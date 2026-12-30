//! Strict, zero-dependency Base64 codec shared across `ailand-storage` (DPAPI)
//! and `ailand-productivity` (IMAP/MIME).

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[inline]
fn b64_val(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as u32),
        b'a'..=b'z' => Some((b - b'a' + 26) as u32),
        b'0'..=b'9' => Some((b - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Encodes raw bytes using standard padded Base64 (RFC 4648).
pub fn encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Strictly decodes RFC 4648 padded Base64.
/// Rejects invalid characters, wrong lengths, misplaced padding, and non-canonical pad bits.
pub fn decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let chunks = bytes.as_chunks::<4>().0;
    let last_idx = chunks.len() - 1;
    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (ci, chunk) in chunks.iter().enumerate() {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let p2 = chunk[2] == b'=';
        let p3 = chunk[3] == b'=';
        if (p2 || p3) && ci != last_idx {
            return None;
        }
        if p2 && !p3 {
            return None;
        }
        let v2 = if p2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if p3 { 0 } else { b64_val(chunk[3])? };
        if p2 && p3 && (v1 & 0x0F) != 0 {
            return None;
        }
        if !p2 && p3 && (v2 & 0x03) != 0 {
            return None;
        }
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((n >> 16) & 0xFF) as u8);
        if !p2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if !p3 {
            out.push((n & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Lenient MIME Base64 decoder that strips ASCII whitespace (`\r`, `\n`, space, `\t`)
/// before strict decoding, tolerating unpadded trailing chunks from mailers.
pub fn decode_mime(input: &str) -> Vec<u8> {
    let mut clean = String::with_capacity(input.len());
    for b in input.bytes() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=') {
            clean.push(b as char);
        } else {
            break;
        }
    }
    if clean.is_empty() || clean.len() % 4 == 1 {
        return Vec::new();
    }
    while !clean.len().is_multiple_of(4) {
        clean.push('=');
    }
    decode(&clean).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_strict_padding() {
        for raw in [b"".as_slice(), b"a", b"ab", b"abc", b"hello world!"] {
            let enc = encode(raw);
            assert_eq!(decode(&enc).as_deref(), Some(raw));
        }
        assert_eq!(decode("AA=A"), None);
        assert_eq!(decode("AA==AAAA"), None);
        assert_eq!(decode("A==="), None);
        assert_eq!(decode("AB=="), None); // non-canonical padding bits
        assert_eq!(decode("AAB="), None); // non-canonical padding bits
        assert_eq!(decode("====AAAA"), None);
        assert_eq!(decode("abc"), None);
        assert!(decode_mime("A").is_empty());
        assert_eq!(decode_mime("SGVs\r\nbG8g\nV29ybGQ="), b"Hello World");
    }
}
