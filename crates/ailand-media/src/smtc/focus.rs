//! Brings the active media player window (Win32, browser/PWA, tray-hidden, or UWP) to foreground.

use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, AO_NONE};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumChildWindows, EnumWindows, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SwitchToThisWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, SW_SHOW, WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AumidMatchSpec {
    pub needles: Vec<String>,
    pub is_browser_or_pwa: bool,
    pub allow_hidden_tray: bool,
    pub title_hints: Vec<&'static str>,
}

const KNOWN_FIREFOX_HASHES: &[&str] = &["308046b0af4a39cb", "e7cf176e110c211b"];
const BROWSER_NEEDLES: &[&str] = &[
    "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "zen", "arc",
];

fn is_hex_hash_16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn resolve_aumid_candidates(aumid: &str) -> AumidMatchSpec {
    let low = aumid.trim().to_ascii_lowercase();
    let mut needles: Vec<String> = Vec::new();
    let mut title_hints: Vec<&'static str> = Vec::new();
    let mut is_browser_or_pwa = false;
    let mut allow_hidden_tray = false;

    let is_yt = low.contains("ytmusic") || low.contains("youtubemusic") || low.contains("youtube");
    if is_yt {
        title_hints.push("youtube");
        title_hints.push("music");
        is_browser_or_pwa = true;
    }

    if low.contains("spotify") {
        needles.push("spotify".into());
        title_hints.push("spotify");
        allow_hidden_tray = true;
    } else if low.contains("firefox")
        || KNOWN_FIREFOX_HASHES.iter().any(|h| low.contains(h))
        || (!low.contains('.') && !low.contains('!') && is_hex_hash_16(&low))
    {
        needles.push("firefox".into());
        is_browser_or_pwa = true;
    } else if let Some(b) = BROWSER_NEEDLES.iter().copied().find(|b| {
        low.contains(b)
            || (*b == "chrome" && low.contains("_crx_"))
            || (*b == "msedge" && low.contains("edge"))
    }) {
        needles.push(b.into());
        is_browser_or_pwa = true;
    } else if low.contains("foobar") {
        needles.push("foobar".into());
        allow_hidden_tray = true;
    } else if low.contains("musicbee") {
        needles.push("musicbee".into());
        allow_hidden_tray = true;
    } else if low.contains("mpv") {
        needles.push("mpv".into());
    } else if low.contains("zunemusic") || low.contains("media.player") {
        needles.push("microsoft.media.player".into());
        needles.push("wmplayer".into());
    } else if low.contains("apple") || low.contains("itunes") {
        needles.push("applemusic".into());
        needles.push("itunes".into());
        allow_hidden_tray = true;
    } else if low.contains("tidal") {
        needles.push("tidal".into());
        allow_hidden_tray = true;
    } else if low.contains("vlc") {
        needles.push("vlc".into());
        allow_hidden_tray = true;
    } else if is_yt {
        for b in BROWSER_NEEDLES {
            needles.push((*b).into());
        }
    } else if let Some(stem) = low.split('!').next().and_then(|s| s.rsplit('\\').next()) {
        let clean = stem.trim_end_matches(".exe").trim();
        if !clean.is_empty() {
            needles.push(clean.to_string());
            allow_hidden_tray = true;
        }
    }

    AumidMatchSpec {
        needles,
        is_browser_or_pwa,
        allow_hidden_tray,
        title_hints,
    }
}

fn process_path_for_hwnd(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc_h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(proc_h) };
    (ok.is_ok() && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
}

fn window_title_low(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 || len > 512 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && cloaked != 0
}

pub(crate) fn exe_stem(path: &str) -> &str {
    let fname = path.rsplit(['\\', '/']).next().unwrap_or(path);
    fname.strip_suffix(".exe").unwrap_or(fname)
}

fn stem_matches_needle(stem: &str, needle: &str) -> bool {
    if matches!(needle, "arc" | "zen" | "mpv" | "vlc") {
        stem == needle
    } else {
        stem.contains(needle)
    }
}

fn is_browser_path(path: &str) -> bool {
    let stem = exe_stem(path);
    BROWSER_NEEDLES.iter().any(|b| stem_matches_needle(stem, b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CandidateScore {
    visible_tier: u8,
    title_matches_track: bool,
    title_hint_match: bool,
    has_title: bool,
    not_iconic: bool,
    area: i64,
}

fn score_candidate(
    spec: &AumidMatchSpec,
    title_low: &str,
    track_low: &str,
    artist_low: &str,
    is_visible: bool,
    is_iconic: bool,
    area: i64,
) -> CandidateScore {
    let visible_tier = if is_visible { 1 } else { 0 };
    let title_matches_track = (!track_low.is_empty() && track_low.len() >= 2 && title_low.contains(track_low))
        || (!artist_low.is_empty() && artist_low.len() >= 3 && title_low.contains(artist_low));
    let title_hint_match = spec.title_hints.iter().any(|h| title_low.contains(h));
    CandidateScore {
        visible_tier,
        title_matches_track,
        title_hint_match,
        has_title: !title_low.is_empty(),
        not_iconic: !is_iconic,
        area,
    }
}

/// Brings the matching media app window to the foreground. Call from the UI thread after a click.
pub fn focus_media_app_window(aumid: &str, media_title: &str, media_artist: &str) -> bool {
    let spec = resolve_aumid_candidates(aumid);
    let track_low = media_title.trim().to_ascii_lowercase();
    let artist_low = media_artist.trim().to_ascii_lowercase();

    struct Ctx<'a> {
        spec: &'a AumidMatchSpec,
        track_low: &'a str,
        artist_low: &'a str,
        best: Option<(HWND, bool, CandidateScore)>, // (hwnd, was_hidden, score)
    }

    struct ChildCtx<'a> {
        needles: &'a [String],
        found: bool,
    }

    unsafe extern "system" fn child_proc(child: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut ChildCtx<'_>) };
        if let Some(path) = process_path_for_hwnd(child) {
            let stem = exe_stem(&path);
            if ctx.needles.iter().any(|n| stem_matches_needle(stem, n.as_str())) {
                ctx.found = true;
                return BOOL(0);
            }
        }
        TRUE
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx<'_>) };
        let is_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let is_iconic = unsafe { IsIconic(hwnd) }.as_bool();
        if is_visible && !is_iconic && is_cloaked(hwnd) {
            return TRUE;
        }
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return TRUE;
        }
        if !is_visible && !is_iconic {
            if !ctx.spec.allow_hidden_tray {
                return TRUE;
            }
            if unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.0.is_null()) {
                return TRUE;
            }
        }
        let mut rc = RECT::default();
        let area = if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
            let w = (rc.right - rc.left) as i64;
            let h = (rc.bottom - rc.top) as i64;
            if is_visible && !is_iconic && (w < 120 || h < 80) {
                return TRUE;
            }
            (w.max(0)) * (h.max(0))
        } else {
            0
        };
        let Some(path) = process_path_for_hwnd(hwnd) else {
            return TRUE;
        };
        let title = window_title_low(hwnd);
        if !is_visible && !is_iconic && title.is_empty() {
            return TRUE;
        }
        let stem = exe_stem(&path);
        let mut matched = ctx.spec.needles.iter().any(|n| stem_matches_needle(stem, n.as_str()));
        if !matched && ctx.spec.is_browser_or_pwa && is_browser_path(&path) {
            let track_hit = !ctx.track_low.is_empty() && title.contains(ctx.track_low);
            let hint_hit = ctx.spec.title_hints.iter().any(|h| title.contains(h));
            if track_hit || hint_hit {
                matched = true;
            }
        }
        if !matched && path.ends_with("applicationframehost.exe") {
            let mut cctx = ChildCtx { needles: &ctx.spec.needles, found: false };
            let _ = unsafe {
                EnumChildWindows(
                    Some(hwnd),
                    Some(child_proc),
                    LPARAM((&mut cctx as *mut ChildCtx<'_>) as isize),
                )
            };
            matched = cctx.found;
        }
        if matched {
            let score = score_candidate(
                ctx.spec,
                &title,
                ctx.track_low,
                ctx.artist_low,
                is_visible,
                is_iconic,
                area,
            );
            let better = match ctx.best {
                None => true,
                Some((_, _, best_score)) => score > best_score,
            };
            if better {
                ctx.best = Some((hwnd, !is_visible && !is_iconic, score));
            }
        }
        TRUE
    }

    if !spec.needles.is_empty() || spec.is_browser_or_pwa {
        let mut ctx = Ctx { spec: &spec, track_low: &track_low, artist_low: &artist_low, best: None };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut Ctx<'_>) as isize));
            if let Some((hwnd, was_hidden, _)) = ctx.best {
                activate_hwnd_reliably(hwnd, was_hidden);
                return true;
            }
        }
    }

    // Fallback for UWP / packaged Shell AUMIDs via COM IApplicationActivationManager (no explorer.exe spawn).
    if aumid.contains('!') {
        let app_id = HSTRING::from(aumid.trim());
        unsafe {
            let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(
                &ApplicationActivationManager,
                None,
                CLSCTX_LOCAL_SERVER,
            ) else {
                return false;
            };
            return mgr
                .ActivateApplication(PCWSTR(app_id.as_ptr()), PCWSTR::null(), AO_NONE)
                .is_ok();
        }
    }
    false
}

unsafe fn activate_hwnd_reliably(hwnd: HWND, was_hidden: bool) {
    unsafe {
        let mut tgt_pid = 0u32;
        let tgt_tid = GetWindowThreadProcessId(hwnd, Some(&mut tgt_pid));
        if tgt_pid != 0 {
            let _ = AllowSetForegroundWindow(tgt_pid);
        }
        if was_hidden {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = GetWindowThreadProcessId(fg, None);
        let attach_fg = fg_tid != 0 && fg_tid != cur_tid;
        let attach_tgt = tgt_tid != 0 && tgt_tid != cur_tid && tgt_tid != fg_tid;
        if attach_fg { let _ = AttachThreadInput(cur_tid, fg_tid, true); }
        if attach_tgt { let _ = AttachThreadInput(cur_tid, tgt_tid, true); }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            SwitchToThisWindow(hwnd, true);
        }
        if attach_tgt { let _ = AttachThreadInput(cur_tid, tgt_tid, false); }
        if attach_fg { let _ = AttachThreadInput(cur_tid, fg_tid, false); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_firefox_hash_pwas_and_players() {
        let ff = resolve_aumid_candidates("308046b0af4a39cb");
        assert!(ff.needles.contains(&"firefox".to_string()));
        assert!(ff.is_browser_or_pwa);

        let ff2 = resolve_aumid_candidates("a1b2c3d4e5f60718");
        assert!(ff2.needles.contains(&"firefox".to_string()));

        let sp = resolve_aumid_candidates("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
        assert!(sp.needles.contains(&"spotify".to_string()));
        assert!(sp.allow_hidden_tray);

        let pwa = resolve_aumid_candidates("Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod");
        assert!(pwa.needles.contains(&"chrome".to_string()));
        assert!(pwa.is_browser_or_pwa);

        let yt = resolve_aumid_candidates("MSEdge.YouTubeMusic");
        assert!(yt.is_browser_or_pwa);
        assert!(yt.title_hints.contains(&"youtube"));

        let s_track = score_candidate(&ff, "all i need - radiohead - youtube music", "all i need", "radiohead", true, false, 500_000);
        let s_other = score_candidate(&ff, "inbox - firefox", "all i need", "radiohead", true, false, 900_000);
        let s_hidden = score_candidate(&sp, "spotify", "all i need", "radiohead", false, false, 0);
        let s_min = score_candidate(&sp, "spotify", "all i need", "radiohead", true, true, 0);
        assert!(s_track > s_other);
        assert!(s_min > s_hidden);
    }

    #[test]
    fn exe_stem_matching_avoids_username_and_folder_false_positives() {
        assert!(!is_browser_path(r"c:\users\marcus\app.exe"));
        assert!(!is_browser_path(r"c:\program files\zenith\editor.exe"));
        assert!(is_browser_path(r"c:\users\marcus\appdata\local\arc\arc.exe"));
        assert!(is_browser_path(r"c:\program files\zen browser\zen.exe"));
        assert!(!stem_matches_needle(exe_stem(r"c:\tools\search.exe"), "arc"));
    }
}
