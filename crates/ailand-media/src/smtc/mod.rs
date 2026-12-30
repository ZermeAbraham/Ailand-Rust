//! Event-driven WinRT SMTC listener + crisp 256×256 center-cropped WIC artwork decoder.

mod artwork;
mod focus;
mod session;

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ailand_core::{
    build_aura_wash, extract_aura_palette, extract_dominant_color, parse_lrc, MediaArtwork,
    MediaCommand, MediaSnapshot,
};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as SmtcManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::lyrics::spawn_lyrics_lookup;
use artwork::ArtworkDecoder;
pub use focus::focus_media_app_window;
use session::SessionHooks;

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

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                msg,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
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
    let Ok(op) = SmtcManager::RequestAsync() else { return };
    let Ok(manager) = op.join() else { return };

    let tx_cur = tx.clone();
    let tok_cur = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_cur.send(SmtcMsg::Refresh);
            Ok(())
        }))
        .unwrap_or(0);

    let mut hooks: Option<SessionHooks> = None;
    let mut decoder = ArtworkDecoder::new();
    let mut pinned_session_idx: Option<usize> = None;
    let mut last_track_key = String::new();
    let mut last_track_change_at = std::time::Instant::now();
    let mut last_thumb_hash: u64 = 0;
    let mut last_artwork: Option<MediaArtwork> = None;
    let mut last_aura = None;
    let mut last_palette = None;
    let mut last_wash: Option<MediaArtwork> = None;
    let mut last_lyrics_key = String::new();
    let mut last_playing = false;

    let mut refresh = |hooks: &mut Option<SessionHooks>, pinned: &mut Option<usize>| {
        let sessions = manager.GetSessions().ok();
        let session_count = sessions
            .as_ref()
            .and_then(|v| v.Size().ok())
            .unwrap_or(0) as usize;
        let (session, active_session_idx) = if let (Some(idx), Some(list)) = (*pinned, sessions.as_ref()) {
            if session_count > 0 {
                let wrapped = idx % session_count;
                *pinned = Some(wrapped);
                (list.GetAt(wrapped as u32).ok(), wrapped)
            } else {
                *pinned = None;
                (None, 0)
            }
        } else {
            let cur = manager.GetCurrentSession().ok();
            let cur_id = cur.as_ref().and_then(|s| s.SourceAppUserModelId().ok());
            let mut idx = 0usize;
            if let (Some(list), Some(cid)) = (sessions.as_ref(), cur_id.as_ref()) {
                for i in 0..session_count {
                    if let Ok(item) = list.GetAt(i as u32) {
                        if item.SourceAppUserModelId().ok().as_ref() == Some(cid) {
                            idx = i;
                            break;
                        }
                    }
                }
            }
            (cur, idx)
        };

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
            decoder.release();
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
                let raw_pos = tl.Position().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                let end = tl.EndTime().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                let mut pos = raw_pos;
                if is_playing {
                    if let Ok(updated) = tl.LastUpdatedTime() {
                        let now_100ns = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| (d.as_nanos() / 100) as i64 + 116_444_736_000_000_000)
                            .unwrap_or(0);
                        let delta_100ns = now_100ns.saturating_sub(updated.UniversalTime);
                        if delta_100ns > 0 && delta_100ns < 3_600 * 10_000_000 {
                            pos = raw_pos.saturating_add((delta_100ns / 10_000) as u64);
                            if end > 0 { pos = pos.min(end); }
                        }
                    }
                }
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

        let source_app_id = sess.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default();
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
            session_count,
            active_session_idx,
            ..Default::default()
        };

        let new_key = snap.track_key();
        let track_changed = new_key != last_track_key;
        if track_changed {
            last_track_change_at = std::time::Instant::now();
        }
        let retry_late_art = last_track_change_at.elapsed() < std::time::Duration::from_secs(5);
        if track_changed || last_artwork.is_none() || retry_late_art {
            if let Some(t_ref) = thumb {
                if let Some(art) = decoder.decode(&t_ref) {
                    let mut h: u64 = 0xcbf29ce484222325 ^ (art.pbgra.len() as u64);
                    for &b in art.pbgra.iter().step_by(97) {
                        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
                    }
                    if track_changed || last_artwork.is_none() || h != last_thumb_hash {
                        last_thumb_hash = h;
                        last_aura = extract_dominant_color(&art.pbgra);
                        last_palette = extract_aura_palette(&art.pbgra);
                        last_wash = build_aura_wash(&art.pbgra, art.width, art.height, art.id);
                        last_artwork = Some(art);
                    }
                } else if track_changed {
                    last_thumb_hash = 0;
                    last_artwork = None;
                    last_aura = None;
                    last_palette = None;
                    last_wash = None;
                }
            } else if track_changed {
                last_thumb_hash = 0;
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
                spawn_lyrics_lookup(
                    key_for_cb,
                    snap.title.clone(),
                    snap.artist.clone(),
                    snap.duration_ms / 1000,
                    move |k, lrc| {
                        let _ = tx_lyr.send(SmtcMsg::LyricsReady { track_key: k, lrc });
                    },
                );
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

    refresh(&mut hooks, &mut pinned_session_idx);

    while let Ok(msg) = rx.recv() {
        match msg {
            SmtcMsg::Refresh => refresh(&mut hooks, &mut pinned_session_idx),
            SmtcMsg::Command(cmd) => {
                if matches!(cmd, MediaCommand::NextSession) {
                    let count = manager
                        .GetSessions()
                        .ok()
                        .and_then(|v| v.Size().ok())
                        .unwrap_or(0) as usize;
                    if count > 1 {
                        let next = match pinned_session_idx {
                            Some(cur) => (cur + 1) % count,
                            None => 1 % count,
                        };
                        pinned_session_idx = Some(next);
                        refresh(&mut hooks, &mut pinned_session_idx);
                    }
                    continue;
                }
                if let Some(ref h) = hooks {
                    match cmd {
                        MediaCommand::TogglePlayPause => { let _ = h.session.TryTogglePlayPauseAsync(); }
                        MediaCommand::NextTrack => { let _ = h.session.TrySkipNextAsync(); }
                        MediaCommand::PrevTrack => { let _ = h.session.TrySkipPreviousAsync(); }
                        MediaCommand::Seek(pos_ms) => {
                            let _ = h.session.TryChangePlaybackPositionAsync((pos_ms as i64).saturating_mul(10_000));
                            let _ = tx.send(SmtcMsg::Refresh);
                        }
                        MediaCommand::FocusApp => {
                            if let Ok(aumid) = h.session.SourceAppUserModelId() {
                                let (t, a) = shared_snap
                                    .lock()
                                    .map(|g| (g.title.clone(), g.artist.clone()))
                                    .unwrap_or_default();
                                focus_media_app_window(&aumid.to_string(), &t, &a);
                            }
                        }
                        MediaCommand::NextSession => {}
                    }
                }
            }
            SmtcMsg::LyricsReady { track_key, lrc } => {
                let parsed = if lrc.trim().is_empty() { Vec::new() } else { parse_lrc(&lrc) };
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

    if let Some(old) = hooks.take() { old.detach(); }
    if tok_cur != 0 { let _ = manager.RemoveCurrentSessionChanged(tok_cur); }
}
