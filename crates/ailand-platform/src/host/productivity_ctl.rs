//! Productivity controllers: Clipboard (`WM_CLIPBOARDUPDATE`), OLE Drag & Drop Shelf,
//! and tab activation/actions. Weather logic lives in `weather_ctl.rs`.

use std::path::Path;
use std::sync::mpsc;
use std::sync::Arc;

use ailand_core::{
    sha256_hex, ClipboardItem, ClipboardItemKind, ExpandedAction, HubTab, IslandState, StageMode,
    CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES,
};
use ailand_productivity::{
    compress_paths_to_zip_with_progress, ClipboardService, RawClipboardCapture, ShelfPasteData,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::dnd::{register_drop_target, revoke_drop_target, DropEvent};
use crate::telemetry::local_time_hhmm;

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_CLIP_CAPTURED, WM_APP_DND};

impl AppState {
    pub(super) fn enable_productivity_hooks(&mut self) {
        self.sync_productivity_hooks();
    }

    pub(super) fn sync_productivity_hooks(&mut self) {
        let want_clip =
            (self.model.settings.mod_clipboard || self.model.smooth_lite_active) && !self.demo_mode;
        if want_clip && !self.clip_listener_added {
            unsafe { self.clip_listener_added = AddClipboardFormatListener(self.hwnd).is_ok(); }
        } else if !want_clip && self.clip_listener_added {
            unsafe { let _ = RemoveClipboardFormatListener(self.hwnd); }
            self.clip_listener_added = false;
        }

        let want_shelf = self.model.settings.mod_shelf && !self.demo_mode;
        if want_shelf && !self.drop_target_added {
            let (tx, rx) = mpsc::channel();
            if let Ok(handle) = register_drop_target(
                self.hwnd, WM_APP_DND, self.scale, tx, Arc::clone(&self.outgoing_drag),
            ) {
                self.dnd_rx = Some(rx);
                self.dnd_handle = Some(handle);
                self.drop_target_added = true;
            }
        } else if !want_shelf && self.drop_target_added {
            revoke_drop_target(self.hwnd);
            self.dnd_rx = None;
            self.dnd_handle = None;
            self.drop_target_added = false;
        }
    }

    pub(super) fn disable_productivity_hooks(&mut self) {
        if self.clip_listener_added {
            unsafe { let _ = RemoveClipboardFormatListener(self.hwnd); }
            self.clip_listener_added = false;
        }
        if self.drop_target_added {
            revoke_drop_target(self.hwnd);
            self.dnd_rx = None;
            self.dnd_handle = None;
            self.drop_target_added = false;
        }
    }

    pub(super) fn reload_clipboard_list(&mut self) {
        if self.demo_mode {
            return;
        }
        if let Some(db) = self.ensure_storage() {
            let mut items = self.clipboard.list_items(&db, self.model.clipboard_filter);
            let q = self.model.clipboard_search.trim().to_ascii_lowercase();
            if !q.is_empty() {
                items.retain(|it| it.content_text.to_ascii_lowercase().contains(&q));
            }
            let max_scroll = items.len().saturating_sub(CLIPBOARD_VISIBLE_ROWS);
            self.model.clipboard_scroll = self.model.clipboard_scroll.min(max_scroll);
            self.model.clipboard_items = items;
        }
        self.sync_clipboard_thumbs();
    }

    pub(super) fn sync_shelf_items(&mut self) {
        let items = self.shelf.items.clone();
        let max_scroll = items.len().saturating_sub(SHELF_VISIBLE_TILES);
        self.model.shelf_scroll = self.model.shelf_scroll.min(max_scroll);
        self.model.shelf_items = items;
    }

    pub(super) fn activate_tab(&mut self, tab: HubTab) {
        let prev = self.model.active_tab;
        self.model.active_tab = tab;
        self.model.hovered_action = None;
        if prev == HubTab::Clipboard && tab != HubTab::Clipboard {
            self.render.clear_clip_thumbs();
            if self.model.clipboard_search_active {
                self.set_clipboard_search_focus(false);
            }
        }
        if prev == HubTab::Discord && tab != HubTab::Discord {
            if let Some(ref svc) = self.discord_service {
                svc.send(ailand_gaming::DiscordCmd::SetTabVisible(false));
            }
        }
        if prev == HubTab::Vault && tab != HubTab::Vault {
            self.on_leave_vault_tab();
        }
        match tab {
            HubTab::Clipboard => {
                self.check_incognito_expiry();
                self.reload_clipboard_list();
            }
            HubTab::Shelf => {
                if !self.demo_mode {
                    self.sync_shelf_items();
                }
            }
            HubTab::Weather => self.activate_weather_tab(),
            HubTab::Vault => self.on_enter_vault_tab(prev != HubTab::Vault),
            HubTab::Discord => self.sync_discord_tab_visibility(),
            HubTab::Home | HubTab::Timer => {}
        }
        self.sync_media_visualizer_state();
        self.sync_media_timer();
    }

    pub(super) fn on_clipboard_update_msg(&mut self) {
        self.check_incognito_expiry();
        let want_listen = self.model.effective_mod_clipboard() || self.model.smooth_lite_active;
        if !self.clipboard.is_incognito() && want_listen && !self.demo_mode {
            self.arm_clipboard_debounce();
        }
    }

    pub(super) fn on_clipboard_captured(&mut self) {
        if self.demo_mode || self.clipboard.is_incognito() {
            return;
        }
        if !self.model.effective_mod_clipboard() {
            if self.model.smooth_lite_active {
                if let Some(RawClipboardCapture::Text(text)) =
                    self.clipboard.snapshot_os_clipboard(self.hwnd)
                {
                    let digest = sha256_hex(text.as_bytes());
                    if !self.clipboard.consume_if_ignored(&digest) {
                        self.try_trigger_smart_clip(&text);
                    }
                }
            }
            return;
        }
        let Some(db) = self.ensure_storage() else {
            return;
        };
        if self
            .clip_capture_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        self.clipboard.cleanup_orphans_once(&db);
        let Some(raw) = self.clipboard.snapshot_os_clipboard(self.hwnd) else {
            self.clip_capture_in_flight.store(false, std::sync::atomic::Ordering::Release);
            return;
        };
        let ignore_hash = self.clipboard.active_ignore_hash();
        let max_texts = self.model.settings.clipboard_max_texts;
        let max_images = self.model.settings.clipboard_max_images;
        let (tx, rx) = mpsc::channel();
        self.clip_capture_rx = Some(rx);
        let busy = Arc::clone(&self.clip_capture_in_flight);
        let busy_err = Arc::clone(&self.clip_capture_in_flight);
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-clip-cap".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let item = ClipboardService::process_raw_capture(
                    raw,
                    ignore_hash.as_deref(),
                    &db,
                    max_texts,
                    max_images,
                );
                busy.store(false, std::sync::atomic::Ordering::Release);
                let _ = tx.send(item);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)), WM_APP_CLIP_CAPTURED, WPARAM(0), LPARAM(0),
                    );
                }
            });
        if spawned.is_err() {
            busy_err.store(false, std::sync::atomic::Ordering::Release);
            self.clip_capture_rx = None;
        }
    }

    pub(super) fn on_clip_captured_ready(&mut self) {
        let Some(rx) = self.clip_capture_rx.take() else {
            return;
        };
        let Some(item) = rx.try_recv().ok().flatten() else {
            return;
        };
        if self.clipboard.consume_if_ignored(&item.content_hash) {
            return;
        }
        let captured_text = (item.kind == ClipboardItemKind::Text).then(|| item.content_text.clone());
        self.model.recent_clip = Some(item);
        if self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
            if self.model.active_tab == HubTab::Clipboard {
                self.reload_clipboard_list();
            }
            self.render_now(false);
        } else if let Some(ref text) = captured_text {
            self.try_trigger_smart_clip(text);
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
                    if self.shelf.add_files(&paths, false) > 0 {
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
            self.render_now(false);
        }
    }

    fn finish_drop(&mut self, x: f32, y: f32) {
        self.demo_mode = false;
        self.sync_shelf_items();
        self.model.active_tab = HubTab::Shelf;
        self.model.trigger_drop_burst(Some((x, y)));
        if self.model.state != IslandState::Expanded {
            self.leave_active_modal_state(IslandState::Expanded);
            self.ensure_stage_mode(StageMode::FullStage);
            self.model.transition_to(IslandState::Expanded);
        }
        self.sync_anim_timer();
    }

    fn send_clip_item_to_shelf(&mut self, item: &ClipboardItem) -> bool {
        let added = match item.kind {
            ClipboardItemKind::Image => {
                let p = Path::new(&item.image_path);
                if p.exists() { self.shelf.add_files(&[p.to_path_buf()], true) > 0 } else { false }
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
            ExpandedAction::HomeDismissRecentClip => self.model.recent_clip = None,
            ExpandedAction::ClipSetFilter(filter) => {
                self.model.clipboard_filter = filter;
                self.model.clipboard_scroll = 0;
                self.reload_clipboard_list();
            }
            ExpandedAction::ClipToggleSearch => self.toggle_clipboard_search(),
            ExpandedAction::ClipToggleIncognito => self.cycle_clipboard_incognito(),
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
                let msg = if self.shelf.items.is_empty() {
                    "No hay elementos para arrastrar"
                } else {
                    "Mantén pulsado «Todo» y arrástralo hacia una carpeta o app"
                };
                self.trigger_toast("Estante", msg, 2.0);
            }
            ExpandedAction::ShelfCompressZip => self.spawn_shelf_zip(),
            ExpandedAction::ShelfPaste => {
                if let Some(data) = ClipboardService::read_clipboard_for_shelf(self.hwnd) {
                    let added = match data {
                        ShelfPasteData::Files(paths) => self.shelf.add_files(&paths, false) > 0,
                        ShelfPasteData::ImagePng(png) => self.shelf.add_png_image(&png, "Pegado").is_some(),
                        ShelfPasteData::Text(text) => self.shelf.add_text_snippet(&text).is_some(),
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
            ExpandedAction::ShelfExtractZip(vis_idx) => self.spawn_shelf_unzip(vis_idx),
            ExpandedAction::ShelfTile(_) => {}
            other => return self.handle_weather_action(other),
        }
        true
    }

    fn spawn_shelf_zip(&mut self) {
        let paths = self.shelf.existing_paths();
        if paths.is_empty() {
            self.trigger_toast("Estante", "Añade archivos primero para crear un ZIP", 2.0);
            return;
        }
        if self
            .zip_in_flight
            .compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed)
            .is_err()
        {
            self.trigger_toast("Estante", "Ya hay una operación ZIP en curso", 2.0);
            return;
        }
        if let Some(out_zip) = self.shelf.next_zip_output_path(&local_time_hhmm().0) {
            self.zip_cancel.store(false, std::sync::atomic::Ordering::Relaxed);
            let cancel = Arc::clone(&self.zip_cancel);
            let busy = Arc::clone(&self.zip_in_flight);
            let busy_err = Arc::clone(&self.zip_in_flight);
            let tx = self.async_tx.clone();
            let hwnd_raw = self.hwnd.0 as isize;
            self.set_internal_live_activity("Comprimiendo ZIP", Some(0), 120);
            self.trigger_toast("Estante", "Comprimiendo (máx 1 GB / 5000 archivos)…", 2.0);
            let spawned = std::thread::Builder::new()
                .name("ailand-shelf-zip".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    struct ResetGuard(Arc<std::sync::atomic::AtomicBool>);
                    impl Drop for ResetGuard {
                        fn drop(&mut self) {
                            self.0.store(false, std::sync::atomic::Ordering::Release);
                        }
                    }
                    let _g = ResetGuard(busy);
                    let tx_prog = tx.clone();
                    let mut on_prog = |pct: u8| {
                        let _ = tx_prog.send(AsyncToast::LiveProgress {
                            title: "Comprimiendo ZIP".into(),
                            progress: Some(pct),
                            ttl_secs: 60,
                        });
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                            );
                        }
                    };
                    let msg = match compress_paths_to_zip_with_progress(&paths, &out_zip, &cancel, &mut on_prog) {
                        Ok(n) => AsyncToast::ShelfZipReady { path: out_zip, ok: true, msg: format!("ZIP creado con {n} elemento(s)") },
                        Err(e) => AsyncToast::ShelfZipReady { path: out_zip, ok: false, msg: e },
                    };
                    let _ = tx.send(msg);
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0),
                        );
                    }
                });
            if spawned.is_err() {
                busy_err.store(false, std::sync::atomic::Ordering::Release);
            }
        } else {
            self.zip_in_flight.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}
