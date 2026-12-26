//! Native event-driven media facade combining SMTC, WIC artwork, WASAPI loopback, and LRCLIB.

mod audio;
mod lyrics;
mod smtc;

use std::sync::{Arc, Mutex};

use ailand_core::{MediaCommand, MediaSnapshot};
use audio::AudioVisualizer;
use smtc::SmtcWorker;

/// Manages SMTC metadata, artwork decoding, WASAPI audio bars, and cached synced lyrics.
pub struct MediaService {
    snapshot: Arc<Mutex<MediaSnapshot>>,
    visualizer: Arc<Mutex<AudioVisualizer>>,
    smtc: SmtcWorker,
}

impl MediaService {
    /// Starts the event-driven SMTC thread; WASAPI and WinHTTP stay unloaded until needed.
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Self {
        let snapshot = Arc::new(Mutex::new(MediaSnapshot::default()));
        let visualizer = Arc::new(Mutex::new(AudioVisualizer::new()));
        let vis_cb = Arc::clone(&visualizer);
        let smtc = SmtcWorker::start(hwnd_raw, notify_msg, Arc::clone(&snapshot), move |playing| {
            if let Ok(mut v) = vis_cb.lock() {
                v.set_active(playing);
            }
        });
        Self {
            snapshot,
            visualizer,
            smtc,
        }
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        let mut snap = self
            .snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if snap.is_playing {
            snap.audio_bars = self.audio_bars();
        }
        snap
    }

    pub fn audio_bars(&self) -> [f32; 5] {
        self.visualizer
            .lock()
            .map(|v| v.read_bars())
            .unwrap_or([0.0; 5])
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
