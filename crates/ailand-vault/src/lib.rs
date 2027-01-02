//! `ailand-vault` — Clean-room MIT native Bitwarden / Vaultwarden client for Ailand Native (v5).
//!
//! Built strictly from public standards (Bitwarden/Vaultwarden REST & CipherString protocol,
//! RFC 9106 Argon2id, RFC 7693 BLAKE2b, RFC 5869 HKDF, RFC 6238 TOTP, RFC 4648 Base32) and
//! Windows CNG (`bcrypt.dll`) / `winhttp.dll` / DPAPI — zero external crypto crates and zero
//! email/IMAP code.
//!
//! License: MIT (see repository root).

pub mod argon;
pub mod bitwarden;
mod blake2b;
pub mod cipher;
pub mod cng;
mod cose;
pub mod find;
pub mod generator;
mod http_client;
pub mod item;
pub mod lock;
pub mod secret;
pub mod totp;

use std::fmt;

/// Error type for vault operations. Never embeds secrets or plaintext credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    Crypto(&'static str),
    Kdf(&'static str),
    Decrypt(&'static str),
    Totp(&'static str),
    Network(&'static str),
    Auth(&'static str),
    AuthDetail(String),
    Protocol(&'static str),
    Hello(&'static str),
    Storage(&'static str),
}

impl VaultError {
    pub fn user_message(&self) -> &str {
        match self {
            VaultError::AuthDetail(m) => m.as_str(),
            VaultError::Crypto(m)
            | VaultError::Kdf(m)
            | VaultError::Decrypt(m)
            | VaultError::Totp(m)
            | VaultError::Network(m)
            | VaultError::Auth(m)
            | VaultError::Protocol(m)
            | VaultError::Hello(m)
            | VaultError::Storage(m) => m,
        }
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.user_message())
    }
}

impl std::error::Error for VaultError {}

pub use bitwarden::{
    create_cipher, login, login_with_api_key, prelogin, refresh_access_token,
    send_two_factor_email, soft_delete_cipher, sync_raw, update_cipher, ApiKeyLoginResponse,
    LoginOutcome, LoginResponse, LoginSecondStep, ServerEndpoints,
};
pub use cipher::{
    decrypt_protected_symmetric_key, decrypt_string, derive_master_key,
    derive_master_password_hash, encrypt_string, stretch_master_key, CipherString, KdfConfig,
};
pub use cng::random_bytes;
pub use find::{
    extract_host, extract_registrable_domain, is_browser_exe, known_app_domains, rank_items,
    ActiveContext, FocusedFieldKind,
};
pub use generator::{generate_password, PasswordOptions};
pub use item::{
    decrypt_sync_ciphers, encrypt_draft_to_cipher_json, extract_sync_profile_info,
    SyncProfileInfo, VaultDraft, VaultItem, VaultItemKind, VaultUri,
};
pub use lock::{
    generate_device_id, unwrap_symmetric_key_with_tpm_sig, wrap_symmetric_key_with_tpm_sig,
    HelloWrappedKey, SealedVaultMeta, SealedVaultRecord, VaultSession,
};
pub use secret::{
    ct_eq, wipe, wipe_string, wipe_units, SecretBytes, SecretKey32, SecretString, SymmetricKey,
    SymmetricKeyKind,
};
pub use totp::{generate_totp, totp_remaining_secs, TotpCode};
