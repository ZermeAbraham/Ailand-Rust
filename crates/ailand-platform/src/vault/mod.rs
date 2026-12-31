//! Platform-level Vault services: real Windows Hello TPM (`KeyCredentialManager`),
//! on-demand Level-A contextual capture (`IUIAutomation`), and secure Win+V-excluded actions.

pub mod actions;
pub mod context;
pub mod hello;

pub use actions::{auto_type_credentials, clear_clipboard_if_unchanged, copy_secret_excluded};
pub use context::capture_active_context;
pub use hello::{
    delete_hello_tpm_key, enroll_hello_tpm, is_hello_supported, unlock_hello_tpm,
    HelloInteractionGate,
};
