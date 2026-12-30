//! Centralized frame rendering and D2D/DXGI device-lost recovery.

use ailand_core::IslandState;

use super::AppState;

impl AppState {
    /// Renders the island frame, automatically rebuilding D3D11/D2D/Composition resources once
    /// if a device-lost error (`D2DERR_RECREATE_TARGET`, `DXGI_ERROR_DEVICE_REMOVED`, etc.) occurs.
    pub(super) fn render_now(&mut self, vsync: bool) {
        if let Err(err) = self.render.render(&self.model, vsync) {
            if ailand_render::is_device_lost_error(&err) && self.recover_graphics_device() {
                let _ = self.render.render(&self.model, vsync);
            }
        }
    }

    pub(super) fn recover_graphics_device(&mut self) -> bool {
        let theme = self.model.effective_theme_id();
        if self.render.recreate(theme).is_err() {
            return false;
        }
        self.render.clear_clip_thumbs();
        self.render.clear_game_covers();
        if self.model.state == IslandState::Expanded {
            self.sync_clipboard_thumbs();
        }
        let shared = self.render.shared_graphics();
        if let Some(ref sw) = self.settings_win {
            sw.recreate_graphics(&shared, theme);
        }
        for pin in &self.pin_windows {
            pin.recreate_graphics(&shared, theme);
        }
        true
    }
}
