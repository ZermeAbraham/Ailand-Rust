//! Native Hito 2 crate: Display/Audio/HDR profiles, Steam/Epic/Playnite library,
//! passive GameTracker (`SetWinEventHook`), XInput gamepad, OTP clipboard helper, and Discord IPC.

pub mod discord;
pub mod display;
pub mod game_library;
pub mod game_tracker;
pub mod gamepad;
pub mod otp;

pub use discord::is_discord_ipc_available;
pub use display::{
    apply_profile, capture_current_profile, list_audio_devices, list_displays, load_profiles,
    save_profiles, set_default_audio_device, set_monitor_hdr, toggle_monitor_hdr,
};
pub use game_library::{
    decode_game_cover_wic, find_playnite_exe, launch_game, launch_or_focus_playnite,
    scan_installed_games,
};
pub use game_tracker::{ForegroundKind, GameTracker};
pub use gamepad::{GamepadAction, GamepadInput, HapticPattern};
pub use otp::copy_otp_excluded;
