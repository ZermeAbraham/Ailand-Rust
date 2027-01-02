//! Windows CNG (`bcrypt.dll`) RAII wrappers for AES-256-CBC, AES-256-GCM, HMAC, PBKDF2,
//! HKDF-Expand, and CSPRNG. Zero external crypto crates.

use std::ffi::c_void;
use std::ptr;

use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDecrypt, BCryptDeriveKeyPBKDF2,
    BCryptDestroyHash, BCryptDestroyKey, BCryptEncrypt, BCryptFinishHash, BCryptGenRandom,
    BCryptGenerateSymmetricKey, BCryptHashData, BCryptOpenAlgorithmProvider, BCryptSetProperty,
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_ALG_HANDLE_HMAC_FLAG,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
    BCRYPT_BLOCK_PADDING, BCRYPT_CHAINING_MODE, BCRYPT_CHAIN_MODE_CBC, BCRYPT_CHAIN_MODE_ECB,
    BCRYPT_CHAIN_MODE_GCM, BCRYPT_FLAGS, BCRYPT_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA1_ALGORITHM, BCRYPT_SHA256_ALGORITHM,
    BCRYPT_SHA512_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

use crate::secret::{wipe, SecretBytes, SecretKey32};
use crate::VaultError;

struct AlgHandle(BCRYPT_ALG_HANDLE);
impl Drop for AlgHandle {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

struct KeyHandle(BCRYPT_KEY_HANDLE);
impl Drop for KeyHandle {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = BCryptDestroyKey(self.0);
            }
        }
    }
}

struct HashHandle(BCRYPT_HASH_HANDLE);
impl Drop for HashHandle {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = BCryptDestroyHash(self.0);
            }
        }
    }
}

fn open_alg(id: PCWSTR, flags: BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS) -> Result<AlgHandle, VaultError> {
    let mut h = BCRYPT_ALG_HANDLE::default();
    let st = unsafe { BCryptOpenAlgorithmProvider(&mut h, id, None, flags) };
    if st.is_err() || h.0.is_null() {
        return Err(VaultError::Crypto("CNG open algorithm failed"));
    }
    Ok(AlgHandle(h))
}

/// Returns the UTF-16 byte slice of a null-terminated wide constant **including** the NUL terminator.
fn pcwstr_bytes_with_nul(s: PCWSTR) -> &'static [u8] {
    unsafe {
        let len = s.len();
        std::slice::from_raw_parts(s.0.cast::<u8>(), (len + 1) * 2)
    }
}

fn open_aes_mode(mode: PCWSTR) -> Result<AlgHandle, VaultError> {
    let alg = open_alg(BCRYPT_AES_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0))?;
    let mode_bytes = pcwstr_bytes_with_nul(mode);
    let st = unsafe {
        BCryptSetProperty(
            BCRYPT_HANDLE(alg.0 .0),
            BCRYPT_CHAINING_MODE,
            mode_bytes,
            0,
        )
    };
    if st.is_err() {
        return Err(VaultError::Crypto("CNG set AES chaining mode failed"));
    }
    Ok(alg)
}

fn gen_aes_key(alg: &AlgHandle, key: &[u8; 32]) -> Result<KeyHandle, VaultError> {
    let mut h = BCRYPT_KEY_HANDLE::default();
    let st = unsafe { BCryptGenerateSymmetricKey(alg.0, &mut h, None, key, 0) };
    if st.is_err() || h.0.is_null() {
        return Err(VaultError::Crypto("CNG symmetric key import failed"));
    }
    Ok(KeyHandle(h))
}

/// Fills `out` with cryptographically strong random bytes from Windows CNG.
pub fn random_bytes(out: &mut [u8]) -> Result<(), VaultError> {
    if out.is_empty() {
        return Ok(());
    }
    let st = unsafe { BCryptGenRandom(None, out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if st.is_err() {
        return Err(VaultError::Crypto("CNG random generation failed"));
    }
    Ok(())
}

fn hmac_generic(alg_id: PCWSTR, key: &[u8], data: &[u8], out: &mut [u8]) -> Result<(), VaultError> {
    let alg = open_alg(alg_id, BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    let st = unsafe { BCryptCreateHash(alg.0, &mut h, None, Some(key), 0) };
    if st.is_err() || h.0.is_null() {
        return Err(VaultError::Crypto("CNG HMAC init failed"));
    }
    let hash = HashHandle(h);
    let st = unsafe { BCryptHashData(hash.0, data, 0) };
    if st.is_err() {
        return Err(VaultError::Crypto("CNG HMAC update failed"));
    }
    let st = unsafe { BCryptFinishHash(hash.0, out, 0) };
    if st.is_err() {
        return Err(VaultError::Crypto("CNG HMAC finish failed"));
    }
    Ok(())
}

pub fn hmac_sha1(key: &[u8], data: &[u8]) -> Result<[u8; 20], VaultError> {
    let mut out = [0u8; 20];
    hmac_generic(BCRYPT_SHA1_ALGORITHM, key, data, &mut out)?;
    Ok(out)
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<[u8; 32], VaultError> {
    let mut out = [0u8; 32];
    hmac_generic(BCRYPT_SHA256_ALGORITHM, key, data, &mut out)?;
    Ok(out)
}

pub fn hmac_sha512(key: &[u8], data: &[u8]) -> Result<[u8; 64], VaultError> {
    let mut out = [0u8; 64];
    hmac_generic(BCRYPT_SHA512_ALGORITHM, key, data, &mut out)?;
    Ok(out)
}

pub fn hmac_sha256_two(key: &[u8], a: &[u8], b: &[u8]) -> Result<[u8; 32], VaultError> {
    let alg = open_alg(BCRYPT_SHA256_ALGORITHM, BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    let st = unsafe { BCryptCreateHash(alg.0, &mut h, None, Some(key), 0) };
    if st.is_err() || h.0.is_null() {
        return Err(VaultError::Crypto("CNG HMAC init failed"));
    }
    let hash = HashHandle(h);
    if unsafe { BCryptHashData(hash.0, a, 0) }.is_err()
        || unsafe { BCryptHashData(hash.0, b, 0) }.is_err()
    {
        return Err(VaultError::Crypto("CNG HMAC update failed"));
    }
    let mut out = [0u8; 32];
    if unsafe { BCryptFinishHash(hash.0, &mut out, 0) }.is_err() {
        return Err(VaultError::Crypto("CNG HMAC finish failed"));
    }
    Ok(out)
}

pub fn sha256_bytes(data: &[u8]) -> Result<[u8; 32], VaultError> {
    let alg = open_alg(BCRYPT_SHA256_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0))?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    let st = unsafe { BCryptCreateHash(alg.0, &mut h, None, None, 0) };
    if st.is_err() || h.0.is_null() {
        return Err(VaultError::Crypto("CNG SHA-256 init failed"));
    }
    let hash = HashHandle(h);
    if unsafe { BCryptHashData(hash.0, data, 0) }.is_err() {
        return Err(VaultError::Crypto("CNG SHA-256 update failed"));
    }
    let mut out = [0u8; 32];
    if unsafe { BCryptFinishHash(hash.0, &mut out, 0) }.is_err() {
        return Err(VaultError::Crypto("CNG SHA-256 finish failed"));
    }
    Ok(out)
}

/// PBKDF2-HMAC-SHA256 backed by Windows CNG `BCryptDeriveKeyPBKDF2`.
pub fn pbkdf2_hmac_sha256(
    password: &[u8],
    salt: &[u8],
    iterations: u64,
    out: &mut [u8],
) -> Result<(), VaultError> {
    if iterations == 0 || out.is_empty() {
        return Err(VaultError::Crypto("Invalid PBKDF2 parameters"));
    }
    let alg = open_alg(BCRYPT_SHA256_ALGORITHM, BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let st = unsafe {
        BCryptDeriveKeyPBKDF2(alg.0, Some(password), Some(salt), iterations, out, 0)
    };
    if st.is_err() {
        return Err(VaultError::Crypto("CNG PBKDF2 failed"));
    }
    Ok(())
}

/// RFC 5869 HKDF-Expand (single 32-byte block `T(1) = HMAC-SHA256(prk, info || 0x01)`).
pub fn hkdf_expand_sha256_32(prk: &[u8], info: &[u8]) -> Result<SecretKey32, VaultError> {
    let mut block = Vec::with_capacity(info.len() + 1);
    block.extend_from_slice(info);
    block.push(0x01);
    let mac = hmac_sha256(prk, &block);
    wipe(&mut block);
    Ok(SecretKey32::new(mac?))
}

/// AES-256-CBC encryption with PKCS#7 padding (`BCRYPT_BLOCK_PADDING`).
pub fn aes_256_cbc_encrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultError> {
    let alg = open_aes_mode(BCRYPT_CHAIN_MODE_CBC)?;
    let kh = gen_aes_key(&alg, key)?;
    let mut iv_copy = *iv;
    let out_cap = plaintext.len().checked_add(16).ok_or(VaultError::Crypto("Plaintext too large"))?;
    let mut out = vec![0u8; out_cap];
    let mut written = 0u32;
    let st = unsafe {
        BCryptEncrypt(
            kh.0,
            Some(plaintext),
            None,
            Some(&mut iv_copy),
            Some(&mut out),
            &mut written,
            BCRYPT_BLOCK_PADDING,
        )
    };
    wipe(&mut iv_copy);
    if st.is_err() {
        return Err(VaultError::Crypto("CNG AES-CBC encrypt failed"));
    }
    out.truncate(written as usize);
    Ok(out)
}

/// AES-256-CBC decryption with PKCS#7 padding (`BCRYPT_BLOCK_PADDING`).
pub fn aes_256_cbc_decrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<SecretBytes, VaultError> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err(VaultError::Decrypt("Invalid AES-CBC ciphertext length"));
    }
    let alg = open_aes_mode(BCRYPT_CHAIN_MODE_CBC)?;
    let kh = gen_aes_key(&alg, key)?;
    let mut iv_copy = *iv;
    let mut out = vec![0u8; ciphertext.len()];
    let mut written = 0u32;
    let st = unsafe {
        BCryptDecrypt(
            kh.0,
            Some(ciphertext),
            None,
            Some(&mut iv_copy),
            Some(&mut out),
            &mut written,
            BCRYPT_BLOCK_PADDING,
        )
    };
    wipe(&mut iv_copy);
    if st.is_err() {
        wipe(&mut out);
        return Err(VaultError::Decrypt("AES-CBC decrypt failed"));
    }
    out.truncate(written as usize);
    Ok(SecretBytes::new(out))
}

/// AES-256-GCM authenticated encryption returning `(ciphertext, 16-byte tag)`.
pub fn aes_256_gcm_encrypt(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<(Vec<u8>, [u8; 16]), VaultError> {
    let alg = open_aes_mode(BCRYPT_CHAIN_MODE_GCM)?;
    let kh = gen_aes_key(&alg, key)?;
    let mut nonce_copy = *nonce;
    let mut tag = [0u8; 16];
    let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce_copy.as_mut_ptr(),
        cbNonce: nonce_copy.len() as u32,
        pbAuthData: if aad.is_empty() { ptr::null_mut() } else { aad.as_ptr() as *mut u8 },
        cbAuthData: aad.len() as u32,
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    };
    let mut out = vec![0u8; plaintext.len()];
    let mut written = 0u32;
    let st = unsafe {
        BCryptEncrypt(
            kh.0,
            Some(plaintext),
            Some((&mut info as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast::<c_void>()),
            None,
            Some(&mut out),
            &mut written,
            BCRYPT_FLAGS(0),
        )
    };
    wipe(&mut nonce_copy);
    if st.is_err() {
        wipe(&mut out);
        wipe(&mut tag);
        return Err(VaultError::Crypto("CNG AES-GCM encrypt failed"));
    }
    out.truncate(written as usize);
    Ok((out, tag))
}

/// AES-256-GCM authenticated decryption; fails cleanly if tag or AAD verification fails.
pub fn aes_256_gcm_decrypt(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
    tag: &[u8; 16],
) -> Result<SecretBytes, VaultError> {
    let alg = open_aes_mode(BCRYPT_CHAIN_MODE_GCM)?;
    let kh = gen_aes_key(&alg, key)?;
    let mut nonce_copy = *nonce;
    let mut tag_copy = *tag;
    let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce_copy.as_mut_ptr(),
        cbNonce: nonce_copy.len() as u32,
        pbAuthData: if aad.is_empty() { ptr::null_mut() } else { aad.as_ptr() as *mut u8 },
        cbAuthData: aad.len() as u32,
        pbTag: tag_copy.as_mut_ptr(),
        cbTag: tag_copy.len() as u32,
        ..Default::default()
    };
    let mut out = vec![0u8; ciphertext.len()];
    let mut written = 0u32;
    let st = unsafe {
        BCryptDecrypt(
            kh.0,
            Some(ciphertext),
            Some((&mut info as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast::<c_void>()),
            None,
            Some(&mut out),
            &mut written,
            BCRYPT_FLAGS(0),
        )
    };
    wipe(&mut nonce_copy);
    wipe(&mut tag_copy);
    if st.is_err() {
        wipe(&mut out);
        return Err(VaultError::Decrypt("AES-GCM authentication failed"));
    }
    out.truncate(written as usize);
    Ok(SecretBytes::new(out))
}

/// Encrypts a single 16-byte block with AES-256-ECB (no padding).
pub fn aes_256_ecb_block(key: &[u8; 32], block: &[u8; 16]) -> Result<[u8; 16], VaultError> {
    let alg = open_aes_mode(BCRYPT_CHAIN_MODE_ECB)?;
    let kh = gen_aes_key(&alg, key)?;
    let mut out = [0u8; 16];
    let mut written = 0u32;
    let st = unsafe {
        BCryptEncrypt(
            kh.0,
            Some(block),
            None,
            None,
            Some(&mut out),
            &mut written,
            BCRYPT_FLAGS(0),
        )
    };
    if st.is_err() || written != 16 {
        wipe(&mut out);
        return Err(VaultError::Crypto("CNG AES-ECB block encrypt failed"));
    }
    Ok(out)
}

fn gf128_double(block: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut carry = 0u8;
    for i in (0..16).rev() {
        let b = block[i];
        out[i] = (b << 1) | carry;
        carry = b >> 7;
    }
    if carry != 0 {
        out[15] ^= 0x87;
    }
    out
}

/// Derives the per-nonce subkey `Kx` and 12-byte GCM nonce `N2` per C2SP XAES-256-GCM.
fn derive_xaes_subkey(key: &[u8; 32], nonce: &[u8; 24]) -> Result<(SecretKey32, [u8; 12]), VaultError> {
    let mut l = aes_256_ecb_block(key, &[0u8; 16])?;
    let mut k1 = gf128_double(&l);
    wipe(&mut l);

    let mut m1 = [0u8; 16];
    m1[0] = 0x00;
    m1[1] = 0x01;
    m1[2] = b'X';
    m1[3] = 0x00;
    m1[4..16].copy_from_slice(&nonce[0..12]);
    let mut m2 = m1;
    m2[1] = 0x02;
    for i in 0..16 {
        m1[i] ^= k1[i];
        m2[i] ^= k1[i];
    }
    wipe(&mut k1);

    let mut part1 = aes_256_ecb_block(key, &m1).inspect_err(|_| {
        wipe(&mut m1);
        wipe(&mut m2);
    })?;
    wipe(&mut m1);
    let mut part2 = aes_256_ecb_block(key, &m2).inspect_err(|_| {
        wipe(&mut m2);
        wipe(&mut part1);
    })?;
    wipe(&mut m2);

    let mut kx = [0u8; 32];
    kx[0..16].copy_from_slice(&part1);
    kx[16..32].copy_from_slice(&part2);
    wipe(&mut part1);
    wipe(&mut part2);

    let mut n2 = [0u8; 12];
    n2.copy_from_slice(&nonce[12..24]);
    let subkey = SecretKey32::new(kx);
    wipe(&mut kx);
    Ok((subkey, n2))
}

/// C2SP XAES-256-GCM authenticated encryption returning `(ciphertext, 16-byte tag)`.
pub fn xaes_256_gcm_encrypt(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<(Vec<u8>, [u8; 16]), VaultError> {
    let (kx, mut n2) = derive_xaes_subkey(key, nonce)?;
    let res = aes_256_gcm_encrypt(kx.expose(), &n2, aad, plaintext);
    wipe(&mut n2);
    res
}

/// C2SP XAES-256-GCM authenticated decryption; fails cleanly if tag or AAD verification fails.
pub fn xaes_256_gcm_decrypt(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    ciphertext: &[u8],
    tag: &[u8; 16],
) -> Result<SecretBytes, VaultError> {
    let (kx, mut n2) = derive_xaes_subkey(key, nonce)?;
    let res = aes_256_gcm_decrypt(kx.expose(), &n2, aad, ciphertext, tag);
    wipe(&mut n2);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    #[test]
    fn hkdf_expand_matches_rfc5869_vector() {
        let prk: [u8; 32] = [
            0x07, 0x77, 0x09, 0x36, 0x2c, 0x2e, 0x32, 0xdf, 0x0d, 0xdc, 0x3f, 0x0d, 0xc4, 0x7b,
            0xba, 0x63, 0x90, 0xb6, 0xc7, 0x3b, 0xb5, 0x0f, 0x9c, 0x31, 0x22, 0xec, 0x84, 0x4a,
            0xd7, 0xc2, 0xb3, 0xe5,
        ];
        let info: [u8; 10] = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
        let okm = hkdf_expand_sha256_32(&prk, &info).unwrap();
        assert_eq!(
            hex(okm.expose()),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf"
        );
    }

    #[test]
    fn pbkdf2_hmac_sha256_matches_known_vector() {
        let mut out = [0u8; 32];
        pbkdf2_hmac_sha256(b"password", b"salt", 1, &mut out).unwrap();
        assert_eq!(
            hex(&out),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
    }

    #[test]
    fn aes_256_cbc_and_gcm_round_trip_and_reject_tampering() {
        let key = [0x42u8; 32];
        let iv = [0x11u8; 16];
        let ct = aes_256_cbc_encrypt(&key, &iv, b"hello bitwarden vault").unwrap();
        let pt = aes_256_cbc_decrypt(&key, &iv, &ct).unwrap();
        assert_eq!(pt.expose(), b"hello bitwarden vault");

        let nonce = [0x22u8; 12];
        let aad = b"ailand-vault-hello-v1";
        let (gcm_ct, tag) = aes_256_gcm_encrypt(&key, &nonce, aad, b"symmetric-key-64b").unwrap();
        let gcm_pt = aes_256_gcm_decrypt(&key, &nonce, aad, &gcm_ct, &tag).unwrap();
        assert_eq!(gcm_pt.expose(), b"symmetric-key-64b");

        let mut bad_tag = tag;
        bad_tag[0] ^= 0x01;
        assert!(aes_256_gcm_decrypt(&key, &nonce, aad, &gcm_ct, &bad_tag).is_err());
        assert!(aes_256_gcm_decrypt(&key, &nonce, b"wrong-aad", &gcm_ct, &tag).is_err());
    }

    #[test]
    fn xaes_256_gcm_matches_c2sp_vectors_and_rejects_tampering() {
        let nonce_alpha: [u8; 24] = *b"ABCDEFGHIJKLMNOPQRSTUVWX";

        let (ct1, tag1) = xaes_256_gcm_encrypt(&[0x01u8; 32], &nonce_alpha, b"", b"XAES-256-GCM").unwrap();
        let mut combined1 = ct1.clone();
        combined1.extend_from_slice(&tag1);
        assert_eq!(hex(&combined1), "ce546ef63c9cc60765923609b33a9a1974e96e52daf2fcf7075e2271");
        assert_eq!(
            xaes_256_gcm_decrypt(&[0x01u8; 32], &nonce_alpha, b"", &ct1, &tag1).unwrap().expose(),
            b"XAES-256-GCM"
        );

        let (ct2, tag2) = xaes_256_gcm_encrypt(
            &[0x03u8; 32],
            &nonce_alpha,
            b"c2sp.org/XAES-256-GCM",
            b"XAES-256-GCM",
        )
        .unwrap();
        let mut combined2 = ct2.clone();
        combined2.extend_from_slice(&tag2);
        assert_eq!(hex(&combined2), "986ec1832593df5443a179437fd083bf3fdb41abd740a21f71eb769d");

        let (ct3, tag3) = xaes_256_gcm_encrypt(&[0x42u8; 32], &[0x24u8; 24], b"aad", b"").unwrap();
        let mut combined3 = ct3.clone();
        combined3.extend_from_slice(&tag3);
        assert_eq!(hex(&combined3), "18ef199c103f13f2e1ce85cf374b9997");
        assert_eq!(
            xaes_256_gcm_decrypt(&[0x42u8; 32], &[0x24u8; 24], b"aad", &ct3, &tag3).unwrap().expose(),
            b""
        );

        let (ct4, tag4) = xaes_256_gcm_encrypt(&[0x42u8; 32], &[0x24u8; 24], b"", &[0x11u8; 17]).unwrap();
        let mut combined4 = ct4.clone();
        combined4.extend_from_slice(&tag4);
        assert_eq!(
            hex(&combined4),
            "ad5c0f01a138cecf2105b59c272f9c753a9e5deb768d43176de5ad57ce51818a93"
        );

        let (ct5, tag5) = xaes_256_gcm_encrypt(
            &[0x42u8; 32],
            &[0x24u8; 24],
            b"aad",
            b"The quick brown fox jumps over the lazy dog",
        )
        .unwrap();
        let mut combined5 = ct5.clone();
        combined5.extend_from_slice(&tag5);
        assert_eq!(
            hex(&combined5),
            "e8257b30c15cb6bd5b34c6ff5949e3444d3eb310e11eef91efd172b8bf2d73f6e8987bd472107d0c660e4ad8ab245fa9f6dca83a0ebfd854a7eb43"
        );
        assert_eq!(
            xaes_256_gcm_decrypt(&[0x42u8; 32], &[0x24u8; 24], b"aad", &ct5, &tag5).unwrap().expose(),
            b"The quick brown fox jumps over the lazy dog"
        );

        let mut bad_tag = tag5;
        bad_tag[15] ^= 0x01;
        assert!(xaes_256_gcm_decrypt(&[0x42u8; 32], &[0x24u8; 24], b"aad", &ct5, &bad_tag).is_err());
        assert!(xaes_256_gcm_decrypt(&[0x42u8; 32], &[0x24u8; 24], b"bad", &ct5, &tag5).is_err());
    }
}
