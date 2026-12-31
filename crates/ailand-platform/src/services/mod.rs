//! Event-driven Phase C system services (zero polling at idle, 256 KB worker stacks).

pub mod downloads;
mod downloads_chromium;
pub mod guard_ipc;
pub mod live_activity;
pub mod notifications;
pub mod ocr;
pub mod osd;
pub mod power;
pub mod privacy;
pub mod raw_input;
pub mod shell_progress;
pub mod smooth_bridge;
pub mod startup;
pub mod steam_downloads;

pub use downloads::{DownloadEvent, DownloadMonitor};
pub use guard_ipc::{is_guard_payload_fresh, is_guard_pid_alive, read_guard_state};
pub use live_activity::{
    ailand_live_activity_msg, read_live_activity_file, send_live_activity_cli,
};
pub use notifications::{NotificationEvent, NotificationService};
pub use ocr::recognize_pbgra_ocr;
pub use osd::{
    adjust_system_render_volume, parse_brightness_broadcast, toggle_system_render_mute,
    BrightnessNotifyGuard, OsdEvent, OsdMonitor, PBT_POWERSETTINGCHANGE,
};
pub use power::{
    parse_power_saver_broadcast, PowerAlert, PowerMonitor, PowerSaverNotifyGuard,
};
pub use privacy::{
    query_system_mic_mute, scan_current_privacy_apps, toggle_system_mic_mute, PrivacyMonitor,
};
pub use raw_input::{
    raw_input_is_consumer_home, register_device_notifications, register_gamepad_raw_input,
    unregister_device_notifications, unregister_gamepad_raw_input,
};
pub use smooth_bridge::SmoothBridgeService;
pub use startup::{is_startup_enabled, set_startup_enabled, sync_startup_exe_path};
pub use steam_downloads::{SteamDownloadEvent, SteamDownloadMonitor};
