//! Event-driven Phase C system services (zero polling at idle, 256 KB worker stacks).

pub mod downloads;
pub mod guard_ipc;
pub mod notifications;
pub mod ocr;
pub mod power;
pub mod raw_input;
pub mod smooth_bridge;
pub mod startup;

pub use downloads::{DownloadEvent, DownloadMonitor};
pub use guard_ipc::{is_guard_payload_fresh, is_guard_pid_alive, read_guard_state};
pub use notifications::{NotificationEvent, NotificationService};
pub use ocr::recognize_pbgra_ocr;
pub use power::{PowerAlert, PowerMonitor};
pub use raw_input::{
    raw_input_is_consumer_home, register_device_notifications, register_gamepad_raw_input,
    unregister_device_notifications, unregister_gamepad_raw_input,
};
pub use smooth_bridge::SmoothBridgeService;
pub use startup::{is_startup_enabled, set_startup_enabled, sync_startup_exe_path};
