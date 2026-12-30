//! Event-driven `IMMNotificationClient` watcher signaling default render endpoint changes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, DEVICE_STATE,
};
use windows::Win32::Foundation::PROPERTYKEY;

#[implement(IMMNotificationClient)]
struct DefaultEndpointClient {
    dirty: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DefaultEndpointClient_Impl {
    fn OnDeviceStateChanged(&self, _pwstrdeviceid: &PCWSTR, _dwnewstate: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.dirty.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _pwstrdeviceid: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub(super) struct DefaultEndpointWatcher {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    dirty: Arc<AtomicBool>,
}

impl DefaultEndpointWatcher {
    pub fn register(enumerator: IMMDeviceEnumerator) -> Option<Self> {
        let dirty = Arc::new(AtomicBool::new(false));
        let client: IMMNotificationClient = DefaultEndpointClient {
            dirty: Arc::clone(&dirty),
        }
        .into();
        unsafe {
            enumerator.RegisterEndpointNotificationCallback(&client).ok()?;
        }
        Some(Self {
            enumerator,
            client,
            dirty,
        })
    }

    pub fn take_changed(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }
}

impl Drop for DefaultEndpointWatcher {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}
