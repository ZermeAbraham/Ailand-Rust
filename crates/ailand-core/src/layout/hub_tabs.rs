//! Clipboard, Shelf, and Weather tab layout geometry for the Minimal Hub.

use crate::productivity::{ClipboardFilter, CLIPBOARD_VISIBLE_ROWS, SHELF_VISIBLE_TILES};

use super::geometry::RectF;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardRowRects {
    pub row_rect: RectF,
    pub pin_btn: RectF,
    pub shelf_btn: RectF,
    pub del_btn: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipboardLayout {
    pub filters: [(ClipboardFilter, RectF); 4],
    pub search_btn: RectF,
    pub incognito_btn: RectF,
    pub clear_btn: RectF,
    pub rows: [ClipboardRowRects; CLIPBOARD_VISIBLE_ROWS],
}

impl ClipboardLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 44.0;
        let bar_h = 22.0;
        let widths = [38.0, 44.0, 50.0, 50.0];
        let mut fx = pill.x + pad_x;
        let mut filters = [(ClipboardFilter::All, RectF::empty()); 4];
        for (i, f) in ClipboardFilter::ALL.into_iter().enumerate() {
            filters[i] = (f, RectF::new(fx, bar_y, widths[i], bar_h));
            fx += widths[i] + 5.0;
        }
        let clear_w = 50.0;
        let incog_w = 64.0;
        let search_w = 88.0;
        let clear_btn = RectF::new(pill.right() - pad_x - clear_w, bar_y, clear_w, bar_h);
        let incognito_btn = RectF::new(clear_btn.x - 5.0 - incog_w, bar_y, incog_w, bar_h);
        let search_btn = RectF::new(incognito_btn.x - 5.0 - search_w, bar_y, search_w, bar_h);

        let mut rows = [ClipboardRowRects {
            row_rect: RectF::empty(),
            pin_btn: RectF::empty(),
            shelf_btn: RectF::empty(),
            del_btn: RectF::empty(),
        }; CLIPBOARD_VISIBLE_ROWS];
        let row_h = 34.0;
        let row_gap = 4.0;
        let btn_s = 22.0;
        let btn_gap = 4.0;
        for (i, slot) in rows.iter_mut().enumerate() {
            let ry = pill.y + 72.0 + i as f32 * (row_h + row_gap);
            let row_rect = RectF::new(pill.x + pad_x, ry, inner_w, row_h);
            let by = ry + (row_h - btn_s) * 0.5;
            let del_btn = RectF::new(row_rect.right() - 4.0 - btn_s, by, btn_s, btn_s);
            let shelf_btn = RectF::new(del_btn.x - btn_gap - btn_s, by, btn_s, btn_s);
            let pin_btn = RectF::new(shelf_btn.x - btn_gap - btn_s, by, btn_s, btn_s);
            *slot = ClipboardRowRects { row_rect, pin_btn, shelf_btn, del_btn };
        }
        Self { filters, search_btn, incognito_btn, clear_btn, rows }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfTileRects {
    pub tile_rect: RectF,
    pub remove_btn: RectF,
    pub extract_btn: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfLayout {
    pub subtitle_rect: RectF,
    pub drag_all_btn: RectF,
    pub zip_btn: RectF,
    pub paste_btn: RectF,
    pub clear_btn: RectF,
    pub grid_rect: RectF,
    pub tiles: [ShelfTileRects; SHELF_VISIBLE_TILES],
}

impl ShelfLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let bar_y = pill.y + 44.0;
        let bar_h = 22.0;
        let gap_btn = 5.0;
        let clear_btn = RectF::new(pill.right() - pad_x - 50.0, bar_y, 50.0, bar_h);
        let paste_btn = RectF::new(clear_btn.x - gap_btn - 48.0, bar_y, 48.0, bar_h);
        let zip_btn = RectF::new(paste_btn.x - gap_btn - 40.0, bar_y, 40.0, bar_h);
        let drag_all_btn = RectF::new(zip_btn.x - gap_btn - 54.0, bar_y, 54.0, bar_h);
        let subtitle_rect = RectF::new(
            pill.x + pad_x,
            bar_y,
            (drag_all_btn.x - 8.0 - (pill.x + pad_x)).max(60.0),
            bar_h,
        );

        let grid_y = pill.y + 74.0;
        let grid_h = 108.0;
        let grid_rect = RectF::new(pill.x + pad_x, grid_y, inner_w, grid_h);
        let cols = SHELF_VISIBLE_TILES;
        let gap = 8.0;
        let tile_w = (inner_w - gap * (cols - 1) as f32) / cols as f32;
        let mut tiles = [ShelfTileRects {
            tile_rect: RectF::empty(),
            remove_btn: RectF::empty(),
            extract_btn: RectF::empty(),
        }; SHELF_VISIBLE_TILES];
        for (i, slot) in tiles.iter_mut().enumerate() {
            let tx = grid_rect.x + i as f32 * (tile_w + gap);
            let tile_rect = RectF::new(tx, grid_y, tile_w, grid_h);
            let remove_btn = RectF::new(tile_rect.right() - 20.0, tile_rect.y + 4.0, 16.0, 16.0);
            let extract_btn = RectF::new(tile_rect.x + 4.0, tile_rect.y + 4.0, 30.0, 16.0);
            *slot = ShelfTileRects { tile_rect, remove_btn, extract_btn };
        }
        Self { subtitle_rect, drag_all_btn, zip_btn, paste_btn, clear_btn, grid_rect, tiles }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherLayout {
    pub hero_rect: RectF,
    pub unit_btn: RectF,
    pub refresh_btn: RectF,
    pub sep1_y: f32,
    pub hourly: [RectF; 6],
    pub sep2_y: f32,
    pub daily: [RectF; 5],
}

impl WeatherLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let hero_rect = RectF::new(pill.x + pad_x, pill.y + 44.0, inner_w, 52.0);
        let refresh_btn = RectF::new(hero_rect.right() - 26.0, hero_rect.y + 12.0, 26.0, 24.0);
        let unit_btn = RectF::new(refresh_btn.x - 6.0 - 38.0, hero_rect.y + 12.0, 38.0, 24.0);

        let sep1_y = pill.y + 99.0;
        let h_gap = 4.0;
        let h_w = (inner_w - h_gap * 5.0) / 6.0;
        let h_y = pill.y + 104.0;
        let h_h = 40.0;
        let mut hourly = [RectF::empty(); 6];
        for (i, slot) in hourly.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (h_w + h_gap), h_y, h_w, h_h);
        }

        let sep2_y = pill.y + 148.0;
        let d_gap = 4.0;
        let d_w = (inner_w - d_gap * 4.0) / 5.0;
        let d_y = pill.y + 153.0;
        let d_h = 34.0;
        let mut daily = [RectF::empty(); 5];
        for (i, slot) in daily.iter_mut().enumerate() {
            *slot = RectF::new(pill.x + pad_x + i as f32 * (d_w + d_gap), d_y, d_w, d_h);
        }

        Self { hero_rect, unit_btn, refresh_btn, sep1_y, hourly, sep2_y, daily }
    }
}
