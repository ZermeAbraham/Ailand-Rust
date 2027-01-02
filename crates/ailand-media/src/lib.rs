//! Native event-driven media facade combining SMTC, WIC artwork, WASAPI loopback, and LRCLIB.

mod audio;
mod lyrics;
mod lyrics_http;
mod lyrics_word_fetch;
mod smtc;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use ailand_core::{MediaCommand, MediaSnapshot};
use audio::AudioVisualizer;
pub use smtc::focus_media_app_window;
use smtc::SmtcWorker;

/// Manages SMTC metadata, artwork decoding, lock-free WASAPI audio bars, and cached synced lyrics.
pub struct MediaService {
    snapshot: Arc<Mutex<MediaSnapshot>>,
    visualizer: Arc<Mutex<AudioVisualizer>>,
    bars: Arc<[AtomicU32; 5]>,
    vis_enabled: Arc<AtomicBool>,
    smtc: SmtcWorker,
}

impl MediaService {
    /// Starts the event-driven SMTC thread; WASAPI and WinHTTP stay unloaded until needed.
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Self {
        let snapshot = Arc::new(Mutex::new(MediaSnapshot::default()));
        let vis = AudioVisualizer::new();
        let bars = vis.bars_handle();
        let visualizer = Arc::new(Mutex::new(vis));
        let vis_enabled = Arc::new(AtomicBool::new(true));
        let vis_cb = Arc::clone(&visualizer);
        let en_cb = Arc::clone(&vis_enabled);
        let smtc = SmtcWorker::start(hwnd_raw, notify_msg, Arc::clone(&snapshot), move |playing| {
            let active = playing && en_cb.load(Ordering::Acquire);
            if let Ok(mut v) = vis_cb.lock() {
                v.set_active(active);
            }
        });
        Self {
            snapshot,
            visualizer,
            bars,
            vis_enabled,
            smtc,
        }
    }

    /// Enables or stops the WASAPI loopback thread immediately to save RAM/CPU.
    pub fn set_visualizer_enabled(&self, enabled: bool) {
        self.vis_enabled.store(enabled, Ordering::Release);
        let playing = self
            .snapshot
            .lock()
            .is_ok_and(|s| s.has_media && s.is_playing);
        if let Ok(mut v) = self.visualizer.lock() {
            v.set_active(enabled && playing);
        }
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        let mut snap = self
            .snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if snap.is_playing && self.vis_enabled.load(Ordering::Acquire) {
            snap.audio_bars = self.audio_bars();
        }
        snap
    }

    /// Lock-free read of the 5 smoothed FFT audio bars.
    pub fn audio_bars(&self) -> [f32; 5] {
        if !self.vis_enabled.load(Ordering::Acquire) {
            return [0.0; 5];
        }
        [
            f32::from_bits(self.bars[0].load(Ordering::Acquire)),
            f32::from_bits(self.bars[1].load(Ordering::Acquire)),
            f32::from_bits(self.bars[2].load(Ordering::Acquire)),
            f32::from_bits(self.bars[3].load(Ordering::Acquire)),
            f32::from_bits(self.bars[4].load(Ordering::Acquire)),
        ]
    }

    pub fn send_command(&self, cmd: MediaCommand) {
        self.smtc.send_command(cmd);
    }
}

impl Drop for MediaService {
    fn drop(&mut self) {
        self.smtc.shutdown();
        if let Ok(mut v) = self.visualizer.lock() {
            v.stop();
        }
    }
}
