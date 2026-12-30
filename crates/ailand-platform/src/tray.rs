//! Native Win32 notification-area icon (embedded `assets/ailand.ico`) and context menu.

use ailand_core::{IslandState, ThemeId};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
    GetCursorPos, GetSystemMetrics, LoadIconW, PostMessageW, SetForegroundWindow, TrackPopupMenu,
    HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR, MF_STRING, SM_CXSMICON,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_APP_TRAY: u32 = WM_APP + 1;

pub const CMD_TOGGLE_EXPAND: usize = 1001;
pub const CMD_TOGGLE_PEEK: usize = 1002;
pub const CMD_OPEN_GAMEBAR: usize = 1004;
pub const CMD_OPEN_SETTINGS: usize = 1005;
pub const CMD_TOGGLE_HDR: usize = 1006;
pub const CMD_OPEN_ONBOARDING: usize = 1007;
pub const CMD_RECENTER: usize = 1008;
pub const CMD_THEME_GLASS: usize = 1010;
pub const CMD_THEME_AURA: usize = 1011;
pub const CMD_THEME_OLED: usize = 1012;
pub const CMD_QUIT: usize = 1099;

const EMBEDDED_ICO: &[u8] = include_bytes!("../../../assets/ailand.ico");

/// Parses a raw `.ico` file's 16-byte `ICONDIRENTRY` table and returns `(offset, size)` for
/// the best entry matching `target_px`.
fn select_ico_entry(ico: &[u8], target_px: u32) -> Option<(usize, usize)> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return None;
    }
    let table_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if table_end > ico.len() {
        return None;
    }
    let mut best: Option<(bool, u32, u16, usize, usize)> = None;
    for i in 0..count {
        let off = 6 + i * 16;
        let w = if ico[off] == 0 { 256 } else { ico[off] as u32 };
        let h = if ico[off + 1] == 0 { 256 } else { ico[off + 1] as u32 };
        let bpp = u16::from_le_bytes([ico[off + 6], ico[off + 7]]);
        let img_sz = u32::from_le_bytes([ico[off + 8], ico[off + 9], ico[off + 10], ico[off + 11]]) as usize;
        let img_off = u32::from_le_bytes([ico[off + 12], ico[off + 13], ico[off + 14], ico[off + 15]]) as usize;
        if img_sz == 0 || img_off.checked_add(img_sz).is_none_or(|end| end > ico.len()) {
            continue;
        }
        let dim = w.max(h);
        let fits_ge = dim >= target_px;
        let dist = dim.abs_diff(target_px);
        let take = match best {
            None => true,
            Some((b_ge, b_dist, b_bpp, _, _)) => {
                (fits_ge && !b_ge)
                    || (fits_ge == b_ge && (dist < b_dist || (dist == b_dist && bpp > b_bpp)))
            }
        };
        if take {
            best = Some((fits_ge, dist, bpp, img_off, img_sz));
        }
    }
    best.map(|(_, _, _, o, s)| (o, s))
}

fn load_embedded_icon() -> (HICON, bool) {
    let target = unsafe { GetSystemMetrics(SM_CXSMICON).max(16) as u32 };
    if let Some((start, res_size)) = select_ico_entry(EMBEDDED_ICO, target) {
        unsafe {
            if let Ok(h) = CreateIconFromResourceEx(
                &EMBEDDED_ICO[start..start + res_size],
                true,
                0x0003_0000,
                target as i32,
                target as i32,
                LR_DEFAULTCOLOR,
            ) {
                if !h.is_invalid() {
                    return (h, true);
                }
            }
        }
    }
    let fallback = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
    (fallback, false)
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    owns_icon: bool,
    added: bool,
}

impl TrayIcon {
    pub fn add(hwnd: HWND) -> Self {
        let (hicon, owns_icon) = load_embedded_icon();
        let mut this = Self {
            hwnd,
            hicon,
            owns_icon,
            added: false,
        };
        this.readd();
        this
    }

    /// Re-registers the tray icon (also called on `TaskbarCreated` after `explorer.exe` restart).
    pub fn readd(&mut self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.hicon,
            ..Default::default()
        };
        let tip: Vec<u16> = "Ailand".encode_utf16().collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        if self.owns_icon && !self.hicon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
            self.owns_icon = false;
        }
    }
}

pub fn show_context_menu(hwnd: HWND, state: IslandState, theme: ThemeId) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let toggle_label = if state == IslandState::Expanded {
            w!("Contraer Isla")
        } else {
            w!("Expandir Isla")
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_EXPAND, toggle_label);
        let peek_label = if state == IslandState::Peek {
            w!("Mostrar Píldora")
        } else {
            w!("Replegar al borde")
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_PEEK, peek_label);
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_GAMEBAR, w!("Game Bar"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_HDR, w!("Alternar HDR"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_RECENTER, w!("Centrar isla"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_ONBOARDING, w!("Guía rápida"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, w!("Configuración..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        let f_glass = if theme == ThemeId::LiquidGlass { MF_STRING | MF_CHECKED } else { MF_STRING };
        let f_aura = if theme == ThemeId::AlbumAura { MF_STRING | MF_CHECKED } else { MF_STRING };
        let f_oled = if theme == ThemeId::OledPure { MF_STRING | MF_CHECKED } else { MF_STRING };
        let _ = AppendMenuW(menu, f_glass, CMD_THEME_GLASS, w!("Tema: Live Glass"));
        let _ = AppendMenuW(menu, f_aura, CMD_THEME_AURA, w!("Tema: Album Aura"));
        let _ = AppendMenuW(menu, f_oled, CMD_THEME_OLED, w!("Tema: OLED"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Salir de Ailand"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        // Required per KB Q135788 so popup closes properly when clicking outside.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_icondir_entries_and_embedded_icon() {
        assert!(select_ico_entry(EMBEDDED_ICO, 16).is_some());
        assert!(select_ico_entry(EMBEDDED_ICO, 32).is_some());
        assert!(select_ico_entry(&[0, 0, 2, 0, 1, 0], 16).is_none());
    }
}
