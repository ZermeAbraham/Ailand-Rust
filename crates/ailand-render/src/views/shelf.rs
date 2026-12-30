//! Clean horizontal desktop-shortcut Shelf (5 visible tiles) and zero-PushLayer drag overlays.

use std::fmt::Write;

use ailand_core::{
    format_file_size, shelf_badge_label, ColorRgba, ExpandedAction, IslandModel, RectF, ShelfKind,
    ShelfLayout, SHELF_VISIBLE_TILES,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use super::{draw_text, rounded_rect, set_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_shelf_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let layout = ShelfLayout::for_pill(pill);
    let total = model.shelf_items.len();
    let sub_txt = if total == 0 {
        "Arrastra archivos, imágenes o notas aquí"
    } else {
        text_buf.clear();
        let _ = write!(text_buf, "{total} archivo(s) · Arrastra hacia fuera o doble clic");
        text_buf.as_str()
    };
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        sub_txt,
        &formats.sub,
        layout.subtitle_rect,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let has_items = total > 0;
    for (rect, label, action, danger, enabled) in [
        (layout.drag_all_btn, "Todo", ExpandedAction::ShelfDragAll, false, has_items),
        (layout.zip_btn, "ZIP", ExpandedAction::ShelfCompressZip, false, has_items),
        (layout.paste_btn, "Pegar", ExpandedAction::ShelfPaste, false, true),
        (layout.clear_btn, "Vaciar", ExpandedAction::ShelfClearAll, true, has_items),
    ] {
        let hov = enabled && model.hovered_action == Some(action);
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(rect, 10.0),
                set_color(
                    brush,
                    if hov && danger {
                        ColorRgba::from_hex(0xEF4444, 0.28 * alpha)
                    } else if hov {
                        accent_col.with_alpha(0.28 * alpha)
                    } else {
                        ColorRgba::new(1.0, 1.0, 1.0, (if enabled { 0.065 } else { 0.03 }) * alpha)
                    },
                ),
            );
        }
        draw_text(
            dc,
            scratch,
            brush,
            if hov {
                prim_col
            } else if enabled {
                sec_col
            } else {
                sec_col.with_alpha(0.38 * alpha)
            },
            false,
            label,
            &formats.tiny,
            rect,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }

    let visible = model.visible_shelf_count();
    if visible == 0 {
        paint_upload_arrow(
            dc,
            brush,
            layout.grid_rect.center_x(),
            layout.grid_rect.center_y() - 10.0,
            accent_col.with_alpha(0.85 * alpha),
        );
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            "Suelta aquí o pulsa «Pegar»",
            &formats.sub,
            RectF::new(
                layout.grid_rect.x,
                layout.grid_rect.center_y() + 14.0,
                layout.grid_rect.w,
                20.0,
            ),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        return Ok(());
    }

    for i in 0..visible.min(SHELF_VISIBLE_TILES) {
        let item = &model.shelf_items[model.shelf_scroll + i];
        let tr = layout.tiles[i];
        let hov = matches!(
            model.hovered_action,
            Some(ExpandedAction::ShelfTile(idx) | ExpandedAction::ShelfRemove(idx)) if idx == i
        );
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(tr.tile_rect, 12.0),
                set_color(
                    brush,
                    ColorRgba::new(1.0, 1.0, 1.0, if hov { 0.10 * alpha } else { 0.045 * alpha }),
                ),
            );
        }
        let badge_col = match item.kind {
            ShelfKind::Folder => ColorRgba::from_hex(0xF59E0B, 0.30 * alpha),
            ShelfKind::Image => ColorRgba::from_hex(0xEC4899, 0.28 * alpha),
            ShelfKind::Text => ColorRgba::from_hex(0x38BDF8, 0.26 * alpha),
            ShelfKind::File => ColorRgba::from_hex(0x94A3B8, 0.24 * alpha),
        };
        let icon_r = RectF::new(tr.tile_rect.center_x() - 22.0, tr.tile_rect.y + 18.0, 44.0, 32.0);
        unsafe {
            dc.FillRoundedRectangle(&rounded_rect(icon_r, 8.0), set_color(brush, badge_col));
        }
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            false,
            &shelf_badge_label(item),
            &formats.tiny,
            icon_r,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;

        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &item.name,
            &formats.metric_lbl,
            RectF::new(tr.tile_rect.x + 5.0, tr.tile_rect.y + 58.0, tr.tile_rect.w - 10.0, 18.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        let meta = if item.kind == ShelfKind::Folder {
            "Carpeta".to_string()
        } else {
            format_file_size(item.size_bytes)
        };
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            &meta,
            &formats.tiny,
            RectF::new(tr.tile_rect.x + 5.0, tr.tile_rect.y + 76.0, tr.tile_rect.w - 10.0, 16.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;

        let is_zip = item.kind == ShelfKind::File
            && item.name.to_ascii_lowercase().ends_with(".zip");
        if is_zip {
            let ext_hov = model.hovered_action == Some(ExpandedAction::ShelfExtractZip(i));
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(tr.extract_btn, 6.0),
                    set_color(
                        brush,
                        if ext_hov {
                            accent_col.with_alpha(0.68 * alpha)
                        } else {
                            ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha)
                        },
                    ),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col,
                false,
                "Ext",
                &formats.tiny,
                tr.extract_btn,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }

        let rem_hov = model.hovered_action == Some(ExpandedAction::ShelfRemove(i));
        if rem_hov || hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(tr.remove_btn, 8.0),
                    set_color(
                        brush,
                        if rem_hov {
                            ColorRgba::from_hex(0xEF4444, 0.72 * alpha)
                        } else {
                            ColorRgba::new(1.0, 1.0, 1.0, 0.14 * alpha)
                        },
                    ),
                );
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col,
                false,
                "×",
                &formats.tiny,
                tr.remove_btn,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
        }
    }

    if total > SHELF_VISIBLE_TILES {
        let track_x = layout.grid_rect.x;
        let track_y = layout.grid_rect.bottom() + 6.0;
        let track_w = layout.grid_rect.w;
        let max_scroll = (total - SHELF_VISIBLE_TILES).max(1) as f32;
        let frac = (model.shelf_scroll as f32 / max_scroll).clamp(0.0, 1.0);
        let thumb_w = ((SHELF_VISIBLE_TILES as f32 / total as f32) * track_w).clamp(28.0, track_w);
        let thumb_x = track_x + (track_w - thumb_w) * frac;
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(track_x, track_y, track_w, 3.0), 1.5),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)),
            );
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(thumb_x, track_y, thumb_w, 3.0), 1.5),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.34 * alpha)),
            );
        }
    }
    Ok(())
}

pub(super) fn paint_upload_arrow(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    col: ColorRgba,
) {
    let b = set_color(brush, col);
    unsafe {
        dc.DrawLine(
            Vector2 { X: cx, Y: cy + 9.0 },
            Vector2 { X: cx, Y: cy - 8.0 },
            b,
            2.1,
            None,
        );
        dc.DrawLine(
            Vector2 { X: cx - 7.0, Y: cy - 1.5 },
            Vector2 { X: cx, Y: cy - 8.5 },
            b,
            2.1,
            None,
        );
        dc.DrawLine(
            Vector2 { X: cx + 7.0, Y: cy - 1.5 },
            Vector2 { X: cx, Y: cy - 8.5 },
            b,
            2.1,
            None,
        );
        dc.DrawLine(
            Vector2 { X: cx - 10.0, Y: cy + 12.0 },
            Vector2 { X: cx + 10.0, Y: cy + 12.0 },
            b,
            1.8,
            None,
        );
    }
}
