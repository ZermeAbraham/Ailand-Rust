//! Platform-level Vault services: real Windows Hello TPM (`KeyCredentialManager`),
//! on-demand Level-A contextual capture (`IUIAutomation`), and secure Win+V-excluded actions.

pub mod actions;
pub mod context;
pub mod hello;

pub use actions::{
    auto_type_with_mode, clear_clipboard_if_unchanged, copy_secret_excluded, decide_autofill_mode,
    AutoFillMode,
};
pub use context::{capture_active_context, run_context_probe_cli};
pub use hello::{
    delete_hello_tpm_key, enroll_hello_tpm, is_hello_supported, run_vault_hello_cli,
    unlock_hello_tpm, HelloInteractionGate,
};

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Returns the current executable path ONLY when running as `ailand.exe` so `cargo test`
/// harnesses fall back to in-process execution cleanly.
pub(crate) fn ailand_exe_for_subproc() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_name()?.to_str()?;
    name.eq_ignore_ascii_case("ailand.exe").then_some(exe)
}
