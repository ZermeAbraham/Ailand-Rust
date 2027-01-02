//! Minimal clean-room RFC 8949 CBOR + RFC 9052 COSE_Key / COSE_Encrypt0 codec
//! for Bitwarden V2 cryptography (`XAES-256-GCM`, `A256GCM`, CipherString type 7).
//! Zero external crates.

use crate::cng::{
    aes_256_gcm_decrypt, aes_256_gcm_encrypt, random_bytes, xaes_256_gcm_decrypt,
    xaes_256_gcm_encrypt,
};
use crate::secret::{ct_eq, wipe, wipe_string, SecretBytes, SecretString, SymmetricKey, SymmetricKeyKind};
use crate::VaultError;

pub const COSE_KTY_SYMMETRIC: i64 = 4;
pub const COSE_ALG_A256GCM: i64 = 3;
pub const COSE_ALG_XAES_256_GCM: i64 = -70010;
pub const COSE_ALG_AES_256_CBC_HMAC_AEAD: i64 = -70011;

pub const CONTENT_TYPE_PADDED_UTF8: &str = "application/x.bitwarden.utf8-padded";
pub const CONTENT_TYPE_PADDED_CBOR: &str = "application/x.bitwarden.cbor-padded";
pub const CONTENT_TYPE_PADDED_OCTET: &str = "application/x.bitwarden.octet-stream-padded";
pub const TEXT_PAD_BLOCK_SIZE: usize = 32;

const MAX_CBOR_DEPTH: usize = 16;

/// Applies Bitwarden's PKCS#7-like padding to reach at least `min_length` bytes (`1..=255` pad).
pub fn pad_bytes(data: &[u8], min_length: usize) -> Result<Vec<u8>, VaultError> {
    let pad_len = min_length.saturating_sub(data.len()).max(1);
    if pad_len > u8::MAX as usize {
        return Err(VaultError::Crypto("COSE padding length exceeds 255 bytes"));
    }
    let mut out = Vec::with_capacity(data.len() + pad_len);
    out.extend_from_slice(data);
    out.resize(data.len() + pad_len, pad_len as u8);
    Ok(out)
}

/// Strips Bitwarden's PKCS#7-like padding, validating all trailing padding bytes.
pub fn unpad_bytes(data: &[u8]) -> Option<&[u8]> {
    let pad_len = *data.last()? as usize;
    if pad_len == 0 || pad_len > data.len() {
        return None;
    }
    let start = data.len() - pad_len;
    if !data[start..].iter().all(|&b| b == pad_len as u8) {
        return None;
    }
    Some(&data[..start])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CborVal {
    Int(i64),
    Bool(bool),
    Null,
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborVal>),
    Map(Vec<(CborVal, CborVal)>),
}

impl CborVal {
    fn as_i64(&self) -> Option<i64> {
        match self {
            CborVal::Int(v) => Some(*v),
            _ => None,
        }
    }

    fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            CborVal::Bytes(b) => Some(b),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            CborVal::Text(s) => Some(s),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[CborVal]> {
        match self {
            CborVal::Array(a) => Some(a),
            _ => None,
        }
    }

    fn as_map(&self) -> Option<&[(CborVal, CborVal)]> {
        match self {
            CborVal::Map(m) => Some(m),
            _ => None,
        }
    }
}

fn map_get_int(map: &[(CborVal, CborVal)], key: i64) -> Option<&CborVal> {
    map.iter().find_map(|(k, v)| match k {
        CborVal::Int(ik) if *ik == key => Some(v),
        _ => None,
    })
}

fn map_get_str<'a>(map: &'a [(CborVal, CborVal)], key: &str) -> Option<&'a CborVal> {
    map.iter().find_map(|(k, v)| match k {
        CborVal::Text(sk) if sk == key => Some(v),
        _ => None,
    })
}

struct CborReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> CborReader<'a> {
    fn read_byte(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_slice(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let s = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn read_arg(&mut self, ai: u8) -> Option<u64> {
        match ai {
            0..=23 => Some(ai as u64),
            24 => Some(self.read_byte()? as u64),
            25 => {
                let s = self.read_slice(2)?;
                Some(u16::from_be_bytes([s[0], s[1]]) as u64)
            }
            26 => {
                let s = self.read_slice(4)?;
                Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64)
            }
            27 => {
                let s = self.read_slice(8)?;
                Some(u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
            }
            _ => None,
        }
    }

    fn decode_val(&mut self, depth: usize) -> Option<CborVal> {
        if depth > MAX_CBOR_DEPTH {
            return None;
        }
        let ib = self.read_byte()?;
        let major = ib >> 5;
        let ai = ib & 0x1F;
        match major {
            0 => {
                let n = self.read_arg(ai)?;
                let v = i64::try_from(n).ok()?;
                Some(CborVal::Int(v))
            }
            1 => {
                let n = self.read_arg(ai)?;
                let n_i128 = -1i128 - (n as i128);
                let v = i64::try_from(n_i128).ok()?;
                Some(CborVal::Int(v))
            }
            2 => {
                let len = usize::try_from(self.read_arg(ai)?).ok()?;
                let s = self.read_slice(len)?;
                Some(CborVal::Bytes(s.to_vec()))
            }
            3 => {
                let len = usize::try_from(self.read_arg(ai)?).ok()?;
                let s = self.read_slice(len)?;
                let text = std::str::from_utf8(s).ok()?;
                Some(CborVal::Text(text.to_owned()))
            }
            4 => {
                if ai == 31 {
                    let mut items = Vec::new();
                    loop {
                        let next = *self.buf.get(self.pos)?;
                        if next == 0xFF {
                            self.pos += 1;
                            break;
                        }
                        items.push(self.decode_val(depth + 1)?);
                    }
                    return Some(CborVal::Array(items));
                }
                let count = usize::try_from(self.read_arg(ai)?).ok()?;
                if count > self.buf.len().saturating_sub(self.pos) {
                    return None;
                }
                let mut items = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    items.push(self.decode_val(depth + 1)?);
                }
                Some(CborVal::Array(items))
            }
            5 => {
                if ai == 31 {
                    let mut entries = Vec::new();
                    loop {
                        let next = *self.buf.get(self.pos)?;
                        if next == 0xFF {
                            self.pos += 1;
                            break;
                        }
                        let k = self.decode_val(depth + 1)?;
                        let v = self.decode_val(depth + 1)?;
                        entries.push((k, v));
                    }
                    return Some(CborVal::Map(entries));
                }
                let count = usize::try_from(self.read_arg(ai)?).ok()?;
                if count.saturating_mul(2) > self.buf.len().saturating_sub(self.pos) {
                    return None;
                }
                let mut entries = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    let k = self.decode_val(depth + 1)?;
                    let v = self.decode_val(depth + 1)?;
                    entries.push((k, v));
                }
                Some(CborVal::Map(entries))
            }
            6 => {
                // Skip semantic tag number (e.g., tag 16 for COSE_Encrypt0) and decode inner item.
                let _tag = self.read_arg(ai)?;
                self.decode_val(depth + 1)
            }
            7 => match ai {
                20 => Some(CborVal::Bool(false)),
                21 => Some(CborVal::Bool(true)),
                22 | 23 => Some(CborVal::Null),
                24 => {
                    let _ = self.read_slice(1)?;
                    Some(CborVal::Null)
                }
                25 => {
                    let _ = self.read_slice(2)?;
                    Some(CborVal::Null)
                }
                26 => {
                    let _ = self.read_slice(4)?;
                    Some(CborVal::Null)
                }
                27 => {
                    let _ = self.read_slice(8)?;
                    Some(CborVal::Null)
                }
                _ => None,
            },
            _ => None,
        }
    }
}

fn decode_cbor_exact(bytes: &[u8]) -> Option<CborVal> {
    let mut r = CborReader { buf: bytes, pos: 0 };
    let val = r.decode_val(0)?;
    if r.pos == bytes.len() {
        Some(val)
    } else {
        None
    }
}

fn wipe_cbor_val(val: &mut CborVal) {
    match val {
        CborVal::Bytes(b) => {
            wipe(b);
            b.clear();
        }
        CborVal::Array(items) => {
            for item in items.iter_mut() {
                wipe_cbor_val(item);
            }
        }
        CborVal::Map(entries) => {
            for (k, v) in entries.iter_mut() {
                wipe_cbor_val(k);
                wipe_cbor_val(v);
            }
        }
        CborVal::Text(s) => wipe_string(s),
        CborVal::Int(_) | CborVal::Bool(_) | CborVal::Null => {}
    }
}

/// Decrypted fields extracted from a Bitwarden V2 `SealedCipherBlob` (`format_version: 1`).
pub(crate) struct UnsealedCipherBlob {
    pub name: String,
    pub notes: SecretString,
    pub username: SecretString,
    pub password: SecretString,
    pub totp_seed: Option<SecretString>,
    pub uris: Vec<crate::item::VaultUri>,
}

fn parse_match_mode_cbor(v: &CborVal) -> Option<u8> {
    match v {
        CborVal::Int(n) => u8::try_from(*n).ok(),
        CborVal::Text(s) => match s.as_str() {
            "Domain" | "domain" => Some(0),
            "Host" | "host" => Some(1),
            "StartsWith" | "startsWith" => Some(2),
            "Exact" | "exact" => Some(3),
            "RegularExpression" | "regularExpression" => Some(4),
            "Never" | "never" => Some(5),
            _ => None,
        },
        _ => None,
    }
}

fn unseal_data_envelope_to_blob(
    env_bytes: &[u8],
    cek: &SymmetricKey,
) -> Result<UnsealedCipherBlob, VaultError> {
    let plain = decrypt_cose_encrypt0(env_bytes, cek)?;
    let mut val = decode_cbor_exact(plain.expose())
        .ok_or(VaultError::Decrypt("Invalid DataEnvelope CBOR payload"))?;

    let result = (|| -> Result<UnsealedCipherBlob, VaultError> {
        let root_map = val
            .as_map()
            .ok_or(VaultError::Decrypt("DataEnvelope payload must be CBOR map"))?;
        let content = map_get_str(root_map, "content")
            .and_then(CborVal::as_map)
            .unwrap_or(root_map);

        let name = map_get_str(content, "name")
            .and_then(CborVal::as_str)
            .unwrap_or("")
            .to_string();
        let notes = map_get_str(content, "notes")
            .and_then(CborVal::as_str)
            .map(SecretString::from_str_copy)
            .unwrap_or_default();

        let mut username = SecretString::empty();
        let mut password = SecretString::empty();
        let mut totp_seed = None;
        let mut uris = Vec::new();

        if let Some(td) = map_get_str(content, "typeData").and_then(CborVal::as_map) {
            username = map_get_str(td, "username")
                .and_then(CborVal::as_str)
                .map(SecretString::from_str_copy)
                .unwrap_or_default();
            password = map_get_str(td, "password")
                .and_then(CborVal::as_str)
                .map(SecretString::from_str_copy)
                .unwrap_or_default();
            totp_seed = map_get_str(td, "totp")
                .and_then(CborVal::as_str)
                .filter(|s| !s.is_empty())
                .map(SecretString::from_str_copy);
            if let Some(uri_arr) = map_get_str(td, "uris").and_then(CborVal::as_array) {
                for entry in uri_arr {
                    if let Some(um) = entry.as_map() {
                        if let Some(u_str) = map_get_str(um, "uri").and_then(CborVal::as_str) {
                            let trimmed = u_str.trim();
                            if !trimmed.is_empty() {
                                let match_mode =
                                    map_get_str(um, "match").and_then(parse_match_mode_cbor);
                                uris.push(crate::item::VaultUri {
                                    uri: trimmed.to_string(),
                                    match_mode,
                                });
                            }
                        }
                    }
                }
            }
        }

        Ok(UnsealedCipherBlob {
            name,
            notes,
            username,
            password,
            totp_seed,
            uris,
        })
    })();

    wipe_cbor_val(&mut val);
    result
}

/// Unseals a Bitwarden V2 `SealedCipherBlob` JSON string (`format_version: 1`) using the cipher key.
pub(crate) fn unseal_cipher_blob_v1(
    data_json: &str,
    cipher_key: &SymmetricKey,
) -> Result<UnsealedCipherBlob, VaultError> {
    let parsed = ailand_core::json::parse_json(data_json)
        .ok_or(VaultError::Decrypt("Invalid SealedCipherBlob JSON"))?;
    let ver = parsed
        .get("format_version")
        .and_then(ailand_core::json::JsonValue::as_i64)
        .ok_or(VaultError::Decrypt("SealedCipherBlob missing format_version"))?;
    if ver != 1 {
        return Err(VaultError::AuthDetail(format!(
            "Versión de SealedCipherBlob no soportada ({ver})"
        )));
    }
    let wrapped_cek = parsed
        .get("wrapped_cek")
        .and_then(ailand_core::json::JsonValue::as_str)
        .ok_or(VaultError::Decrypt("SealedCipherBlob missing wrapped_cek"))?;
    let envelope_b64 = parsed
        .get("envelope")
        .and_then(ailand_core::json::JsonValue::as_str)
        .ok_or(VaultError::Decrypt("SealedCipherBlob missing envelope"))?;

    let cek = crate::cipher::decrypt_protected_symmetric_key(wrapped_cek, cipher_key)?;
    let env_bytes = ailand_core::base64::decode(envelope_b64)
        .ok_or(VaultError::Decrypt("Invalid DataEnvelope base64"))?;
    unseal_data_envelope_to_blob(&env_bytes, &cek)
}

fn encode_head(out: &mut Vec<u8>, major: u8, n: u64) {
    let m = major << 5;
    if n < 24 {
        out.push(m | (n as u8));
    } else if n <= u8::MAX as u64 {
        out.push(m | 24);
        out.push(n as u8);
    } else if n <= u16::MAX as u64 {
        out.push(m | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= u32::MAX as u64 {
        out.push(m | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

fn encode_int(out: &mut Vec<u8>, v: i64) {
    if v >= 0 {
        encode_head(out, 0, v as u64);
    } else {
        encode_head(out, 1, (-1i128 - v as i128) as u64);
    }
}

fn encode_bytes(out: &mut Vec<u8>, b: &[u8]) {
    encode_head(out, 2, b.len() as u64);
    out.extend_from_slice(b);
}

fn encode_text(out: &mut Vec<u8>, s: &str) {
    encode_head(out, 3, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn build_encrypt0_aad(protected_raw: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + protected_raw.len());
    encode_head(&mut aad, 4, 3);
    encode_text(&mut aad, "Encrypt0");
    encode_bytes(&mut aad, protected_raw);
    encode_bytes(&mut aad, &[]);
    aad
}

/// Parses a Bitwarden V2 `COSE_Key` (either raw or PKCS#7-like padded CBOR bytes) into a `SymmetricKey`.
pub fn parse_cose_symmetric_key(raw: &[u8]) -> Result<SymmetricKey, VaultError> {
    let mut val = decode_cbor_exact(raw)
        .or_else(|| unpad_bytes(raw).and_then(decode_cbor_exact))
        .ok_or(VaultError::Decrypt("Invalid COSE symmetric key CBOR"))?;

    let result = (|| -> Result<SymmetricKey, VaultError> {
        let map = val
            .as_map()
            .ok_or(VaultError::Decrypt("COSE_Key must be a CBOR map"))?;
        let kty = map_get_int(map, 1)
            .and_then(CborVal::as_i64)
            .ok_or(VaultError::Decrypt("COSE_Key missing kty"))?;
        if kty != COSE_KTY_SYMMETRIC {
            return Err(VaultError::AuthDetail(format!(
                "COSE kty no soportado ({kty})"
            )));
        }
        let alg = map_get_int(map, 3)
            .and_then(CborVal::as_i64)
            .ok_or(VaultError::Decrypt("COSE_Key missing alg"))?;
        let key_bytes = map_get_int(map, -1)
            .and_then(CborVal::as_bytes)
            .ok_or(VaultError::Decrypt("COSE_Key missing key bytes"))?;

        match alg {
            COSE_ALG_XAES_256_GCM | COSE_ALG_A256GCM => {
                if key_bytes.len() != 32 {
                    return Err(VaultError::Decrypt("COSE AEAD key must be 32 bytes"));
                }
                let kid_bytes = map_get_int(map, 2)
                    .and_then(CborVal::as_bytes)
                    .ok_or(VaultError::Decrypt("COSE_Key missing 16-byte kid"))?;
                if kid_bytes.len() != 16 {
                    return Err(VaultError::Decrypt("COSE_Key kid must be 16 bytes"));
                }
                let mut enc = [0u8; 32];
                let mut kid = [0u8; 16];
                enc.copy_from_slice(key_bytes);
                kid.copy_from_slice(kid_bytes);
                let sym = if alg == COSE_ALG_XAES_256_GCM {
                    SymmetricKey::xaes_256_gcm(enc, kid)
                } else {
                    SymmetricKey::aes_256_gcm(enc, kid)
                };
                wipe(&mut enc);
                wipe(&mut kid);
                Ok(sym)
            }
            COSE_ALG_AES_256_CBC_HMAC_AEAD => SymmetricKey::from_64(key_bytes)
                .ok_or(VaultError::Decrypt("COSE CBC-HMAC key must be 64 bytes")),
            other => Err(VaultError::AuthDetail(format!(
                "Algoritmo COSE no soportado ({other})"
            ))),
        }
    })();

    wipe_cbor_val(&mut val);
    result
}

/// Decrypts a Bitwarden type `7` (`COSE_Encrypt0`) payload using a V2 symmetric key.
pub fn decrypt_cose_encrypt0(
    cose_bytes: &[u8],
    key: &SymmetricKey,
) -> Result<SecretBytes, VaultError> {
    let val = decode_cbor_exact(cose_bytes)
        .ok_or(VaultError::Decrypt("Invalid COSE_Encrypt0 CBOR"))?;
    let arr = val
        .as_array()
        .ok_or(VaultError::Decrypt("COSE_Encrypt0 must be a CBOR array"))?;
    if arr.len() != 3 {
        return Err(VaultError::Decrypt("COSE_Encrypt0 must have 3 elements"));
    }
    let protected_raw = arr[0]
        .as_bytes()
        .ok_or(VaultError::Decrypt("COSE_Encrypt0 protected must be bstr"))?;
    let unprotected = arr[1]
        .as_map()
        .ok_or(VaultError::Decrypt("COSE_Encrypt0 unprotected must be map"))?;
    let ct_and_tag = arr[2]
        .as_bytes()
        .ok_or(VaultError::Decrypt("COSE_Encrypt0 ciphertext must be bstr"))?;

    let protected_val = decode_cbor_exact(protected_raw)
        .ok_or(VaultError::Decrypt("Invalid COSE protected header CBOR"))?;
    let protected = protected_val
        .as_map()
        .ok_or(VaultError::Decrypt("COSE protected header must be map"))?;

    let alg = map_get_int(protected, 1)
        .and_then(CborVal::as_i64)
        .ok_or(VaultError::Decrypt("COSE protected header missing alg"))?;
    if let (Some(header_kid), Some(expected_kid)) = (
        map_get_int(protected, 4).and_then(CborVal::as_bytes),
        key.key_id(),
    ) {
        if !ct_eq(header_kid, expected_kid) {
            return Err(VaultError::Decrypt("COSE key ID mismatch"));
        }
    }
    let content_type = map_get_int(protected, 3).and_then(CborVal::as_str);
    let iv = map_get_int(unprotected, 5)
        .and_then(CborVal::as_bytes)
        .ok_or(VaultError::Decrypt("COSE unprotected header missing iv"))?;
    if ct_and_tag.len() < 16 {
        return Err(VaultError::Decrypt("COSE ciphertext shorter than GCM tag"));
    }
    let split = ct_and_tag.len() - 16;
    let ct = &ct_and_tag[..split];
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&ct_and_tag[split..]);
    let aad = build_encrypt0_aad(protected_raw);

    let plain = match (alg, key.kind()) {
        (COSE_ALG_XAES_256_GCM, SymmetricKeyKind::XAes256Gcm) => {
            if iv.len() != 24 {
                return Err(VaultError::Decrypt("XAES-256-GCM nonce must be 24 bytes"));
            }
            let mut nonce = [0u8; 24];
            nonce.copy_from_slice(iv);
            let res = xaes_256_gcm_decrypt(key.enc_key(), &nonce, &aad, ct, &tag);
            wipe(&mut nonce);
            res?
        }
        (COSE_ALG_A256GCM, SymmetricKeyKind::Aes256Gcm) => {
            if iv.len() != 12 {
                return Err(VaultError::Decrypt("A256GCM nonce must be 12 bytes"));
            }
            let mut nonce = [0u8; 12];
            nonce.copy_from_slice(iv);
            let res = aes_256_gcm_decrypt(key.enc_key(), &nonce, &aad, ct, &tag);
            wipe(&mut nonce);
            res?
        }
        (other, _) => {
            return Err(VaultError::AuthDetail(format!(
                "Algoritmo COSE_Encrypt0 no soportado ({other})"
            )));
        }
    };
    wipe(&mut tag);

    let needs_unpad = matches!(
        content_type,
        Some(CONTENT_TYPE_PADDED_UTF8 | CONTENT_TYPE_PADDED_CBOR | CONTENT_TYPE_PADDED_OCTET)
    );
    if needs_unpad {
        let stripped = unpad_bytes(plain.expose())
            .ok_or(VaultError::Decrypt("Invalid Bitwarden COSE payload padding"))?;
        Ok(SecretBytes::from_slice(stripped))
    } else {
        Ok(plain)
    }
}

/// Encrypts a UTF-8 string into a Bitwarden V2 `COSE_Encrypt0` payload (`application/x.bitwarden.utf8-padded`).
pub fn encrypt_cose_encrypt0_utf8(plain: &str, key: &SymmetricKey) -> Result<Vec<u8>, VaultError> {
    let (alg, nonce_len) = match key.kind() {
        SymmetricKeyKind::XAes256Gcm => (COSE_ALG_XAES_256_GCM, 24usize),
        SymmetricKeyKind::Aes256Gcm => (COSE_ALG_A256GCM, 12usize),
        _ => return Err(VaultError::Crypto("Key kind does not support COSE AEAD encryption")),
    };
    let kid = key
        .key_id()
        .ok_or(VaultError::Crypto("COSE key missing key ID"))?;

    let raw = plain.as_bytes();
    let min_len = TEXT_PAD_BLOCK_SIZE * (1 + raw.len() / TEXT_PAD_BLOCK_SIZE);
    let mut padded = pad_bytes(raw, min_len)?;

    let mut protected_raw = Vec::with_capacity(64);
    encode_head(&mut protected_raw, 5, 3);
    encode_int(&mut protected_raw, 1);
    encode_int(&mut protected_raw, alg);
    encode_int(&mut protected_raw, 3);
    encode_text(&mut protected_raw, CONTENT_TYPE_PADDED_UTF8);
    encode_int(&mut protected_raw, 4);
    encode_bytes(&mut protected_raw, kid);

    let aad = build_encrypt0_aad(&protected_raw);
    let mut nonce_buf = vec![0u8; nonce_len];
    random_bytes(&mut nonce_buf)?;

    let enc_res = match key.kind() {
        SymmetricKeyKind::XAes256Gcm => {
            let mut n = [0u8; 24];
            n.copy_from_slice(&nonce_buf);
            let r = xaes_256_gcm_encrypt(key.enc_key(), &n, &aad, &padded);
            wipe(&mut n);
            r
        }
        SymmetricKeyKind::Aes256Gcm => {
            let mut n = [0u8; 12];
            n.copy_from_slice(&nonce_buf);
            let r = aes_256_gcm_encrypt(key.enc_key(), &n, &aad, &padded);
            wipe(&mut n);
            r
        }
        _ => unreachable!(),
    };
    wipe(&mut padded);
    let (mut ct, mut tag) = enc_res.inspect_err(|_| wipe(&mut nonce_buf))?;

    let mut ct_and_tag = Vec::with_capacity(ct.len() + 16);
    ct_and_tag.append(&mut ct);
    ct_and_tag.extend_from_slice(&tag);
    wipe(&mut tag);

    let mut out = Vec::with_capacity(16 + protected_raw.len() + nonce_buf.len() + ct_and_tag.len());
    encode_head(&mut out, 4, 3);
    encode_bytes(&mut out, &protected_raw);
    encode_head(&mut out, 5, 1);
    encode_int(&mut out, 5);
    encode_bytes(&mut out, &nonce_buf);
    encode_bytes(&mut out, &ct_and_tag);
    wipe(&mut nonce_buf);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use ailand_core::base64;

    use super::*;

    fn encode_test_cose_key(alg: i64, kid: &[u8; 16], key_bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_head(&mut out, 5, 5);
        encode_int(&mut out, 1);
        encode_int(&mut out, COSE_KTY_SYMMETRIC);
        encode_int(&mut out, 2);
        encode_bytes(&mut out, kid);
        encode_int(&mut out, 3);
        encode_int(&mut out, alg);
        encode_int(&mut out, 4);
        encode_head(&mut out, 4, 4);
        encode_int(&mut out, 3);
        encode_int(&mut out, 4);
        encode_int(&mut out, 5);
        encode_int(&mut out, 6);
        encode_int(&mut out, -1);
        encode_bytes(&mut out, key_bytes);
        out
    }

    #[test]
    fn parses_official_bitwarden_aes256_gcm_cose_key_vector() {
        let raw = base64::decode(
            "pQEEAlACAgICAgICAgICAgICAgICAwMEhAMEBQYgWCABAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        )
        .unwrap();
        let sym = parse_cose_symmetric_key(&raw).unwrap();
        assert_eq!(sym.kind(), SymmetricKeyKind::Aes256Gcm);
        assert_eq!(sym.enc_key(), &[1u8; 32]);
        assert_eq!(sym.key_id(), Some(&[2u8; 16]));
    }

    #[test]
    fn parses_padded_xaes_256_gcm_cose_key() {
        let raw_cbor = encode_test_cose_key(COSE_ALG_XAES_256_GCM, &[0x22u8; 16], &[0x11u8; 32]);
        let min_len = 32 * (1 + raw_cbor.len() / 32);
        let padded = pad_bytes(&raw_cbor, min_len).unwrap();
        assert!(padded.len() > 64);
        let sym = parse_cose_symmetric_key(&padded).unwrap();
        assert_eq!(sym.kind(), SymmetricKeyKind::XAes256Gcm);
        assert_eq!(sym.enc_key(), &[0x11u8; 32]);
        assert_eq!(sym.key_id(), Some(&[0x22u8; 16]));
    }

    #[test]
    fn cose_encrypt0_utf8_round_trip_and_tamper_rejection() {
        let xaes_key = SymmetricKey::xaes_256_gcm([0x33u8; 32], [0x44u8; 16]);
        let blob = encrypt_cose_encrypt0_utf8("hola-bóveda-v2-🔐", &xaes_key).unwrap();
        let dec = decrypt_cose_encrypt0(&blob, &xaes_key).unwrap();
        assert_eq!(dec.into_secret_string().unwrap().expose(), "hola-bóveda-v2-🔐");

        let mut tampered = blob.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(decrypt_cose_encrypt0(&tampered, &xaes_key).is_err());

        let wrong_kid = SymmetricKey::xaes_256_gcm([0x33u8; 32], [0x45u8; 16]);
        assert!(decrypt_cose_encrypt0(&blob, &wrong_kid).is_err());

        let gcm_key = SymmetricKey::aes_256_gcm([0x55u8; 32], [0x66u8; 16]);
        let blob_gcm = encrypt_cose_encrypt0_utf8("a256gcm-secret", &gcm_key).unwrap();
        let dec_gcm = decrypt_cose_encrypt0(&blob_gcm, &gcm_key).unwrap();
        assert_eq!(dec_gcm.into_secret_string().unwrap().expose(), "a256gcm-secret");
    }

    #[test]
    fn rejects_invalid_padding_and_unsupported_alg() {
        assert!(unpad_bytes(&[]).is_none());
        assert!(unpad_bytes(&[1, 2, 0]).is_none());
        assert!(unpad_bytes(&[1, 2, 3]).is_none());
        assert!(unpad_bytes(&[1, 2, 99]).is_none());

        let unsupported = encode_test_cose_key(-70099, &[0u8; 16], &[0u8; 32]);
        let err = parse_cose_symmetric_key(&unsupported).err().unwrap();
        assert!(err.user_message().contains("-70099"));
    }

    #[test]
    fn unseals_official_bitwarden_sealed_cipher_blob_vector() {
        const TEST_VECTOR_WRAPPING_KEY: &str =
            "ytx2yTeNHMbFXIV0Et+PdH12TP6Od/SSJPryvQPqh3xacJI6Z1f3fyRjvNa5mhq/jncIN6KRkv+2j3EaS2D9cA==";
        const TEST_VECTOR_SEALED_BLOB: &str = r#"{"format_version":1,"wrapped_cek":"2.lWM2PaWJINJGmKz4FMN8ew==|bZ5qtkbxjniS1098TVzm63IKQOUgffznGkPP9LqvT5i7Y9wLjlhpxAB2h3icZvgGGtlMBWv5I21GnlcNjG830EBFyC+VaaeJtJoslu0+zpo=|jy4zv45oVDgbBV9N+E38I1KKHgMbZ+agJvGgHH+82Ls=","envelope":"g1hHpQEDA3gjYXBwbGljYXRpb24veC5iaXR3YXJkZW4uY2Jvci1wYWRkZWQEUOsIztihvsPzeLfnHjp76pY6AAE4gQI6AAE4gAGhBUzhTmCubZnEmR36ZJtYcUPFbv7gfSbFKNpQVoO/LB0Rc+xusns6bnK5oX972HnKQ6JRX4lYGrHoXxQFU15WJFqEVFR9QJf3wb3UjdVQ9d0aIGZuPr3H+TGr8rNk0UrEDcPsPrLEoEMkPgXqCwpd9aevAJM/6UqnzsqEK4NSBBTT"}"#;

        let wk_bytes = base64::decode(TEST_VECTOR_WRAPPING_KEY).unwrap();
        let wrapping_key = SymmetricKey::from_64(&wk_bytes).unwrap();
        let blob = unseal_cipher_blob_v1(TEST_VECTOR_SEALED_BLOB, &wrapping_key).unwrap();
        assert_eq!(blob.name, "Test Cipher");
        assert_eq!(blob.notes.expose(), "Some notes");
    }

    #[test]
    fn unseals_official_bitwarden_login_data_envelope_vector() {
        const TEST_VECTOR_LOGIN_CEK: &str =
            "pQEEAlAPiJuk0g1gP+wJaLiQu5I8AwMEgQQgWCAj4jncSOTYNONjGNiV6dS5cI0dHd2CT+WZd+U4Ico24wQEBAQ=";
        const TEST_VECTOR_LOGIN_ENVELOPE: &str = "g1hHpQEDA3gjYXBwbGljYXRpb24veC5iaXR3YXJkZW4uY2Jvci1wYWRkZWQEUA+Im6TSDWA/7AlouJC7kjw6AAE4gQI6AAE4gAGhBUz9wJ+LiuSbPq/KWCdZAvXL/naP/T1Nwq6W5PifCb3wLwRX9GG3+q1E6LyKy4CXFUPTqo6H8zprGTa37Zi+Jim3/B2VUSwU2TWx/tks4w5uSD8kMlGFst3FDp6Z5kIYJqhdU/QTZ+7a7AqSPknMjCqvyQ5uOP+MfXm2K8atZrrudZExbprYD028P0zaJlSZYyshziyZvZ0PRNu3JI/4gAd+HmCL9/xCiraq+d43CSo8JLhcD5OY+2BB3wrjwLGGcmPrSMfMN4/OvYWZhm03bJUli3tLhJ9Q8GWydCyukg2pw7DuQu0BAAM6tMAOOfuRXw/X2cKoH9TWBlstsb8l9ILKJBqWQzn9dIWlphyCq/7bBsUyk9W828e6B7uYJIpkdTXRqmmyWdvgtZXFoDDYnoVBskngsefHtkI4G0CFSnNPO6T69aJHSSDAxwHGZpkoXXA8AYl5WmDcLmj9luODqEnc9GcqPvwHIPG5g8pkWZvO171yJKtj4tiSgjwOYa5b52XePsP6HZvu92Tx2Ttz50ic+NXvvLIhzRb9dGdUaiJtqK+apBl4DYyyU/2BMcDN5YTqCh3C3/dy8LXua52uMy6A8OkGpB/3vWtdIUYgkj7+AJ6iVTTW5fcveG7xk56icr0iBMf66W1EnHXov2/ElzumXoTWJSOl0+kr0FnxLv3JlhJ3cm3k5qQSIpYX19cUyMh+yGAvQ7bmemailRXEeXUbFSFQF78oWciqVOrLtIREaOMK27lM+jcWm9btjsIRxLuyFD5EJBoTgOlA+kZMn4pFWz2AEywVloyeXTBzNSnuUF7CiXorG5V3XGm9sPubbibQkqjMt4y0oFtngqHXKnKfvSUZ5+o6lhYOGYNK2TiBIJgAXMB8Sfo1J/45zWtKSKWsa2mdKGQ9tm8Kr+O/8I0zegdrWyUS7kYwDzKJj1TGxRQLVLwgzNYCK+oXvmpkC2KIQ/lPg+/zMVW7w9WpycDiC5EacgEedlXdSA5dtiA2RlHnBrK764JJ1PPAGFtUn3lwbsae";

        let cek_bytes = base64::decode(TEST_VECTOR_LOGIN_CEK).unwrap();
        let cek = parse_cose_symmetric_key(&cek_bytes).unwrap();
        let env_bytes = base64::decode(TEST_VECTOR_LOGIN_ENVELOPE).unwrap();
        let blob = unseal_data_envelope_to_blob(&env_bytes, &cek).unwrap();
        assert_eq!(blob.name, "Test Login");
        assert_eq!(blob.notes.expose(), "Login notes");
        assert_eq!(blob.username.expose(), "testuser@example.com");
        assert_eq!(blob.password.expose(), "p@ssw0rd123");
        assert_eq!(
            blob.totp_seed.as_ref().unwrap().expose(),
            "otpauth://totp/test?secret=JBSWY3DPEHPK3PXP"
        );
        assert_eq!(blob.uris.len(), 1);
        assert_eq!(blob.uris[0].uri, "https://example.com/login");
    }
}
