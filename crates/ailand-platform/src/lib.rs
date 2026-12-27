//! Win32 platform host for Ailand Native.

mod dnd;
mod host;
mod monitor;
mod quick_ask_win;
mod screenshot_win;
mod services;
mod settings_win;
mod telemetry;
mod tray;

pub use ailand_render::RenderBackend;
pub use monitor::{enable_per_monitor_dpi, primary_monitor_metrics, MonitorMetrics};
pub use telemetry::{local_time_hhmm, sample_memory, MemorySnapshot};
pub use host::{IslandApp, RunOptions};
