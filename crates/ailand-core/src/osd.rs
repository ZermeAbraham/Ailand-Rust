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
            title: String::from("Salida de audio"),
            subtitle: short,
            device_icon: icon,
            device_index,
            device_count,
        }
    }

    /// Updates target volume/mute in-place without snapping `display_level`, preserving liquid motion.
    pub fn update_level(&mut self, level: f32, muted: bool, title: &str) {
        self.level = level.clamp(0.0, 1.0);
        self.muted = muted;
        self.title.clear();
        self.title.push_str(title);
    }

    /// Smoothly interpolates `display_level` toward `level`. Returns `true` while still moving.
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !matches!(self.kind, OsdKind::Volume | OsdKind::Brightness) {
            return false;
        }
        let target = if self.muted { 0.0 } else { self.level };
        let delta = target - self.display_level;
        if delta.abs() < 0.004 {
            self.display_level = target;
            return false;
        }
        let dt = dt_sec.clamp(0.0, 0.05);
        let alpha = 1.0 - (-dt * 18.0).exp();
        self.display_level += delta * alpha;
        true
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
