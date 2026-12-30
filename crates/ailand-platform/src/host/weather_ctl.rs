//! Lazy Open-Meteo Weather controller (tab activation, city resolution, refresh, and unit toggle).

use ailand_core::{ExpandedAction, IslandState, WeatherCity};

use crate::telemetry::local_time_hhmm;

use super::{AppState, WM_APP_WEATHER};

impl AppState {
    pub(super) fn activate_weather_tab(&mut self) {
        if self.demo_mode || !self.model.effective_mod_weather() {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            let (cached, unit) = self.weather.load_from_storage(&db);
            self.model.weather_unit = unit;
            if self.model.weather.is_none() {
                self.model.weather = cached;
            }
            let (clock, _) = local_time_hhmm();
            if self.weather.refresh_if_needed(
                Some(db), clock, self.hwnd.0 as isize, WM_APP_WEATHER, false,
            ) {
                self.model.weather_loading = true;
            }
        }
    }

    pub(super) fn on_weather_update(&mut self) {
        let (snap, loading, err) = self.weather.state();
        self.model.weather = snap;
        self.model.weather_loading = loading;
        self.model.weather_error = err;
        if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
            self.render_now(false);
        }
    }

    pub(super) fn apply_resolved_weather_city(&mut self, city: WeatherCity, label: String) {
        if let Some(db) = self.ensure_storage() {
            db.set_setting("weather_city", &city.to_json());
            self.weather.invalidate_cache();
            self.model.weather = None;
            let (clock, _) = local_time_hhmm();
            if self.weather.refresh_if_needed(
                Some(db), clock, self.hwnd.0 as isize, WM_APP_WEATHER, true,
            ) {
                self.model.weather_loading = true;
            }
        }
        self.push_settings_update(format!("Ciudad fijada: {label}"));
    }

    pub(super) fn handle_weather_action(&mut self, action: ExpandedAction) -> bool {
        match action {
            ExpandedAction::WeatherToggleUnit => {
                let next = self.model.weather_unit.toggle();
                self.model.weather_unit = next;
                if !self.demo_mode {
                    if let Some(db) = self.ensure_storage() {
                        self.weather.save_unit(&db, next);
                    }
                }
                true
            }
            ExpandedAction::WeatherRefresh => {
                self.demo_mode = false;
                let db = self.ensure_storage();
                let (clock, _) = local_time_hhmm();
                if self.weather.refresh_if_needed(
                    db, clock, self.hwnd.0 as isize, WM_APP_WEATHER, true,
                ) {
                    self.model.weather_loading = true;
                }
                true
            }
            _ => false,
        }
    }
}
