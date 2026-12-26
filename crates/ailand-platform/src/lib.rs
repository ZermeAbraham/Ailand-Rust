//! Win32 platform host for Ailand Native.

mod dnd;
mod gamebar_win;
mod monitor;
mod settings_win;
mod telemetry;
mod tray;
mod window;

pub use ailand_render::RenderBackend;
pub use monitor::{enable_per_monitor_dpi, primary_monitor_metrics, MonitorMetrics};
pub use telemetry::{local_time_hhmm, sample_memory, MemorySnapshot};
pub use window::{IslandApp, RunOptions};
