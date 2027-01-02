//! Offline sealed vault envelope (`vault.sealed`), Windows Hello TPM key wrapping,
//! and in-memory unlocked session (wiped completely on lock/drop).

use std::path::{Path, PathBuf};
use std::time::Instant;

use ailand_core::base64;
use ailand_core::json::{json_escape, parse_json};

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
    let plain = sym_key.to_sealed_bytes();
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
    SymmetricKey::from_sealed_bytes(plain.expose())
        .ok_or(VaultError::Hello("Unwrapped symmetric key length invalid"))
}

/// Lightweight metadata from `vault.sealed` held in RAM when locked (excludes 500+ KB `sync_json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedVaultMeta {
    pub server_url: String,
    pub email: String,
    pub hello_enrolled: bool,
    pub api_secret_set: bool,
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
    /// Optional DPAPI-protected Personal API Key client_id (`dpapi:<base64>`).
    pub dpapi_api_client_id: Option<String>,
    /// Optional DPAPI-protected Personal API Key client_secret (`dpapi:<base64>`).
    pub dpapi_api_client_secret: Option<String>,
}

impl SealedVaultRecord {
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(base).join("AilandNative").join("vault.sealed"))
    }

    /// Returns lightweight metadata without cloning the encrypted sync JSON payload.
    pub fn meta(&self) -> SealedVaultMeta {
        SealedVaultMeta {
            server_url: self.server_url.clone(),
            email: self.email.clone(),
            hello_enrolled: self.hello_wrapped_key.is_some(),
            api_secret_set: self.dpapi_api_client_secret.is_some(),
        }
    }

    /// Parses only lightweight metadata fields from `vault.sealed`, skipping `sync_json` with zero allocation.
    pub fn parse_meta_json(raw: &str) -> Option<SealedVaultMeta> {
        let mut server_url = None;
        let mut email = None;
        let mut hello_enrolled = false;
        let mut api_secret_set = false;
        let ok = scan_top_level_object_fields(raw, |key_raw, val_raw| {
            match key_raw {
                "server_url" => server_url = parse_json_str_token(val_raw),
                "email" => email = parse_json_str_token(val_raw),
                "hello" => hello_enrolled = val_raw.starts_with('{'),
                "api_secret" => {
                    api_secret_set = val_raw.starts_with('"') && val_raw != "\"\"";
                }
                _ => {}
            }
            true
        });
        if !ok {
            return None;
        }
        Some(SealedVaultMeta {
            server_url: server_url?,
            email: email?,
            hello_enrolled,
            api_secret_set,
        })
    }

    /// Reads only lightweight metadata from disk without retaining `sync_json` in memory.
    pub fn load_meta_from_path(path: &Path) -> Option<SealedVaultMeta> {
        let raw = std::fs::read_to_string(path).ok()?;
        Self::parse_meta_json(&raw)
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

    pub fn set_api_credentials(&mut self, client_id: &str, client_secret: &SecretString) {
        let cid = client_id.trim();
        if cid.is_empty() || client_secret.is_empty() {
            self.dpapi_api_client_id = None;
            self.dpapi_api_client_secret = None;
        } else {
            self.dpapi_api_client_id = ailand_storage::dpapi_protect_base64(cid)
                .map(|enc| format!("dpapi:{enc}"));
            self.dpapi_api_client_secret =
                ailand_storage::dpapi_protect_base64(client_secret.expose())
                    .map(|enc| format!("dpapi:{enc}"));
        }
    }

    pub fn get_api_credentials(&self) -> Option<(String, SecretString)> {
        let raw_id = self.dpapi_api_client_id.as_deref()?.strip_prefix("dpapi:")?;
        let raw_sec = self.dpapi_api_client_secret.as_deref()?.strip_prefix("dpapi:")?;
        let cid = ailand_storage::dpapi_unprotect_base64(raw_id)?;
        let csec = ailand_storage::dpapi_unprotect_base64(raw_sec)?;
        Some((cid, SecretString::new(csec)))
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
        let api_id_json = match &self.dpapi_api_client_id {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => String::from("null"),
        };
        let api_sec_json = match &self.dpapi_api_client_secret {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => String::from("null"),
        };
        format!(
            r#"{{"v":1,"server_url":"{}","email":"{}","device_id":"{}","kdf_type":{kdf_type},"kdf_iter":{kdf_iter},"kdf_mem":{kdf_mem},"kdf_par":{kdf_par},"protected_key":"{}","sync_json":"{}","hello":{hello_json},"refresh":{refresh_json},"api_id":{api_id_json},"api_secret":{api_sec_json}}}"#,
            json_escape(&self.server_url),
            json_escape(&self.email),
            json_escape(&self.device_id),
            json_escape(&self.protected_key),
            json_escape(&self.encrypted_sync_json),
        )
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let mut server_url: Option<String> = None;
        let mut email: Option<String> = None;
        let mut device_id: Option<String> = None;
        let mut protected_key: Option<String> = None;
        let mut encrypted_sync_json = String::new();
        let mut kdf_type: i64 = 0;
        let mut kdf_iter: i64 = 600_000;
        let mut kdf_mem: i64 = 64;
        let mut kdf_par: i64 = 4;
        let mut hello_wrapped_key: Option<HelloWrappedKey> = None;
        let mut dpapi_refresh_token: Option<String> = None;
        let mut dpapi_api_client_id: Option<String> = None;
        let mut dpapi_api_client_secret: Option<String> = None;

        let ok = scan_top_level_object_fields(raw, |key_raw, val_raw| {
            match key_raw {
                "server_url" => server_url = parse_json_str_token(val_raw),
                "email" => email = parse_json_str_token(val_raw),
                "device_id" => device_id = parse_json_str_token(val_raw),
                "protected_key" => protected_key = parse_json_str_token(val_raw),
                "sync_json" => {
                    if let Some(s) = parse_json_str_token(val_raw) {
                        encrypted_sync_json = s;
                    }
                }
                "kdf_type" => {
                    if let Ok(n) = val_raw.parse::<i64>() {
                        kdf_type = n;
                    }
                }
                "kdf_iter" => {
                    if let Ok(n) = val_raw.parse::<i64>() {
                        kdf_iter = n;
                    }
                }
                "kdf_mem" => {
                    if let Ok(n) = val_raw.parse::<i64>() {
                        kdf_mem = n;
                    }
                }
                "kdf_par" => {
                    if let Ok(n) = val_raw.parse::<i64>() {
                        kdf_par = n;
                    }
                }
                "hello" if val_raw.starts_with('{') => {
                    hello_wrapped_key = parse_json(val_raw).and_then(|h| {
                        Some(HelloWrappedKey {
                            challenge_b64: h.get("challenge")?.as_str()?.to_string(),
                            nonce_b64: h.get("nonce")?.as_str()?.to_string(),
                            ciphertext_b64: h.get("ct")?.as_str()?.to_string(),
                            tag_b64: h.get("tag")?.as_str()?.to_string(),
                        })
                    });
                }
                "refresh" => dpapi_refresh_token = parse_json_str_token(val_raw),
                "api_id" => dpapi_api_client_id = parse_json_str_token(val_raw),
                "api_secret" => dpapi_api_client_secret = parse_json_str_token(val_raw),
                _ => {}
            }
            true
        });
        if !ok {
            return None;
        }
        let kdf_iter_u32 = kdf_iter.max(1) as u32;
        let kdf = if kdf_type == 1 {
            KdfConfig::Argon2id {
                iterations: kdf_iter_u32,
                memory_mb: kdf_mem.clamp(15, 1024) as u32,
                parallelism: kdf_par.clamp(1, 16) as u32,
            }
        } else {
            KdfConfig::Pbkdf2Sha256 { iterations: kdf_iter_u32 }
        };
        Some(Self {
            server_url: server_url?,
            email: email?,
            device_id: device_id?,
            kdf,
            protected_key: protected_key?,
            encrypted_sync_json,
            hello_wrapped_key,
            dpapi_refresh_token,
            dpapi_api_client_id,
            dpapi_api_client_secret,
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

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

/// Advances past a double-quoted JSON string starting at `pos` (`bytes[pos] == b'"'`),
/// returning the index immediately after the closing `"`.
fn skip_json_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = i.checked_add(2)?,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Advances past any JSON value starting at `start` without allocating.
fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let pos = skip_ws(bytes, start);
    let first = *bytes.get(pos)?;
    match first {
        b'"' => skip_json_string(bytes, pos),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = pos;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => i = skip_json_string(bytes, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        _ => {
            let mut i = pos;
            while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            (i > pos).then_some(i)
        }
    }
}

/// Scans top-level fields of a JSON object without building a `JsonValue` AST.
/// Passes raw unquoted key slice (for simple ASCII keys without escapes) and raw trimmed value slice.
pub(crate) fn scan_top_level_object_fields<'a>(
    raw: &'a str,
    mut on_field: impl FnMut(&str, &'a str) -> bool,
) -> bool {
    let bytes = raw.as_bytes();
    let mut pos = skip_ws(bytes, 0);
    if bytes.get(pos) != Some(&b'{') {
        return false;
    }
    pos = skip_ws(bytes, pos + 1);
    if bytes.get(pos) == Some(&b'}') {
        return true;
    }
    loop {
        if bytes.get(pos) != Some(&b'"') {
            return false;
        }
        let key_end = match skip_json_string(bytes, pos) {
            Some(e) => e,
            None => return false,
        };
        let key_inner = &raw[pos + 1..key_end - 1];
        pos = skip_ws(bytes, key_end);
        if bytes.get(pos) != Some(&b':') {
            return false;
        }
        let val_start = skip_ws(bytes, pos + 1);
        let val_end = match skip_json_value(bytes, val_start) {
            Some(e) => e,
            None => return false,
        };
        let val_slice = &raw[val_start..val_end];
        if !on_field(key_inner, val_slice) {
            return true;
        }
        pos = skip_ws(bytes, val_end);
        match bytes.get(pos) {
            Some(b',') => pos = skip_ws(bytes, pos + 1),
            Some(b'}') => return true,
            _ => return false,
        }
    }
}

fn parse_hex4(bytes: &[u8], i: usize) -> Option<u16> {
    let slice = bytes.get(i..i + 4)?;
    let s = std::str::from_utf8(slice).ok()?;
    u16::from_str_radix(s, 16).ok()
}

fn parse_json_str_token(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return None;
    }
    let inner = &bytes[1..bytes.len() - 1];
    if !inner.contains(&b'\\') {
        return std::str::from_utf8(inner).ok().map(String::from);
    }
    let mut out = String::with_capacity(inner.len());
    let mut i = 0usize;
    let mut run_start = 0usize;
    while i < inner.len() {
        if inner[i] != b'\\' {
            i += 1;
            continue;
        }
        if i > run_start {
            out.push_str(std::str::from_utf8(&inner[run_start..i]).ok()?);
        }
        let esc = *inner.get(i + 1)?;
        i += 2;
        match esc {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let code = parse_hex4(inner, i)?;
                i += 4;
                if (0xD800..=0xDBFF).contains(&code) {
                    if inner.get(i..i + 2) != Some(b"\\u") {
                        return None;
                    }
                    let low = parse_hex4(inner, i + 2)?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return None;
                    }
                    i += 6;
                    let scalar = 0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                    out.push(char::from_u32(scalar)?);
                } else {
                    out.push(char::from_u32(code as u32)?);
                }
            }
            _ => return None,
        }
        run_start = i;
    }
    if run_start < inner.len() {
        out.push_str(std::str::from_utf8(&inner[run_start..]).ok()?);
    }
    Some(out)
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

        // V2 COSE XAES-256-GCM symmetric key also round-trips cleanly.
        let v2_sym = SymmetricKey::xaes_256_gcm([0x33u8; 32], [0x44u8; 16]);
        let v2_wrap = wrap_symmetric_key_with_tpm_sig(&v2_sym, challenge, tpm_sig).unwrap();
        let v2_unwrap = unwrap_symmetric_key_with_tpm_sig(&v2_wrap, tpm_sig).unwrap();
        assert_eq!(v2_unwrap.kind(), crate::secret::SymmetricKeyKind::XAes256Gcm);
        assert_eq!(v2_unwrap.enc_key(), v2_sym.enc_key());
        assert_eq!(v2_unwrap.key_id(), v2_sym.key_id());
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
            dpapi_api_client_id: None,
            dpapi_api_client_secret: None,
        };
        rec.set_refresh_token(&SecretString::from_str_copy("rt-super-secret-value"));
        rec.set_api_credentials("user.1234", &SecretString::from_str_copy("api-super-secret-value"));
        let json = rec.to_json();
        assert!(!json.contains("rt-super-secret-value"));
        assert!(!json.contains("api-super-secret-value"));

        let parsed = SealedVaultRecord::from_json(&json).unwrap();
        assert_eq!(parsed.email, "alice@example.com");
        assert_eq!(parsed.kdf, rec.kdf);
        assert_eq!(
            parsed.get_refresh_token().unwrap().expose(),
            "rt-super-secret-value"
        );
        let (cid, csec) = parsed.get_api_credentials().unwrap();
        assert_eq!(cid, "user.1234");
        assert_eq!(csec.expose(), "api-super-secret-value");
    }

    #[test]
    fn parse_meta_and_streaming_from_json_skip_large_sync_json() {
        let big_sync = format!(
            r#"{{"profile":{{"email":"a@b.com"}},"ciphers":[{{"id":"1","name":"x\"{{}}y","emoji":"{}"}}]}}"#,
            "\u{1F510}".repeat(64)
        );
        let rec = SealedVaultRecord {
            server_url: "https://vault.bitwarden.eu".into(),
            email: "meta@example.com".into(),
            device_id: "dev-123".into(),
            kdf: KdfConfig::Pbkdf2Sha256 { iterations: 600_000 },
            protected_key: "2.a|b|c".into(),
            encrypted_sync_json: big_sync.clone(),
            hello_wrapped_key: Some(HelloWrappedKey {
                challenge_b64: "Y2g=".into(),
                nonce_b64: "bm8=".into(),
                ciphertext_b64: "Y3Q=".into(),
                tag_b64: "dGc=".into(),
            }),
            dpapi_refresh_token: Some("dpapi:rt".into()),
            dpapi_api_client_id: Some("dpapi:cid".into()),
            dpapi_api_client_secret: Some("dpapi:csec".into()),
        };
        let raw = rec.to_json();
        let meta = SealedVaultRecord::parse_meta_json(&raw).expect("meta parsed");
        assert_eq!(meta.server_url, "https://vault.bitwarden.eu");
        assert_eq!(meta.email, "meta@example.com");
        assert!(meta.hello_enrolled);
        assert!(meta.api_secret_set);

        let decoded = SealedVaultRecord::from_json(&raw).expect("record parsed");
        assert_eq!(decoded.encrypted_sync_json, big_sync);
        assert_eq!(decoded.kdf, KdfConfig::Pbkdf2Sha256 { iterations: 600_000 });
        assert_eq!(decoded.hello_wrapped_key, rec.hello_wrapped_key);
        assert_eq!(decoded.dpapi_refresh_token.as_deref(), Some("dpapi:rt"));
        assert_eq!(decoded.dpapi_api_client_id.as_deref(), Some("dpapi:cid"));
        assert_eq!(decoded.dpapi_api_client_secret.as_deref(), Some("dpapi:csec"));

        // Ensure null hello & missing api_secret report false.
        let bare = SealedVaultRecord {
            hello_wrapped_key: None,
            dpapi_api_client_secret: None,
            ..rec
        };
        let bare_meta = SealedVaultRecord::parse_meta_json(&bare.to_json()).expect("bare meta");
        assert!(!bare_meta.hello_enrolled);
        assert!(!bare_meta.api_secret_set);
    }
}
