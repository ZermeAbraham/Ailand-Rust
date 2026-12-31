//! CSPRNG password generator using Windows CNG `BCryptGenRandom` with rejection sampling.

use crate::cng::random_bytes;
use crate::secret::{wipe, SecretString};
use crate::VaultError;

const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{}?~";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordOptions {
    pub length: usize,
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
    pub avoid_ambiguous: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 20,
            upper: true,
            lower: true,
            digits: true,
            symbols: true,
            avoid_ambiguous: false,
        }
    }
}

fn filter_pool(src: &[u8], avoid_ambiguous: bool) -> Vec<u8> {
    if !avoid_ambiguous {
        return src.to_vec();
    }
    src.iter()
        .copied()
        .filter(|b| !matches!(b, b'0' | b'O' | b'o' | b'1' | b'l' | b'I'))
        .collect()
}

fn pick_unbiased(pool: &[u8]) -> Result<u8, VaultError> {
    let n = pool.len();
    if n == 0 || n > 256 {
        return Err(VaultError::Crypto("Invalid password alphabet size"));
    }
    let limit = (256 / n) * n;
    let mut byte = [0u8; 1];
    loop {
        random_bytes(&mut byte)?;
        let v = byte[0] as usize;
        if v < limit {
            wipe(&mut byte);
            return Ok(pool[v % n]);
        }
    }
}

fn pick_index_unbiased(bound: usize) -> Result<usize, VaultError> {
    if bound <= 1 {
        return Ok(0);
    }
    let limit = (u32::MAX as u64 + 1) / (bound as u64) * (bound as u64);
    let mut buf = [0u8; 4];
    loop {
        random_bytes(&mut buf)?;
        let v = u32::from_le_bytes(buf) as u64;
        if v < limit {
            wipe(&mut buf);
            return Ok((v % bound as u64) as usize);
        }
    }
}

/// Generates a strong random password guaranteeing at least one character from every enabled class.
pub fn generate_password(opts: PasswordOptions) -> Result<SecretString, VaultError> {
    let mut classes: Vec<Vec<u8>> = Vec::with_capacity(4);
    if opts.lower {
        classes.push(filter_pool(LOWER, opts.avoid_ambiguous));
    }
    if opts.upper {
        classes.push(filter_pool(UPPER, opts.avoid_ambiguous));
    }
    if opts.digits {
        classes.push(filter_pool(DIGITS, opts.avoid_ambiguous));
    }
    if opts.symbols {
        classes.push(filter_pool(SYMBOLS, false));
    }
    if classes.is_empty() {
        return Err(VaultError::Crypto("Enable at least one character class"));
    }
    let len = opts.length.clamp(classes.len().max(8), 128);
    let mut combined = Vec::new();
    for c in &classes {
        combined.extend_from_slice(c);
    }

    let mut chars = Vec::with_capacity(len);
    for c in &classes {
        chars.push(pick_unbiased(c)?);
    }
    while chars.len() < len {
        chars.push(pick_unbiased(&combined)?);
    }
    // Fisher-Yates shuffle using CSPRNG.
    for i in (1..chars.len()).rev() {
        let j = pick_index_unbiased(i + 1)?;
        chars.swap(i, j);
    }

    let s = String::from_utf8(chars.clone())
        .map_err(|_| VaultError::Crypto("Generated password UTF-8 error"))?;
    wipe(&mut chars);
    Ok(SecretString::new(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_respects_length_classes_and_ambiguous_filter() {
        let opts = PasswordOptions {
            length: 24,
            upper: true,
            lower: true,
            digits: true,
            symbols: true,
            avoid_ambiguous: true,
        };
        let p1 = generate_password(opts).unwrap();
        let p2 = generate_password(opts).unwrap();
        assert_eq!(p1.len(), 24);
        assert_eq!(p2.len(), 24);
        assert_ne!(p1.expose(), p2.expose());
        let s = p1.expose();
        assert!(s.bytes().any(|b| b.is_ascii_lowercase()));
        assert!(s.bytes().any(|b| b.is_ascii_uppercase()));
        assert!(s.bytes().any(|b| b.is_ascii_digit()));
        assert!(s.bytes().any(|b| SYMBOLS.contains(&b)));
        assert!(!s.bytes().any(|b| matches!(b, b'0' | b'O' | b'o' | b'1' | b'l' | b'I')));
    }
}
