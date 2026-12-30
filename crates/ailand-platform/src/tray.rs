//! Native Win32 notification-area icon (embedded `assets/ailand.ico`) and context menu.

use ailand_core::{IslandState, ThemeId};
use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
    GetCursorPos, LoadIconW, LookupIconIdFromDirectoryEx, SetForegroundWindow, TrackPopupMenu,
    HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP,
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

fn load_embedded_icon() -> (HICON, bool) {
    if EMBEDDED_ICO.len() >= 22 {
        unsafe {
            let id = LookupIconIdFromDirectoryEx(
                EMBEDDED_ICO.as_ptr(),
                true,
                32,
                32,
                LR_DEFAULTCOLOR,
            );
            if id > 0 {
                // Find matching icon entry offset in ICONDIR to compute safe slice length.
                let count = u16::from_le_bytes([EMBEDDED_ICO[4], EMBEDDED_ICO[5]]) as usize;
                let mut res_size = EMBEDDED_ICO.len().saturating_sub(id as usize);
                for i in 0..count {
                    let off = 6 + i * 16;
                    if off + 16 > EMBEDDED_ICO.len() {
                        break;
                    }
                    let img_off = u32::from_le_bytes([
                        EMBEDDED_ICO[off + 12],
                        EMBEDDED_ICO[off + 13],
                        EMBEDDED_ICO[off + 14],
                        EMBEDDED_ICO[off + 15],
                    ]) as usize;
                    let img_sz = u32::from_le_bytes([
                        EMBEDDED_ICO[off + 8],
                        EMBEDDED_ICO[off + 9],
                        EMBEDDED_ICO[off + 10],
                        EMBEDDED_ICO[off + 11],
                    ]) as usize;
                    if img_off == id as usize && img_off + img_sz <= EMBEDDED_ICO.len() {
                        res_size = img_sz;
                        break;
                    }
                }
                let start = id as usize;
                if start + res_size <= EMBEDDED_ICO.len() {
                    if let Ok(h) = CreateIconFromResourceEx(
                        &EMBEDDED_ICO[start..start + res_size],
                        true,
                        0x0003_0000,
                        32,
                        32,
                        LR_DEFAULTCOLOR,
                    ) {
                        if !h.is_invalid() {
                            return (h, true);
                        }
                    }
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
        let _ = DestroyMenu(menu);
    }
}
