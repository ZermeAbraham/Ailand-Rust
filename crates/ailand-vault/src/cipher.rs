//! Bitwarden KDF derivation, key stretching, and `CipherString` (type 0 & type 2) codec.

use ailand_core::base64;

use crate::argon::argon2id_32;
use crate::cng::{
    aes_256_cbc_decrypt, aes_256_cbc_encrypt, hkdf_expand_sha256_32, hmac_sha256_two,
    pbkdf2_hmac_sha256, random_bytes, sha256_bytes,
};
use crate::secret::{
    ct_eq, wipe, SecretBytes, SecretKey32, SecretString, SymmetricKey, SymmetricKeyKind,
};
use crate::VaultError;

/// KDF parameters returned by Bitwarden/Vaultwarden `/identity/accounts/prelogin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KdfConfig {
    Pbkdf2Sha256 { iterations: u32 },
    Argon2id { iterations: u32, memory_mb: u32, parallelism: u32 },
}

impl Default for KdfConfig {
    fn default() -> Self {
        Self::Pbkdf2Sha256 { iterations: 600_000 }
    }
}

/// Derives the 32-byte Bitwarden master key from normalized email + master password.
pub fn derive_master_key(
    email: &str,
    password: &SecretString,
    kdf: KdfConfig,
) -> Result<SecretKey32, VaultError> {
    let norm_email = email.trim().to_ascii_lowercase();
    if norm_email.is_empty() || password.is_empty() {
        return Err(VaultError::Kdf("Email or master password is empty"));
    }
    match kdf {
        KdfConfig::Pbkdf2Sha256 { iterations } => {
            if iterations == 0 {
                return Err(VaultError::Kdf("PBKDF2 iterations must be > 0"));
            }
            let mut out = [0u8; 32];
            pbkdf2_hmac_sha256(password.as_bytes(), norm_email.as_bytes(), iterations as u64, &mut out)?;
            let k = SecretKey32::new(out);
            wipe(&mut out);
            Ok(k)
        }
        KdfConfig::Argon2id {
            iterations,
            memory_mb,
            parallelism,
        } => {
            let salt = sha256_bytes(norm_email.as_bytes())?;
            let memory_kib = memory_mb
                .checked_mul(1024)
                .ok_or(VaultError::Kdf("Argon2id memory overflow"))?;
            argon2id_32(password.as_bytes(), &salt, iterations, memory_kib, parallelism)
        }
    }
}

/// Derives the Bitwarden `hashedPassword` sent to `/identity/connect/token`:
/// `Base64(PBKDF2-HMAC-SHA256(master_key, password, 1, 32))`.
pub fn derive_master_password_hash(
    master_key: &SecretKey32,
    password: &SecretString,
) -> Result<SecretString, VaultError> {
    let mut out = [0u8; 32];
    pbkdf2_hmac_sha256(master_key.expose(), password.as_bytes(), 1, &mut out)?;
    let b64 = base64::encode(&out);
    wipe(&mut out);
    Ok(SecretString::new(b64))
}

/// Stretches a 32-byte master key into the 64-byte `(enc_key, mac_key)` pair via HKDF-Expand.
pub fn stretch_master_key(master_key: &SecretKey32) -> Result<SymmetricKey, VaultError> {
    let enc = hkdf_expand_sha256_32(master_key.expose(), b"enc")?;
    let mac = hkdf_expand_sha256_32(master_key.expose(), b"mac")?;
    Ok(SymmetricKey::new(*enc.expose(), *mac.expose()))
}

/// Parsed Bitwarden `CipherString` (`<type>.<iv>|<ct>[|<mac>]`).
pub struct CipherString {
    pub enc_type: u8,
    pub iv: Vec<u8>,
    pub ct: Vec<u8>,
    pub mac: Option<Vec<u8>>,
}

impl CipherString {
    pub fn parse(raw: &str) -> Result<Self, VaultError> {
        let s = raw.trim();
        let (type_str, rest) = s
            .split_once('.')
            .ok_or(VaultError::Decrypt("Invalid CipherString format"))?;
        let enc_type = type_str
            .parse::<u8>()
            .map_err(|_| VaultError::Decrypt("Invalid CipherString type"))?;
        let parts: Vec<&str> = rest.split('|').collect();
        match enc_type {
            0 => {
                if parts.len() != 2 {
                    return Err(VaultError::Decrypt("Invalid type 0 CipherString"));
                }
                let iv = base64::decode(parts[0]).ok_or(VaultError::Decrypt("Invalid IV base64"))?;
                let ct = base64::decode(parts[1]).ok_or(VaultError::Decrypt("Invalid CT base64"))?;
                Ok(Self { enc_type, iv, ct, mac: None })
            }
            2 => {
                if parts.len() != 3 {
                    return Err(VaultError::Decrypt("Invalid type 2 CipherString"));
                }
                let iv = base64::decode(parts[0]).ok_or(VaultError::Decrypt("Invalid IV base64"))?;
                let ct = base64::decode(parts[1]).ok_or(VaultError::Decrypt("Invalid CT base64"))?;
                let mac = base64::decode(parts[2]).ok_or(VaultError::Decrypt("Invalid MAC base64"))?;
                Ok(Self { enc_type, iv, ct, mac: Some(mac) })
            }
            7 => {
                let ct = base64::decode(rest).ok_or(VaultError::Decrypt("Invalid COSE base64"))?;
                Ok(Self {
                    enc_type,
                    iv: Vec::new(),
                    ct,
                    mac: None,
                })
            }
            _ => Err(VaultError::AuthDetail(format!(
                "Formato de clave Bitwarden no soportado (tipo {enc_type})"
            ))),
        }
    }
}

/// Verifies HMAC-SHA256 (for type 2) in constant time and decrypts to wiped bytes.
/// Also dispatches Bitwarden V2 type `7` (`COSE_Encrypt0`) CipherStrings.
pub fn decrypt_to_bytes(cipher: &CipherString, key: &SymmetricKey) -> Result<SecretBytes, VaultError> {
    if cipher.enc_type == 7 {
        return crate::cose::decrypt_cose_encrypt0(&cipher.ct, key);
    }
    if cipher.iv.len() != 16 {
        return Err(VaultError::Decrypt("CipherString IV must be 16 bytes"));
    }
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&cipher.iv);
    if cipher.enc_type == 2 {
        let mac = cipher
            .mac
            .as_deref()
            .ok_or(VaultError::Decrypt("Missing MAC on type 2 CipherString"))?;
        let expected = hmac_sha256_two(key.mac_key(), &iv, &cipher.ct)?;
        if !ct_eq(&expected, mac) {
            wipe(&mut iv);
            return Err(VaultError::Decrypt("CipherString HMAC verification failed"));
        }
    }
    let res = aes_256_cbc_decrypt(key.enc_key(), &iv, &cipher.ct);
    wipe(&mut iv);
    res
}

/// Decrypts a Bitwarden `CipherString` into a `SecretString`.
pub fn decrypt_string(raw: &str, key: &SymmetricKey) -> Result<SecretString, VaultError> {
    let cs = CipherString::parse(raw)?;
    let bytes = decrypt_to_bytes(&cs, key)?;
    bytes
        .into_secret_string()
        .ok_or(VaultError::Decrypt("Decrypted value is not valid UTF-8"))
}

/// Encrypts a UTF-8 plaintext using Bitwarden type `2` (`AES-256-CBC+HMAC`) for legacy keys
/// or type `7` (`COSE_Encrypt0`) for V2 `XAES-256-GCM` / `AES-256-GCM` keys.
pub fn encrypt_string(plain: &str, key: &SymmetricKey) -> Result<String, VaultError> {
    if matches!(key.kind(), SymmetricKeyKind::XAes256Gcm | SymmetricKeyKind::Aes256Gcm) {
        let cose_bytes = crate::cose::encrypt_cose_encrypt0_utf8(plain, key)?;
        return Ok(format!("7.{}", base64::encode(&cose_bytes)));
    }
    let mut iv = [0u8; 16];
    random_bytes(&mut iv)?;
    let ct = aes_256_cbc_encrypt(key.enc_key(), &iv, plain.as_bytes()).inspect_err(|_| wipe(&mut iv))?;
    let mac = hmac_sha256_two(key.mac_key(), &iv, &ct).inspect_err(|_| wipe(&mut iv))?;
    let out = format!(
        "2.{}|{}|{}",
        base64::encode(&iv),
        base64::encode(&ct),
        base64::encode(&mac)
    );
    wipe(&mut iv);
    Ok(out)
}

/// Decrypts Bitwarden's `Key` (protected symmetric key) using the stretched master key.
/// Supports V1 64-byte `AES-256-CBC+HMAC`, 32-byte `AES-256-CBC`, and V2 COSE-encoded keys.
pub fn decrypt_protected_symmetric_key(
    protected_key: &str,
    stretched: &SymmetricKey,
) -> Result<SymmetricKey, VaultError> {
    let cs = CipherString::parse(protected_key)?;
    let bytes = decrypt_to_bytes(&cs, stretched)?;
    match bytes.len() {
        64 => crate::cose::parse_cose_symmetric_key(bytes.expose()).or_else(|_| {
            SymmetricKey::from_64(bytes.expose())
                .ok_or(VaultError::Decrypt("Invalid 64-byte symmetric key"))
        }),
        32 => {
            let mut enc = [0u8; 32];
            enc.copy_from_slice(bytes.expose());
            let sym = SymmetricKey::aes_256_cbc(enc);
            wipe(&mut enc);
            Ok(sym)
        }
        len if len > 64 => crate::cose::parse_cose_symmetric_key(bytes.expose()),
        len => Err(VaultError::AuthDetail(format!(
            "Longitud de clave simétrica no soportada ({len} bytes)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cipher_string_type2_round_trip_and_tamper_detection() {
        let mk = SecretKey32::new([0x55u8; 32]);
        let stretched = stretch_master_key(&mk).unwrap();
        let enc = encrypt_string("my-secret-password-🔐", &stretched).unwrap();
        assert!(enc.starts_with("2."));
        let dec = decrypt_string(&enc, &stretched).unwrap();
        assert_eq!(dec.expose(), "my-secret-password-🔐");

        // Flip one byte in MAC -> must reject before decrypting.
        let mut parts: Vec<String> = enc[2..].split('|').map(String::from).collect();
        let mut mac_bytes = base64::decode(&parts[2]).unwrap();
        mac_bytes[0] ^= 0x80;
        parts[2] = base64::encode(&mac_bytes);
        let tampered_mac = format!("2.{}", parts.join("|"));
        assert!(decrypt_string(&tampered_mac, &stretched).is_err());

        // Flip one byte in CT -> MAC must reject.
        let mut parts_ct: Vec<String> = enc[2..].split('|').map(String::from).collect();
        let mut ct_bytes = base64::decode(&parts_ct[1]).unwrap();
        ct_bytes[0] ^= 0x01;
        parts_ct[1] = base64::encode(&ct_bytes);
        let tampered_ct = format!("2.{}", parts_ct.join("|"));
        assert!(decrypt_string(&tampered_ct, &stretched).is_err());
    }

    #[test]
    fn protected_symmetric_key_round_trip() {
        let pw = SecretString::from_str_copy("correct-horse-battery-staple");
        let mk = derive_master_key("User@Example.com", &pw, KdfConfig::Pbkdf2Sha256 { iterations: 1000 }).unwrap();
        let hash = derive_master_password_hash(&mk, &pw).unwrap();
        assert!(!hash.is_empty());

        let stretched = stretch_master_key(&mk).unwrap();
        let mut raw_sym = [0xABu8; 64];
        raw_sym[32..64].fill(0xCD);
        let mut iv = [0x12u8; 16];
        let ct = aes_256_cbc_encrypt(stretched.enc_key(), &iv, &raw_sym).unwrap();
        let mac = hmac_sha256_two(stretched.mac_key(), &iv, &ct).unwrap();
        let protected = format!("2.{}|{}|{}", base64::encode(&iv), base64::encode(&ct), base64::encode(&mac));
        wipe(&mut iv);

        let unwrapped = decrypt_protected_symmetric_key(&protected, &stretched).unwrap();
        assert_eq!(unwrapped.enc_key(), &[0xABu8; 32]);
        assert_eq!(unwrapped.mac_key(), &[0xCDu8; 32]);
    }

    #[test]
    fn pbkdf2_matches_bitwarden_known_answer_vector() {
        let pw = SecretString::from_str_copy("abcabc");
        let mk = derive_master_key(
            "Example@Example.com",
            &pw,
            KdfConfig::Pbkdf2Sha256 { iterations: 250_000 },
        )
        .unwrap();
        assert_eq!(
            base64::encode(mk.expose()),
            "vVoH/o3Ki3zWTftk+iaKA4u4Vc01M6vdnqy4Ce7RWQM="
        );
        let hp = derive_master_password_hash(&mk, &pw).unwrap();
        assert_eq!(hp.expose(), "EMHlu18ukn+1EGf9RpmLCNtWDH6knYMy2Cx+3imu4wU=");
    }
}
