//! Productivity controllers: Clipboard (`WM_CLIPBOARDUPDATE`), OLE Drag & Drop Shelf,
//! lazy Open-Meteo Weather, and tab activation/actions.

use std::path::Path;
use std::sync::mpsc;
use std::sync::Arc;

use ailand_core::{
    ClipboardItem, ClipboardItemKind, ExpandedAction, HubTab, IslandState, StageMode,
    CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
use ailand_productivity::{compress_paths_to_zip, ClipboardService, ShelfPasteData};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::dnd::{register_drop_target, revoke_drop_target, DropEvent};
use crate::telemetry::local_time_hhmm;

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_DND, WM_APP_WEATHER};

impl AppState {
    pub(super) fn enable_productivity_hooks(&mut self) {
        self.sync_productivity_hooks();
    }

    pub(super) fn sync_productivity_hooks(&mut self) {
        let want_clip = self.model.settings.mod_clipboard && !self.demo_mode;
        if want_clip && !self.clip_listener_added {
            unsafe {
                self.clip_listener_added = AddClipboardFormatListener(self.hwnd).is_ok();
            }
        } else if !want_clip && self.clip_listener_added {
            unsafe {
                let _ = RemoveClipboardFormatListener(self.hwnd);
            }
            self.clip_listener_added = false;
        }

        let want_shelf = self.model.settings.mod_shelf && !self.demo_mode;
        if want_shelf && !self.drop_target_added {
            let (tx, rx) = mpsc::channel();
            if register_drop_target(
                self.hwnd,
                WM_APP_DND,
                self.scale,
                tx,
                Arc::clone(&self.outgoing_drag),
            )
            .is_ok()
            {
                self.dnd_rx = Some(rx);
                self.drop_target_added = true;
            }
        } else if !want_shelf && self.drop_target_added {
            revoke_drop_target(self.hwnd);
            self.dnd_rx = None;
            self.drop_target_added = false;
        }
    }

    pub(super) fn disable_productivity_hooks(&mut self) {
        if self.clip_listener_added {
            unsafe {
                let _ = RemoveClipboardFormatListener(self.hwnd);
            }
            self.clip_listener_added = false;
        }
        if self.drop_target_added {
            revoke_drop_target(self.hwnd);
            self.dnd_rx = None;
            self.drop_target_added = false;
        }
    }

    pub(super) fn reload_clipboard_list(&mut self) {
        if self.demo_mode {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            let items = self.clipboard.list_items(&db, self.model.clipboard_filter);
            let max_scroll = items.len().saturating_sub(CLIPBOARD_VISIBLE_ROWS);
            self.model.clipboard_scroll = self.model.clipboard_scroll.min(max_scroll);
            self.model.clipboard_items = items;
        }
    }

    pub(super) fn sync_shelf_items(&mut self) {
        let items = self.shelf.items.clone();
        let max_scroll = items.len().saturating_sub(SHELF_VISIBLE_TILES);
        self.model.shelf_scroll = self.model.shelf_scroll.min(max_scroll);
        self.model.shelf_items = items;
    }

    pub(super) fn activate_tab(&mut self, tab: HubTab) {
        self.model.active_tab = tab;
        self.model.hovered_action = None;
        match tab {
            HubTab::Clipboard => {
                self.reload_clipboard_list();
            }
            HubTab::Shelf => {
                if !self.demo_mode {
                    self.sync_shelf_items();
                }
            }
            HubTab::Weather => {
                if !self.demo_mode {
                    if let Some(db) = self.ensure_storage() {
                        let (cached, unit) = self.weather.load_from_storage(&db);
                        self.model.weather_unit = unit;
                        if self.model.weather.is_none() {
                            self.model.weather = cached;
                        }
                        let (clock, _) = local_time_hhmm();
                        let started = self.weather.refresh_if_needed(
                            Some(db),
                            clock,
                            self.hwnd.0 as isize,
                            WM_APP_WEATHER,
                            false,
                        );
                        if started {
                            self.model.weather_loading = true;
                        }
                    }
                }
            }
            HubTab::Home => {}
        }
    }

    pub(super) fn on_clipboard_update_msg(&mut self) {
        if !self.clipboard.is_incognito()
            && self.model.settings.mod_clipboard
            && !self.demo_mode
        {
            self.arm_clipboard_debounce();
        }
    }

    pub(super) fn on_clipboard_captured(&mut self) {
        if self.demo_mode || !self.model.settings.mod_clipboard || self.clipboard.is_incognito() {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            if let Some(item) = self.clipboard.capture_from_os_clipboard(self.hwnd, &db) {
                self.model.recent_clip = Some(item);
                if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
                    if self.model.active_tab == HubTab::Clipboard {
                        self.reload_clipboard_list();
                    }
                    let _ = self.render.render(&self.model, false);
                }
            }
        }
    }

    pub(super) fn on_weather_update(&mut self) {
        let (snap, loading, err) = self.weather.state();
        self.model.weather = snap;
        self.model.weather_loading = loading;
        self.model.weather_error = err;
        if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
            let _ = self.render.render(&self.model, false);
        }
    }

    pub(super) fn on_dnd_events(&mut self) {
        let events: Vec<DropEvent> = match self.dnd_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        let mut dirty = false;
        for ev in events {
            match ev {
                DropEvent::Enter(x, y) => {
                    self.model.drag_active = true;
                    self.model.drag_pos_dip = Some((x, y));
                    if self.model.state == IslandState::Expanded {
                        self.model.active_tab = HubTab::Shelf;
                    } else {
                        self.arm_drag_open_timer();
                    }
                    dirty = true;
                }
                DropEvent::Over(x, y) => {
                    self.model.drag_active = true;
                    self.model.drag_pos_dip = Some((x, y));
                    dirty = true;
                }
                DropEvent::Leave => {
                    self.cancel_drag_open_timer();
                    self.model.drag_active = false;
                    self.model.drag_pos_dip = None;
                    dirty = true;
                }
                DropEvent::DropFiles(paths, x, y) => {
                    self.cancel_drag_open_timer();
                    let added = self.shelf.add_files(&paths, false);
                    if added > 0 {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
                DropEvent::DropDib(dib, x, y) => {
                    self.cancel_drag_open_timer();
                    if self.shelf.add_dib_image(&dib).is_some() {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
                DropEvent::DropText(text, x, y) => {
                    self.cancel_drag_open_timer();
                    if self.shelf.add_text_snippet(&text).is_some() {
                        self.finish_drop(x, y);
                    } else {
                        self.model.drag_active = false;
                        self.model.drag_pos_dip = None;
                    }
                    dirty = true;
                }
            }
        }
        if dirty {
            self.sync_anim_timer();
            let _ = self.render.render(&self.model, false);
        }
    }

    fn finish_drop(&mut self, x: f32, y: f32) {
        self.demo_mode = false;
        self.sync_shelf_items();
        self.model.active_tab = HubTab::Shelf;
        self.model.trigger_drop_burst(Some((x, y)));
        if self.model.state != IslandState::Expanded {
            self.ensure_stage_mode(StageMode::FullStage);
            self.model.transition_to(IslandState::Expanded);
        }
        self.sync_anim_timer();
    }

    fn send_clip_item_to_shelf(&mut self, item: &ClipboardItem) -> bool {
        let added = match item.kind {
            ClipboardItemKind::Image => {
                let p = Path::new(&item.image_path);
                if p.exists() {
                    self.shelf.add_files(&[p.to_path_buf()], true) > 0
                } else {
                    false
                }
            }
            ClipboardItemKind::Text => self.shelf.add_text_snippet(&item.content_text).is_some(),
        };
        if added {
            self.demo_mode = false;
            self.sync_shelf_items();
            self.model.active_tab = HubTab::Shelf;
            self.model.trigger_drop_burst(None);
        }
        added
    }

    pub(super) fn handle_productivity_action(&mut self, action: ExpandedAction) -> bool {
        match action {
            ExpandedAction::HomeWeatherClick => self.activate_tab(HubTab::Weather),
            ExpandedAction::HomeOpenShelf => self.activate_tab(HubTab::Shelf),
            ExpandedAction::HomeOpenClipboard => self.activate_tab(HubTab::Clipboard),
            ExpandedAction::HomeCopyRecentClip => {
                if let Some(item) = self.model.recent_clip.clone() {
                    if self.clipboard.copy_item_to_clipboard(self.hwnd, &item) {
                        self.trigger_toast("Portapapeles", "Copiado al sistema", 1.8);
                    }
                }
            }
            ExpandedAction::HomeRecentClipToShelf => {
                if let Some(item) = self.model.recent_clip.take() {
                    let _ = self.send_clip_item_to_shelf(&item);
                }
            }
            ExpandedAction::HomeDismissRecentClip => {
                self.model.recent_clip = None;
            }
            ExpandedAction::ClipSetFilter(filter) => {
                self.model.clipboard_filter = filter;
                self.model.clipboard_scroll = 0;
                self.reload_clipboard_list();
            }
            ExpandedAction::ClipToggleIncognito => {
                let incog = self.clipboard.toggle_incognito();
                self.model.clipboard_incognito = incog;
            }
            ExpandedAction::ClipClearUnpinned => {
                if self.demo_mode {
                    self.model.clipboard_items.retain(|i| i.pinned);
                } else if let Some(db) = self.ensure_storage() {
                    self.clipboard.clear_unpinned(&db);
                    self.reload_clipboard_list();
                }
            }
            ExpandedAction::ClipCopy(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get(abs_idx).cloned() {
                    if self.clipboard.copy_item_to_clipboard(self.hwnd, &item) {
                        self.trigger_toast("Portapapeles", "Copiado al sistema", 1.8);
                    }
                }
            }
            ExpandedAction::ClipTogglePin(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get_mut(abs_idx) {
                    let id = item.id;
                    if self.demo_mode {
                        item.pinned = !item.pinned;
                    } else if let Some(db) = self.ensure_storage() {
                        self.clipboard.toggle_pin(&db, id);
                        self.reload_clipboard_list();
                    }
                }
            }
            ExpandedAction::ClipSendToShelf(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if let Some(item) = self.model.clipboard_items.get(abs_idx).cloned() {
                    let _ = self.send_clip_item_to_shelf(&item);
                }
            }
            ExpandedAction::ClipDelete(vis_idx) => {
                let abs_idx = self.model.clipboard_scroll + vis_idx;
                if abs_idx < self.model.clipboard_items.len() {
                    let id = self.model.clipboard_items[abs_idx].id;
                    if self.demo_mode {
                        self.model.clipboard_items.remove(abs_idx);
                    } else if let Some(db) = self.ensure_storage() {
                        self.clipboard.delete_item(&db, id);
                        self.reload_clipboard_list();
                    }
                }
            }
            ExpandedAction::ShelfDragAll => {
                if self.shelf.items.is_empty() {
                    self.trigger_toast("Estante", "No hay elementos para arrastrar", 1.8);
                } else {
                    self.trigger_toast(
                        "Arrastrar todo",
                        "Mantén pulsado «Todo» y arrástralo hacia una carpeta o app",
                        2.2,
                    );
                }
            }
            ExpandedAction::ShelfCompressZip => {
                let paths = self.shelf.existing_paths();
                if paths.is_empty() {
                    self.trigger_toast("Estante", "Añade archivos primero para crear un ZIP", 2.0);
                } else if let Some(out_zip) = self.shelf.next_zip_output_path(&local_time_hhmm().0) {
                    self.zip_cancel.store(false, std::sync::atomic::Ordering::Relaxed);
                    let cancel = Arc::clone(&self.zip_cancel);
                    let tx = self.async_tx.clone();
                    let hwnd_raw = self.hwnd.0 as isize;
                    self.trigger_toast("Estante", "Comprimiendo (máx 256 MB / 1500 archivos)…", 2.0);
                    let _ = std::thread::Builder::new()
                        .name("ailand-shelf-zip".into())
                        .stack_size(256 * 1024)
                        .spawn(move || {
                            let res = compress_paths_to_zip(&paths, &out_zip, &cancel);
                            let msg = match res {
                                Ok(n) => AsyncToast::ShelfZipReady {
                                    path: out_zip,
                                    ok: true,
                                    msg: format!("ZIP creado con {n} elemento(s)"),
                                },
                                Err(e) => AsyncToast::ShelfZipReady {
                                    path: out_zip,
                                    ok: false,
                                    msg: e,
                                },
                            };
                            let _ = tx.send(msg);
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as *mut _)),
                                    WM_APP_ASYNC_TOAST,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        });
                }
            }
            ExpandedAction::ShelfPaste => {
                if let Some(data) = ClipboardService::read_clipboard_for_shelf(self.hwnd) {
                    let added = match data {
                        ShelfPasteData::Files(paths) => self.shelf.add_files(&paths, false) > 0,
                        ShelfPasteData::ImagePng(png) => {
                            self.shelf.add_png_image(&png, "Pegado").is_some()
                        }
                        ShelfPasteData::Text(text) => {
                            self.shelf.add_text_snippet(&text).is_some()
                        }
                    };
                    if added {
                        self.demo_mode = false;
                        self.sync_shelf_items();
                        self.model.trigger_drop_burst(None);
                    }
                }
            }
            ExpandedAction::ShelfClearAll => {
                self.zip_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.shelf.clear_all();
                self.model.shelf_items.clear();
                self.model.shelf_scroll = 0;
            }
            ExpandedAction::ShelfRemove(vis_idx) => {
                let abs_idx = self.model.shelf_scroll + vis_idx;
                if self.demo_mode {
                    if abs_idx < self.model.shelf_items.len() {
                        self.model.shelf_items.remove(abs_idx);
                    }
                } else {
                    self.shelf.remove_at(abs_idx);
                    self.sync_shelf_items();
                }
            }
            ExpandedAction::ShelfTile(_) => {}
            ExpandedAction::WeatherToggleUnit => {
                let next = self.model.weather_unit.toggle();
                self.model.weather_unit = next;
                if !self.demo_mode {
                    if let Some(db) = self.ensure_storage() {
                        self.weather.save_unit(&db, next);
                    }
                }
            }
            ExpandedAction::WeatherRefresh => {
                self.demo_mode = false;
                let db = self.ensure_storage();
                let (clock, _) = local_time_hhmm();
                if self.weather.refresh_if_needed(
                    db,
                    clock,
                    self.hwnd.0 as isize,
                    WM_APP_WEATHER,
                    true,
                ) {
                    self.model.weather_loading = true;
                }
            }
            _ => return false,
        }
        true
    }
}
