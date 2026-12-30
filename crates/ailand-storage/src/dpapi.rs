//! Pure Win32 DPAPI secret encryption (`crypt32.dll`) with zero external crates.
//! Caches library handles once per process and zeroizes sensitive memory before freeing.

use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;

use ailand_core::base64;
use windows::core::{s, w};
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

struct DpapiProcs {
    protect: CryptProtectDataFn,
    unprotect: CryptUnprotectDataFn,
    local_free: LocalFreeFn,
}

// Function pointers loaded from system DLLs remain valid for the process lifetime.
unsafe impl Send for DpapiProcs {}
unsafe impl Sync for DpapiProcs {}

fn dpapi_procs() -> Option<&'static DpapiProcs> {
    static PROCS: OnceLock<Option<DpapiProcs>> = OnceLock::new();
    PROCS
        .get_or_init(|| unsafe {
            let crypt32 = LoadLibraryW(w!("crypt32.dll")).ok()?;
            let kernel32 = LoadLibraryW(w!("kernel32.dll")).ok()?;
            let protect = std::mem::transmute::<unsafe extern "system" fn() -> isize, CryptProtectDataFn>(
                GetProcAddress(crypt32, s!("CryptProtectData"))?,
            );
            let unprotect = std::mem::transmute::<unsafe extern "system" fn() -> isize, CryptUnprotectDataFn>(
                GetProcAddress(crypt32, s!("CryptUnprotectData"))?,
            );
            let local_free = std::mem::transmute::<unsafe extern "system" fn() -> isize, LocalFreeFn>(
                GetProcAddress(kernel32, s!("LocalFree"))?,
            );
            Some(DpapiProcs {
                protect,
                unprotect,
                local_free,
            })
        })
        .as_ref()
}

/// Zeroizes bytes in place using volatile writes so the compiler cannot optimize them out.
#[inline]
fn zeroize_bytes(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        unsafe { ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

struct LocalMemGuard {
    ptr: *mut u8,
    len: usize,
    zeroize: bool,
    local_free: LocalFreeFn,
}

impl Drop for LocalMemGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            if self.zeroize && self.len > 0 {
                unsafe {
                    zeroize_bytes(std::slice::from_raw_parts_mut(self.ptr, self.len));
                }
            }
            unsafe {
                let _ = (self.local_free)(self.ptr.cast());
            }
            self.ptr = ptr::null_mut();
        }
    }
}

/// Encrypts a UTF-8 secret with the current Windows user's DPAPI key and returns Base64.
pub fn dpapi_protect_base64(plain: &str) -> Option<String> {
    if plain.is_empty() {
        return None;
    }
    let procs = dpapi_procs()?;
    unsafe {
        let src = plain.as_bytes();
        let in_blob = DataBlob {
            cb_data: u32::try_from(src.len()).ok()?,
            pb_data: src.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = (procs.protect)(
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
        let guard = LocalMemGuard {
            ptr: out_blob.pb_data,
            len: out_blob.cb_data as usize,
            zeroize: false,
            local_free: procs.local_free,
        };
        let cipher = std::slice::from_raw_parts(guard.ptr, guard.len);
        Some(base64::encode(cipher))
    }
}

/// Decrypts a Base64-encoded DPAPI blob for the current Windows user.
pub fn dpapi_unprotect_base64(encoded: &str) -> Option<String> {
    let cipher = base64::decode(encoded.trim())?;
    if cipher.is_empty() {
        return None;
    }
    let procs = dpapi_procs()?;
    unsafe {
        let in_blob = DataBlob {
            cb_data: u32::try_from(cipher.len()).ok()?,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = (procs.unprotect)(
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
        let guard = LocalMemGuard {
            ptr: out_blob.pb_data,
            len: out_blob.cb_data as usize,
            zeroize: true,
            local_free: procs.local_free,
        };
        let plain_bytes = std::slice::from_raw_parts(guard.ptr, guard.len).to_vec();
        match String::from_utf8(plain_bytes) {
            Ok(s) => Some(s),
            Err(e) => {
                let mut raw = e.into_bytes();
                zeroize_bytes(&mut raw);
                None
            }
        }
    }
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

    #[test]
    fn dpapi_error_paths_return_none() {
        assert_eq!(dpapi_protect_base64(""), None);
        assert_eq!(dpapi_unprotect_base64(""), None);
        assert_eq!(dpapi_unprotect_base64("!!!not-base64!!!"), None);
        assert_eq!(dpapi_unprotect_base64("café"), None);
        assert_eq!(dpapi_unprotect_base64("YWJj"), None); // truncated non-DPAPI bytes

        let enc = dpapi_protect_base64("secret-to-tamper").expect("protect");
        let mut bytes = base64::decode(&enc).expect("decode");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        let tampered = base64::encode(&bytes);
        assert_eq!(dpapi_unprotect_base64(&tampered), None);
    }
}
