//! Passive event-driven Bluetooth peripheral battery watcher (WinRT `DeviceWatcher`).
//! Reads `DEVPKEY_Bluetooth_Battery` (`{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2`) without
//! polling or waking peripherals; native HID/XInput gamepad readings take strict precedence.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ailand_core::{BatterySourceKind, PeripheralBattery};
use windows::core::{h, Interface, Result, HSTRING, GUID};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    DeviceWatcherStatus,
};
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows_collections::{IIterable, IMapView};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const PROP_BATTERY: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
const PROP_CONTAINER: &HSTRING = h!("System.Devices.ContainerId");
const PROP_BTH_CONNECTED: &HSTRING = h!("{83DA6326-97A6-4088-9453-A1923F573B29} 15");
const PROP_CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const PROP_PRESENT: &HSTRING = h!("System.Devices.Present");
const BTH_FILTER: &HSTRING = h!("System.Devices.DeviceInstanceId:~<\"BTH\"");

/// Pure filter requiring positive connection confirmation so paired-but-powered-off
/// Bluetooth devices (e.g. WH-1000XM4 caching 10% with `IsPresent=true`, `Conn15=false`)
/// never trigger phantom low-battery alerts.
pub(crate) fn is_bt_device_connected(
    devnode_connected: Option<bool>,
    aep_connected: Option<bool>,
    present: Option<bool>,
) -> bool {
    if present == Some(false) || devnode_connected == Some(false) || aep_connected == Some(false) {
        return false;
    }
    devnode_connected == Some(true) || aep_connected == Some(true)
}

struct OwnedEvent(HANDLE);
unsafe impl Send for OwnedEvent {}
unsafe impl Sync for OwnedEvent {}

impl OwnedEvent {
    fn create_manual() -> Option<Self> {
        unsafe { CreateEventW(None, true, false, None).ok().map(Self) }
    }

    fn signal(&self) {
        unsafe { let _ = SetEvent(self.0); }
    }

    fn reset(&self) {
        unsafe { let _ = ResetEvent(self.0); }
    }
}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe { let _ = CloseHandle(self.0); }
        }
    }
}

struct BtWatcherGuard {
    watcher: DeviceWatcher,
    tok_added: i64,
    tok_updated: i64,
    tok_removed: i64,
}

impl Drop for BtWatcherGuard {
    fn drop(&mut self) {
        let _ = self.watcher.RemoveAdded(self.tok_added);
        let _ = self.watcher.RemoveUpdated(self.tok_updated);
        let _ = self.watcher.RemoveRemoved(self.tok_removed);
        let _ = self.watcher.Stop();
    }
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn read_u8_prop(props: &IMapView<HSTRING, windows::core::IInspectable>, key: &HSTRING) -> Option<u8> {
    if !props.HasKey(key).ok()? {
        return None;
    }
    let val = props.Lookup(key).ok()?;
    let pv: IPropertyValue = val.cast().ok()?;
    pv.GetUInt8().ok().filter(|&p| p <= 100)
}

fn read_bool_prop(props: &IMapView<HSTRING, windows::core::IInspectable>, key: &HSTRING) -> Option<bool> {
    if !props.HasKey(key).ok()? {
        return None;
    }
    let val = props.Lookup(key).ok()?;
    let pv: IPropertyValue = val.cast().ok()?;
    pv.GetBoolean().ok()
}

fn read_guid_key(props: &IMapView<HSTRING, windows::core::IInspectable>, key: &HSTRING) -> Option<String> {
    if !props.HasKey(key).ok()? {
        return None;
    }
    let val = props.Lookup(key).ok()?;
    let pv: IPropertyValue = val.cast().ok()?;
    let g: GUID = pv.GetGuid().ok()?;
    Some(format!("bt:{:032x}", g.to_u128()))
}

fn scan_bt_batteries() -> Vec<PeripheralBattery> {
    let props_req: IIterable<HSTRING> = vec![
        PROP_BATTERY.clone(),
        PROP_CONTAINER.clone(),
        PROP_BTH_CONNECTED.clone(),
        PROP_CONNECTED.clone(),
        PROP_PRESENT.clone(),
    ]
    .into();
    let Ok(op) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        BTH_FILTER,
        &props_req,
        DeviceInformationKind::Device,
    ) else {
        return Vec::new();
    };
    let Ok(all) = op.join() else {
        return Vec::new();
    };
    let mut out: Vec<PeripheralBattery> = Vec::new();
    for dev in &all {
        let Ok(props) = dev.Properties() else { continue };
        let dev_conn = read_bool_prop(&props, PROP_BTH_CONNECTED);
        let aep_conn = read_bool_prop(&props, PROP_CONNECTED);
        let present = read_bool_prop(&props, PROP_PRESENT);
        if !is_bt_device_connected(dev_conn, aep_conn, present) {
            continue;
        }
        let Some(pct) = read_u8_prop(&props, PROP_BATTERY) else { continue };
        let name = dev.Name().map(|s| s.to_string()).unwrap_or_default();
        if name.trim().is_empty() {
            continue;
        }
        let key = read_guid_key(&props, PROP_CONTAINER)
            .or_else(|| dev.Id().ok().map(|id| format!("bt:{id}")))
            .unwrap_or_else(|| format!("bt:{name}"));
        if let Some(existing) = out.iter_mut().find(|d| d.key == key) {
            existing.percent = pct;
        } else {
            out.push(PeripheralBattery {
                key,
                name,
                percent: pct,
                charging: false,
                source: BatterySourceKind::BluetoothPeripheral,
            });
        }
    }
    out
}

fn create_watcher(wake: Arc<OwnedEvent>) -> Result<BtWatcherGuard> {
    let props: IIterable<HSTRING> = vec![
        PROP_BATTERY.clone(),
        PROP_BTH_CONNECTED.clone(),
        PROP_CONNECTED.clone(),
        PROP_PRESENT.clone(),
    ]
    .into();
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        BTH_FILTER,
        &props,
        DeviceInformationKind::Device,
    )?;
    let w_add = Arc::clone(&wake);
    let tok_added = watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |w, _| {
        if let Some(dw) = w.as_ref() {
            if dw.Status()? != DeviceWatcherStatus::Started {
                w_add.signal();
            }
        }
        Ok(())
    }))?;
    let w_upd = Arc::clone(&wake);
    let tok_updated = watcher.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
        if let Some(upd) = u.as_ref() {
            let p = upd.Properties()?;
            if p.HasKey(PROP_BATTERY)?
                || p.HasKey(PROP_BTH_CONNECTED)?
                || p.HasKey(PROP_CONNECTED)?
                || p.HasKey(PROP_PRESENT)?
            {
                w_upd.signal();
            }
        }
        Ok(())
    }))?;
    let w_rem = Arc::clone(&wake);
    let tok_removed = watcher.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, _| {
        w_rem.signal();
        Ok(())
    }))?;
    let guard = BtWatcherGuard {
        watcher,
        tok_added,
        tok_updated,
        tok_removed,
    };
    guard.watcher.Start()?;
    Ok(guard)
}

pub struct BluetoothBatteryService {
    rx: Receiver<Vec<PeripheralBattery>>,
    stop_event: Arc<OwnedEvent>,
    wake_event: Arc<OwnedEvent>,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for BluetoothBatteryService {}

impl BluetoothBatteryService {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = Arc::new(OwnedEvent::create_manual()?);
        let wake_event = Arc::new(OwnedEvent::create_manual()?);
        let stop_bg = Arc::clone(&stop_event);
        let wake_bg = Arc::clone(&wake_event);
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ailand-bt-bat".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_bt_loop(hwnd_raw, notify_msg, stop_bg, wake_bg, tx);
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok()?;
        Some(Self {
            rx,
            stop_event,
            wake_event,
            worker: Some(worker),
        })
    }

    pub fn refresh_now(&self) {
        self.wake_event.signal();
    }

    pub fn drain_latest(&self) -> Option<Vec<PeripheralBattery>> {
        self.rx.try_iter().last()
    }
}

impl Drop for BluetoothBatteryService {
    fn drop(&mut self) {
        self.stop_event.signal();
        self.wake_event.signal();
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn run_bt_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: Arc<OwnedEvent>,
    wake_event: Arc<OwnedEvent>,
    tx: Sender<Vec<PeripheralBattery>>,
) {
    let last_sent: Arc<Mutex<Vec<PeripheralBattery>>> = Arc::new(Mutex::new(Vec::new()));
    let emit = |list: Vec<PeripheralBattery>| {
        let changed = last_sent
            .lock()
            .map(|mut prev| {
                if *prev != list {
                    *prev = list.clone();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(true);
        if changed {
            let _ = tx.send(list);
            post_notify(hwnd_raw, notify_msg);
        }
    };

    emit(scan_bt_batteries());
    let _watcher = create_watcher(Arc::clone(&wake_event)).ok();
    let handles = [stop_event.0, wake_event.0];
    loop {
        let res = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        wake_event.reset();
        emit(scan_bt_batteries());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_disconnected_paired_sony_headphones() {
        // Exact WH-1000XM4 state verified via pnputil: IsPresent=true, Conn15=false, Aep=None.
        assert!(!is_bt_device_connected(Some(false), None, Some(true)));
        assert!(!is_bt_device_connected(None, None, Some(true)));
        assert!(!is_bt_device_connected(Some(true), None, Some(false)));
        assert!(!is_bt_device_connected(Some(false), Some(true), Some(true)));
        assert!(is_bt_device_connected(Some(true), None, Some(true)));
        assert!(is_bt_device_connected(None, Some(true), Some(true)));
        assert!(is_bt_device_connected(Some(true), Some(true), Some(true)));
    }
}
