//! Real Windows Hello TPM unlock via WinRT `KeyCredentialManager`.
//! Signs a 32-byte random challenge with a TPM-backed asymmetric key to derive the AES-256-GCM
//! sealing key (never a boolean `UserConsentVerifier`), gated by a <3 s explicit click check.

use std::time::{Duration, Instant};

use ailand_core::base64;
use ailand_vault::{
    random_bytes, unwrap_symmetric_key_with_tpm_sig, wipe, wrap_symmetric_key_with_tpm_sig,
    HelloWrappedKey, SymmetricKey, VaultError,
};
use windows::core::HSTRING;
use windows::Security::Credentials::{
    KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus,
};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

const KEY_NAME: &str = "AilandNative.Vault.v1";
const MAX_CLICK_AGE: Duration = Duration::from_secs(3);

/// Enforces that Windows Hello TPM prompts are only triggered within 3 s of an explicit click.
#[derive(Debug, Default)]
pub struct HelloInteractionGate {
    last_click: Option<Instant>,
}

impl HelloInteractionGate {
    pub fn record_click(&mut self) {
        self.last_click = Some(Instant::now());
    }

    #[cfg(test)]
    pub fn record_click_at(&mut self, at: Instant) {
        self.last_click = Some(at);
    }

    /// Consumes the click token if and only if it occurred strictly less than 3 s ago.
    pub fn consume_if_fresh(&mut self, now: Instant) -> bool {
        let Some(at) = self.last_click.take() else {
            return false;
        };
        now.saturating_duration_since(at) < MAX_CLICK_AGE
    }
}

struct MtaGuard(bool);
impl MtaGuard {
    fn enter() -> Self {
        let ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        Self(ok)
    }
}
impl Drop for MtaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Checks whether a TPM-backed Windows Hello KeyCredential can be created on this device.
pub fn is_hello_supported() -> bool {
    let _mta = MtaGuard::enter();
    KeyCredentialManager::IsSupportedAsync()
        .and_then(|op| op.join())
        .unwrap_or(false)
}

fn sign_challenge(
    cred: &windows::Security::Credentials::KeyCredential,
    challenge: &[u8; 32],
) -> Result<Vec<u8>, VaultError> {
    let buf = CryptographicBuffer::CreateFromByteArray(challenge)
        .map_err(|_| VaultError::Hello("Failed to create challenge buffer"))?;
    let res = cred
        .RequestSignAsync(&buf)
        .and_then(|op| op.join())
        .map_err(|_| VaultError::Hello("Windows Hello signing failed"))?;
    if res.Status().ok() != Some(KeyCredentialStatus::Success) {
        return Err(VaultError::Hello("Windows Hello cancelled or denied"));
    }
    let sig_buf = res
        .Result()
        .map_err(|_| VaultError::Hello("Windows Hello returned no signature"))?;
    let mut sig_arr = windows_core::Array::<u8>::new();
    CryptographicBuffer::CopyToByteArray(&sig_buf, &mut sig_arr)
        .map_err(|_| VaultError::Hello("Failed to copy TPM signature"))?;
    Ok(sig_arr.to_vec())
}

/// Creates/replaces the TPM-backed Hello credential, signs 32 random bytes, and wraps `sym_key`.
pub fn enroll_hello_tpm(sym_key: &SymmetricKey) -> Result<HelloWrappedKey, VaultError> {
    let _mta = MtaGuard::enter();
    let create_res = KeyCredentialManager::RequestCreateAsync(
        &HSTRING::from(KEY_NAME),
        KeyCredentialCreationOption::ReplaceExisting,
    )
    .and_then(|op| op.join())
    .map_err(|_| VaultError::Hello("Failed to create Windows Hello key"))?;
    if create_res.Status().ok() != Some(KeyCredentialStatus::Success) {
        return Err(VaultError::Hello("Windows Hello enrollment cancelled"));
    }
    let cred = create_res
        .Credential()
        .map_err(|_| VaultError::Hello("Windows Hello credential missing"))?;

    let mut challenge = [0u8; 32];
    random_bytes(&mut challenge)?;
    let mut sig = sign_challenge(&cred, &challenge)?;
    let wrapped = wrap_symmetric_key_with_tpm_sig(sym_key, challenge, &sig);
    wipe(&mut sig);
    wipe(&mut challenge);
    wrapped
}

/// Opens the existing TPM-backed Hello credential, re-signs the stored challenge, and unwraps `sym_key`.
pub fn unlock_hello_tpm(wrapped: &HelloWrappedKey) -> Result<SymmetricKey, VaultError> {
    let _mta = MtaGuard::enter();
    let challenge_vec =
        base64::decode(&wrapped.challenge_b64).ok_or(VaultError::Hello("Invalid Hello challenge"))?;
    if challenge_vec.len() != 32 {
        return Err(VaultError::Hello("Invalid Hello challenge length"));
    }
    let mut challenge = [0u8; 32];
    challenge.copy_from_slice(&challenge_vec);

    let open_res = KeyCredentialManager::OpenAsync(&HSTRING::from(KEY_NAME))
        .and_then(|op| op.join())
        .map_err(|_| VaultError::Hello("Failed to open Windows Hello key"))?;
    if open_res.Status().ok() != Some(KeyCredentialStatus::Success) {
        wipe(&mut challenge);
        return Err(VaultError::Hello("Windows Hello key unavailable — use master password"));
    }
    let cred = open_res
        .Credential()
        .map_err(|_| VaultError::Hello("Windows Hello credential missing"))?;

    let mut sig = sign_challenge(&cred, &challenge).inspect_err(|_| wipe(&mut challenge))?;
    let unwrapped = unwrap_symmetric_key_with_tpm_sig(wrapped, &sig);
    wipe(&mut sig);
    wipe(&mut challenge);
    unwrapped
}

/// Deletes the TPM-backed Hello key when the user signs out of the Vault.
pub fn delete_hello_tpm_key() {
    let _mta = MtaGuard::enter();
    if let Ok(op) = KeyCredentialManager::DeleteAsync(&HSTRING::from(KEY_NAME)) {
        let _ = op.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_interaction_gate_enforces_3s_window_and_single_use() {
        let mut gate = HelloInteractionGate::default();
        let t0 = Instant::now();
        assert!(!gate.consume_if_fresh(t0));

        gate.record_click_at(t0);
        assert!(gate.consume_if_fresh(t0 + Duration::from_millis(2999)));
        // Single-use: second consume must fail.
        assert!(!gate.consume_if_fresh(t0 + Duration::from_millis(10)));

        gate.record_click_at(t0);
        assert!(!gate.consume_if_fresh(t0 + Duration::from_secs(3)));
    }
}
