//! Native Hito 2/3 crate: Display/Audio/HDR profiles, Steam/Epic/Playnite library,
//! passive GameTracker & AppLaunchHook (`SetWinEventHook`), XInput + Sony HID gamepad,
//! OTP clipboard helper, and Discord IPC.

pub mod app_icon;
pub mod app_launch_hook;
pub mod bluetooth_battery;
mod com_guard;
pub mod discord;
pub mod display;
pub mod game_library;
pub mod game_tracker;
pub mod gamepad;
pub mod otp;

pub use app_icon::extract_exe_icon_pbgra;
pub use app_launch_hook::AppLaunchHook;
pub use bluetooth_battery::BluetoothBatteryService;
pub use discord::{
    close_discord_cleanly, find_discord_pids, find_discord_update_exe, focus_discord_window,
    is_discord_invite_url, is_discord_ipc_available, is_process_name_running,
    launch_discord_minimized, matches_discord_trigger_game, minimize_discord_windows,
    open_discord_channel_url, parse_discord_channel_target, parse_discord_channel_url,
    DiscordCmd, DiscordConfig, DiscordEvent, DiscordIpcClient, DiscordService, DiscordTokens,
    DEFAULT_DISCORD_TRIGGER_GAMES,
};
pub use display::{
    apply_profile, capture_current_profile, is_oled_display_detected, is_oled_name,
    list_audio_devices, list_displays, load_profiles, save_profiles, set_default_audio_device,
    set_monitor_hdr, toggle_monitor_hdr,
};
pub use game_library::{
    decode_game_cover_wic, find_playnite_exe, launch_game, launch_or_focus_playnite,
    scan_installed_games, scan_installed_games_cached,
};
pub use game_tracker::{set_foreground_wake_event, ForegroundKind, GameTracker};
pub use gamepad::{
    is_raw_consumer_home_report, ControllerEvent, ControllerSnapshot, GamepadAction, GamepadInput,
    HapticPattern,
};
pub use otp::{
    capture_foreground_hwnd, clear_clipboard_win32, copy_otp_excluded, paste_otp_into_window,
    read_clipboard_text_win32, write_clipboard_text_plain,
};
