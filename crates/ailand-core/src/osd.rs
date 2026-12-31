//! Pure OSD state model for liquid volume/brightness bars and Quick Audio Switcher.

/// Current system output audio & brightness snapshot for interactive `Home` chips.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SystemAudioSnapshot {
    pub volume: f32,
    pub muted: bool,
    pub device_name: String,
    pub device_icon: AudioDeviceIcon,
    pub brightness_pct: Option<u8>,
}

/// Active OSD display variant shown inside `IslandState::Toast`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OsdKind {
    Volume,
    Brightness,
    AudioDevice,
}

/// Visual icon hint for audio output devices in the Quick Audio Switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AudioDeviceIcon {
    Headphones,
    Tv,
    #[default]
    Speaker,
}

/// Ephemeral OSD state driven by CoreAudio / brightness broadcasts / wheel switching.
#[derive(Debug, Clone, PartialEq)]
pub struct OsdState {
    pub kind: OsdKind,
    pub level: f32,
    pub display_level: f32,
    pub muted: bool,
    pub shake_time: f32,
    pub icon_pulse: f32,
    pub title: String,
    pub subtitle: String,
    pub device_icon: AudioDeviceIcon,
    pub device_index: usize,
    pub device_count: usize,
}

impl OsdState {
    pub fn volume(level: f32, muted: bool, device_name: impl Into<String>) -> Self {
        let clamped = level.clamp(0.0, 1.0);
        Self {
            kind: OsdKind::Volume,
            level: clamped,
            display_level: clamped,
            muted,
            shake_time: if muted { 0.38 } else { 0.0 },
            icon_pulse: 1.0,
            title: String::from(if muted { "Silenciado" } else { "Volumen" }),
            subtitle: friendly_audio_device_short_name(&device_name.into()),
            device_icon: AudioDeviceIcon::Speaker,
            device_index: 0,
            device_count: 0,
        }
    }

    pub fn brightness(level: f32) -> Self {
        let clamped = level.clamp(0.0, 1.0);
        Self {
            kind: OsdKind::Brightness,
            level: clamped,
            display_level: clamped,
            muted: false,
            shake_time: 0.0,
            icon_pulse: 1.0,
            title: String::from("Brillo"),
            subtitle: String::from("Pantalla"),
            device_icon: AudioDeviceIcon::Speaker,
            device_index: 0,
            device_count: 0,
        }
    }

    pub fn audio_device(
        device_name: &str,
        device_index: usize,
        device_count: usize,
    ) -> Self {
        let short = friendly_audio_device_short_name(device_name);
        let icon = classify_audio_device_icon(device_name);
        Self {
            kind: OsdKind::AudioDevice,
            level: 0.0,
            display_level: 0.0,
            muted: false,
            shake_time: 0.0,
            icon_pulse: 1.0,
            title: String::from("Salida de audio"),
            subtitle: short,
            device_icon: icon,
            device_index,
            device_count,
        }
    }

    /// Updates target volume/mute in-place without snapping `display_level`, preserving smooth motion
    /// and triggering a damped horizontal icon tremor when entering mute.
    pub fn update_level(&mut self, level: f32, muted: bool, title: &str) {
        let clamped = level.clamp(0.0, 1.0);
        if muted && (!self.muted || self.shake_time <= 0.01) {
            self.shake_time = 0.38;
        }
        if (self.level - clamped).abs() > 0.001 || self.muted != muted {
            self.icon_pulse = 1.0;
        }
        self.level = clamped;
        self.muted = muted;
        self.title.clear();
        self.title.push_str(title);
    }

    /// Damped horizontal tremor offset (DIP) for the speaker icon when muted.
    pub fn shake_offset_dip(&self) -> f32 {
        if self.shake_time <= 0.0 {
            0.0
        } else {
            let t = (self.shake_time / 0.38).clamp(0.0, 1.0);
            (self.shake_time * 52.0).sin() * t * t * 5.5
        }
    }

    /// Smoothly interpolates `display_level` toward `level` and decays tremor/pulse.
    /// Returns `true` while still moving so static idle stays at 0 FPS.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0, 0.05);
        let mut active = false;

        if self.shake_time > 0.0 {
            self.shake_time = (self.shake_time - dt).max(0.0);
            if self.shake_time > 0.002 {
                active = true;
            } else {
                self.shake_time = 0.0;
            }
        }
        if self.icon_pulse > 0.0 {
            self.icon_pulse = (self.icon_pulse - dt * 5.0).max(0.0);
            if self.icon_pulse > 0.005 {
                active = true;
            } else {
                self.icon_pulse = 0.0;
            }
        }

        if matches!(self.kind, OsdKind::Volume | OsdKind::Brightness) {
            let target = if self.muted { 0.0 } else { self.level };
            let delta = target - self.display_level;
            if delta.abs() < 0.003 {
                self.display_level = target;
            } else {
                let alpha = 1.0 - (-dt * 20.0).exp();
                self.display_level += delta * alpha;
                active = true;
            }
        }
        active
    }
}

/// Removes Windows numeric prefixes (`"2 - LG TV" -> "LG TV"`) and collapses extra spaces.
pub fn friendly_audio_device_short_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::from("Audio");
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let stripped = if i > 0 {
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'-' {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            &trimmed[j..]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let clean: Vec<&str> = stripped.split_whitespace().collect();
    if clean.is_empty() {
        String::from("Audio")
    } else {
        clean.join(" ")
    }
}

/// Classifies an audio endpoint name into Headphones, TV/Monitor, or Speaker icon.
pub fn classify_audio_device_icon(name: &str) -> AudioDeviceIcon {
    let low = name.to_ascii_lowercase();
    const HEADPHONES: &[&str] = &[
        "headphone", "headset", "audífono", "audifono", "earbud", "airpod", "buds", "hyperx",
        "cloud", "arctis", "razer", "wh-", "wf-", "auricular",
    ];
    if HEADPHONES.iter().any(|k| low.contains(k)) {
        return AudioDeviceIcon::Headphones;
    }
    const TV: &[&str] = &[
        "tv", "hdmi", "lg", "samsung", "monitor", "displayport", "nvidia high definition",
        "amd high definition", "oled",
    ];
    if TV.iter().any(|k| low.contains(k)) {
        return AudioDeviceIcon::Tv;
    }
    AudioDeviceIcon::Speaker
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_level_interpolates_and_snaps() {
        let mut osd = OsdState::volume(0.2, false, "2 - LG TV");
        assert_eq!(osd.subtitle, "LG TV");
        osd.update_level(0.8, false, "Volumen");
        assert!(osd.step(1.0 / 60.0));
        assert!(osd.display_level > 0.2 && osd.display_level < 0.8);
        for _ in 0..80 {
            if !osd.step(1.0 / 60.0) {
                break;
            }
        }
        assert!((osd.display_level - 0.8).abs() < 0.005);

        // Mute triggers horizontal damped tremor and smoothly drains bar to 0
        osd.update_level(0.8, true, "Silenciado");
        assert!(osd.shake_time > 0.3);
        assert!(osd.step(0.02));
        assert!(osd.shake_offset_dip().abs() > 0.01);
        for _ in 0..80 {
            if !osd.step(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(osd.shake_time, 0.0);
        assert_eq!(osd.display_level, 0.0);
    }

    #[test]
    fn classifies_audio_device_icons_and_short_names() {
        assert_eq!(friendly_audio_device_short_name("2 - LG TV  OLED"), "LG TV OLED");
        assert_eq!(friendly_audio_device_short_name("10-Speakers (Realtek)"), "Speakers (Realtek)");
        assert_eq!(classify_audio_device_icon("Headphones (Sony WH-1000XM5)"), AudioDeviceIcon::Headphones);
        assert_eq!(classify_audio_device_icon("HyperX Cloud III"), AudioDeviceIcon::Headphones);
        assert_eq!(classify_audio_device_icon("LG TV (NVIDIA High Definition Audio)"), AudioDeviceIcon::Tv);
        assert_eq!(classify_audio_device_icon("Speakers (Realtek Audio)"), AudioDeviceIcon::Speaker);
    }
}
