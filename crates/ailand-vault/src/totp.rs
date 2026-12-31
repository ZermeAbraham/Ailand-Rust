//! RFC 6238 TOTP generator supporting raw Base32 seeds, `otpauth://totp/...` URIs,
//! SHA-1 / SHA-256 / SHA-512, custom digits/periods, and Steam Guard codes.

use crate::cng::{hmac_sha1, hmac_sha256, hmac_sha512};
use crate::secret::{wipe, SecretBytes, SecretString};
use crate::VaultError;

const STEAM_ALPHABET: &[u8; 26] = b"23456789BCDFGHJKMNPQRTVWXY";

#[derive(Clone, Copy, PartialEq, Eq)]
enum TotpAlgo {
    Sha1,
    Sha256,
    Sha512,
}

struct TotpSpec {
    secret: SecretBytes,
    algo: TotpAlgo,
    digits: u32,
    period: u64,
    steam: bool,
}

/// Generated TOTP code; `code` is wiped on drop. Intentionally no `Debug`/`Display`.
pub struct TotpCode {
    pub code: SecretString,
    pub remaining_secs: u64,
    pub period: u64,
}

fn decode_base32(raw: &str) -> Result<SecretBytes, VaultError> {
    let mut out = Vec::with_capacity(raw.len() * 5 / 8);
    let mut buf: u64 = 0;
    let mut bits: u32 = 0;
    for ch in raw.bytes() {
        if matches!(ch, b' ' | b'\t' | b'\r' | b'\n' | b'-' | b'=') {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => (ch.to_ascii_uppercase() - b'A') as u64,
            b'2'..=b'7' => (ch - b'2' + 26) as u64,
            _ => {
                wipe(&mut out);
                return Err(VaultError::Totp("Invalid Base32 character in TOTP secret"));
            }
        };
        buf = (buf << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() {
        return Err(VaultError::Totp("Empty TOTP secret"));
    }
    Ok(SecretBytes::new(out))
}

fn percent_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_totp_spec(seed: &str) -> Result<TotpSpec, VaultError> {
    let trimmed = seed.trim();
    if trimmed.is_empty() {
        return Err(VaultError::Totp("Empty TOTP seed"));
    }
    if let Some(rest) = trimmed.strip_prefix("steam://") {
        let secret = decode_base32(rest)?;
        return Ok(TotpSpec { secret, algo: TotpAlgo::Sha1, digits: 5, period: 30, steam: true });
    }
    if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        let (_, query) = trimmed
            .split_once('?')
            .ok_or(VaultError::Totp("otpauth URI missing query parameters"))?;
        let mut secret_raw: Option<String> = None;
        let mut algo = TotpAlgo::Sha1;
        let mut digits = 6u32;
        let mut period = 30u64;
        let mut steam = false;
        for pair in query.split('&') {
            let Some((k, v)) = pair.split_once('=') else { continue };
            match k.to_ascii_lowercase().as_str() {
                "secret" => secret_raw = Some(percent_decode_simple(v)),
                "algorithm" => {
                    algo = match v.to_ascii_uppercase().as_str() {
                        "SHA256" => TotpAlgo::Sha256,
                        "SHA512" => TotpAlgo::Sha512,
                        _ => TotpAlgo::Sha1,
                    };
                }
                "digits" => {
                    if let Ok(d) = v.parse::<u32>() {
                        if (5..=8).contains(&d) {
                            digits = d;
                        }
                    }
                }
                "period" => {
                    if let Ok(p) = v.parse::<u64>() {
                        if (10..=120).contains(&p) {
                            period = p;
                        }
                    }
                }
                "encoder" if v.eq_ignore_ascii_case("steam") => {
                    steam = true;
                    digits = 5;
                }
                _ => {}
            }
        }
        let sec_str = secret_raw.ok_or(VaultError::Totp("otpauth URI missing secret"))?;
        let secret = decode_base32(&sec_str)?;
        return Ok(TotpSpec { secret, algo, digits, period, steam });
    }
    let secret = decode_base32(trimmed)?;
    Ok(TotpSpec { secret, algo: TotpAlgo::Sha1, digits: 6, period: 30, steam: false })
}

/// Generates a TOTP code for `unix_secs` from either a raw Base32 secret or `otpauth://totp/...`.
pub fn generate_totp(seed: &str, unix_secs: u64) -> Result<TotpCode, VaultError> {
    let spec = parse_totp_spec(seed)?;
    let counter = unix_secs / spec.period;
    let remaining_secs = spec.period - (unix_secs % spec.period);
    let msg = counter.to_be_bytes();

    let dt = match spec.algo {
        TotpAlgo::Sha1 => {
            let mut h = hmac_sha1(spec.secret.expose(), &msg)?;
            let off = (h[19] & 0x0F) as usize;
            let val = u32::from_be_bytes([h[off] & 0x7F, h[off + 1], h[off + 2], h[off + 3]]);
            wipe(&mut h);
            val
        }
        TotpAlgo::Sha256 => {
            let mut h = hmac_sha256(spec.secret.expose(), &msg)?;
            let off = (h[31] & 0x0F) as usize;
            let val = u32::from_be_bytes([h[off] & 0x7F, h[off + 1], h[off + 2], h[off + 3]]);
            wipe(&mut h);
            val
        }
        TotpAlgo::Sha512 => {
            let mut h = hmac_sha512(spec.secret.expose(), &msg)?;
            let off = (h[63] & 0x0F) as usize;
            let val = u32::from_be_bytes([h[off] & 0x7F, h[off + 1], h[off + 2], h[off + 3]]);
            wipe(&mut h);
            val
        }
    };

    let code_str = if spec.steam {
        let mut x = dt;
        let mut out = String::with_capacity(5);
        for _ in 0..5 {
            out.push(STEAM_ALPHABET[(x % 26) as usize] as char);
            x /= 26;
        }
        out
    } else {
        let modulus = 10u32.pow(spec.digits);
        format!("{:0width$}", dt % modulus, width = spec.digits as usize)
    };

    Ok(TotpCode {
        code: SecretString::new(code_str),
        remaining_secs,
        period: spec.period,
    })
}

/// Returns remaining seconds for a seed's period without returning the code itself.
pub fn totp_remaining_secs(seed: &str, unix_secs: u64) -> Option<u64> {
    let spec = parse_totp_spec(seed).ok()?;
    Some(spec.period - (unix_secs % spec.period))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_matches_rfc6238_vectors() {
        // RFC 6238 Appendix B test secrets encoded in Base32.
        let sha1_seed = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"; // "12345678901234567890"
        let sha256_uri = "otpauth://totp/Test?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA&algorithm=SHA256&digits=8&period=30";
        let sha512_uri = "otpauth://totp/Test?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA&algorithm=SHA512&digits=8&period=30";

        let c1 = generate_totp(&format!("otpauth://totp/A?secret={sha1_seed}&digits=8"), 59).unwrap();
        assert_eq!(c1.code.expose(), "94287082");
        assert_eq!(c1.remaining_secs, 1);

        let c2 = generate_totp(sha256_uri, 59).unwrap();
        assert_eq!(c2.code.expose(), "46119246");

        let c3 = generate_totp(sha512_uri, 59).unwrap();
        assert_eq!(c3.code.expose(), "90693936");
    }

    #[test]
    fn base32_handles_lowercase_spaces_and_dashes() {
        let a = generate_totp("jbsw y3dp ehp k3pxp", 1_700_000_000).unwrap();
        let b = generate_totp("JBSWY3DPEHPK3PXP", 1_700_000_000).unwrap();
        assert_eq!(a.code.expose(), b.code.expose());
        assert_eq!(a.code.len(), 6);
    }
}
