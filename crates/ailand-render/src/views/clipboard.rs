//! Boxless flat hairline Clipboard list (3 visible rows, scrollable with mouse wheel).

use ailand_core::{
    ColorRgba, ClipboardItemKind, ClipboardLayout, ExpandedAction, IslandModel, RectF,
    CLIPBOARD_VISIBLE_ROWS,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::Vector2;

use crate::draw::paint_rounded_bitmap;
use super::{draw_text, rounded_rect, set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_clipboard_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
    clip_thumbs: &[(i64, ID2D1Bitmap1)],
) -> Result<()> {
    let layout = ClipboardLayout::for_pill(pill);

    // Borderless filter links + subtle Incognito/Clear chips
    for (filter, rect) in layout.filters {
        let active = model.clipboard_filter == filter;
        let hov = model.hovered_action == Some(ExpandedAction::ClipSetFilter(filter));
        draw_text(
            dc,
            scratch,
            brush,
            if active {
                prim_col
            } else if hov {
                prim_col.with_alpha(0.85 * alpha)
            } else {
                sec_col
            },
            translucent,
            filter.label(),
            if active { &formats.chip } else { &formats.tiny },
            rect,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }

    let incog = model.clipboard_incognito;
    let search_active = model.clipboard_search_active;
    let search_hov = model.hovered_action == Some(ExpandedAction::ClipToggleSearch);
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(layout.search_btn, 10.0),
            set_color(
                brush,
                if search_active {
                    accent_col.with_alpha(0.30 * alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, if search_hov { 0.14 } else { 0.065 } * alpha)
                },
            ),
        );
        dc.FillRoundedRectangle(
            &rounded_rect(layout.incognito_btn, 10.0),
            set_color(
                brush,
                if incog {
                    ColorRgba::from_hex(0xF59E0B, 0.28 * alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha)
                },
            ),
        );
        dc.FillRoundedRectangle(
            &rounded_rect(layout.clear_btn, 10.0),
            set_color(
                brush,
                if model.hovered_action == Some(ExpandedAction::ClipClearUnpinned) {
                    ColorRgba::from_hex(0xEF4444, 0.26 * alpha)
                } else {
                    ColorRgba::new(1.0, 1.0, 1.0, 0.065 * alpha)
                },
            ),
        );
    }
    let search_lbl = if !model.clipboard_search.is_empty() {
        format!("⌕ {}", model.clipboard_search)
    } else if search_active {
        "Escribe…".to_string()
    } else {
        "Buscar".to_string()
    };
    draw_text(
        dc,
        scratch,
        brush,
        if search_active || !model.clipboard_search.is_empty() { prim_col } else { sec_col },
        false,
        &search_lbl,
        &formats.tiny,
        RectF::new(layout.search_btn.x + 6.0, layout.search_btn.y, layout.search_btn.w - 12.0, layout.search_btn.h),
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        if incog { ColorRgba::from_hex(0xFDE68A, alpha) } else { sec_col },
        false,
        &model.clipboard_incognito_label,
        &formats.tiny,
        layout.incognito_btn,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        false,
        "Limpiar",
        &formats.tiny,
        layout.clear_btn,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let visible = model.visible_clipboard_count();
    if visible == 0 {
        draw_text(
            dc,
            scratch,
            brush,
            sec_col,
            translucent,
            if incog {
                "Modo incógnito activo — no se guarda historial"
            } else {
                "Copia texto o imágenes para verlos aquí"
            },
            &formats.label,
            RectF::new(pill.x + 18.0, pill.y + 82.0, pill.w - 36.0, 90.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
        return Ok(());
    }

    for i in 0..visible.min(CLIPBOARD_VISIBLE_ROWS) {
        let item = &model.clipboard_items[model.clipboard_scroll + i];
        let rr = layout.rows[i];
        let row_hov = matches!(
            model.hovered_action,
            Some(
                ExpandedAction::ClipCopy(idx)
                    | ExpandedAction::ClipTogglePin(idx)
                    | ExpandedAction::ClipSendToShelf(idx)
                    | ExpandedAction::ClipDelete(idx)
            ) if idx == i
        );
        if row_hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(rr.row_rect, 8.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.06 * alpha)),
                );
            }
        }
        if i > 0 {
            unsafe {
                dc.FillRectangle(
                    &to_d2d_rect(RectF::new(
                        rr.row_rect.x + 4.0,
                        rr.row_rect.y - 2.0,
                        rr.row_rect.w - 8.0,
                        1.0,
                    )),
                    set_color(brush, hairline),
                );
            }
        }

        let thumb_bmp = if item.kind == ClipboardItemKind::Image {
            clip_thumbs.iter().find(|(id, _)| *id == item.id).map(|(_, b)| b)
        } else {
            None
        };
        let badge_r = if let Some(bmp) = thumb_bmp {
            let tr = RectF::new(rr.row_rect.x + 4.0, rr.row_rect.center_y() - 13.0, 26.0, 26.0);
            let _ = paint_rounded_bitmap(dc, bmp, tr, 5.0, alpha);
            tr
        } else {
            let br = RectF::new(rr.row_rect.x + 4.0, rr.row_rect.center_y() - 8.0, 28.0, 16.0);
            let (badge_col, badge_txt) = match item.kind {
                ClipboardItemKind::Image => (ColorRgba::from_hex(0xEC4899, 0.28 * alpha), "IMG"),
                ClipboardItemKind::Text => (ColorRgba::from_hex(0x38BDF8, 0.24 * alpha), "TXT"),
            };
            unsafe {
                dc.FillRoundedRectangle(&rounded_rect(br, 5.0), set_color(brush, badge_col));
            }
            draw_text(
                dc,
                scratch,
                brush,
                prim_col,
                false,
                badge_txt,
                &formats.tiny,
                br,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            br
        };

        let text_x = badge_r.right() + 9.0;
        let text_w = (rr.pin_btn.x - 8.0 - text_x).max(40.0);
        draw_text(
            dc,
            scratch,
            brush,
            prim_col,
            translucent,
            &item.preview_line(),
            &formats.sub,
            RectF::new(text_x, rr.row_rect.y, text_w, rr.row_rect.h),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        paint_clip_mini_icon(
            dc,
            brush,
            rr.pin_btn,
            ClipMiniIcon::Pin,
            item.pinned,
            model.hovered_action == Some(ExpandedAction::ClipTogglePin(i)),
            accent_col,
            alpha,
        );
        paint_clip_mini_icon(
            dc,
            brush,
            rr.shelf_btn,
            ClipMiniIcon::ToShelf,
            false,
            model.hovered_action == Some(ExpandedAction::ClipSendToShelf(i)),
            ColorRgba::from_hex(0x38BDF8, 1.0),
            alpha,
        );
        paint_clip_mini_icon(
            dc,
            brush,
            rr.del_btn,
            ClipMiniIcon::Delete,
            false,
            model.hovered_action == Some(ExpandedAction::ClipDelete(i)),
            ColorRgba::from_hex(0xEF4444, 1.0),
            alpha,
        );
    }

    let total = model.clipboard_items.len();
    if total > CLIPBOARD_VISIBLE_ROWS {
        let top = layout.rows[0].row_rect.y;
        let bot = layout.rows[CLIPBOARD_VISIBLE_ROWS - 1].row_rect.bottom();
        let track_h = (bot - top).max(16.0);
        let max_scroll = (total - CLIPBOARD_VISIBLE_ROWS).max(1) as f32;
        let frac = (model.clipboard_scroll as f32 / max_scroll).clamp(0.0, 1.0);
        let thumb_h = ((CLIPBOARD_VISIBLE_ROWS as f32 / total as f32) * track_h).clamp(18.0, track_h);
        let thumb_y = top + (track_h - thumb_h) * frac;
        let tx = pill.right() - 10.0;
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(tx, top, 3.0, track_h), 1.5),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.08 * alpha)),
            );
            dc.FillRoundedRectangle(
                &rounded_rect(RectF::new(tx, thumb_y, 3.0, thumb_h), 1.5),
                set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.34 * alpha)),
            );
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ClipMiniIcon { Pin, ToShelf, Delete }

#[allow(clippy::too_many_arguments)]
fn paint_clip_mini_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    icon: ClipMiniIcon,
    active: bool,
    hovered: bool,
    tint: ColorRgba,
    alpha: f32,
) {
    if active || hovered {
        unsafe {
            dc.FillRoundedRectangle(
                &rounded_rect(rect, 6.0),
                set_color(
                    brush,
                    tint.with_alpha(if active { 0.30 * alpha } else { 0.22 * alpha }),
                ),
            );
        }
    }
    let fg = set_color(
        brush,
        if active || hovered {
            ColorRgba::new(0.98, 0.98, 1.0, alpha)
        } else {
            ColorRgba::new(0.84, 0.86, 0.90, 0.65 * alpha)
        },
    );
    let cx = rect.center_x();
    let cy = rect.center_y();
    unsafe {
        match icon {
            ClipMiniIcon::Pin => {
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 3.2, cy - 4.0, 6.4, 3.6), 1.4),
                    fg,
                );
                dc.FillRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 4.4, cy - 0.5, 8.8, 1.6), 0.8),
                    fg,
                );
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy + 1.1 },
                    Vector2 { X: cx, Y: cy + 4.8 },
                    fg,
                    1.3,
                    None,
                );
            }
            ClipMiniIcon::ToShelf => {
                dc.DrawLine(
                    Vector2 { X: cx - 3.2, Y: cy + 3.2 },
                    Vector2 { X: cx + 3.2, Y: cy - 3.2 },
                    fg,
                    1.35,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx - 0.6, Y: cy - 3.2 },
                    Vector2 { X: cx + 3.2, Y: cy - 3.2 },
                    fg,
                    1.35,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + 3.2, Y: cy - 3.2 },
                    Vector2 { X: cx + 3.2, Y: cy + 0.6 },
                    fg,
                    1.35,
                    None,
                );
            }
            ClipMiniIcon::Delete => {
                dc.DrawLine(
                    Vector2 { X: cx - 3.0, Y: cy - 3.0 },
                    Vector2 { X: cx + 3.0, Y: cy + 3.0 },
                    fg,
                    1.3,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx + 3.0, Y: cy - 3.0 },
                    Vector2 { X: cx - 3.0, Y: cy + 3.0 },
                    fg,
                    1.3,
                    None,
                );
            }
        }
    }
}
