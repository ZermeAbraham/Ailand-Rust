//! Win32 platform host for Ailand Native.

mod dnd;
mod host;
mod memory;
mod monitor;
mod screenshot;
mod services;
mod settings_win;
mod telemetry;
mod tray;
mod vault;

pub use ailand_render::RenderBackend;
pub use monitor::{enable_per_monitor_dpi, primary_monitor_metrics, MonitorMetrics};
pub use telemetry::{local_time_hhmm, sample_memory, MemorySnapshot};
pub use host::{
    append_error_log, attach_parent_console, show_fatal_error_dialog, IslandApp, RunOptions,
};
pub use services::send_live_activity_cli;
pub use vault::{run_context_probe_cli, run_vault_hello_cli};
