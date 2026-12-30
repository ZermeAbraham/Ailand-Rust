//! Device-lost error classification for Direct2D / DXGI recovery.

use windows::core::Error;

const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;
const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
const DXGI_ERROR_DEVICE_HUNG: i32 = 0x887A_0006u32 as i32;
const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
const DXGI_ERROR_DRIVER_INTERNAL_ERROR: i32 = 0x887A_0020u32 as i32;

/// Returns `true` when a Direct2D/DXGI error indicates the GPU/WARP device or swapchain
/// target must be rebuilt (e.g., TDR reset, RDP switch, HDR/display mode transition, sleep/wake).
pub fn is_device_lost_error(err: &Error) -> bool {
    matches!(
        err.code().0,
        D2DERR_RECREATE_TARGET
            | DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HRESULT;

    #[test]
    fn classifies_d2d_and_dxgi_device_lost_codes() {
        assert!(is_device_lost_error(&Error::from_hresult(HRESULT(D2DERR_RECREATE_TARGET))));
        assert!(is_device_lost_error(&Error::from_hresult(HRESULT(DXGI_ERROR_DEVICE_REMOVED))));
        assert!(is_device_lost_error(&Error::from_hresult(HRESULT(DXGI_ERROR_DEVICE_RESET))));
        assert!(is_device_lost_error(&Error::from_hresult(HRESULT(DXGI_ERROR_DEVICE_HUNG))));
        assert!(is_device_lost_error(&Error::from_hresult(HRESULT(DXGI_ERROR_DRIVER_INTERNAL_ERROR))));
        assert!(!is_device_lost_error(&Error::from_hresult(HRESULT(0x8007_0057u32 as i32)))); // E_INVALIDARG
    }
}
