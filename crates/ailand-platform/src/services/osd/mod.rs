//! Event-driven CoreAudio output volume/mute & default render device monitor.
//! Strictly 0% polling at idle: blocks on `WaitForMultipleObjects(..., INFINITE)`.

mod brightness;

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{implement, GUID, Result, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, PROPERTYKEY, S_FALSE, S_OK, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub use brightness::{parse_brightness_broadcast, BrightnessNotifyGuard, PBT_POWERSETTINGCHANGE};

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init_mta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self { should_uninit: hr == S_OK || hr == S_FALSE }
    }

    fn init_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self { should_uninit: hr == S_OK || hr == S_FALSE }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

#[derive(Debug, Clone)]
pub enum OsdEvent {
    Initial {
        level: f32,
        muted: bool,
        device_name: String,
    },
    Volume {
        level: f32,
        muted: bool,
        device_name: String,
    },
    DeviceChanged {
        level: f32,
        muted: bool,
        device_name: String,
    },
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn read_device_friendly_name(dev: &IMMDevice) -> String {
    use std::ffi::c_void;
    use windows::core::Interface;
    unsafe {
        let vtbl_entry = |obj: *mut c_void, idx: usize| -> *const c_void {
            let vtbl = *(obj.cast::<*const *const c_void>());
            *vtbl.add(idx)
        };
        let raw_dev = dev.as_raw();
        let mut ps: *mut c_void = std::ptr::null_mut();
        let open_ps: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(vtbl_entry(raw_dev, 4));
        if open_ps(raw_dev, STGM_READ.0, &mut ps) != 0 || ps.is_null() {
            return String::from("Audio");
        }
        let mut pv = PROPVARIANT::default();
        let get_val: extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PROPVARIANT) -> i32 =
            std::mem::transmute(vtbl_entry(ps, 5));
        let mut name = String::new();
        if get_val(ps, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) == 0 {
            let s = pv.to_string();
            if !s.trim().is_empty() {
                name = s;
            }
            let _ = PropVariantClear(&mut pv);
        }
        let release: extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(vtbl_entry(ps, 2));
        let _ = release(ps);
        if name.is_empty() {
            String::from("Audio")
        } else {
            name
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct RenderVolCallback {
    tx: Sender<OsdEvent>,
    device_name: String,
    hwnd_raw: isize,
    notify_msg: u32,
}

impl IAudioEndpointVolumeCallback_Impl for RenderVolCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if !pnotify.is_null() {
            let data = unsafe { &*pnotify };
            let level = data.fMasterVolume.clamp(0.0, 1.0);
            let muted = data.bMuted.as_bool();
            let _ = self.tx.send(OsdEvent::Volume {
                level,
                muted,
                device_name: self.device_name.clone(),
            });
            post_notify(self.hwnd_raw, self.notify_msg);
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct RenderDeviceCallback {
    rebind: Arc<AtomicBool>,
    event_raw: isize,
}

impl IMMNotificationClient_Impl for RenderDeviceCallback_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.rebind.store(true, Ordering::Release);
            if self.event_raw != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(self.event_raw as *mut _));
                }
            }
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct RenderVolBinding {
    endpoint: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for RenderVolBinding {
    fn drop(&mut self) {
        unsafe {
            let _ = self.endpoint.UnregisterControlChangeNotify(&self.callback);
        }
    }
}

fn bind_default_render(
    enumerator: &IMMDeviceEnumerator,
    tx: &Sender<OsdEvent>,
    hwnd_raw: isize,
    notify_msg: u32,
) -> Option<(RenderVolBinding, String, f32, bool)> {
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()? };
    let device_name = read_device_friendly_name(&dev);
    let endpoint: IAudioEndpointVolume = unsafe { dev.Activate(CLSCTX_ALL, None).ok()? };
    let level = unsafe { endpoint.GetMasterVolumeLevelScalar() }.unwrap_or(0.5).clamp(0.0, 1.0);
    let muted = unsafe { endpoint.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
    let callback: IAudioEndpointVolumeCallback = RenderVolCallback {
        tx: tx.clone(),
        device_name: device_name.clone(),
        hwnd_raw,
        notify_msg,
    }
    .into();
    unsafe {
        endpoint.RegisterControlChangeNotify(&callback).ok()?;
    }
    Some((RenderVolBinding { endpoint, callback }, device_name, level, muted))
}

pub struct OsdMonitor {
    rx: Receiver<OsdEvent>,
    stop_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for OsdMonitor {}

impl OsdMonitor {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let stop_raw = stop_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("ailand-osd".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_osd_loop(hwnd_raw, notify_msg, HANDLE(stop_raw as *mut _), tx);
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = windows::Win32::Foundation::CloseHandle(stop_event);
                }
                return None;
            }
        };
        Some(Self { rx, stop_event, worker: Some(worker) })
    }

    pub fn drain(&self) -> Vec<OsdEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for OsdMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.stop_event);
        }
    }
}

fn run_osd_loop(hwnd_raw: isize, notify_msg: u32, stop_event: HANDLE, tx: Sender<OsdEvent>) {
    // Declare `_com` BEFORE all COM objects so they drop before `CoUninitialize`.
    let _com = ComGuard::init_mta();
    let Ok(rebind_ev) = (unsafe { CreateEventW(None, true, false, None) }) else {
        return;
    };
    let Ok(enumerator): Result<IMMDeviceEnumerator> =
        (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
    else {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(rebind_ev);
        }
        return;
    };
    let rebind = Arc::new(AtomicBool::new(false));
    let dev_client: IMMNotificationClient = RenderDeviceCallback {
        rebind: Arc::clone(&rebind),
        event_raw: rebind_ev.0 as isize,
    }
    .into();
    if unsafe { enumerator.RegisterEndpointNotificationCallback(&dev_client) }.is_err() {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(rebind_ev);
        }
        return;
    }

    // Bind initial endpoint silently (populate Home chips, no flash OSD at app startup).
    let mut binding = bind_default_render(&enumerator, &tx, hwnd_raw, notify_msg)
        .map(|(b, name, level, muted)| {
            let _ = tx.send(OsdEvent::Initial { level, muted, device_name: name });
            post_notify(hwnd_raw, notify_msg);
            b
        });

    let handles = [stop_event, rebind_ev];
    loop {
        let res = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        if res.0 == WAIT_OBJECT_0.0 + 1 {
            unsafe {
                let _ = ResetEvent(rebind_ev);
            }
            if rebind.swap(false, Ordering::AcqRel) {
                binding = None;
                if let Some((new_b, name, level, muted)) =
                    bind_default_render(&enumerator, &tx, hwnd_raw, notify_msg)
                {
                    binding = Some(new_b);
                    let _ = tx.send(OsdEvent::DeviceChanged { level, muted, device_name: name });
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        } else {
            break;
        }
    }

    drop(binding);
    unsafe {
        let _ = enumerator.UnregisterEndpointNotificationCallback(&dev_client);
        let _ = windows::Win32::Foundation::CloseHandle(rebind_ev);
    }
}

/// Toggles mute on the default audio render endpoint (`eRender`, `eConsole`).
pub fn toggle_system_render_mute() -> Option<(f32, bool)> {
    let _com = ComGuard::init_sta();
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()? };
    let endpoint: IAudioEndpointVolume = unsafe { dev.Activate(CLSCTX_ALL, None).ok()? };
    let cur_muted = unsafe { endpoint.GetMute() }.ok()?.as_bool();
    let next_muted = !cur_muted;
    unsafe { endpoint.SetMute(next_muted, std::ptr::null()).ok()? };
    let level = unsafe { endpoint.GetMasterVolumeLevelScalar() }.unwrap_or(0.0).clamp(0.0, 1.0);
    Some((level, next_muted))
}

/// Adjusts master volume on the default render endpoint by `delta` (`-1.0..=1.0`).
/// Automatically unmutes when raising volume.
pub fn adjust_system_render_volume(delta: f32) -> Option<(f32, bool, String)> {
    let _com = ComGuard::init_sta();
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()? };
    let name = read_device_friendly_name(&dev);
    let endpoint: IAudioEndpointVolume = unsafe { dev.Activate(CLSCTX_ALL, None).ok()? };
    let cur = unsafe { endpoint.GetMasterVolumeLevelScalar() }.unwrap_or(0.5).clamp(0.0, 1.0);
    let next = (cur + delta).clamp(0.0, 1.0);
    unsafe { endpoint.SetMasterVolumeLevelScalar(next, std::ptr::null()).ok()? };
    let mut muted = unsafe { endpoint.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
    if delta > 0.0 && muted {
        unsafe { let _ = endpoint.SetMute(false, std::ptr::null()); }
        muted = false;
    }
    Some((next, muted, name))
}
