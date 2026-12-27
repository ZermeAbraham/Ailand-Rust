//! Pure Rust app launch animation specs, classifier, and 4-phase native icon spin curve
//! matching Python `app_launch_renderer.py`.

use crate::media::MediaArtwork;
use crate::layout::RectF;
use crate::theme::ColorRgba;

pub const APP_LAUNCH_FULL_W: f32 = 310.0;
pub const APP_LAUNCH_FULL_H: f32 = 52.0;
pub const APP_LAUNCH_FULL_RADIUS: f32 = 26.0;

pub const APP_LAUNCH_BADGE_SIZE: f32 = 52.0;

pub const APP_LAUNCH_PULSE_W: f32 = 248.0;
pub const APP_LAUNCH_PULSE_H: f32 = 44.0;
pub const APP_LAUNCH_PULSE_RADIUS: f32 = 22.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLaunchKind {
    Full,
    Pulse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLaunchStage {
    Spin,
    Expand,
    Hold,
    SmoothOut,
    PulseIn,
    PulseOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppLaunchSpec {
    pub display_name: String,
    pub subtitle: String,
    pub accent: ColorRgba,
    pub kind: AppLaunchKind,
    pub duration_sec: f32,
    pub icon: Option<MediaArtwork>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppLaunchData {
    pub app_name: String,
    pub subtitle: String,
    pub accent: ColorRgba,
    pub kind: AppLaunchKind,
    pub total_sec: f32,
    pub elapsed_sec: f32,
    pub icon: Option<MediaArtwork>,
    pub start_rect: RectF,
    pub end_rect: RectF,
}

impl AppLaunchData {
    pub fn from_spec(spec: AppLaunchSpec, start_rect: RectF, end_rect: RectF) -> Self {
        Self {
            app_name: spec.display_name,
            subtitle: spec.subtitle,
            accent: spec.accent,
            kind: spec.kind,
            total_sec: spec.duration_sec.max(0.8),
            elapsed_sec: 0.0,
            icon: spec.icon,
            start_rect,
            end_rect,
        }
    }

    pub fn progress(&self) -> f32 {
        (self.elapsed_sec / self.total_sec).clamp(0.0, 1.0)
    }

    pub fn frame(&self) -> AppLaunchFrame {
        compute_app_launch_frame(self.progress(), self.kind, self.start_rect, self.end_rect)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppLaunchFrame {
    pub stage: AppLaunchStage,
    pub rect: RectF,
    pub radius: f32,
    pub logo_angle_deg: f32,
    pub logo_scale: f32,
    pub logo_alpha: f32,
    pub orbit_alpha: f32,
    pub orbit_deg: f32,
    pub text_alpha: f32,
    pub text_slide_x: f32,
    pub glow_alpha: f32,
    pub pulse_ring: f32,
    pub launch_opacity: f32,
    pub sweep_phase: f32,
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    1.0 - (1.0 - u).powi(3)
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    if u < 0.5 {
        4.0 * u * u * u
    } else {
        1.0 - (-2.0 * u + 2.0).powi(3) * 0.5
    }
}

fn ease_out_back_soft(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    let c1 = 1.15;
    let c3 = c1 + 1.0;
    1.0 + c3 * (u - 1.0).powi(3) + c1 * (u - 1.0).powi(2)
}

fn lerp_rect(a: RectF, b: RectF, k: f32) -> RectF {
    let cx = a.center_x() + (b.center_x() - a.center_x()) * k;
    let cy = a.center_y() + (b.center_y() - a.center_y()) * k;
    let w = (a.w + (b.w - a.w) * k).max(8.0);
    let h = (a.h + (b.h - a.h) * k).max(6.0);
    RectF::new(cx - w * 0.5, cy - h * 0.5, w, h)
}

/// Computes the exact 2D geometry & icon spin parameters matching `app_launch_renderer.py`.
pub fn compute_app_launch_frame(
    progress: f32,
    kind: AppLaunchKind,
    start_rect: RectF,
    end_rect: RectF,
) -> AppLaunchFrame {
    let t = progress.clamp(0.0, 1.0);
    let cx = end_rect.center_x();
    let cy = end_rect.y + APP_LAUNCH_FULL_H * 0.5;

    let badge_rect = RectF::new(
        cx - APP_LAUNCH_BADGE_SIZE * 0.5,
        cy - APP_LAUNCH_BADGE_SIZE * 0.5,
        APP_LAUNCH_BADGE_SIZE,
        APP_LAUNCH_BADGE_SIZE,
    );
    let (exp_w, exp_h) = match kind {
        AppLaunchKind::Full => (APP_LAUNCH_FULL_W, APP_LAUNCH_FULL_H),
        AppLaunchKind::Pulse => (APP_LAUNCH_PULSE_W, APP_LAUNCH_PULSE_H),
    };
    let expanded_rect = RectF::new(cx - exp_w * 0.5, end_rect.y, exp_w, exp_h);

    if kind == AppLaunchKind::Pulse {
        if t < 0.24 {
            let u = ease_out_back_soft(t / 0.24);
            let rect = lerp_rect(start_rect, expanded_rect, u);
            let tx = ((t - 0.06) / 0.18).clamp(0.0, 1.0);
            return AppLaunchFrame {
                stage: AppLaunchStage::PulseIn,
                rect,
                radius: rect.h * 0.5,
                logo_angle_deg: -14.0 * (1.0 - u.min(1.0)),
                logo_scale: 0.65 + 0.35 * u.min(1.0),
                logo_alpha: ((t / 0.22) * 1.35).min(1.0),
                orbit_alpha: 0.0,
                orbit_deg: 0.0,
                text_alpha: tx,
                text_slide_x: 8.0 * (1.0 - tx),
                glow_alpha: (t / 0.24).min(1.0),
                pulse_ring: (1.0 - t / 0.24).max(0.0),
                launch_opacity: (t / 0.14).min(1.0),
                sweep_phase: t,
            };
        }
        if t < 0.76 {
            let hold_u = (t - 0.24) / 0.52;
            return AppLaunchFrame {
                stage: AppLaunchStage::Hold,
                rect: expanded_rect,
                radius: expanded_rect.h * 0.5,
                logo_angle_deg: 0.0,
                logo_scale: 1.0,
                logo_alpha: 1.0,
                orbit_alpha: 0.0,
                orbit_deg: 0.0,
                text_alpha: 1.0,
                text_slide_x: 0.0,
                glow_alpha: 1.0 - 0.22 * hold_u,
                pulse_ring: 0.0,
                launch_opacity: 1.0,
                sweep_phase: hold_u,
            };
        }
        let u = ease_out_cubic((t - 0.76) / 0.24);
        let rect = lerp_rect(expanded_rect, end_rect, u);
        return AppLaunchFrame {
            stage: AppLaunchStage::PulseOut,
            rect,
            radius: rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0 - 0.18 * u,
            logo_alpha: (1.0 - u * 1.65).max(0.0),
            orbit_alpha: 0.0,
            orbit_deg: 0.0,
            text_alpha: (1.0 - u * 1.9).max(0.0),
            text_slide_x: -6.0 * u,
            glow_alpha: (1.0 - u * 1.4).max(0.0),
            pulse_ring: 0.0,
            launch_opacity: (1.0 - u * 1.35).max(0.0),
            sweep_phase: 1.0,
        };
    }

    // Full 4-phase animation: Spin circle -> Expand pill -> Hold sweep -> SmoothOut
    if t < 0.34 {
        let u = t / 0.34;
        let morph_k = ease_out_cubic((u / 0.34).min(1.0));
        let rect = lerp_rect(start_rect, badge_rect, morph_k);
        let spin_u = ease_in_out_cubic(((u - 0.05) / 0.95).max(0.0));
        return AppLaunchFrame {
            stage: AppLaunchStage::Spin,
            rect,
            radius: rect.w.min(rect.h) * 0.5,
            logo_angle_deg: 360.0 * spin_u,
            logo_scale: 0.55 + 0.45 * ease_out_cubic((u / 0.40).min(1.0)),
            logo_alpha: (u / 0.24).min(1.0),
            orbit_alpha: (u * std::f32::consts::PI).sin() * 0.95,
            orbit_deg: 540.0 * u,
            text_alpha: 0.0,
            text_slide_x: 12.0,
            glow_alpha: 0.45 + 0.45 * (u * std::f32::consts::PI).sin(),
            pulse_ring: if u < 0.42 { (1.0 - u * 2.4).max(0.0) } else { 0.0 },
            launch_opacity: (u / 0.22).min(1.0),
            sweep_phase: 0.0,
        };
    }

    if t < 0.52 {
        let u = (t - 0.34) / 0.18;
        let k = ease_out_back_soft(u);
        let rect = lerp_rect(badge_rect, expanded_rect, k);
        let txt_u = ease_out_cubic(((u - 0.26) / 0.74).max(0.0));
        return AppLaunchFrame {
            stage: AppLaunchStage::Expand,
            rect,
            radius: rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0,
            logo_alpha: 1.0,
            orbit_alpha: ((1.0 - u * 2.2) * 0.45).max(0.0),
            orbit_deg: 540.0 + u * 90.0,
            text_alpha: txt_u,
            text_slide_x: 12.0 * (1.0 - txt_u),
            glow_alpha: 0.72 + 0.28 * u.min(1.0),
            pulse_ring: 0.0,
            launch_opacity: 1.0,
            sweep_phase: u * 0.25,
        };
    }

    if t < 0.80 {
        let hold_u = (t - 0.52) / 0.28;
        return AppLaunchFrame {
            stage: AppLaunchStage::Hold,
            rect: expanded_rect,
            radius: expanded_rect.h * 0.5,
            logo_angle_deg: 0.0,
            logo_scale: 1.0,
            logo_alpha: 1.0,
            orbit_alpha: 0.0,
            orbit_deg: 0.0,
            text_alpha: 1.0,
            text_slide_x: 0.0,
            glow_alpha: 0.90 + 0.10 * (hold_u * std::f32::consts::TAU).sin(),
            pulse_ring: 0.0,
            launch_opacity: 1.0,
            sweep_phase: 0.25 + hold_u * 0.75,
        };
    }

    let k = ease_out_cubic((t - 0.80) / 0.20);
    let rect = lerp_rect(expanded_rect, end_rect, k);
    AppLaunchFrame {
        stage: AppLaunchStage::SmoothOut,
        rect,
        radius: rect.h * 0.5,
        logo_angle_deg: 0.0,
        logo_scale: 1.0 - 0.16 * k,
        logo_alpha: (1.0 - k * 1.75).max(0.0),
        orbit_alpha: 0.0,
        orbit_deg: 0.0,
        text_alpha: (1.0 - k * 2.0).max(0.0),
        text_slide_x: -8.0 * k,
        glow_alpha: (1.0 - k * 1.4).max(0.0),
        pulse_ring: 0.0,
        launch_opacity: (1.0 - k * 1.15).max(0.0),
        sweep_phase: 1.0,
    }
}

const IGNORED_EXES: &[&str] = &[
    "ailand.exe", "dwm.exe", "searchhost.exe", "shellexperiencehost.exe",
    "startmenuexperiencehost.exe", "lockapp.exe", "textinputhost.exe",
    "applicationframehost.exe", "screenclippinghost.exe", "snippingtool.exe",
    "conhost.exe", "svchost.exe", "runtimebroker.exe", "smartscreen.exe",
    "consent.exe", "taskmgr.exe",
];

const FULL_APPS: &[(&str, &str, &str, u32)] = &[
    ("discord.exe", "Discord", "Abriendo voz y chat…", 0x5865F2),
    ("steam.exe", "Steam", "Iniciando biblioteca…", 0x66C0F4),
    ("steamwebhelper.exe", "Steam", "Iniciando biblioteca…", 0x66C0F4),
    ("epicgameslauncher.exe", "Epic Games", "Cargando tienda…", 0x8E92A4),
    ("playnite.fullscreenapp.exe", "Playnite", "Modo consola…", 0x38BDF8),
    ("playnite.desktopapp.exe", "Playnite", "Cargando biblioteca…", 0x38BDF8),
    ("code.exe", "VS Code", "Abriendo editor…", 0x3B82F6),
    ("cursor.exe", "Cursor", "Preparando entorno IA…", 0xA855F7),
    ("devenv.exe", "Visual Studio", "Cargando IDE…", 0x9333EA),
    ("blender.exe", "Blender", "Inicializando escena 3D…", 0xF97316),
    ("obs64.exe", "OBS Studio", "Preparando transmisión…", 0x818CF8),
    ("photoshop.exe", "Photoshop", "Cargando lienzo…", 0x38BDF8),
    ("adobe premiere pro.exe", "Premiere Pro", "Abriendo línea de tiempo…", 0xA78BFA),
    ("resolve.exe", "DaVinci Resolve", "Inicializando motor…", 0xF43F5E),
    ("spotify.exe", "Spotify", "Preparando tu música…", 0x1DB954),
    ("applemusic.exe", "Apple Music", "Abriendo biblioteca…", 0xFA243C),
    ("tidal.exe", "TIDAL", "Audio Hi-Fi listo…", 0x22D3EE),
];

const EMULATOR_APPS: &[(&str, &str, u32)] = &[
    ("pcsx2-qt.exe", "PCSX2", 0x60A5FA),
    ("rpcs3.exe", "RPCS3", 0x818CF8),
    ("shadps4.exe", "shadPS4", 0x38BDF8),
    ("dolphin.exe", "Dolphin", 0x34D399),
    ("cemu.exe", "Cemu", 0x22D3EE),
    ("ryujinx.exe", "Ryujinx", 0xF43F5E),
    ("yuzu.exe", "Yuzu", 0xF97316),
    ("retroarch.exe", "RetroArch", 0xA78BFA),
    ("ppssppwindows64.exe", "PPSSPP", 0x38BDF8),
    ("xenia.exe", "Xenia", 0x4ADE80),
    ("xenia_canary.exe", "Xenia Canary", 0x4ADE80),
];

const PULSE_APPS: &[(&str, &str, u32)] = &[
    ("chrome.exe", "Chrome", 0x60A5FA),
    ("msedge.exe", "Edge", 0x22D3EE),
    ("firefox.exe", "Firefox", 0xF97316),
    ("brave.exe", "Brave", 0xFB923C),
    ("opera.exe", "Opera", 0xF43F5E),
    ("opera_gx.exe", "Opera GX", 0xEC4899),
    ("arc.exe", "Arc", 0xF472B6),
    ("zen.exe", "Zen Browser", 0xC084FC),
    ("windowsterminal.exe", "Terminal", 0x34D399),
    ("notion.exe", "Notion", 0xE2E8F0),
    ("obsidian.exe", "Obsidian", 0xA78BFA),
    ("telegram.exe", "Telegram", 0x38BDF8),
    ("whatsapp.exe", "WhatsApp", 0x22C55E),
    ("slack.exe", "Slack", 0xE879F9),
    ("ms-teams.exe", "Teams", 0x818CF8),
    ("teams.exe", "Teams", 0x818CF8),
    ("winword.exe", "Word", 0x3B82F6),
    ("excel.exe", "Excel", 0x22C55E),
    ("powerpnt.exe", "PowerPoint", 0xF97316),
];

const GAME_DIR_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\ubisoft\",
    r"\ea games\",
    r"\origin games\",
    r"\riot games\",
    r"\battle.net\",
];

/// Classifies a newly shown foreground process into a Full cinematic launch or quick Pulse.
pub fn classify_app_launch(exe_name: &str, full_path: &str) -> Option<AppLaunchSpec> {
    let exe_low = exe_name.trim().to_ascii_lowercase();
    if exe_low.is_empty() || IGNORED_EXES.contains(&exe_low.as_str()) {
        return None;
    }
    let path_low = full_path.to_ascii_lowercase();

    for &(k, name, sub, hex) in FULL_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: sub.into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Full,
                duration_sec: 2.4,
                icon: None,
            });
        }
    }

    for &(k, name, hex) in EMULATOR_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: "Iniciando emulador…".into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Full,
                duration_sec: 2.45,
                icon: None,
            });
        }
    }

    if GAME_DIR_MARKERS.iter().any(|m| path_low.contains(m))
        && !exe_low.contains("crash")
        && !exe_low.contains("unins")
        && !exe_low.contains("setup")
        && !exe_low.contains("launcher")
        && !exe_low.contains("helper")
    {
        let stem = exe_name
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .replace(['_', '-'], " ");
        let display = if stem.is_empty() { "Juego".into() } else { stem };
        return Some(AppLaunchSpec {
            display_name: display,
            subtitle: "Iniciando juego…".into(),
            accent: ColorRgba::from_hex(0x818CF8, 1.0),
            kind: AppLaunchKind::Full,
            duration_sec: 2.5,
            icon: None,
        });
    }

    for &(k, name, hex) in PULSE_APPS {
        if exe_low == k {
            return Some(AppLaunchSpec {
                display_name: name.into(),
                subtitle: "Abriendo…".into(),
                accent: ColorRgba::from_hex(hex, 1.0),
                kind: AppLaunchKind::Pulse,
                duration_sec: 1.3,
                icon: None,
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_full_pulse_games_and_ignores_system() {
        let vs = classify_app_launch("Code.exe", r"C:\Users\me\Code.exe").expect("vscode");
        assert_eq!(vs.kind, AppLaunchKind::Full);
        assert_eq!(vs.display_name, "VS Code");

        let game = classify_app_launch(
            "Hades2.exe",
            r"C:\Program Files (x86)\Steam\steamapps\common\Hades II\Hades2.exe",
        )
        .expect("steam game");
        assert_eq!(game.kind, AppLaunchKind::Full);
        assert_eq!(game.subtitle, "Iniciando juego…");

        let ch = classify_app_launch("chrome.exe", r"C:\Program Files\Google\Chrome\chrome.exe")
            .expect("chrome");
        assert_eq!(ch.kind, AppLaunchKind::Pulse);

        assert!(classify_app_launch("ailand.exe", r"C:\ailand.exe").is_none());
        assert!(classify_app_launch("SearchHost.exe", r"C:\Windows\SearchHost.exe").is_none());
    }

    #[test]
    fn four_phase_launch_curve_spins_expands_holds_and_returns() {
        let start = RectF::new(200.0, 24.0, 152.0, 34.0);
        let f_spin = compute_app_launch_frame(0.18, AppLaunchKind::Full, start, start);
        assert_eq!(f_spin.stage, AppLaunchStage::Spin);
        assert!(f_spin.logo_angle_deg > 90.0 && f_spin.logo_angle_deg < 350.0);
        assert!((f_spin.rect.w - APP_LAUNCH_BADGE_SIZE).abs() < 2.0);

        let f_exp = compute_app_launch_frame(0.45, AppLaunchKind::Full, start, start);
        assert_eq!(f_exp.stage, AppLaunchStage::Expand);
        assert!(f_exp.rect.w > APP_LAUNCH_BADGE_SIZE + 80.0);

        let f_hold = compute_app_launch_frame(0.65, AppLaunchKind::Full, start, start);
        assert_eq!(f_hold.stage, AppLaunchStage::Hold);
        assert!((f_hold.rect.w - APP_LAUNCH_FULL_W).abs() < 1.0);
        assert_eq!(f_hold.text_alpha, 1.0);

        let f_out = compute_app_launch_frame(0.95, AppLaunchKind::Full, start, start);
        assert_eq!(f_out.stage, AppLaunchStage::SmoothOut);
        assert!(f_out.rect.w < APP_LAUNCH_FULL_W);
    }
}
