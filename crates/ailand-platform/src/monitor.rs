//! Per-monitor DPI awareness and multi-monitor metrics helpers.

use ailand_core::ScreenRect;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorMetrics {
    pub screen: ScreenRect,
    pub dpi: f32,
    pub scale: f32,
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn metrics_from_hmonitor(hmon: HMONITOR) -> MonitorMetrics {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let screen = if GetMonitorInfoW(hmon, &mut info).as_bool() {
            ScreenRect {
                left: info.rcMonitor.left,
                top: info.rcMonitor.top,
                width: (info.rcMonitor.right - info.rcMonitor.left).max(640),
                height: (info.rcMonitor.bottom - info.rcMonitor.top).max(480),
            }
        } else {
            ScreenRect { left: 0, top: 0, width: 1920, height: 1080 }
        };
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let dpi = if dpi_x >= 48 { dpi_x as f32 } else { 96.0 };
        MonitorMetrics { screen, dpi, scale: (dpi / 96.0).max(0.5) }
    }
}

pub fn primary_monitor_metrics() -> MonitorMetrics {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        metrics_from_hmonitor(hmon)
    }
}

/// Returns metrics for the monitor currently containing the mouse cursor.
pub fn monitor_under_cursor() -> MonitorMetrics {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            return metrics_from_hmonitor(hmon);
        }
    }
    primary_monitor_metrics()
}

/// Enumerates all active monitors sorted left-to-right, top-to-bottom.
pub fn enumerate_monitors() -> Vec<MonitorMetrics> {
    unsafe extern "system" fn cb(hmon: HMONITOR, _hdc: HDC, _rc: *mut RECT, data: LPARAM) -> BOOL {
        let out = unsafe { &mut *(data.0 as *mut Vec<MonitorMetrics>) };
        out.push(metrics_from_hmonitor(hmon));
        BOOL::from(true)
    }
    let mut list: Vec<MonitorMetrics> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    if list.is_empty() {
        list.push(primary_monitor_metrics());
    }
    list.sort_by_key(|m| (m.screen.left, m.screen.top));
    list
}
