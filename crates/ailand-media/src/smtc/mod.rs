//! Event-driven WinRT SMTC listener + crisp 256×256 center-cropped WIC artwork decoder.

mod artwork;
mod focus;
mod session;
mod worker;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::lyrics::{clear_miss_cache_entry, spawn_lyrics_lookup};
use artwork::ArtworkDecoder;
pub use focus::focus_media_app_window;
use session::{await_async_op, same_com_object, SessionHooks};
pub use worker::SmtcWorker;

const LATE_ART_MAX_ATTEMPTS: u8 = 2;
const LATE_ART_MIN_GAP: Duration = Duration::from_millis(800);
const LATE_ART_WINDOW: Duration = Duration::from_secs(5);

pub enum SmtcMsg {
    Refresh,
    Command(MediaCommand),
    LyricsReady { track_key: String, lrc: String },
    Shutdown,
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

/// Pure decision helper preventing stale SMTC timelines (inherited on track change or
/// unchanged across pause/resume) from corrupting the monotonic clock or lyrics duration filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TimelineDecision {
    position_ms: u64,
    duration_ms: u64,
    advance_seq: bool,
    new_sig: Option<(u64, u64, i64)>,
}

fn resolve_timeline_update(
    track_changed: bool,
    is_playing: bool,
    tl_sig: (u64, u64, i64),
    last_tl_sig: Option<(u64, u64, i64)>,
    now_100ns: i64,
) -> TimelineDecision {
    let (raw_pos_ms, end_ms, updated_100ns) = tl_sig;
    if track_changed && last_tl_sig == Some(tl_sig) {
        // Track switched before SMTC emitted the new track's timeline — start cleanly at 0/unknown.
        return TimelineDecision {
            position_ms: 0,
            duration_ms: 0,
            advance_seq: true,
            new_sig: last_tl_sig,
        };
    }
    if !track_changed && last_tl_sig == Some(tl_sig) {
        // Pause/resume or late artwork without a fresh timeline update: keep timeline_seq unchanged
        // and DO NOT extrapolate `now - stale_LastUpdatedTime`.
        return TimelineDecision {
            position_ms: raw_pos_ms,
            duration_ms: end_ms,
            advance_seq: false,
            new_sig: last_tl_sig,
        };
    }
    let mut pos = raw_pos_ms;
    if is_playing && updated_100ns > 0 {
        let delta_100ns = now_100ns.saturating_sub(updated_100ns);
        if delta_100ns > 0 && delta_100ns < 3_600 * 10_000_000 {
            pos = raw_pos_ms.saturating_add((delta_100ns / 10_000) as u64);
            if end_ms > 0 {
                pos = pos.min(end_ms);
            }
        }
    }
    TimelineDecision {
        position_ms: pos,
        duration_ms: end_ms,
        advance_seq: true,
        new_sig: Some(tl_sig),
    }
}

pub(super) fn run_smtc_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    shared_snap: Arc<Mutex<MediaSnapshot>>,
    rx: Receiver<SmtcMsg>,
    tx: Sender<SmtcMsg>,
    stop: Arc<AtomicBool>,
    on_playing: Arc<dyn Fn(bool) + Send + Sync>,
) {
    let Ok(op) = SmtcManager::RequestAsync() else { return };
    let Some(manager) = await_async_op(&op, 3_000, &stop) else { return };

    let tx_cur = tx.clone();
    let tok_cur = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_cur.send(SmtcMsg::Refresh);
            Ok(())
        }))
        .unwrap_or(0);
    let tx_sess = tx.clone();
    let tok_sessions = manager
        .SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_sess.send(SmtcMsg::Refresh);
            Ok(())
        }))
        .unwrap_or(0);

    let mut hooks: Option<SessionHooks> = None;
    let mut decoder = ArtworkDecoder::new();
    let mut pinned_session_idx: Option<usize> = None;
    let mut last_track_key = String::new();
    let mut last_track_change_at = Instant::now();
    let mut last_art_decode_at: Option<Instant> = None;
    let mut late_art_attempts: u8 = 0;
    let mut last_thumb_hash: u64 = 0;
    let mut last_artwork: Option<MediaArtwork> = None;
    let mut last_aura = None;
    let mut last_palette = None;
    let mut last_wash: Option<MediaArtwork> = None;
    let mut last_lyrics_key = String::new();
    let mut lyrics_fetched_with_zero_dur = false;
    let mut lyrics_retried_with_dur = false;
    let mut last_playing = false;
    let mut timeline_seq: u64 = 0;
    let mut last_tl_sig: Option<(u64, u64, i64)> = None;
    let latest_duration_ms = Arc::new(AtomicU64::new(0));

    let mut refresh = |hooks: &mut Option<SessionHooks>, pinned: &mut Option<usize>| {
        if stop.load(Ordering::Acquire) {
            return;
        }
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
            let mut idx = 0usize;
            if let (Some(list), Some(c)) = (sessions.as_ref(), cur.as_ref()) {
                for i in 0..session_count {
                    if let Ok(item) = list.GetAt(i as u32) {
                        if same_com_object(&item, c) {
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
            (Some(old), Some(new)) => !same_com_object(&old.session, new),
            (None, None) => false,
        };
        if need_rehook {
            *hooks = None;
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
            last_art_decode_at = None;
            late_art_attempts = 0;
            last_tl_sig = None;
            lyrics_fetched_with_zero_dur = false;
            lyrics_retried_with_dur = false;
            latest_duration_ms.store(0, Ordering::Release);
            timeline_seq = timeline_seq.wrapping_add(1).max(1);
            if last_playing {
                last_playing = false;
                on_playing(false);
            }
            if let Ok(mut g) = shared_snap.lock() {
                *g = MediaSnapshot { timeline_seq, ..Default::default() };
            }
            post_notify(hwnd_raw, notify_msg);
            return;
        };

        let pb_info = sess.GetPlaybackInfo().ok();
        let is_playing = pb_info
            .as_ref()
            .and_then(|p| p.PlaybackStatus().ok())
            .map(|st| st == PlaybackStatus::Playing)
            .unwrap_or(false);
        let playback_rate = pb_info
            .as_ref()
            .and_then(|p| p.PlaybackRate().ok())
            .and_then(|r| r.Value().ok())
            .unwrap_or(1.0);

        let (raw_pos_ms, end_ms, updated_100ns) = sess
            .GetTimelineProperties()
            .map(|tl| {
                let raw_pos = tl.Position().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                let end = tl.EndTime().map(|t| (t.Duration / 10_000).max(0) as u64).unwrap_or(0);
                let upd = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
                (raw_pos, end, upd)
            })
            .unwrap_or((0, 0, 0));

        let (title, artist, album, thumb) = sess
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| await_async_op(&op, 1_500, &stop))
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
        let prelim_key = if has_media {
            format!("{}|{}", artist.trim().to_lowercase(), title.trim().to_lowercase())
        } else {
            String::new()
        };
        let track_changed = prelim_key != last_track_key;
        let now_100ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_nanos() / 100) as i64 + 116_444_736_000_000_000)
            .unwrap_or(0);
        let tl_decision = resolve_timeline_update(
            track_changed,
            is_playing,
            (raw_pos_ms, end_ms, updated_100ns),
            last_tl_sig,
            now_100ns,
        );
        last_tl_sig = tl_decision.new_sig;
        if tl_decision.advance_seq {
            timeline_seq = timeline_seq.wrapping_add(1).max(1);
        }
        let position_ms = tl_decision.position_ms;
        let duration_ms = tl_decision.duration_ms;
        latest_duration_ms.store(duration_ms, Ordering::Release);
        let mut snap = MediaSnapshot {
            has_media,
            is_playing: has_media && is_playing,
            title,
            artist,
            album,
            source_app_id,
            position_ms,
            duration_ms,
            timeline_seq,
            playback_rate,
            session_count,
            active_session_idx,
            ..Default::default()
        };

        let new_key = snap.track_key();
        if track_changed {
            last_track_change_at = Instant::now();
            last_art_decode_at = None;
            late_art_attempts = 0;
        }
        let retry_late_art = !track_changed
            && last_track_change_at.elapsed() < LATE_ART_WINDOW
            && late_art_attempts < LATE_ART_MAX_ATTEMPTS
            && last_art_decode_at.is_none_or(|t| t.elapsed() >= LATE_ART_MIN_GAP);
        if track_changed || last_artwork.is_none() || retry_late_art {
            last_art_decode_at = Some(Instant::now());
            if retry_late_art {
                late_art_attempts = late_art_attempts.saturating_add(1);
            }
            if let Some(t_ref) = thumb {
                if let Some(art) = decoder.decode(&t_ref, &stop) {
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
                lyrics_fetched_with_zero_dur = duration_ms == 0;
                lyrics_retried_with_dur = false;
                let tx_lyr = tx.clone();
                let key_for_cb = new_key.clone();
                spawn_lyrics_lookup(
                    key_for_cb,
                    snap.title.clone(),
                    snap.artist.clone(),
                    snap.album.clone(),
                    snap.duration_ms / 1000,
                    Arc::clone(&latest_duration_ms),
                    move |k, lrc| {
                        let _ = tx_lyr.send(SmtcMsg::LyricsReady { track_key: k, lrc });
                    },
                );
            }
        } else if has_media
            && duration_ms > 0
            && lyrics_fetched_with_zero_dur
            && !lyrics_retried_with_dur
            && shared_snap.lock().is_ok_and(|g| g.track_key() == new_key && g.lyrics.is_empty())
        {
            lyrics_retried_with_dur = true;
            clear_miss_cache_entry(&new_key);
            let tx_lyr = tx.clone();
            let key_for_cb = new_key.clone();
            spawn_lyrics_lookup(
                key_for_cb,
                snap.title.clone(),
                snap.artist.clone(),
                snap.album.clone(),
                snap.duration_ms / 1000,
                Arc::clone(&latest_duration_ms),
                move |k, lrc| {
                    let _ = tx_lyr.send(SmtcMsg::LyricsReady { track_key: k, lrc });
                },
            );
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

    let mut pending: VecDeque<SmtcMsg> = VecDeque::new();
    while !stop.load(Ordering::Acquire) {
        let msg = if let Some(queued) = pending.pop_front() {
            queued
        } else {
            let Ok(m) = rx.recv() else { break };
            m
        };
        match msg {
            SmtcMsg::Refresh => {
                // Coalesce back-to-back Refresh notifications while preserving non-Refresh messages.
                while let Ok(extra) = rx.try_recv() {
                    if !matches!(extra, SmtcMsg::Refresh) {
                        pending.push_back(extra);
                    }
                }
                refresh(&mut hooks, &mut pinned_session_idx);
            }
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
                        // FocusApp runs strictly on the UI thread (see media_ctl.rs) for foreground rights.
                        MediaCommand::FocusApp | MediaCommand::NextSession => {}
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

    drop(hooks);
    if tok_cur != 0 { let _ = manager.RemoveCurrentSessionChanged(tok_cur); }
    if tok_sessions != 0 { let _ = manager.RemoveSessionsChanged(tok_sessions); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prevents_stale_timeline_carryover_and_pause_jump() {
        let stale_sig = (196_000, 196_000, 1_000_000);
        // Track changed while SMTC still reports previous song's timeline -> reset to 0/unknown.
        let d_change = resolve_timeline_update(true, true, stale_sig, Some(stale_sig), 500_000_000);
        assert_eq!(d_change.position_ms, 0);
        assert_eq!(d_change.duration_ms, 0);
        assert!(d_change.advance_seq);

        // Pause/resume without fresh timeline -> do NOT advance seq or extrapolate stale delta.
        let d_pause = resolve_timeline_update(false, true, stale_sig, Some(stale_sig), 500_000_000);
        assert!(!d_pause.advance_seq);
        assert_eq!(d_pause.position_ms, 196_000);

        // Fresh timeline -> advance seq and extrapolate normally.
        let fresh_sig = (10_000, 231_000, 1_000_000_000);
        let d_fresh = resolve_timeline_update(false, true, fresh_sig, Some(stale_sig), 1_030_000_000);
        assert!(d_fresh.advance_seq);
        assert_eq!(d_fresh.position_ms, 13_000);
        assert_eq!(d_fresh.duration_ms, 231_000);
    }
}
