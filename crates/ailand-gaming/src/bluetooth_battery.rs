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
const PROP_CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const BTH_FILTER: &HSTRING = h!("System.Devices.DeviceInstanceId:~<\"BTH\"");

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
    let props_req: IIterable<HSTRING> =
        vec![PROP_BATTERY.clone(), PROP_CONTAINER.clone()].into();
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

fn create_watcher(wake_raw: isize) -> Result<DeviceWatcher> {
    let props: IIterable<HSTRING> = vec![PROP_BATTERY.clone(), PROP_CONNECTED.clone()].into();
    let watcher = DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(BTH_FILTER, &props)?;
    watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |w, _| {
        if let Some(dw) = w.as_ref() {
            if dw.Status()? != DeviceWatcherStatus::Started {
                unsafe { let _ = SetEvent(HANDLE(wake_raw as *mut _)); }
            }
        }
        Ok(())
    }))?;
    watcher.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
        if let Some(upd) = u.as_ref() {
            let p = upd.Properties()?;
            if p.HasKey(PROP_BATTERY)? || p.HasKey(PROP_CONNECTED)? {
                unsafe { let _ = SetEvent(HANDLE(wake_raw as *mut _)); }
            }
        }
        Ok(())
    }))?;
    watcher.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, _| {
        unsafe { let _ = SetEvent(HANDLE(wake_raw as *mut _)); }
        Ok(())
    }))?;
    watcher.Start()?;
    Ok(watcher)
}

pub struct BluetoothBatteryService {
    rx: Receiver<Vec<PeripheralBattery>>,
    stop_event: HANDLE,
    wake_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for BluetoothBatteryService {}

impl BluetoothBatteryService {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let wake_event = unsafe { CreateEventW(None, true, false, None).ok() }.or_else(|| {
            unsafe { let _ = CloseHandle(stop_event); }
            None
        })?;
        let stop_raw = stop_event.0 as isize;
        let wake_raw = wake_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("ailand-bt-bat".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_bt_loop(
                    hwnd_raw,
                    notify_msg,
                    HANDLE(stop_raw as *mut _),
                    HANDLE(wake_raw as *mut _),
                    tx,
                );
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(wake_event);
                    let _ = CloseHandle(stop_event);
                }
                return None;
            }
        };
        Some(Self {
            rx,
            stop_event,
            wake_event,
            worker: Some(worker),
        })
    }

    pub fn refresh_now(&self) {
        unsafe { let _ = SetEvent(self.wake_event); }
    }

    pub fn drain_latest(&self) -> Option<Vec<PeripheralBattery>> {
        self.rx.try_iter().last()
    }
}

impl Drop for BluetoothBatteryService {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
            let _ = SetEvent(self.wake_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.wake_event);
            let _ = CloseHandle(self.stop_event);
        }
    }
}

fn run_bt_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    wake_event: HANDLE,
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
    let watcher = create_watcher(wake_event.0 as isize).ok();
    let handles = [stop_event, wake_event];
    loop {
        let res = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        unsafe { let _ = ResetEvent(wake_event); }
        emit(scan_bt_batteries());
    }
    if let Some(w) = watcher {
        let _ = w.Stop();
    }
}
