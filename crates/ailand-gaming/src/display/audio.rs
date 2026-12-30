//! CoreAudio endpoint enumeration and default device switching via COM `IPolicyConfig`.

use std::ffi::c_void;
use std::ptr;

use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

const DEVICE_STATE_ACTIVE: u32 = 1;
const E_RENDER: u32 = 0;

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);
const IID_IPOLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568B9108_44BF_40B4_9006_86AFE5B5A620);
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};

unsafe fn vtbl_entry(obj: *mut c_void, idx: usize) -> *const c_void {
    let vtbl = *(obj.cast::<*const *const c_void>());
    *vtbl.add(idx)
}

unsafe fn release_com(obj: *mut c_void) {
    if !obj.is_null() {
        let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtbl_entry(obj, 2));
        let _ = f(obj);
    }
}

unsafe fn read_mmdevice_id_name(dev: *mut c_void) -> (String, String) {
    let mut id_ptr: *mut u16 = ptr::null_mut();
    let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
        std::mem::transmute(vtbl_entry(dev, 5));
    let id = if get_id(dev, &mut id_ptr) == 0 && !id_ptr.is_null() {
        let mut len = 0usize;
        while *id_ptr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(id_ptr, len));
        CoTaskMemFree(Some(id_ptr.cast()));
        s
    } else {
        String::new()
    };

    let mut name = String::new();
    let mut ps: *mut c_void = ptr::null_mut();
    let open_ps: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtbl_entry(dev, 4));
    if open_ps(dev, STGM_READ.0, &mut ps) == 0 && !ps.is_null() {
        let mut pv = PROPVARIANT::default();
        let get_val: extern "system" fn(*mut c_void, *const PropertyKey, *mut PROPVARIANT) -> i32 =
            std::mem::transmute(vtbl_entry(ps, 5));
        if get_val(ps, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) == 0 {
            let s = pv.to_string();
            if !s.is_empty() {
                name = s;
            }
            let _ = PropVariantClear(&mut pv);
        }
        release_com(ps);
    }
    if name.is_empty() {
        name = id.clone();
    }
    (id, name)
}

/// Strips Windows numeric prefixes like `"2 - LG TV"` -> `"lg tv"`.
pub fn strip_endpoint_index_prefix(name: &str) -> String {
    let low = name.trim().to_ascii_lowercase();
    let bytes = low.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return low;
    }
    let mut j = i;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j < bytes.len() && bytes[j] == b'-' {
        j += 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        return low[j..].to_string();
    }
    low
}

/// Lists active audio render endpoints as `(id, friendly_name, is_default)`.
pub fn list_audio_devices() -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let _com = crate::com_guard::ComGuard::init_sta();
    unsafe {
        let enum_obj: *mut c_void = match CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_MM_DEVICE_ENUMERATOR,
            None,
            CLSCTX_ALL,
        ) {
            Ok(unk) => {
                let mut raw: *mut c_void = ptr::null_mut();
                let qi: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(windows::core::Interface::as_raw(&unk), 0));
                if qi(
                    windows::core::Interface::as_raw(&unk),
                    &IID_IMM_DEVICE_ENUMERATOR,
                    &mut raw,
                ) == 0
                {
                    raw
                } else {
                    ptr::null_mut()
                }
            }
            Err(_) => ptr::null_mut(),
        };
        if !enum_obj.is_null() {
            let mut default_id = String::new();
            let mut def_dev: *mut c_void = ptr::null_mut();
            let get_def: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_entry(enum_obj, 4));
            if get_def(enum_obj, E_RENDER, 0, &mut def_dev) == 0 && !def_dev.is_null() {
                let (id, _) = read_mmdevice_id_name(def_dev);
                default_id = id;
                release_com(def_dev);
            }

            let mut coll: *mut c_void = ptr::null_mut();
            let enum_eps: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_entry(enum_obj, 3));
            if enum_eps(enum_obj, E_RENDER, DEVICE_STATE_ACTIVE, &mut coll) == 0 && !coll.is_null()
            {
                let mut count = 0u32;
                let get_cnt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                    std::mem::transmute(vtbl_entry(coll, 3));
                let _ = get_cnt(coll, &mut count);
                let item_fn: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(coll, 4));
                for idx in 0..count {
                    let mut dev: *mut c_void = ptr::null_mut();
                    if item_fn(coll, idx, &mut dev) == 0 && !dev.is_null() {
                        let (id, name) = read_mmdevice_id_name(dev);
                        if !id.is_empty() {
                            out.push((id.clone(), name, id == default_id));
                        }
                        release_com(dev);
                    }
                }
                release_com(coll);
            }
            release_com(enum_obj);
        }
    }
    out
}

/// Switches the default audio render endpoint across all 3 Windows roles (`Console`, `Multimedia`, `Communications`).
pub fn set_default_audio_device(device_id: &str, fallback_name: &str) -> (bool, String) {
    let active = list_audio_devices();
    let needle = fallback_name.trim().to_ascii_lowercase();
    let stripped_needle = strip_endpoint_index_prefix(fallback_name);

    let target = active
        .iter()
        .find(|(id, _, _)| !device_id.is_empty() && id.eq_ignore_ascii_case(device_id))
        .or_else(|| {
            (!needle.is_empty())
                .then(|| active.iter().find(|(_, n, _)| n.trim().to_ascii_lowercase() == needle))
                .flatten()
        })
        .or_else(|| {
            (!needle.is_empty())
                .then(|| active.iter().find(|(_, n, _)| n.trim().to_ascii_lowercase().contains(&needle)))
                .flatten()
        })
        .or_else(|| {
            (!stripped_needle.is_empty())
                .then(|| {
                    active
                        .iter()
                        .find(|(_, n, _)| strip_endpoint_index_prefix(n) == stripped_needle)
                })
                .flatten()
        })
        .or_else(|| {
            (stripped_needle.len() >= 4)
                .then(|| {
                    active
                        .iter()
                        .find(|(_, n, _)| strip_endpoint_index_prefix(n).contains(&stripped_needle))
                })
                .flatten()
        })
        .map(|(id, name, _)| (id.clone(), name.clone()));

    let Some((target_id, target_name)) = target else {
        let label = if fallback_name.is_empty() {
            device_id
        } else {
            fallback_name
        };
        return (false, format!("Audio no disponible ({label})"));
    };

    let wid = HSTRING::from(&target_id);
    let _com = crate::com_guard::ComGuard::init_sta();
    unsafe {
        let (policy, set_ep_slot): (*mut c_void, usize) = match CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_POLICY_CONFIG_CLIENT,
            None,
            CLSCTX_ALL,
        ) {
            Ok(unk) => {
                let mut raw: *mut c_void = ptr::null_mut();
                let qi: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                    std::mem::transmute(vtbl_entry(windows::core::Interface::as_raw(&unk), 0));
                let hr = qi(
                    windows::core::Interface::as_raw(&unk),
                    &IID_IPOLICY_CONFIG,
                    &mut raw,
                );
                if hr == 0 && !raw.is_null() {
                    // IPolicyConfig::SetDefaultEndpoint is vtable index 13.
                    (raw, 13)
                } else {
                    raw = ptr::null_mut();
                    let hr_v = qi(
                        windows::core::Interface::as_raw(&unk),
                        &IID_IPOLICY_CONFIG_VISTA,
                        &mut raw,
                    );
                    if hr_v == 0 && !raw.is_null() {
                        // IPolicyConfigVista omits ResetDeviceFormat, so SetDefaultEndpoint is index 12
                        // (index 13 is SetEndpointVisibility!).
                        (raw, 12)
                    } else {
                        (ptr::null_mut(), 13)
                    }
                }
            }
            Err(_) => (ptr::null_mut(), 13),
        };
        let res = if !policy.is_null() {
            let set_ep: extern "system" fn(*mut c_void, PCWSTR, u32) -> i32 =
                std::mem::transmute(vtbl_entry(policy, set_ep_slot));
            let mut fail_hr = 0i32;
            let mut fail_role = 0u32;
            for role in [0u32, 1u32, 2u32] {
                let hr = set_ep(policy, PCWSTR(wid.as_ptr()), role);
                if hr != 0 && fail_hr == 0 {
                    fail_hr = hr;
                    fail_role = role;
                }
            }
            release_com(policy);
            if fail_hr == 0 {
                (true, target_name)
            } else {
                (
                    false,
                    format!("SetDefaultEndpoint(role={fail_role}) hr=0x{:08X}", fail_hr as u32),
                )
            }
        } else {
            (false, "IPolicyConfig no disponible".into())
        };
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_numeric_endpoint_prefixes() {
        assert_eq!(strip_endpoint_index_prefix("2 - LG TV"), "lg tv");
        assert_eq!(strip_endpoint_index_prefix("10-Speakers (Realtek)"), "speakers (realtek)");
        assert_eq!(strip_endpoint_index_prefix("Headphones"), "headphones");
    }
}
