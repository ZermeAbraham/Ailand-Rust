//! Monotonic playback clock immune to timer throttling, Eco Mode cadence, and paused UI timers.

use std::time::Instant;

/// Tracks media playback position strictly from `std::time::Instant` + `playback_rate`.
#[derive(Debug, Clone, Copy)]
pub struct PlaybackClock {
    anchor_ms: u64,
    anchor_at: Option<Instant>,
    playing: bool,
    playback_rate: f64,
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self::new()
    }
}

fn normalize_rate(rate: f64) -> f64 {
    if !rate.is_finite() || rate <= 0.0 {
        1.0
    } else {
        rate.clamp(0.25, 4.0)
    }
}

impl PlaybackClock {
    pub const fn new() -> Self {
        Self {
            anchor_ms: 0,
            anchor_at: None,
            playing: false,
            playback_rate: 1.0,
        }
    }

    pub fn reanchor(&mut self, position_ms: u64, playing: bool, playback_rate: f64, now: Instant) {
        self.anchor_ms = position_ms;
        self.anchor_at = playing.then_some(now);
        self.playing = playing;
        self.playback_rate = normalize_rate(playback_rate);
    }

    pub fn seek(&mut self, position_ms: u64, now: Instant) {
        self.anchor_ms = position_ms;
        self.anchor_at = self.playing.then_some(now);
    }

    pub fn set_playing(&mut self, playing: bool, duration_ms: u64, now: Instant) {
        if self.playing == playing {
            return;
        }
        if !playing {
            self.anchor_ms = self.position_ms_at(duration_ms, now);
            self.anchor_at = None;
        } else {
            self.anchor_at = Some(now);
        }
        self.playing = playing;
    }

    pub fn position_ms_at(&self, duration_ms: u64, now: Instant) -> u64 {
        let extra = if self.playing {
            self.anchor_at
                .map(|t| {
                    let secs = now.saturating_duration_since(t).as_secs_f64();
                    (secs * 1000.0 * self.playback_rate).max(0.0) as u64
                })
                .unwrap_or(0)
        } else {
            0
        };
        let pos = self.anchor_ms.saturating_add(extra);
        if duration_ms > 0 {
            pos.min(duration_ms)
        } else {
            pos
        }
    }

    pub fn position_ms(&self, duration_ms: u64) -> u64 {
        self.position_ms_at(duration_ms, Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn advances_monotonically_without_eco_clamp_drift() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new();
        clock.reanchor(10_000, true, 1.0, t0);
        // Simulate 5 s passing while TIMER_MEDIA_UI was stopped (e.g. GameBar/Eco/other tab).
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(5)), 15_000);
        // Clamp strictly at duration_ms.
        assert_eq!(clock.position_ms_at(14_000, t0 + Duration::from_secs(10)), 14_000);
    }

    #[test]
    fn respects_playback_rate_pause_resume_and_invalid_rates() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new();
        clock.reanchor(1_000, true, 1.5, t0);
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(2)), 4_000);

        clock.set_playing(false, 60_000, t0 + Duration::from_secs(2));
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(10)), 4_000);

        clock.set_playing(true, 60_000, t0 + Duration::from_secs(10));
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(12)), 7_000);

        clock.reanchor(0, true, f64::NAN, t0);
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(3)), 3_000);
        clock.reanchor(0, true, 0.0, t0);
        assert_eq!(clock.position_ms_at(60_000, t0 + Duration::from_secs(3)), 3_000);
    }
}
