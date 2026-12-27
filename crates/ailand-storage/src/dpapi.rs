//! Pure Win32 DPAPI secret encryption (`crypt32.dll`) with zero external crates.

use std::ffi::c_void;
use std::ptr;

use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

type CryptProtectDataFn = unsafe extern "system" fn(
    *const DataBlob,
    *const u16,
    *const DataBlob,
    *mut c_void,
    *mut c_void,
    u32,
    *mut DataBlob,
) -> i32;

type CryptUnprotectDataFn = unsafe extern "system" fn(
    *const DataBlob,
    *mut *mut u16,
    *const DataBlob,
    *mut c_void,
    *mut c_void,
    u32,
    *mut DataBlob,
) -> i32;

type LocalFreeFn = unsafe extern "system" fn(*mut c_void) -> *mut c_void;

struct LibGuard(HMODULE);
impl Drop for LibGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

/// Encrypts a UTF-8 secret with the current Windows user's DPAPI key and returns Base64.
pub fn dpapi_protect_base64(plain: &str) -> Option<String> {
    if plain.is_empty() {
        return None;
    }
    unsafe {
        let crypt32 = LibGuard(LoadLibraryW(w!("crypt32.dll")).ok()?);
        let kernel32 = LibGuard(LoadLibraryW(w!("kernel32.dll")).ok()?);
        let protect: CryptProtectDataFn =
            std::mem::transmute(GetProcAddress(crypt32.0, s!("CryptProtectData"))?);
        let local_free: LocalFreeFn =
            std::mem::transmute(GetProcAddress(kernel32.0, s!("LocalFree"))?);

        let src = plain.as_bytes();
        let in_blob = DataBlob {
            cb_data: src.len() as u32,
            pb_data: src.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = protect(
            &in_blob,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let cipher = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
        let encoded = b64_encode(cipher);
        let _ = local_free(out_blob.pb_data.cast());
        Some(encoded)
    }
}

/// Decrypts a Base64-encoded DPAPI blob for the current Windows user.
pub fn dpapi_unprotect_base64(encoded: &str) -> Option<String> {
    let cipher = b64_decode(encoded.trim())?;
    if cipher.is_empty() {
        return None;
    }
    unsafe {
        let crypt32 = LibGuard(LoadLibraryW(w!("crypt32.dll")).ok()?);
        let kernel32 = LibGuard(LoadLibraryW(w!("kernel32.dll")).ok()?);
        let unprotect: CryptUnprotectDataFn =
            std::mem::transmute(GetProcAddress(crypt32.0, s!("CryptUnprotectData"))?);
        let local_free: LocalFreeFn =
            std::mem::transmute(GetProcAddress(kernel32.0, s!("LocalFree"))?);

        let in_blob = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unprotect(
            &in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let plain_bytes =
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec();
        let _ = local_free(out_blob.pb_data.cast());
        String::from_utf8(plain_bytes).ok()
    }
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(input: &[u8]) -> String {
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

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let p2 = chunk[2] == b'=';
        let p3 = chunk[3] == b'=';
        let v2 = if p2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if p3 { 0 } else { b64_val(chunk[3])? };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let secret = "AIzaSyTestSecretKey-123456";
        let enc = dpapi_protect_base64(secret).expect("dpapi protect");
        assert!(!enc.is_empty());
        assert_ne!(enc, secret);
        let dec = dpapi_unprotect_base64(&enc).expect("dpapi unprotect");
        assert_eq!(dec, secret);
    }
}
