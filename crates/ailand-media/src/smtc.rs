//! Event-driven WinRT SMTC listener + WIC 64x64 PBGRA artwork decoder.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ailand_core::{
    build_aura_wash, extract_aura_palette, extract_dominant_color, parse_lrc, MediaArtwork,
    MediaCommand, MediaSnapshot,
};
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as SmtcSession,
    GlobalSystemMediaTransportControlsSessionManager as SmtcManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::lyrics::spawn_lyrics_lookup;

const ARTWORK_DIM: u32 = 64;
static ARTWORK_SEQ: AtomicU64 = AtomicU64::new(1);

pub enum SmtcMsg {
    Refresh,
    Command(MediaCommand),
    LyricsReady { track_key: String, lrc: String },
    Shutdown,
}

pub struct SmtcWorker {
    tx: Sender<SmtcMsg>,
    thread: Option<JoinHandle<()>>,
}

impl SmtcWorker {
    pub fn start(
        hwnd_raw: isize,
        notify_msg: u32,
        shared_snap: Arc<Mutex<MediaSnapshot>>,
        on_playing_changed: impl Fn(bool) + Send + Sync + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let tx_clone = tx.clone();
        let playing_cb = Arc::new(on_playing_changed);
        let thread = thread::Builder::new()
            .name("ailand-smtc".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                run_smtc_loop(hwnd_raw, notify_msg, shared_snap, rx, tx_clone, playing_cb);
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok();
        Self { tx, thread }
    }

    pub fn send_command(&self, cmd: MediaCommand) {
        let _ = self.tx.send(SmtcMsg::Command(cmd));
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(SmtcMsg::Shutdown);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for SmtcWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct SessionHooks {
    session: SmtcSession,
    tok_props: i64,
    tok_play: i64,
    tok_time: i64,
}

impl SessionHooks {
    fn attach(session: SmtcSession, tx: &Sender<SmtcMsg>) -> Self {
        let t1 = tx.clone();
        let tok_props = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t1.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        let t2 = tx.clone();
        let tok_play = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t2.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        let t3 = tx.clone();
        let tok_time = session
            .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t3.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        Self {
            session,
            tok_props,
            tok_play,
            tok_time,
        }
    }

    fn detach(self) {
        if self.tok_props != 0 {
            let _ = self.session.RemoveMediaPropertiesChanged(self.tok_props);
        }
        if self.tok_play != 0 {
            let _ = self.session.RemovePlaybackInfoChanged(self.tok_play);
        }
        if self.tok_time != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.tok_time);
        }
    }
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
        }
    }
}

fn run_smtc_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    shared_snap: Arc<Mutex<MediaSnapshot>>,
    rx: Receiver<SmtcMsg>,
    tx: Sender<SmtcMsg>,
    on_playing: Arc<dyn Fn(bool) + Send + Sync>,
) {
    let Ok(op) = SmtcManager::RequestAsync() else {
        return;
    };
    let Ok(manager) = op.join() else {
        return;
    };

    let tx_cur = tx.clone();
    let tok_cur = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_cur.send(SmtcMsg::Refresh);
            Ok(())
        }))
        .unwrap_or(0);

    let mut hooks: Option<SessionHooks> = None;
    let mut last_track_key = String::new();
    let mut last_artwork: Option<MediaArtwork> = None;
    let mut last_aura = None;
    let mut last_palette = None;
    let mut last_wash: Option<MediaArtwork> = None;
    let mut last_lyrics_key = String::new();
    let mut last_playing = false;

    let mut refresh = |hooks: &mut Option<SessionHooks>| {
        let session = manager.GetCurrentSession().ok();
        let need_rehook = match (&*hooks, &session) {
            (None, Some(_)) | (Some(_), None) => true,
            (Some(old), Some(new)) => {
                old.session.SourceAppUserModelId().ok() != new.SourceAppUserModelId().ok()
            }
            (None, None) => false,
        };
        if need_rehook {
            if let Some(old) = hooks.take() {
                old.detach();
            }
            if let Some(s) = session.clone() {
                *hooks = Some(SessionHooks::attach(s, &tx));
            }
        }

        let Some(sess) = session else {
            last_track_key.clear();
            last_artwork = None;
            last_aura = None;
            last_palette = None;
            last_wash = None;
            if last_playing {
                last_playing = false;
                on_playing(false);
            }
            if let Ok(mut g) = shared_snap.lock() {
                *g = MediaSnapshot::default();
            }
            post_notify(hwnd_raw, notify_msg);
            return;
        };

        let is_playing = sess
            .GetPlaybackInfo()
            .and_then(|p| p.PlaybackStatus())
            .map(|st| st == PlaybackStatus::Playing)
            .unwrap_or(false);

        let (position_ms, duration_ms) = sess
            .GetTimelineProperties()
            .map(|tl| {
                let pos = tl.Position().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                let end = tl.EndTime().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                (pos, end)
            })
            .unwrap_or((0, 0));

        let (title, artist, album, thumb) = sess
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.join().ok())
            .map(|p| {
                (
                    p.Title().map(|s| s.to_string()).unwrap_or_default(),
                    p.Artist().map(|s| s.to_string()).unwrap_or_default(),
                    p.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
                    p.Thumbnail().ok(),
                )
            })
            .unwrap_or_default();

        let source_app_id = sess
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();

        let has_media = !title.trim().is_empty();
        let mut snap = MediaSnapshot {
            has_media,
            is_playing: has_media && is_playing,
            title,
            artist,
            album,
            source_app_id,
            position_ms,
            duration_ms,
            ..Default::default()
        };

        let new_key = snap.track_key();
        let track_changed = new_key != last_track_key;
        if track_changed || last_artwork.is_none() {
            if let Some(t_ref) = thumb {
                if let Some(art) = decode_thumbnail_wic(&t_ref) {
                    last_aura = extract_dominant_color(&art.pbgra);
                    last_palette = extract_aura_palette(&art.pbgra);
                    last_wash = build_aura_wash(&art.pbgra, art.width, art.height, art.id);
                    last_artwork = Some(art);
                } else if track_changed {
                    last_artwork = None;
                    last_aura = None;
                    last_palette = None;
                    last_wash = None;
                }
            } else if track_changed {
                last_artwork = None;
                last_aura = None;
                last_palette = None;
                last_wash = None;
            }
        }
        snap.artwork = last_artwork.clone();
        snap.aura_color = last_aura;
        snap.aura_palette = last_palette;
        snap.aura_wash = last_wash.clone();

        if track_changed {
            last_track_key = new_key.clone();
            if has_media && new_key != last_lyrics_key {
                last_lyrics_key = new_key.clone();
                let tx_lyr = tx.clone();
                let key_for_cb = new_key.clone();
                let t_copy = snap.title.clone();
                let a_copy = snap.artist.clone();
                spawn_lyrics_lookup(key_for_cb, t_copy, a_copy, move |k, lrc| {
                    let _ = tx_lyr.send(SmtcMsg::LyricsReady { track_key: k, lrc });
                });
            }
        }

        if let Ok(mut g) = shared_snap.lock() {
            if g.lyrics_track_key == snap.track_key() && !g.lyrics.is_empty() {
                snap.lyrics = g.lyrics.clone();
                snap.lyrics_track_key = g.lyrics_track_key.clone();
            }
            *g = snap;
        }

        let now_playing = has_media && is_playing;
        if now_playing != last_playing {
            last_playing = now_playing;
            on_playing(now_playing);
        }
        post_notify(hwnd_raw, notify_msg);
    };

    // Initial query on startup
    refresh(&mut hooks);

    while let Ok(msg) = rx.recv() {
        match msg {
            SmtcMsg::Refresh => refresh(&mut hooks),
            SmtcMsg::Command(cmd) => {
                if let Some(ref h) = hooks {
                    match cmd {
                        MediaCommand::TogglePlayPause => {
                            let _ = h.session.TryTogglePlayPauseAsync();
                        }
                        MediaCommand::NextTrack => {
                            let _ = h.session.TrySkipNextAsync();
                        }
                        MediaCommand::PrevTrack => {
                            let _ = h.session.TrySkipPreviousAsync();
                        }
                        MediaCommand::Seek(pos_ms) => {
                            let ticks = (pos_ms as i64).saturating_mul(10_000);
                            let _ = h.session.TryChangePlaybackPositionAsync(ticks);
                            let _ = tx.send(SmtcMsg::Refresh);
                        }
                        MediaCommand::FocusApp => {
                            if let Ok(aumid) = h.session.SourceAppUserModelId() {
                                focus_media_app_window(&aumid.to_string());
                            }
                        }
                    }
                }
            }
            SmtcMsg::LyricsReady { track_key, lrc } => {
                let parsed = if lrc.trim().is_empty() {
                    Vec::new()
                } else {
                    parse_lrc(&lrc)
                };
                if let Ok(mut g) = shared_snap.lock() {
                    if g.track_key() == track_key {
                        g.lyrics = parsed;
                        g.lyrics_track_key = track_key;
                    }
                }
                post_notify(hwnd_raw, notify_msg);
            }
            SmtcMsg::Shutdown => break,
        }
    }

    if let Some(old) = hooks.take() {
        old.detach();
    }
    if tok_cur != 0 {
        let _ = manager.RemoveCurrentSessionChanged(tok_cur);
    }
}

fn decode_thumbnail_wic(
    thumb: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<MediaArtwork> {
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let len = size as u32;
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(len).ok()?.join().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wic_stream = factory.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(
                &frame,
                ARTWORK_DIM,
                ARTWORK_DIM,
                WICBitmapInterpolationModeFant,
            )
            .ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        let scaler_src = scaler.cast::<windows::Win32::Graphics::Imaging::IWICBitmapSource>().ok()?;
        converter
            .Initialize(
                &scaler_src,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stride = ARTWORK_DIM * 4;
        let mut pbgra = vec![0u8; (stride * ARTWORK_DIM) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pbgra)
            .ok()?;
        Some(MediaArtwork {
            id: ARTWORK_SEQ.fetch_add(1, Ordering::Relaxed),
            width: ARTWORK_DIM,
            height: ARTWORK_DIM,
            pbgra,
        })
    }
}

fn focus_media_app_window(aumid: &str) {
    use windows::Win32::Foundation::{LPARAM, TRUE};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
        ShowWindow, SW_RESTORE,
    };
    use windows_core::BOOL;

    let low = aumid.to_ascii_lowercase();
    let needle = if low.contains("spotify") {
        "spotify"
    } else if low.contains("chrome") {
        "chrome"
    } else if low.contains("edge") || low.contains("msedge") {
        "msedge"
    } else if low.contains("firefox") {
        "firefox"
    } else if low.contains("brave") {
        "brave"
    } else if low.contains("apple") || low.contains("itunes") {
        "applemusic"
    } else if low.contains("vlc") {
        "vlc"
    } else if let Some(stem) = low.split('!').next().and_then(|s| s.rsplit('\\').next()) {
        stem.trim_end_matches(".exe")
    } else {
        return;
    };

    struct Ctx<'a> {
        needle: &'a str,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx<'_>) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return TRUE;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return TRUE;
        }
        if let Ok(proc_h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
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
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(proc_h) };
            if ok.is_ok() && len > 0 {
                let path = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
                if path.contains(ctx.needle) {
                    ctx.found = Some(hwnd);
                    return BOOL(0);
                }
            }
        }
        TRUE
    }

    let mut ctx = Ctx {
        needle,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut Ctx<'_>) as isize));
        if let Some(hwnd) = ctx.found {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}
