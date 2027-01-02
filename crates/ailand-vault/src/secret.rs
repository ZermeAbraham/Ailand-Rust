//! Strict secret hygiene primitives with explicit volatile wiping and constant-time comparison.
//! None of the secret wrapper types implement `Debug` or `Display`.

use std::ptr;
use std::sync::atomic::{compiler_fence, Ordering};

/// Zeroizes bytes in place using volatile writes so the compiler cannot elide clearing.
#[inline]
pub fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Zeroizes UTF-16 code units in place using volatile writes.
#[inline]
pub fn wipe_units(buf: &mut [u16]) {
    for u in buf.iter_mut() {
        unsafe { ptr::write_volatile(u, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Zeroizes a `String`'s backing UTF-8 buffer and clears its length.
#[inline]
pub fn wipe_string(s: &mut String) {
    unsafe {
        wipe(s.as_bytes_mut());
    }
    s.clear();
}

/// Constant-time equality comparison for equal-length authentication tags or secrets.
#[inline]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    let mut out = diff;
    unsafe {
        ptr::write_volatile(&mut out, diff);
    }
    compiler_fence(Ordering::SeqCst);
    out == 0
}

/// Owned byte buffer wiped on drop. Intentionally does NOT implement `Debug` or `Display`.
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn empty() -> Self {
        Self(Vec::new())
    }

    pub fn from_slice(slice: &[u8]) -> Self {
        Self(slice.to_vec())
    }

    #[inline]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        wipe(&mut self.0);
        self.0.clear();
    }

    pub fn into_secret_string(mut self) -> Option<SecretString> {
        let raw = std::mem::take(&mut self.0);
        match String::from_utf8(raw) {
            Ok(s) => Some(SecretString(s)),
            Err(e) => {
                let mut bad = e.into_bytes();
                wipe(&mut bad);
                None
            }
        }
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        wipe(&mut self.0);
        self.0.clear();
    }
}

/// Owned UTF-8 secret string wiped on drop. Intentionally does NOT implement `Debug` or `Display`.
pub struct SecretString(String);

impl SecretString {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn from_str_copy(s: &str) -> Self {
        Self(s.to_owned())
    }

    pub fn empty() -> Self {
        Self(String::new())
    }

    #[inline]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn char_count(&self) -> usize {
        self.0.chars().count()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, ch: char) {
        self.0.push(ch);
    }

    pub fn push_str(&mut self, s: &str) {
        self.0.push_str(s);
    }

    pub fn pop(&mut self) -> Option<char> {
        let ch = self.0.pop()?;
        // Wipe slack bytes left behind by UTF-8 pop.
        let new_len = self.0.len();
        let cap = self.0.capacity();
        if new_len < cap {
            unsafe {
                let spare = std::slice::from_raw_parts_mut(self.0.as_mut_ptr().add(new_len), cap - new_len);
                wipe(spare);
            }
        }
        Some(ch)
    }

    pub fn clear(&mut self) {
        wipe_string(&mut self.0);
    }

    pub fn clone_secret(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Default for SecretString {
    fn default() -> Self {
        Self::empty()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        wipe_string(&mut self.0);
    }
}

/// Fixed 32-byte key wiped on drop. Intentionally does NOT implement `Debug` or `Display`.
pub struct SecretKey32([u8; 32]);

impl SecretKey32 {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[inline]
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Drop for SecretKey32 {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Algorithm kind carried by a Bitwarden `SymmetricKey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymmetricKeyKind {
    Aes256CbcHmac = 0,
    XAes256Gcm = 1,
    Aes256Gcm = 2,
    Aes256Cbc = 3,
}

/// Bitwarden symmetric key (V1 64-byte AES-256-CBC+HMAC, 32-byte AES-256-CBC, or
/// V2 COSE XAES-256-GCM / AES-256-GCM with 16-byte key ID stored in `mac_key[..16]`),
/// wiped on drop. Intentionally does NOT implement `Debug` or `Display`.
pub struct SymmetricKey {
    kind: SymmetricKeyKind,
    enc_key: [u8; 32],
    mac_key: [u8; 32],
}

impl SymmetricKey {
    pub fn new(enc_key: [u8; 32], mac_key: [u8; 32]) -> Self {
        Self {
            kind: SymmetricKeyKind::Aes256CbcHmac,
            enc_key,
            mac_key,
        }
    }

    pub fn xaes_256_gcm(enc_key: [u8; 32], key_id: [u8; 16]) -> Self {
        let mut mac_key = [0u8; 32];
        mac_key[..16].copy_from_slice(&key_id);
        Self {
            kind: SymmetricKeyKind::XAes256Gcm,
            enc_key,
            mac_key,
        }
    }

    pub fn aes_256_gcm(enc_key: [u8; 32], key_id: [u8; 16]) -> Self {
        let mut mac_key = [0u8; 32];
        mac_key[..16].copy_from_slice(&key_id);
        Self {
            kind: SymmetricKeyKind::Aes256Gcm,
            enc_key,
            mac_key,
        }
    }

    pub fn aes_256_cbc(enc_key: [u8; 32]) -> Self {
        Self {
            kind: SymmetricKeyKind::Aes256Cbc,
            enc_key,
            mac_key: [0u8; 32],
        }
    }

    pub fn from_64(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 64 {
            return None;
        }
        let mut enc_key = [0u8; 32];
        let mut mac_key = [0u8; 32];
        enc_key.copy_from_slice(&bytes[..32]);
        mac_key.copy_from_slice(&bytes[32..64]);
        Some(Self {
            kind: SymmetricKeyKind::Aes256CbcHmac,
            enc_key,
            mac_key,
        })
    }

    #[inline]
    pub fn kind(&self) -> SymmetricKeyKind {
        self.kind
    }

    #[inline]
    pub fn enc_key(&self) -> &[u8; 32] {
        &self.enc_key
    }

    #[inline]
    pub fn mac_key(&self) -> &[u8; 32] {
        &self.mac_key
    }

    #[inline]
    pub fn key_id(&self) -> Option<&[u8; 16]> {
        match self.kind {
            SymmetricKeyKind::XAes256Gcm | SymmetricKeyKind::Aes256Gcm => {
                self.mac_key[..16].try_into().ok()
            }
            SymmetricKeyKind::Aes256CbcHmac | SymmetricKeyKind::Aes256Cbc => None,
        }
    }

    pub fn clone_secret(&self) -> Self {
        Self {
            kind: self.kind,
            enc_key: self.enc_key,
            mac_key: self.mac_key,
        }
    }

    pub fn to_64_wiped(&self) -> SecretBytes {
        let mut buf = Vec::with_capacity(64);
        buf.extend_from_slice(&self.enc_key);
        buf.extend_from_slice(&self.mac_key);
        SecretBytes::new(buf)
    }

    /// Serializes this key for sealed TPM/Hello wrapping (`64B` preserves legacy CBC+HMAC format).
    pub fn to_sealed_bytes(&self) -> SecretBytes {
        match self.kind {
            SymmetricKeyKind::Aes256CbcHmac => self.to_64_wiped(),
            SymmetricKeyKind::XAes256Gcm => {
                let mut buf = Vec::with_capacity(49);
                buf.push(SymmetricKeyKind::XAes256Gcm as u8);
                buf.extend_from_slice(&self.enc_key);
                buf.extend_from_slice(&self.mac_key[..16]);
                SecretBytes::new(buf)
            }
            SymmetricKeyKind::Aes256Gcm => {
                let mut buf = Vec::with_capacity(49);
                buf.push(SymmetricKeyKind::Aes256Gcm as u8);
                buf.extend_from_slice(&self.enc_key);
                buf.extend_from_slice(&self.mac_key[..16]);
                SecretBytes::new(buf)
            }
            SymmetricKeyKind::Aes256Cbc => {
                let mut buf = Vec::with_capacity(33);
                buf.push(SymmetricKeyKind::Aes256Cbc as u8);
                buf.extend_from_slice(&self.enc_key);
                SecretBytes::new(buf)
            }
        }
    }

    /// Deserializes a key produced by `to_sealed_bytes` (including legacy 64-byte envelopes).
    pub fn from_sealed_bytes(bytes: &[u8]) -> Option<Self> {
        match bytes.len() {
            64 => Self::from_64(bytes),
            49 if bytes[0] == SymmetricKeyKind::XAes256Gcm as u8 => {
                let mut enc = [0u8; 32];
                let mut kid = [0u8; 16];
                enc.copy_from_slice(&bytes[1..33]);
                kid.copy_from_slice(&bytes[33..49]);
                Some(Self::xaes_256_gcm(enc, kid))
            }
            49 if bytes[0] == SymmetricKeyKind::Aes256Gcm as u8 => {
                let mut enc = [0u8; 32];
                let mut kid = [0u8; 16];
                enc.copy_from_slice(&bytes[1..33]);
                kid.copy_from_slice(&bytes[33..49]);
                Some(Self::aes_256_gcm(enc, kid))
            }
            33 if bytes[0] == SymmetricKeyKind::Aes256Cbc as u8 => {
                let mut enc = [0u8; 32];
                enc.copy_from_slice(&bytes[1..33]);
                Some(Self::aes_256_cbc(enc))
            }
            _ => None,
        }
    }
}

impl Drop for SymmetricKey {
    fn drop(&mut self) {
        wipe(&mut self.enc_key);
        wipe(&mut self.mac_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wipe_clears_bytes_units_and_strings() {
        let mut b = [1u8, 2, 3, 4, 5];
        wipe(&mut b);
        assert_eq!(b, [0u8; 5]);

        let mut u = [0x0041u16, 0x0042, 0x0043];
        wipe_units(&mut u);
        assert_eq!(u, [0u16; 3]);

        let mut s = String::from("hunter2");
        wipe_string(&mut s);
        assert!(s.is_empty());
    }

    #[test]
    fn ct_eq_compares_correctly() {
        assert!(ct_eq(b"abcdef", b"abcdef"));
        assert!(!ct_eq(b"abcdef", b"abcdeg"));
        assert!(!ct_eq(b"abc", b"abcd"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn secret_wrappers_expose_and_clear_cleanly() {
        let mut s = SecretString::from_str_copy("s3cr3t!");
        assert_eq!(s.expose(), "s3cr3t!");
        assert_eq!(s.pop(), Some('!'));
        assert_eq!(s.expose(), "s3cr3t");
        s.clear();
        assert!(s.is_empty());

        let raw = vec![0xAAu8; 64];
        let sk = SymmetricKey::from_64(&raw).expect("64 bytes");
        assert_eq!(sk.enc_key(), &[0xAAu8; 32]);
        assert_eq!(sk.mac_key(), &[0xAAu8; 32]);
        let exported = sk.to_64_wiped();
        assert_eq!(exported.expose(), raw.as_slice());
        assert!(SymmetricKey::from_64(&[0u8; 32]).is_none());
    }
}
