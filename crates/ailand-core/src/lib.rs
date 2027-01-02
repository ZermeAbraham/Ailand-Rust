//! Pure Rust core for Ailand Native: themes, media, productivity, gaming, settings, physics, and layout.

pub mod app_launch;
pub mod base64;
pub mod converter;
pub mod discord;
pub mod gaming;
pub mod hotkeys;
pub mod json;
pub mod layout;
pub mod live_activity;
pub mod media;
pub mod motion;
pub mod osd;
pub mod otp;
pub mod privacy;
pub mod productivity;
pub mod quick_commands;
pub mod screenshot;
pub mod settings;
mod settings_serde;
pub mod smart_clip;
pub mod smooth;
pub mod state;
pub mod theme;
pub mod vault_ui;

pub use app_launch::{
    classify_app_launch, compute_app_launch_frame, AppLaunchData, AppLaunchFrame, AppLaunchKind,
    AppLaunchSpec, AppLaunchStage, APP_LAUNCH_BADGE_SIZE, APP_LAUNCH_FULL_H,
    APP_LAUNCH_FULL_W, APP_LAUNCH_PULSE_H, APP_LAUNCH_PULSE_W,
};
pub use converter::{evaluate_quick_query, QuickCalcResult};
pub use discord::{
    DiscordModel, DiscordParticipant, DiscordStatus, DiscordTabLayout, DiscordVoiceChannel,
};

pub use gaming::{
    parse_profiles_json, serialize_profiles_json, BatteryAlert, BatteryAlertKind,
    BatteryAlertTracker, BatterySourceKind, DisplayAudioProfile, DisplayMonitorInfo, GameBarHover,
    GameBarModel, GameBarTab, GameEntry, PeripheralBattery, ProfileMonitorSpec, BATTERY_CRITICAL_THRESHOLD,
    BATTERY_LOW_THRESHOLD, BATTERY_RESET_THRESHOLD, GAMEBAR_H, GAMEBAR_RADIUS, GAMEBAR_W,
    SETTINGS_WIN_H, SETTINGS_WIN_RADIUS, SETTINGS_WIN_W, SPRING_CAROUSEL, SPRING_FOCUS_POP,
};
pub use otp::{
    diagnose_otp_extraction, extract_otp_code, imap_preset_by_id, imap_preset_next,
    is_allowed_otp_source, is_imap_provider_available, is_mail_or_bridge_app, text_has_otp_anchor,
    OtpDiagnostic, IMAP_PRESETS,
};
pub use privacy::{
    compact_privacy_hit_rect, hit_test_expanded_privacy, parse_consent_subkey_app_name,
    PrivacyState, COMPACT_MEDIA_PRIVACY_RESERVE, COMPACT_PRIVACY_W,
};
pub use hotkeys::{
    validate_hotkey_binding, HotkeyAction, HotkeyBinding, HotkeyConfig, HotkeyValidation,
    HK_MOD_ALT, HK_MOD_CONTROL, HK_MOD_SHIFT, HK_MOD_WIN,
};
pub use json::{json_escape, parse_json, JsonValue};
pub use layout::{
    compute_compact_media_width, compute_stage_bounds_for_mode,
    compute_target_pill, compute_target_pill_in_mode, compute_target_pill_with_compact_w,
    hit_test_expanded_hub_full, hit_test_expanded_hub_with_extras, hover_pop_delta,
    rounded_rect_contains, stage_size_for_mode, visible_hub_tabs, visible_hub_tabs_with_timer,
    ClipboardLayout, ClipboardRowRects, ExpandedAction, ExpandedButtons,
    ExpandedHeaderLayout, HubTab, PillGeometry, RectF, ScreenRect, ShelfLayout, ShelfTileRects,
    StageMode, TimerTabLayout, WeatherLayout, COMPACT_H, COMPACT_MEDIA_H, COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W,
    COMPACT_MEDIA_RADIUS, COMPACT_MEDIA_W, COMPACT_RADIUS, COMPACT_W, EXPANDED_H, EXPANDED_RADIUS,
    EXPANDED_W, HOVER_POP_H, HOVER_POP_W, OVERSHOOT_PAD, PEEK_H, PEEK_MEDIA_H, PEEK_MEDIA_W,
    PEEK_RADIUS, PEEK_W, QUICK_ASK_H, QUICK_ASK_RADIUS, QUICK_ASK_W, SHADOW_MARGIN, TOAST_H,
    TOAST_RADIUS, TOAST_W, TOP_MARGIN, TOP_PAD_NORMAL,
};
pub use live_activity::{
    format_live_activity_json, parse_live_activity_json, ExpressTimer, LiveActivity,
    LiveActivityPayload, COMPACT_ACTIVITY_W,
};
pub use media::{
    active_lyric_at, active_lyric_line_at, build_aura_wash, extract_aura_palette,
    extract_dominant_color, extract_json_string_field, format_duration_ms, parse_lrc,
    parse_lyricsplus_to_elrc, parse_ttml_to_elrc, resolve_compact_lyric_text,
    sanitize_lyric_for_display, word_progress_at, LyricLine, LyricWord, MediaArtwork,
    MediaCommand, MediaSnapshot, PlaybackClock, WordSweepState,
};
pub use motion::{
    ClipSpringSpec, Spring1D, SpringParams, SpringRect, SPRING_COLLAPSE, SPRING_EXPAND,
    SPRING_GAMEBAR, SPRING_HOVER, SPRING_HOVER_POP, SPRING_LYRIC_GLIDE, SPRING_PEEK, SPRING_TOAST,
};
pub use osd::{
    classify_audio_device_icon, friendly_audio_device_short_name, AudioDeviceIcon, OsdKind,
    OsdState, SystemAudioSnapshot,
};
pub use productivity::{
    default_city_for_country, ed25519_verify, format_file_size, parse_hex_bytes,
    parse_open_meteo_response, sha256_hex, Sha256Hasher,
    shelf_badge_label, weekday_from_ymd, wmo_to_icon, wmo_to_spanish, ClipboardFilter,
    ClipboardItem, ClipboardItemKind, ShelfItem, ShelfKind, TempUnit, WeatherCity, WeatherDay,
    WeatherHour, WeatherIcon, WeatherSnapshot, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
pub use quick_commands::{
    fuzzy_match_score, parse_express_timer, parse_prompt_context_tags, parse_quick_command,
    ExpressTimerSpec, PromptContextTags, QuickCommand,
};
pub use screenshot::{
    bake_commands_into_pbgra, ShotCmd, ShotEditorModel, ShotTool, SHOT_COLORS, SHOT_MAX_UNDO,
    SHOT_STROKES,
};
pub use settings::{AppSettings, ModuleFlags, SettingsSection};
pub use smart_clip::{
    analyze_clipboard_smart, format_unix_iso, SmartClipAction, SmartClipSuggestion,
};
pub use smooth::{
    extract_wpn_toast_texts, normalize_game_key, parse_guard_state_json, parse_smooth_config_toml,
    GuardEventKind, GuardStatePayload, SmoothConfigSnapshot,
};
pub use state::{
    AilandReactiveConfig, FerroPhase, FerrofluidState, IslandModel, IslandState, QuickAskHit,
    QuickAskModel, ToastData, ToastKind, AILAND_REACTIVE_CONFIG, FERRO_BREAK_DIST, FERRO_MAG_DIST,
    SPRING_FERRO,
};
pub use theme::{theme_spec, ColorRgba, ThemeId, ThemeSpec};
pub use vault_ui::{hit_test_vault_tab, VaultLayout, VaultRowRects, VaultRowView, VaultUiScreen, VaultViewModel, VAULT_VISIBLE_ROWS};
