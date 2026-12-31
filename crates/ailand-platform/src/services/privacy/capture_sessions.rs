//! Real-time CoreAudio capture session monitor (`IAudioSessionManager2`).
//! Detects active microphone usage by PID even when Windows ConsentStore lags or
//! caches `LastUsedTimeStop`. Strictly 0% polling: wakes only on COM session events.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ailand_core::parse_consent_subkey_app_name;
use windows::core::{implement, Interface, Result, GUID, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    eCapture, AudioSessionDisconnectReason, AudioSessionState,
    AudioSessionStateActive, IAudioSessionControl, IAudioSessionControl2, IAudioSessionEnumerator,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, SetEvent, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

fn signal_event(raw: isize) {
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut _));
        }
    }
}

#[implement(IAudioSessionEvents)]
struct SessionEventsCb {
    dirty: Arc<AtomicBool>,
    event_raw: isize,
}

impl IAudioSessionEvents_Impl for SessionEventsCb_Impl {
    fn OnDisplayNameChanged(
        &self,
        _newdisplayname: &windows::core::PCWSTR,
        _eventcontext: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(
        &self,
        _newiconpath: &windows::core::PCWSTR,
        _eventcontext: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(
        &self,
        _newvolume: f32,
        _newmute: windows::core::BOOL,
        _eventcontext: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(
        &self,
        _channelcount: u32,
        _newchannelvolumearray: *const f32,
        _changedchannel: u32,
        _eventcontext: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(
        &self,
        _newgroupingparam: *const GUID,
        _eventcontext: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, _newstate: AudioSessionState) -> Result<()> {
        self.dirty.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }

    fn OnSessionDisconnected(&self, _disconnectreason: AudioSessionDisconnectReason) -> Result<()> {
        self.dirty.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct SessionCreatedCb {
    dirty: Arc<AtomicBool>,
    event_raw: isize,
}

impl IAudioSessionNotification_Impl for SessionCreatedCb_Impl {
    fn OnSessionCreated(&self, _newsession: windows::core::Ref<'_, IAudioSessionControl>) -> Result<()> {
        self.dirty.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }
}

struct SessionSub {
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
}

impl Drop for SessionSub {
    fn drop(&mut self) {
        unsafe {
            let _ = self.control.UnregisterAudioSessionNotification(&self.events);
        }
    }
}

struct ManagerBinding {
    manager: IAudioSessionManager2,
    notif: IAudioSessionNotification,
    subs: Vec<SessionSub>,
}

impl Drop for ManagerBinding {
    fn drop(&mut self) {
        self.subs.clear();
        unsafe {
            let _ = self.manager.UnregisterSessionNotification(&self.notif);
        }
    }
}

fn process_label_from_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok.ok()?;
    if len == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let label = parse_consent_subkey_app_name(&path, true);
    (!label.is_empty()).then_some(label)
}

fn collect_manager_sessions(
    manager: &IAudioSessionManager2,
    dirty: &Arc<AtomicBool>,
    event_raw: isize,
    register_events: bool,
    out_subs: &mut Vec<SessionSub>,
    out_apps: &mut Vec<String>,
) {
    let Ok(en): Result<IAudioSessionEnumerator> = (unsafe { manager.GetSessionEnumerator() }) else {
        return;
    };
    let count = unsafe { en.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(ctrl) = (unsafe { en.GetSession(i) }) else {
            continue;
        };
        if register_events {
            let ev: IAudioSessionEvents = SessionEventsCb {
                dirty: Arc::clone(dirty),
                event_raw,
            }
            .into();
            if unsafe { ctrl.RegisterAudioSessionNotification(&ev) }.is_ok() {
                out_subs.push(SessionSub {
                    control: ctrl.clone(),
                    events: ev,
                });
            }
        }
        let state = unsafe { ctrl.GetState() }.unwrap_or(AudioSessionState(0));
        if state != AudioSessionStateActive {
            continue;
        }
        if let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() {
            if let Ok(pid) = unsafe { ctrl2.GetProcessId() } {
                if let Some(label) = process_label_from_pid(pid) {
                    out_apps.push(label);
                }
            }
        }
    }
}

fn dedup_apps(mut apps: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    apps.retain(|name| seen.insert(name.to_ascii_lowercase()));
    apps
}

pub(super) struct CaptureSessionWatcher {
    bindings: Vec<ManagerBinding>,
    dirty: Arc<AtomicBool>,
    event_raw: isize,
}

impl CaptureSessionWatcher {
    pub(super) fn new(enumerator: &IMMDeviceEnumerator, event_raw: isize) -> Self {
        let dirty = Arc::new(AtomicBool::new(true));
        let mut w = Self {
            bindings: Vec::new(),
            dirty,
            event_raw,
        };
        w.rebind(enumerator);
        w
    }

    pub(super) fn rebind(&mut self, enumerator: &IMMDeviceEnumerator) {
        self.bindings.clear();
        let mut seen_ids = HashSet::new();
        let Ok(col) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }) else {
            return;
        };
        let count = unsafe { col.GetCount() }.unwrap_or(0);
        for i in 0..count {
            let Ok(dev) = (unsafe { col.Item(i) }) else {
                continue;
            };
            let id = unsafe {
                dev.GetId()
                    .ok()
                    .map(|pw| {
                        let s = pw.to_string().unwrap_or_default();
                        windows::Win32::System::Com::CoTaskMemFree(Some(pw.0.cast()));
                        s
                    })
                    .unwrap_or_default()
            };
            if !id.is_empty() && !seen_ids.insert(id.to_ascii_lowercase()) {
                continue;
            }
            let Ok(manager) = (unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) })
            else {
                continue;
            };
            let notif: IAudioSessionNotification = SessionCreatedCb {
                dirty: Arc::clone(&self.dirty),
                event_raw: self.event_raw,
            }
            .into();
            if unsafe { manager.RegisterSessionNotification(&notif) }.is_err() {
                continue;
            }
            self.bindings.push(ManagerBinding {
                manager,
                notif,
                subs: Vec::new(),
            });
        }
        self.dirty.store(true, Ordering::Release);
    }

    pub(super) fn sync(&mut self, need_rebind: bool, enumerator: &IMMDeviceEnumerator) -> Vec<String> {
        if need_rebind {
            self.rebind(enumerator);
        }
        let mut apps = Vec::new();
        let refresh = self.dirty.swap(false, Ordering::AcqRel) || need_rebind;
        for b in &mut self.bindings {
            if refresh {
                b.subs.clear();
            }
            let mut dummy = Vec::new();
            let subs_target = if refresh { &mut b.subs } else { &mut dummy };
            collect_manager_sessions(
                &b.manager,
                &self.dirty,
                self.event_raw,
                refresh,
                subs_target,
                &mut apps,
            );
        }
        dedup_apps(apps)
    }
}

/// One-shot scan of active capture sessions via CoreAudio (`--doctor` helper).
pub fn scan_active_capture_session_apps() -> Vec<String> {
    use windows::Win32::Media::Audio::MMDeviceEnumerator;
    use windows::Win32::System::Com::CoCreateInstance;
    let _com = super::mic_audio::ComGuard::init_sta();
    let Ok(enumerator): Result<IMMDeviceEnumerator> =
        (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
    else {
        return Vec::new();
    };
    let dummy_dirty = Arc::new(AtomicBool::new(false));
    let mut apps = Vec::new();
    let mut seen_ids = HashSet::new();
    let Ok(col) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }) else {
        return Vec::new();
    };
    let count = unsafe { col.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(dev) = (unsafe { col.Item(i) }) else {
            continue;
        };
        let id = unsafe {
            dev.GetId()
                .ok()
                .map(|pw| {
                    let s = pw.to_string().unwrap_or_default();
                    windows::Win32::System::Com::CoTaskMemFree(Some(pw.0.cast()));
                    s
                })
                .unwrap_or_default()
        };
        if !id.is_empty() && !seen_ids.insert(id.to_ascii_lowercase()) {
            continue;
        }
        if let Ok(manager) = unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) } {
            let mut dummy = Vec::new();
            collect_manager_sessions(&manager, &dummy_dirty, 0, false, &mut dummy, &mut apps);
        }
    }
    let _ = std::mem::size_of::<AUDIO_VOLUME_NOTIFICATION_DATA>();
    dedup_apps(apps)
}
