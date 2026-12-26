//! Per-monitor DPI awareness and primary monitor metrics.

use ailand_core::ScreenRect;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};

#[derive(Debug, Clone, Copy)]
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

pub fn primary_monitor_metrics() -> MonitorMetrics {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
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
            ScreenRect {
                left: 0,
                top: 0,
                width: 1920,
                height: 1080,
            }
        };

        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let dpi = if dpi_x >= 48 { dpi_x as f32 } else { 96.0 };
        MonitorMetrics {
            screen,
            dpi,
            scale: (dpi / 96.0).max(0.5),
        }
    }
}
