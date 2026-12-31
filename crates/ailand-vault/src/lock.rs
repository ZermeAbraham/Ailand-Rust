//! Offline sealed vault envelope (`vault.sealed`), Windows Hello TPM key wrapping,
//! and in-memory unlocked session (wiped completely on lock/drop).

use std::path::{Path, PathBuf};
use std::time::Instant;

use ailand_core::base64;
use ailand_core::json::{json_escape, parse_json, JsonValue};

use crate::cipher::KdfConfig;
use crate::cng::{
    aes_256_gcm_decrypt, aes_256_gcm_encrypt, hkdf_expand_sha256_32, random_bytes, sha256_bytes,
};
use crate::item::VaultItem;
use crate::secret::{wipe, SecretString, SymmetricKey};
use crate::VaultError;

const HELLO_SEAL_INFO: &[u8] = b"ailand-vault-hello-seal-v1";
const HELLO_AAD_PREFIX: &[u8] = b"ailand-vault-hello-v1";

/// AES-256-GCM wrapped 64-byte vault symmetric key sealed under a Windows Hello TPM signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloWrappedKey {
    pub challenge_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub tag_b64: String,
}

fn derive_hello_sealing_key(tpm_sig: &[u8]) -> Result<crate::secret::SecretKey32, VaultError> {
    if tpm_sig.is_empty() {
        return Err(VaultError::Hello("Empty TPM signature"));
    }
    let mut prk = sha256_bytes(tpm_sig)?;
    let key = hkdf_expand_sha256_32(&prk, HELLO_SEAL_INFO);
    wipe(&mut prk);
    key
}

fn build_hello_aad(challenge: &[u8; 32]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(HELLO_AAD_PREFIX.len() + 32);
    aad.extend_from_slice(HELLO_AAD_PREFIX);
    aad.extend_from_slice(challenge);
    aad
}

/// Wraps the vault's 64-byte `SymmetricKey` using a key derived from the TPM signature over `challenge`.
pub fn wrap_symmetric_key_with_tpm_sig(
    sym_key: &SymmetricKey,
    challenge: [u8; 32],
    tpm_sig: &[u8],
) -> Result<HelloWrappedKey, VaultError> {
    let sealing_key = derive_hello_sealing_key(tpm_sig)?;
    let mut nonce = [0u8; 12];
    random_bytes(&mut nonce)?;
    let aad = build_hello_aad(&challenge);
    let plain = sym_key.to_64_wiped();
    let (ct, tag) = aes_256_gcm_encrypt(sealing_key.expose(), &nonce, &aad, plain.expose())?;
    let wrapped = HelloWrappedKey {
        challenge_b64: base64::encode(&challenge),
        nonce_b64: base64::encode(&nonce),
        ciphertext_b64: base64::encode(&ct),
        tag_b64: base64::encode(&tag),
    };
    wipe(&mut nonce);
    Ok(wrapped)
}

/// Unwraps the vault's 64-byte `SymmetricKey` by re-deriving the sealing key from the TPM signature.
/// Fails cleanly if the signature differs or the ciphertext/tag/challenge was tampered with.
pub fn unwrap_symmetric_key_with_tpm_sig(
    wrapped: &HelloWrappedKey,
    tpm_sig: &[u8],
) -> Result<SymmetricKey, VaultError> {
    let challenge_vec =
        base64::decode(&wrapped.challenge_b64).ok_or(VaultError::Hello("Invalid challenge base64"))?;
    let nonce_vec =
        base64::decode(&wrapped.nonce_b64).ok_or(VaultError::Hello("Invalid nonce base64"))?;
    let ct = base64::decode(&wrapped.ciphertext_b64)
        .ok_or(VaultError::Hello("Invalid wrapped key base64"))?;
    let tag_vec =
        base64::decode(&wrapped.tag_b64).ok_or(VaultError::Hello("Invalid tag base64"))?;
    if challenge_vec.len() != 32 || nonce_vec.len() != 12 || tag_vec.len() != 16 {
        return Err(VaultError::Hello("Corrupted Hello wrapped key envelope"));
    }
    let mut challenge = [0u8; 32];
    let mut nonce = [0u8; 12];
    let mut tag = [0u8; 16];
    challenge.copy_from_slice(&challenge_vec);
    nonce.copy_from_slice(&nonce_vec);
    tag.copy_from_slice(&tag_vec);

    let sealing_key = derive_hello_sealing_key(tpm_sig)?;
    let aad = build_hello_aad(&challenge);
    let plain = aes_256_gcm_decrypt(sealing_key.expose(), &nonce, &aad, &ct, &tag)
        .map_err(|_| VaultError::Hello("Windows Hello key mismatch — use master password"))?;
    wipe(&mut nonce);
    wipe(&mut tag);
    SymmetricKey::from_64(plain.expose())
        .ok_or(VaultError::Hello("Unwrapped symmetric key length invalid"))
}

/// On-disk sealed vault envelope. NEVER stores plaintext passwords, master password, or TOTP seeds.
#[derive(Debug, Clone)]
pub struct SealedVaultRecord {
    pub server_url: String,
    pub email: String,
    pub device_id: String,
    pub kdf: KdfConfig,
    /// Bitwarden's encrypted symmetric key (`2.<iv>|<ct>|<mac>`).
    pub protected_key: String,
    /// Raw Bitwarden `/api/sync` JSON containing only encrypted cipherstrings.
    pub encrypted_sync_json: String,
    /// Optional TPM-wrapped symmetric key for Windows Hello unlock.
    pub hello_wrapped_key: Option<HelloWrappedKey>,
    /// Optional DPAPI-protected refresh token (`dpapi:<base64>`).
    pub dpapi_refresh_token: Option<String>,
}

impl SealedVaultRecord {
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(base).join("AilandNative").join("vault.sealed"))
    }

    pub fn set_refresh_token(&mut self, token: &SecretString) {
        if token.is_empty() {
            self.dpapi_refresh_token = None;
        } else {
            self.dpapi_refresh_token = ailand_storage::dpapi_protect_base64(token.expose())
                .map(|enc| format!("dpapi:{enc}"));
        }
    }

    pub fn get_refresh_token(&self) -> Option<SecretString> {
        let raw = self.dpapi_refresh_token.as_deref()?;
        let enc = raw.strip_prefix("dpapi:")?;
        ailand_storage::dpapi_unprotect_base64(enc).map(SecretString::new)
    }

    pub fn to_json(&self) -> String {
        let (kdf_type, kdf_iter, kdf_mem, kdf_par) = match self.kdf {
            KdfConfig::Pbkdf2Sha256 { iterations } => (0, iterations, 0, 0),
            KdfConfig::Argon2id { iterations, memory_mb, parallelism } => {
                (1, iterations, memory_mb, parallelism)
            }
        };
        let hello_json = match &self.hello_wrapped_key {
            Some(h) => format!(
                r#"{{"challenge":"{}","nonce":"{}","ct":"{}","tag":"{}"}}"#,
                json_escape(&h.challenge_b64),
                json_escape(&h.nonce_b64),
                json_escape(&h.ciphertext_b64),
                json_escape(&h.tag_b64),
            ),
            None => String::from("null"),
        };
        let refresh_json = match &self.dpapi_refresh_token {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => String::from("null"),
        };
        format!(
            r#"{{"v":1,"server_url":"{}","email":"{}","device_id":"{}","kdf_type":{kdf_type},"kdf_iter":{kdf_iter},"kdf_mem":{kdf_mem},"kdf_par":{kdf_par},"protected_key":"{}","sync_json":"{}","hello":{hello_json},"refresh":{refresh_json}}}"#,
            json_escape(&self.server_url),
            json_escape(&self.email),
            json_escape(&self.device_id),
            json_escape(&self.protected_key),
            json_escape(&self.encrypted_sync_json),
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let v = parse_json(raw)?;
        let server_url = v.get("server_url")?.as_str()?.to_string();
        let email = v.get("email")?.as_str()?.to_string();
        let device_id = v.get("device_id")?.as_str()?.to_string();
        let protected_key = v.get("protected_key")?.as_str()?.to_string();
        let encrypted_sync_json = v.get("sync_json").and_then(JsonValue::as_str).unwrap_or("").to_string();
        let kdf_type = v.get("kdf_type").and_then(JsonValue::as_i64).unwrap_or(0);
        let kdf_iter = v.get("kdf_iter").and_then(JsonValue::as_i64).unwrap_or(600_000).max(1) as u32;
        let kdf = if kdf_type == 1 {
            KdfConfig::Argon2id {
                iterations: kdf_iter,
                memory_mb: v.get("kdf_mem").and_then(JsonValue::as_i64).unwrap_or(64).clamp(15, 1024) as u32,
                parallelism: v.get("kdf_par").and_then(JsonValue::as_i64).unwrap_or(4).clamp(1, 16) as u32,
            }
        } else {
            KdfConfig::Pbkdf2Sha256 { iterations: kdf_iter }
        };
        let hello_wrapped_key = v.get("hello").and_then(|h| {
            Some(HelloWrappedKey {
                challenge_b64: h.get("challenge")?.as_str()?.to_string(),
                nonce_b64: h.get("nonce")?.as_str()?.to_string(),
                ciphertext_b64: h.get("ct")?.as_str()?.to_string(),
                tag_b64: h.get("tag")?.as_str()?.to_string(),
            })
        });
        let dpapi_refresh_token = v.get("refresh").and_then(JsonValue::as_str).map(String::from);
        Some(Self {
            server_url,
            email,
            device_id,
            kdf,
            protected_key,
            encrypted_sync_json,
            hello_wrapped_key,
            dpapi_refresh_token,
        })
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), VaultError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| VaultError::Storage("Failed to create vault dir"))?;
        }
        let tmp = path.with_extension("sealed.tmp");
        std::fs::write(&tmp, self.to_json()).map_err(|_| VaultError::Storage("Failed to write vault file"))?;
        std::fs::rename(&tmp, path).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            VaultError::Storage("Failed to finalize vault file")
        })
    }

    pub fn load_from_path(path: &Path) -> Option<Self> {
        let raw = std::fs::read_to_string(path).ok()?;
        Self::from_json(&raw)
    }

    pub fn delete_file(path: &Path) {
        let _ = std::fs::remove_file(path);
    }
}

/// Generates a random RFC 4122 v4 UUID string for Bitwarden `deviceIdentifier`.
pub fn generate_device_id() -> Result<String, VaultError> {
    let mut b = [0u8; 16];
    random_bytes(&mut b)?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

/// In-memory unlocked session. Dropping this struct wipes the symmetric key, token, and all items.
pub struct VaultSession {
    pub sym_key: SymmetricKey,
    pub access_token: SecretString,
    pub items: Vec<VaultItem>,
    pub last_activity: Instant,
}

impl VaultSession {
    pub fn new(sym_key: SymmetricKey, access_token: SecretString, items: Vec<VaultItem>) -> Self {
        Self {
            sym_key,
            access_token,
            items,
            last_activity: Instant::now(),
        }
    }

    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tpm_hello_wrap_and_unwrap_round_trip_and_fallback_on_bad_sig() {
        let mut enc = [0x11u8; 32];
        let mut mac = [0x22u8; 32];
        enc[0] = 0x99;
        mac[31] = 0x77;
        let sym = SymmetricKey::new(enc, mac);
        let challenge = [0x5Au8; 32];
        let tpm_sig = b"simulated-tpm-ecdsa-signature-bytes-0123456789";

        let wrapped = wrap_symmetric_key_with_tpm_sig(&sym, challenge, tpm_sig).unwrap();
        let unwrapped = unwrap_symmetric_key_with_tpm_sig(&wrapped, tpm_sig).unwrap();
        assert_eq!(unwrapped.enc_key(), sym.enc_key());
        assert_eq!(unwrapped.mac_key(), sym.mac_key());

        // Different signature must fail cleanly (triggering master password fallback).
        assert!(unwrap_symmetric_key_with_tpm_sig(&wrapped, b"wrong-signature").is_err());

        // Tampered challenge must fail AAD authentication.
        let mut bad_wrap = wrapped.clone();
        bad_wrap.challenge_b64 = base64::encode(&[0x5Bu8; 32]);
        assert!(unwrap_symmetric_key_with_tpm_sig(&bad_wrap, tpm_sig).is_err());
    }

    #[test]
    fn sealed_record_round_trip_contains_no_plaintext_secrets() {
        let mut rec = SealedVaultRecord {
            server_url: "https://vault.bitwarden.com".into(),
            email: "alice@example.com".into(),
            device_id: generate_device_id().unwrap(),
            kdf: KdfConfig::Argon2id { iterations: 3, memory_mb: 64, parallelism: 4 },
            protected_key: "2.abc|def|ghi".into(),
            encrypted_sync_json: r#"{"ciphers":[]}"#.into(),
            hello_wrapped_key: None,
            dpapi_refresh_token: None,
        };
        rec.set_refresh_token(&SecretString::from_str_copy("rt-super-secret-value"));
        let json = rec.to_json();
        assert!(!json.contains("rt-super-secret-value"));

        let parsed = SealedVaultRecord::from_json(&json).unwrap();
        assert_eq!(parsed.email, "alice@example.com");
        assert_eq!(parsed.kdf, rec.kdf);
        assert_eq!(
            parsed.get_refresh_token().unwrap().expose(),
            "rt-super-secret-value"
        );
    }
}
