//! Pure Rust models for Gaming, Display/Audio/HDR profiles, and lightweight Game Bar.

mod battery;
mod gamebar;
mod profiles;

pub use battery::{
    BatteryAlert, BatteryAlertKind, BatteryAlertTracker, BatterySourceKind, PeripheralBattery,
    BATTERY_CRITICAL_THRESHOLD, BATTERY_LOW_THRESHOLD, BATTERY_RESET_THRESHOLD,
};
pub use gamebar::{
    GameBarHover, GameBarModel, GameBarTab, GameEntry, GAMEBAR_H, GAMEBAR_RADIUS, GAMEBAR_W,
    SETTINGS_WIN_H, SETTINGS_WIN_RADIUS, SETTINGS_WIN_W, SPRING_CAROUSEL, SPRING_FOCUS_POP,
};
pub use profiles::{
    parse_profiles_json, serialize_profiles_json, DisplayAudioProfile, DisplayMonitorInfo,
    ProfileMonitorSpec,
};
