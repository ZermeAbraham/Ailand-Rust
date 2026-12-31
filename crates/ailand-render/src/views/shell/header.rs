//! Borderless expanded hub header with dynamic text tabs and icon buttons.

use ailand_core::{ColorRgba, ExpandedAction, ExpandedHeaderLayout, HubTab, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, DWRITE_TEXT_ALIGNMENT_LEADING};
use windows_numerics::Vector2;

use crate::d2d::{measure_one_line, TextFormats};
use crate::draw::{draw_text, rounded_rect, set_color};

fn tab_cache_idx(tab: HubTab) -> usize {
    match tab {
        HubTab::Home => 0,
        HubTab::Clipboard => 1,
        HubTab::Shelf => 2,
        HubTab::Weather => 3,
        HubTab::Vault => 4,
        HubTab::Discord => 5,
        HubTab::Timer => 6,
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::views) fn paint_expanded_header(
    dc: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    scratch: &mut Vec<u16>,
    tab_widths: &mut [Option<f32>; 7],
    formats: &TextFormats,
    pill: RectF,
    model: &IslandModel,
    translucent: bool,
    alpha: f32,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
) -> Result<()> {
    let modules = model.effective_modules();
    let header = ExpandedHeaderLayout::for_pill_with_modules_and_timer(
        pill,
        modules,
        model.express_timer.is_some(),
    );
    for &(tab, rect) in header.active_tabs() {
        let active = model.active_tab == tab;
        let hovered = model.hovered_action == Some(ExpandedAction::SelectTab(tab));
        draw_text(
            dc,
            scratch,
            brush,
            if active || hovered { prim_col } else { sec_col },
            translucent,
            tab.label(),
            if active { &formats.label } else { &formats.chip },
            RectF::new(rect.x, rect.y - 1.0, rect.w, 20.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        if active {
            let idx = tab_cache_idx(tab);
            let text_w = match tab_widths[idx] {
                Some(w) => w,
                None => {
                    let w = measure_one_line(dwrite, scratch, tab.label(), &formats.label.leading);
                    tab_widths[idx] = Some(w);
                    w
                }
            };
            let dot_x = rect.x + (text_w * 0.5).min(rect.w * 0.5);
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: dot_x, Y: rect.bottom() - 2.0 },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    set_color(brush, prim_col),
                );
            }
        }
    }

    if model.privacy.show_expanded_chip() {
        let priv_hov = model.hovered_action == Some(ExpandedAction::ToggleMicMute);
        crate::views::privacy::paint_expanded_privacy_chip(
            dc,
            brush,
            scratch,
            formats,
            header.privacy_btn,
            model,
            translucent,
            priv_hov,
            alpha,
        )?;
    }

    for (rect, action, kind) in [
        (header.gamebar_btn, ExpandedAction::OpenGameBar, HeaderIcon::Gamepad),
        (header.settings_btn, ExpandedAction::OpenSettings, HeaderIcon::Gear),
    ] {
        let hov = model.hovered_action == Some(action);
        if hov {
            unsafe {
                dc.FillRoundedRectangle(
                    &rounded_rect(rect, 13.0),
                    set_color(brush, ColorRgba::new(1.0, 1.0, 1.0, 0.11 * alpha)),
                );
            }
        }
        paint_header_icon(
            dc,
            brush,
            rect.center_x(),
            rect.center_y(),
            kind,
            if hov { prim_col } else { sec_col.with_alpha(0.82 * alpha) },
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum HeaderIcon {
    Gamepad,
    Gear,
}

fn paint_header_icon(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    kind: HeaderIcon,
    c: ColorRgba,
) {
    let b = set_color(brush, c);
    unsafe {
        match kind {
            HeaderIcon::Gamepad => {
                dc.DrawRoundedRectangle(
                    &rounded_rect(RectF::new(cx - 7.0, cy - 4.2, 14.0, 8.4), 3.6),
                    b,
                    1.25,
                    None,
                );
                dc.DrawLine(Vector2 { X: cx - 4.2, Y: cy }, Vector2 { X: cx - 1.8, Y: cy }, b, 1.1, None);
                dc.DrawLine(Vector2 { X: cx - 3.0, Y: cy - 1.2 }, Vector2 { X: cx - 3.0, Y: cy + 1.2 }, b, 1.1, None);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 3.0, Y: cy - 0.8 }, radiusX: 0.9, radiusY: 0.9 }, b);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 4.4, Y: cy + 0.9 }, radiusX: 0.9, radiusY: 0.9 }, b);
            }
            HeaderIcon::Gear => {
                dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.0, radiusY: 4.0 }, b, 1.35, None);
                for k in 0..6 {
                    let a = k as f32 * std::f32::consts::FRAC_PI_3;
                    dc.DrawLine(
                        Vector2 { X: cx + a.cos() * 4.5, Y: cy + a.sin() * 4.5 },
                        Vector2 { X: cx + a.cos() * 6.5, Y: cy + a.sin() * 6.5 },
                        b,
                        1.4,
                        None,
                    );
                }
            }
        }
    }
}
