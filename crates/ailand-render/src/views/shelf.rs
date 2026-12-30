//! Clean horizontal desktop-shortcut Shelf (5 visible tiles) and zero-PushLayer drag overlays.

use ailand_core::{
    format_file_size, shelf_badge_label, ColorRgba, ExpandedAction, IslandModel, RectF, ShelfKind,
    ShelfLayout, SHELF_VISIBLE_TILES,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_BRUSH_PROPERTIES, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::d2d::BrushCache;
use super::{draw_text, rounded_rect, set_color, to_d2d_color};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_shelf_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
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
        "Arrastra archivos, imágenes o notas aquí".to_string()
    } else {
        format!("{total} archivo(s) · Arrastra hacia fuera o doble clic")
    };
    draw_text(
        dc,
        scratch,
        brush,
        sec_col,
        translucent,
        &sub_txt,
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
    Ok(())
}

fn paint_upload_arrow(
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

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_drag_overlay(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    formats: &crate::d2d::TextFormats,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    pos_dip: Option<(f32, f32)>,
) -> Result<()> {
    unsafe {
        dc.FillRoundedRectangle(
            &rounded_rect(pill, radius),
            set_color(brush, ColorRgba::new(0.02, 0.03, 0.06, 0.66)),
        );
    }
    let (sx, sy) = pos_dip.unwrap_or((pill.center_x(), pill.center_y()));
    brushes.fill_soft_spot(
        dc,
        pill,
        radius,
        sx.clamp(pill.x, pill.right()),
        sy.clamp(pill.y, pill.bottom()),
        (pill.w * 0.42).max(60.0),
        (pill.h * 0.72).max(50.0),
        accent,
        0.52,
    )?;
    unsafe {
        dc.DrawRoundedRectangle(
            &rounded_rect(pill, radius),
            set_color(brush, accent.with_alpha(0.75)),
            1.4,
            None,
        );
    }
    paint_upload_arrow(
        dc,
        brush,
        pill.center_x(),
        pill.center_y() - (if pill.h > 80.0 { 12.0 } else { 2.0 }),
        ColorRgba::new(1.0, 1.0, 1.0, 0.94),
    );
    if pill.h > 80.0 {
        draw_text(
            dc,
            scratch,
            brush,
            ColorRgba::new(0.98, 0.98, 1.0, 0.96),
            true,
            "Suelta para añadir al Estante",
            &formats.clock,
            RectF::new(pill.x + 20.0, pill.center_y() + 10.0, pill.w - 40.0, 24.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;
    }
    Ok(())
}

pub(super) fn paint_drop_burst(
    dc: &ID2D1DeviceContext,
    pill: RectF,
    radius: f32,
    accent: ColorRgba,
    progress: f32,
    origin_dip: Option<(f32, f32)>,
) -> Result<()> {
    let t = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let fade = (1.0 - t).max(0.0);
    let (ox, oy) = origin_dip.unwrap_or((pill.center_x(), pill.center_y()));
    let ring_r = (14.0 + pill.w.max(pill.h) * 0.62 * ease).max(16.0);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: to_d2d_color(accent.with_alpha(0.24 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.72, color: to_d2d_color(accent.with_alpha(0.05 * fade)) },
        D2D1_GRADIENT_STOP { position: 0.86, color: to_d2d_color(accent.with_alpha(0.68 * fade)) },
        D2D1_GRADIENT_STOP {
            position: 0.94,
            color: to_d2d_color(ColorRgba::new(1.0, 1.0, 1.0, 0.45 * fade)),
        },
        D2D1_GRADIENT_STOP { position: 1.0, color: to_d2d_color(accent.with_alpha(0.0)) },
    ];
    let collection = unsafe {
        ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: Vector2 { X: ox, Y: oy },
        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
        radiusX: ring_r,
        radiusY: ring_r,
    };
    let b_props = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
    let brush: ID2D1RadialGradientBrush =
        unsafe { dc.CreateRadialGradientBrush(&props, Some(&b_props), &collection)? };
    unsafe {
        dc.FillRoundedRectangle(&rounded_rect(pill, radius), &brush);
    }
    Ok(())
}
