//! Real Windows Hello TPM unlock via WinRT `KeyCredentialManager`.
//! Signs a 32-byte random challenge with a TPM-backed asymmetric key to derive the AES-256-GCM
//! sealing key (never a boolean `UserConsentVerifier`), gated by a <3 s explicit click check.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ailand_core::base64;
use ailand_vault::{
    random_bytes, unwrap_symmetric_key_with_tpm_sig, wipe, wipe_string,
    wrap_symmetric_key_with_tpm_sig, HelloWrappedKey, SymmetricKey, VaultError,
};
use windows::core::HSTRING;
use windows::Security::Credentials::{
    KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus,
};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

const KEY_NAME: &str = "AilandNative.Vault.v1";
const MAX_CLICK_AGE: Duration = Duration::from_secs(3);
const HELLO_SHORT_TIMEOUT: Duration = Duration::from_secs(4);
const HELLO_MAX_STDOUT: usize = 8 * 1024;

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

fn is_hello_supported_inproc() -> bool {
    let _mta = MtaGuard::enter();
    KeyCredentialManager::IsSupportedAsync()
        .and_then(|op| op.join())
        .unwrap_or(false)
}

/// Checks whether a TPM-backed Windows Hello KeyCredential can be created on this device.
/// Runs inside a short-lived `ailand.exe --vault-hello probe` subprocess when possible so
/// WinRT Hello DLLs never stay loaded in the resident process.
pub fn is_hello_supported() -> bool {
    if let Some(exe) = super::ailand_exe_for_subproc() {
        return run_hello_subproc_short(&exe, "probe")
            .map(|out| out.trim() == "1")
            .unwrap_or(false);
    }
    is_hello_supported_inproc()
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

fn run_hello_subproc_short(exe: &std::path::Path, op: &str) -> Result<String, VaultError> {
    let mut child = Command::new(exe)
        .args(["--vault-hello", op])
        .creation_flags(super::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| VaultError::Hello("Failed to spawn Windows Hello helper"))?;
    let deadline = Instant::now() + HELLO_SHORT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err(VaultError::Hello("Windows Hello helper failed"));
                }
                let Some(stdout) = child.stdout.take() else {
                    return Err(VaultError::Hello("Windows Hello helper missing stdout"));
                };
                let mut buf = Vec::with_capacity(64);
                let _ = stdout.take(HELLO_MAX_STDOUT as u64).read_to_end(&mut buf);
                return String::from_utf8(buf)
                    .map_err(|_| VaultError::Hello("Invalid Windows Hello helper output"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(VaultError::Hello("Windows Hello helper timed out"));
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(VaultError::Hello("Windows Hello helper wait failed"));
            }
        }
    }
}

fn run_hello_subproc_sign(
    exe: &std::path::Path,
    op: &str,
    challenge: &[u8; 32],
) -> Result<Vec<u8>, VaultError> {
    let mut child = Command::new(exe)
        .args(["--vault-hello", op])
        .creation_flags(super::CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| VaultError::Hello("Failed to spawn Windows Hello helper"))?;

    let mut ch_b64 = base64::encode(challenge);
    ch_b64.push('\n');
    let write_ok = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(ch_b64.as_bytes()).is_ok()
    } else {
        false
    };
    wipe_string(&mut ch_b64);
    if !write_ok {
        let _ = child.kill();
        let _ = child.wait();
        return Err(VaultError::Hello("Failed to send challenge to Windows Hello helper"));
    }

    // Windows Hello prompts are interactive; wait for the user to complete or cancel.
    let output = child
        .wait_with_output()
        .map_err(|_| VaultError::Hello("Windows Hello helper wait failed"))?;
    if !output.status.success() {
        let mut stderr_s = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let msg = if stderr_s.contains("cancelled") || stderr_s.contains("denied") {
            "Windows Hello cancelled or denied"
        } else if stderr_s.contains("unavailable") {
            "Windows Hello key unavailable — use master password"
        } else {
            "Windows Hello signing failed"
        };
        wipe_string(&mut stderr_s);
        return Err(VaultError::Hello(msg));
    }
    let mut stdout_raw = output.stdout;
    let sig_res = std::str::from_utf8(&stdout_raw)
        .ok()
        .and_then(|s| base64::decode(s.trim()))
        .ok_or(VaultError::Hello("Invalid Windows Hello signature response"));
    wipe(&mut stdout_raw);
    sig_res
}

fn create_and_sign_hello_inproc(challenge: &[u8; 32]) -> Result<Vec<u8>, VaultError> {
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
    sign_challenge(&cred, challenge)
}

fn open_and_sign_hello_inproc(challenge: &[u8; 32]) -> Result<Vec<u8>, VaultError> {
    let _mta = MtaGuard::enter();
    let open_res = KeyCredentialManager::OpenAsync(&HSTRING::from(KEY_NAME))
        .and_then(|op| op.join())
        .map_err(|_| VaultError::Hello("Failed to open Windows Hello key"))?;
    if open_res.Status().ok() != Some(KeyCredentialStatus::Success) {
        return Err(VaultError::Hello("Windows Hello key unavailable — use master password"));
    }
    let cred = open_res
        .Credential()
        .map_err(|_| VaultError::Hello("Windows Hello credential missing"))?;
    sign_challenge(&cred, challenge)
}

fn delete_hello_tpm_key_inproc() {
    let _mta = MtaGuard::enter();
    if let Ok(op) = KeyCredentialManager::DeleteAsync(&HSTRING::from(KEY_NAME)) {
        let _ = op.join();
    }
}

/// Headless CLI entry point invoked by `ailand.exe --vault-hello <probe|create|sign|delete>`.
/// Challenge bytes are read strictly from stdin (never argv) and wiped immediately after use.
pub fn run_vault_hello_cli(op: &str) -> Result<String, String> {
    match op {
        "probe" => Ok(if is_hello_supported_inproc() { "1" } else { "0" }.to_string()),
        "delete" => {
            delete_hello_tpm_key_inproc();
            Ok("ok".into())
        }
        "create" | "sign" => {
            let mut line = String::new();
            std::io::stdin()
                .take(256)
                .read_to_string(&mut line)
                .map_err(|_| "Failed to read challenge".to_string())?;
            let decoded_opt = base64::decode(line.trim());
            wipe_string(&mut line);
            let mut decoded = decoded_opt.ok_or_else(|| "Invalid challenge base64".to_string())?;
            if decoded.len() != 32 {
                wipe(&mut decoded);
                return Err("Invalid challenge length".into());
            }
            let mut challenge = [0u8; 32];
            challenge.copy_from_slice(&decoded);
            wipe(&mut decoded);
            let sig_res = if op == "create" {
                create_and_sign_hello_inproc(&challenge)
            } else {
                open_and_sign_hello_inproc(&challenge)
            };
            wipe(&mut challenge);
            let mut sig = sig_res.map_err(|e| e.user_message().to_string())?;
            let sig_b64 = base64::encode(&sig);
            wipe(&mut sig);
            Ok(sig_b64)
        }
        _ => Err("Unknown vault-hello op".into()),
    }
}

/// Creates/replaces the TPM-backed Hello credential, signs 32 random bytes, and wraps `sym_key`.
/// `sym_key` never leaves this process; only the random challenge and signature cross the pipe.
pub fn enroll_hello_tpm(sym_key: &SymmetricKey) -> Result<HelloWrappedKey, VaultError> {
    let mut challenge = [0u8; 32];
    random_bytes(&mut challenge)?;
    let sig_res = if let Some(exe) = super::ailand_exe_for_subproc() {
        run_hello_subproc_sign(&exe, "create", &challenge)
    } else {
        create_and_sign_hello_inproc(&challenge)
    };
    let mut sig = sig_res.inspect_err(|_| wipe(&mut challenge))?;
    let wrapped = wrap_symmetric_key_with_tpm_sig(sym_key, challenge, &sig);
    wipe(&mut sig);
    wipe(&mut challenge);
    wrapped
}

/// Opens the existing TPM-backed Hello credential, re-signs the stored challenge, and unwraps `sym_key`.
pub fn unlock_hello_tpm(wrapped: &HelloWrappedKey) -> Result<SymmetricKey, VaultError> {
    let mut challenge_vec =
        base64::decode(&wrapped.challenge_b64).ok_or(VaultError::Hello("Invalid Hello challenge"))?;
    if challenge_vec.len() != 32 {
        wipe(&mut challenge_vec);
        return Err(VaultError::Hello("Invalid Hello challenge length"));
    }
    let mut challenge = [0u8; 32];
    challenge.copy_from_slice(&challenge_vec);
    wipe(&mut challenge_vec);

    let sig_res = if let Some(exe) = super::ailand_exe_for_subproc() {
        run_hello_subproc_sign(&exe, "sign", &challenge)
    } else {
        open_and_sign_hello_inproc(&challenge)
    };
    let mut sig = sig_res.inspect_err(|_| wipe(&mut challenge))?;
    let unwrapped = unwrap_symmetric_key_with_tpm_sig(wrapped, &sig);
    wipe(&mut sig);
    wipe(&mut challenge);
    unwrapped
}

/// Deletes the TPM-backed Hello key when the user signs out of the Vault.
pub fn delete_hello_tpm_key() {
    if let Some(exe) = super::ailand_exe_for_subproc() {
        let _ = run_hello_subproc_short(&exe, "delete");
        return;
    }
    delete_hello_tpm_key_inproc();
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
