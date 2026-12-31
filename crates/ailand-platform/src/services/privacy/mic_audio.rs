//! Event-driven CoreAudio capture-endpoint mute watcher (`IAudioEndpointVolumeCallback`)
//! and 1-click system microphone mute toggle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Foundation::{HANDLE, PROPERTYKEY, S_FALSE, S_OK};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::SetEvent;

pub(super) struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub(super) fn init_mta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }

    pub(super) fn init_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn signal_event(raw: isize) {
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut _));
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct MicVolCallback {
    muted: Arc<AtomicBool>,
    event_raw: isize,
}

impl IAudioEndpointVolumeCallback_Impl for MicVolCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if !pnotify.is_null() {
            let is_muted = unsafe { (*pnotify).bMuted.as_bool() };
            self.muted.store(is_muted, Ordering::Release);
            signal_event(self.event_raw);
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct CaptureDeviceCallback {
    rebind: Arc<AtomicBool>,
    event_raw: isize,
}

impl IMMNotificationClient_Impl for CaptureDeviceCallback_Impl {
    fn OnDeviceStateChanged(&self, _pwstrdeviceid: &PCWSTR, _dwnewstate: DEVICE_STATE) -> Result<()> {
        self.rebind.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        self.rebind.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        self.rebind.store(true, Ordering::Release);
        signal_event(self.event_raw);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        _role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> Result<()> {
        if flow == eCapture {
            self.rebind.store(true, Ordering::Release);
            signal_event(self.event_raw);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _pwstrdeviceid: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct CaptureVolBinding {
    endpoint: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for CaptureVolBinding {
    fn drop(&mut self) {
        unsafe {
            let _ = self.endpoint.UnregisterControlChangeNotify(&self.callback);
        }
    }
}

fn default_capture_device(enumerator: &IMMDeviceEnumerator) -> Option<IMMDevice> {
    unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eCapture, eCommunications)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
            .ok()
    }
}

fn device_id_string(dev: &IMMDevice) -> String {
    unsafe {
        let Ok(pw) = dev.GetId() else {
            return String::new();
        };
        let s = pw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pw.0.cast()));
        s
    }
}

fn activate_endpoint_volume(dev: &IMMDevice) -> Option<IAudioEndpointVolume> {
    unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() }
}

pub(super) struct CaptureAudioWatcher {
    enumerator: IMMDeviceEnumerator,
    dev_client: IMMNotificationClient,
    binding: Option<CaptureVolBinding>,
    muted: Arc<AtomicBool>,
    rebind: Arc<AtomicBool>,
    event_raw: isize,
}

impl CaptureAudioWatcher {
    pub(super) fn new(event_raw: isize) -> Option<Self> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
        let muted = Arc::new(AtomicBool::new(false));
        let rebind = Arc::new(AtomicBool::new(false));
        let dev_client: IMMNotificationClient = CaptureDeviceCallback {
            rebind: Arc::clone(&rebind),
            event_raw,
        }
        .into();
        unsafe {
            enumerator.RegisterEndpointNotificationCallback(&dev_client).ok()?;
        }
        let mut watcher = Self {
            enumerator,
            dev_client,
            binding: None,
            muted,
            rebind,
            event_raw,
        };
        watcher.bind_default();
        Some(watcher)
    }

    fn bind_default(&mut self) {
        self.binding = None;
        let Some(dev) = default_capture_device(&self.enumerator) else {
            self.muted.store(false, Ordering::Release);
            return;
        };
        let Some(endpoint) = activate_endpoint_volume(&dev) else {
            self.muted.store(false, Ordering::Release);
            return;
        };
        let is_muted = unsafe { endpoint.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        self.muted.store(is_muted, Ordering::Release);
        let callback: IAudioEndpointVolumeCallback = MicVolCallback {
            muted: Arc::clone(&self.muted),
            event_raw: self.event_raw,
        }
        .into();
        if unsafe { endpoint.RegisterControlChangeNotify(&callback) }.is_ok() {
            self.binding = Some(CaptureVolBinding { endpoint, callback });
        }
    }

    pub(super) fn sync(&mut self) -> (bool, bool, bool) {
        let rebound = self.rebind.swap(false, Ordering::AcqRel);
        if rebound {
            self.bind_default();
        }
        let has_dev = self.binding.is_some();
        let muted = self.muted.load(Ordering::Acquire);
        (has_dev, has_dev && muted, rebound)
    }
}

impl Drop for CaptureAudioWatcher {
    fn drop(&mut self) {
        // Unregister endpoint volume callback before releasing the enumerator client.
        self.binding = None;
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.dev_client);
        }
    }
}

/// Returns `(has_mic_device, is_muted)` for the default capture endpoint.
pub fn query_system_mic_mute() -> (bool, bool) {
    let _com = ComGuard::init_sta();
    let Ok(enumerator): Result<IMMDeviceEnumerator> =
        (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
    else {
        return (false, false);
    };
    let Some(dev) = default_capture_device(&enumerator) else {
        return (false, false);
    };
    let Some(endpoint) = activate_endpoint_volume(&dev) else {
        return (false, false);
    };
    let muted = unsafe { endpoint.GetMute() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    (true, muted)
}

/// Toggles mute on the default communications capture endpoint (and console endpoint if distinct).
/// Returns `Some(new_muted)` on success, or `None` if no capture device is available.
pub fn toggle_system_mic_mute() -> Option<bool> {
    let _com = ComGuard::init_sta();
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
    let comm_dev = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications).ok() };
    let console_dev = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok() };
    let primary = comm_dev.as_ref().or(console_dev.as_ref())?;
    let primary_vol = activate_endpoint_volume(primary)?;
    let cur = unsafe { primary_vol.GetMute() }.ok()?.as_bool();
    let target = !cur;
    unsafe {
        primary_vol.SetMute(target, std::ptr::null()).ok()?;
    }
    if let (Some(c_dev), Some(k_dev)) = (comm_dev.as_ref(), console_dev.as_ref()) {
        let id_comm = device_id_string(c_dev);
        let id_console = device_id_string(k_dev);
        if !id_console.is_empty() && !id_console.eq_ignore_ascii_case(&id_comm) {
            if let Some(k_vol) = activate_endpoint_volume(k_dev) {
                unsafe {
                    let _ = k_vol.SetMute(target, std::ptr::null());
                }
            }
        }
    }
    Some(target)
}
