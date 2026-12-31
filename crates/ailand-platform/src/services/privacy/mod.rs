//! Event-driven mic/cam privacy monitor (`RegNotifyChangeKeyValue` + CoreAudio callbacks).
//! Strictly 0% polling at idle: blocks on `WaitForMultipleObjects(..., INFINITE)`.

mod capture_sessions;
mod mic_audio;
mod registry;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ailand_core::PrivacyState;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use capture_sessions::CaptureSessionWatcher;
pub use mic_audio::{query_system_mic_mute, toggle_system_mic_mute};
use mic_audio::{CaptureAudioWatcher, ComGuard};
use registry::{scan_active_from_hkey, ConsentKeyWatch, CAM_SUBKEY, MIC_SUBKEY};

fn merge_app_lists(primary: &[String], secondary: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(primary.len() + secondary.len());
    for s in primary.iter().chain(secondary.iter()) {
        if seen.insert(s.to_ascii_lowercase()) {
            out.push(s.clone());
        }
    }
    out
}

/// Read-only snapshot of `(mic_apps, cam_apps)` merging ConsentStore + CoreAudio sessions.
pub fn scan_current_privacy_apps() -> (Vec<String>, Vec<String>) {
    let (consent_mic, cam) = registry::scan_current_privacy_apps();
    let session_mic = capture_sessions::scan_active_capture_session_apps();
    (merge_app_lists(&session_mic, &consent_mic), cam)
}

pub struct PrivacyMonitor {
    latest: Arc<Mutex<PrivacyState>>,
    stop_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for PrivacyMonitor {}

impl PrivacyMonitor {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let latest = Arc::new(Mutex::new(PrivacyState::default()));
        let latest_worker = Arc::clone(&latest);

        let worker = match thread::Builder::new()
            .name("ailand-privacy".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_privacy_loop(hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), latest_worker);
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(stop_event);
                }
                return None;
            }
        };

        Some(Self {
            latest,
            stop_event,
            worker: Some(worker),
        })
    }

    pub fn snapshot(&self) -> PrivacyState {
        self.latest.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for PrivacyMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.stop_event);
        }
    }
}

fn run_privacy_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    latest: Arc<Mutex<PrivacyState>>,
) {
    // Declare `_com` BEFORE `audio_watcher` so COM interfaces drop before `CoUninitialize`.
    let _com = ComGuard::init_mta();
    let Ok(audio_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
        return;
    };

    let mic_watch = ConsentKeyWatch::open(MIC_SUBKEY);
    let cam_watch = ConsentKeyWatch::open(CAM_SUBKEY);
    let mut audio_watcher = CaptureAudioWatcher::new(audio_event.0 as isize);
    let session_enum: Option<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
    let mut session_watcher = session_enum
        .as_ref()
        .map(|en| CaptureSessionWatcher::new(en, audio_event.0 as isize));

    let mut handles = Vec::with_capacity(4);
    handles.push(stop_event);
    let audio_idx = handles.len();
    handles.push(audio_event);
    let mic_idx = mic_watch.as_ref().map(|w| {
        let i = handles.len();
        handles.push(w.event);
        i
    });
    let cam_idx = cam_watch.as_ref().map(|w| {
        let i = handles.len();
        handles.push(w.event);
        i
    });

    // Arm registry watches BEFORE initial scan so concurrent transitions aren't missed.
    if let Some(ref w) = mic_watch {
        let _ = w.rearm();
    }
    if let Some(ref w) = cam_watch {
        let _ = w.rearm();
    }

    let (mut has_mic_device, mut mic_muted, _) = audio_watcher
        .as_mut()
        .map(CaptureAudioWatcher::sync)
        .unwrap_or((false, false, false));
    let mut session_mic_apps = match (session_watcher.as_mut(), session_enum.as_ref()) {
        (Some(sw), Some(en)) => sw.sync(false, en),
        _ => Vec::new(),
    };
    let mut consent_mic_apps = mic_watch
        .as_ref()
        .map(|w| scan_active_from_hkey(w.hkey))
        .unwrap_or_default();
    let mut cam_apps = cam_watch
        .as_ref()
        .map(|w| scan_active_from_hkey(w.hkey))
        .unwrap_or_default();

    let mut prev = PrivacyState {
        mic_apps: merge_app_lists(&session_mic_apps, &consent_mic_apps),
        cam_apps: cam_apps.clone(),
        mic_muted,
        has_mic_device,
    };
    if let Ok(mut guard) = latest.lock() {
        *guard = prev.clone();
    }
    post_update(hwnd_raw, notify_msg);

    loop {
        let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let base = WAIT_OBJECT_0.0;
        if wait.0 == base {
            break;
        }
        if wait.0 < base || (wait.0 - base) as usize >= handles.len() {
            break;
        }
        let signaled = (wait.0 - base) as usize;
        if signaled == audio_idx {
            unsafe {
                let _ = ResetEvent(audio_event);
            }
            let mut rebound = false;
            if let Some(ref mut aw) = audio_watcher {
                let (h, m, dev_changed) = aw.sync();
                if dev_changed || h != has_mic_device {
                    rebound = true;
                }
                has_mic_device = h;
                mic_muted = m;
            }
            if let (Some(sw), Some(en)) = (session_watcher.as_mut(), session_enum.as_ref()) {
                session_mic_apps = sw.sync(rebound, en);
            }
        } else if Some(signaled) == mic_idx {
            if let Some(ref w) = mic_watch {
                let _ = w.rearm();
                consent_mic_apps = scan_active_from_hkey(w.hkey);
            }
        } else if Some(signaled) == cam_idx {
            if let Some(ref w) = cam_watch {
                let _ = w.rearm();
                cam_apps = scan_active_from_hkey(w.hkey);
            }
        }

        let next = PrivacyState {
            mic_apps: merge_app_lists(&session_mic_apps, &consent_mic_apps),
            cam_apps: cam_apps.clone(),
            mic_muted,
            has_mic_device,
        };
        if next != prev {
            prev = next.clone();
            if let Ok(mut guard) = latest.lock() {
                *guard = next;
            }
            post_update(hwnd_raw, notify_msg);
        }
    }

    drop(session_watcher);
    drop(session_enum);
    drop(audio_watcher);
    drop(mic_watch);
    drop(cam_watch);
    unsafe {
        let _ = CloseHandle(audio_event);
    }
}

fn post_update(hwnd_raw: isize, notify_msg: u32) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            notify_msg,
            WPARAM(0),
            LPARAM(0),
        );
    }
}
