//! Pure models for universal Live Activities (CLI / local IPC) and Express countdown timers.

use crate::json::{json_escape, parse_json};

/// Compact idle pill width when a Live Activity or Express Timer badge is visible.
/// Fits comfortably inside `StageMode::TightCompact` (278 DIP) without resizing the HWND.
pub const COMPACT_ACTIVITY_W: f32 = 224.0;

/// Live background progress shown discretely in the compact pill (downloads, builds, scripts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveActivity {
    pub title: String,
    pub progress: Option<u8>, // 0..=100, None = indeterminate
    pub expires_at_ms: u64,
}

impl LiveActivity {
    pub fn progress_ratio(&self) -> Option<f32> {
        self.progress.map(|p| (p.min(100) as f32) / 100.0)
    }

    pub fn short_title(&self) -> String {
        let t = self.title.trim();
        let mut out: String = t.chars().take(16).collect();
        if t.chars().count() > 16 {
            out.push('…');
        }
        out
    }
}

/// Countdown timer created directly from Quick Ask (`10m café`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpressTimer {
    pub label: String,
    pub total_secs: u32,
    pub remaining_secs: u32,
    pub paused: bool,
}

impl ExpressTimer {
    pub fn formatted(&self) -> String {
        let h = self.remaining_secs / 3600;
        let m = (self.remaining_secs % 3600) / 60;
        let s = self.remaining_secs % 60;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m:02}:{s:02}")
        }
    }

    pub fn progress(&self) -> f32 {
        if self.total_secs == 0 {
            0.0
        } else {
            (self.remaining_secs as f32 / self.total_secs as f32).clamp(0.0, 1.0)
        }
    }
}

/// JSON payload written atomically to `%LOCALAPPDATA%\AilandNative\live_activity.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveActivityPayload {
    pub title: String,
    pub progress: Option<u8>,
    pub ttl_secs: u64,
    pub clear: bool,
    pub timestamp_ms: u64,
}

pub fn format_live_activity_json(p: &LiveActivityPayload) -> String {
    let prog_json = match p.progress {
        Some(v) => v.min(100).to_string(),
        None => String::from("null"),
    };
    format!(
        r#"{{"title":"{}","progress":{},"ttl_secs":{},"clear":{},"timestamp_ms":{}}}"#,
        json_escape(&p.title),
        prog_json,
        p.ttl_secs,
        p.clear,
        p.timestamp_ms
    )
}

pub fn parse_live_activity_json(raw: &str) -> Option<LiveActivityPayload> {
    let v = parse_json(raw)?;
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let progress = v
        .get("progress")
        .and_then(|x| x.as_i64())
        .map(|n| n.clamp(0, 100) as u8);
    let ttl_secs = v.get("ttl_secs").and_then(|x| x.as_i64()).unwrap_or(30).max(1) as u64;
    let clear = v.get("clear").and_then(|x| x.as_bool()).unwrap_or(false);
    let timestamp_ms = v.get("timestamp_ms").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u64;
    Some(LiveActivityPayload {
        title,
        progress,
        ttl_secs,
        clear,
        timestamp_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_activity_json_round_trip_and_timer_format() {
        let p = LiveActivityPayload {
            title: "Compilando \"release\"...".into(),
            progress: Some(65),
            ttl_secs: 45,
            clear: false,
            timestamp_ms: 1_700_000_000_123,
        };
        let encoded = format_live_activity_json(&p);
        assert_eq!(parse_live_activity_json(&encoded), Some(p));

        let t = ExpressTimer {
            label: "café".into(),
            total_secs: 600,
            remaining_secs: 125,
            paused: false,
        };
        assert_eq!(t.formatted(), "02:05");
        assert!((t.progress() - (125.0 / 600.0)).abs() < 0.001);

        let th = ExpressTimer {
            label: "reunión".into(),
            total_secs: 5400,
            remaining_secs: 3665,
            paused: true,
        };
        assert_eq!(th.formatted(), "1:01:05");
    }
}
