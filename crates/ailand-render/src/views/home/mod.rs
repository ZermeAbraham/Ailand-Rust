//! Boxless Minimalist Home Split Canvas matching Python `MinimalHubWidget` (NO grey card boxes!).

mod controls;
mod media;
mod widgets;

use ailand_core::{ColorRgba, ExpandedButtons, IslandModel, RectF};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1SolidColorBrush};

use crate::d2d::{BrushCache, CachedBitmap, TextFormats};
use crate::draw::{set_color, to_d2d_rect};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_tab_home_boxless(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    brushes: &mut BrushCache,
    scratch: &mut Vec<u16>,
    text_buf: &mut String,
    formats: &TextFormats,
    pill: RectF,
    model: &IslandModel,
    accent_col: ColorRgba,
    translucent: bool,
    alpha: f32,
    hairline: ColorRgba,
    prim_col: ColorRgba,
    sec_col: ColorRgba,
    artwork: Option<&CachedBitmap>,
) -> Result<()> {
    let btns = ExpandedButtons::for_pill(pill);

    // Single subtle vertical hairline divider separating left & right open panes
    unsafe {
        dc.FillRectangle(
            &to_d2d_rect(RectF::new(
                btns.divider_x,
                btns.divider_top,
                1.0,
                btns.divider_bottom - btns.divider_top,
            )),
            set_color(brush, hairline),
        );
    }

    if model.media.has_media {
        media::paint_home_media(
            dc,
            brush,
            brushes,
            scratch,
            text_buf,
            formats,
            pill,
            &btns,
            model,
            accent_col,
            translucent,
            alpha,
            prim_col,
            sec_col,
            artwork,
        )?;
    } else {
        media::paint_home_idle_left(
            dc,
            brush,
            scratch,
            text_buf,
            formats,
            pill,
            &btns,
            model,
            translucent,
            alpha,
            prim_col,
            sec_col,
        )?;
    }

    widgets::paint_home_right_pane(
        dc,
        brush,
        scratch,
        text_buf,
        formats,
        &btns,
        model,
        translucent,
        alpha,
        prim_col,
        sec_col,
    )
}
