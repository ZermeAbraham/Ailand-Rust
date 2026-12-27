//! Native Win32 notification-area icon and context menu.

use ailand_core::{IslandState, ThemeId};
use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
    TrackPopupMenu, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP,
};

pub const WM_APP_TRAY: u32 = WM_APP + 1;

pub const CMD_TOGGLE_EXPAND: usize = 1001;
pub const CMD_TOGGLE_PEEK: usize = 1002;
pub const CMD_OPEN_GAMEBAR: usize = 1004;
pub const CMD_OPEN_SETTINGS: usize = 1005;
pub const CMD_TOGGLE_HDR: usize = 1006;
pub const CMD_THEME_GLASS: usize = 1010;
pub const CMD_THEME_AURA: usize = 1011;
pub const CMD_THEME_OLED: usize = 1012;
pub const CMD_QUIT: usize = 1099;

pub struct TrayIcon {
    hwnd: HWND,
    added: bool,
}

impl TrayIcon {
    pub fn add(hwnd: HWND) -> Self {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() },
            ..Default::default()
        };
        let tip: Vec<u16> = "Ailand Native (Rust)".encode_utf16().collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
        Self { hwnd, added }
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
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_GAMEBAR, w!("Game Bar  (Ctrl+Alt+G)"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_HDR, w!("Alternar HDR"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, w!("Configuración..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        let f_glass = if theme == ThemeId::LiquidGlass { MF_STRING | MF_CHECKED } else { MF_STRING };
        let f_aura = if theme == ThemeId::AlbumAura { MF_STRING | MF_CHECKED } else { MF_STRING };
        let f_oled = if theme == ThemeId::OledPure { MF_STRING | MF_CHECKED } else { MF_STRING };
        let _ = AppendMenuW(menu, f_glass, CMD_THEME_GLASS, w!("Tema: Live Glass"));
        let _ = AppendMenuW(menu, f_aura, CMD_THEME_AURA, w!("Tema: Album Aura"));
        let _ = AppendMenuW(menu, f_oled, CMD_THEME_OLED, w!("Tema: OLED"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Salir de Ailand Native"));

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
