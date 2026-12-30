//! Clamped PBGRA rasterizer for screenshot annotations with single-pass coverage masking
//! for `ShotCmd::Highlight` and safe handling for single-point and out-of-bounds coordinates.

use crate::layout::RectF;

use super::ShotCmd;

const MAX_SEGMENT_STEPS: i32 = 8192;
const HIGHLIGHT_ALPHA: f32 = 0.34;

#[allow(clippy::too_many_arguments)]
#[inline]
fn blend_px(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, b: u8, g: u8, r: u8, alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    if idx + 3 >= buf.len() {
        return;
    }
    let inv = 1.0 - alpha;
    buf[idx] = (buf[idx] as f32 * inv + b as f32 * alpha).clamp(0.0, 255.0) as u8;
    buf[idx + 1] = (buf[idx + 1] as f32 * inv + g as f32 * alpha).clamp(0.0, 255.0) as u8;
    buf[idx + 2] = (buf[idx + 2] as f32 * inv + r as f32 * alpha).clamp(0.0, 255.0) as u8;
    buf[idx + 3] = 255;
}

#[allow(clippy::too_many_arguments)]
fn draw_disc(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, rad: f32, hex: u32, alpha: f32) {
    if !cx.is_finite() || !cy.is_finite() || !rad.is_finite() || w == 0 || h == 0 {
        return;
    }
    let r = ((hex >> 16) & 0xFF) as u8;
    let g = ((hex >> 8) & 0xFF) as u8;
    let b = (hex & 0xFF) as u8;
    let x0 = ((cx - rad).floor() as i32).max(0);
    let y0 = ((cy - rad).floor() as i32).max(0);
    let x1 = ((cx + rad).ceil() as i32).min(w as i32 - 1);
    let y1 = ((cy + rad).ceil() as i32).min(h as i32 - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    let r2 = rad * rad;
    for py in y0..=y1 {
        let dy = py as f32 - cy;
        for px in x0..=x1 {
            let dx = px as f32 - cx;
            if dx * dx + dy * dy <= r2 {
                blend_px(buf, w, h, px, py, b, g, r, alpha);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_segment(buf: &mut [u8], w: u32, h: u32, x0: f32, y0: f32, x1: f32, y1: f32, hex: u32, width: f32, alpha: f32) {
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() || w == 0 || h == 0 {
        return;
    }
    let rad = (width * 0.5).max(1.0);
    // Quick AABB reject when segment is completely outside canvas.
    let min_x = x0.min(x1) - rad;
    let max_x = x0.max(x1) + rad;
    let min_y = y0.min(y1) - rad;
    let max_y = y0.max(y1) + rad;
    if max_x < 0.0 || max_y < 0.0 || min_x >= w as f32 || min_y >= h as f32 {
        return;
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    if len <= 0.001 {
        draw_disc(buf, w, h, x0, y0, rad, hex, alpha);
        return;
    }
    let cx0 = x0.clamp(-(rad + 16.0), w as f32 + rad + 16.0);
    let cy0 = y0.clamp(-(rad + 16.0), h as f32 + rad + 16.0);
    let cx1 = x1.clamp(-(rad + 16.0), w as f32 + rad + 16.0);
    let cy1 = y1.clamp(-(rad + 16.0), h as f32 + rad + 16.0);
    let sdx = cx1 - cx0;
    let sdy = cy1 - cy0;
    let steps = (sdx.hypot(sdy).ceil() as i32).clamp(1, MAX_SEGMENT_STEPS);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        draw_disc(buf, w, h, cx0 + sdx * t, cy0 + sdy * t, rad, hex, alpha);
    }
}

/// Stamps a stroke into a 1-byte-per-pixel coverage mask, then blends ONCE at `HIGHLIGHT_ALPHA`
/// so self-overlapping highlighter strokes never saturate toward opaque.
fn draw_highlight_masked(buf: &mut [u8], w: u32, h: u32, points: &[(f32, f32)], hex: u32, width: f32) {
    if points.is_empty() || w == 0 || h == 0 {
        return;
    }
    let rad = (width * 3.0 * 0.5).max(1.0);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(px, py) in points {
        if px.is_finite() && py.is_finite() {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
    }
    if !min_x.is_finite() {
        return;
    }
    let bx0 = ((min_x - rad).floor() as i32).clamp(0, w as i32 - 1);
    let by0 = ((min_y - rad).floor() as i32).clamp(0, h as i32 - 1);
    let bx1 = ((max_x + rad).ceil() as i32).clamp(0, w as i32 - 1);
    let by1 = ((max_y + rad).ceil() as i32).clamp(0, h as i32 - 1);
    if min_x - rad >= w as f32 || min_y - rad >= h as f32 || max_x + rad < 0.0 || max_y + rad < 0.0 {
        return;
    }
    if bx0 > bx1 || by0 > by1 {
        return;
    }
    let box_w = (bx1 - bx0 + 1) as usize;
    let box_h = (by1 - by0 + 1) as usize;
    let mut mask = vec![0u8; box_w * box_h];
    let r2 = rad * rad;

    let stamp_disc = |mask: &mut [u8], cx: f32, cy: f32| {
        let lx0 = ((cx - rad).floor() as i32).max(bx0);
        let ly0 = ((cy - rad).floor() as i32).max(by0);
        let lx1 = ((cx + rad).ceil() as i32).min(bx1);
        let ly1 = ((cy + rad).ceil() as i32).min(by1);
        if lx0 > lx1 || ly0 > ly1 {
            return;
        }
        for py in ly0..=ly1 {
            let dy = py as f32 - cy;
            let row_off = (py - by0) as usize * box_w;
            for px in lx0..=lx1 {
                let dx = px as f32 - cx;
                if dx * dx + dy * dy <= r2 {
                    mask[row_off + (px - bx0) as usize] = 1;
                }
            }
        }
    };

    if points.len() == 1 {
        let (px, py) = points[0];
        if px.is_finite() && py.is_finite() {
            stamp_disc(&mut mask, px, py);
        }
    } else {
        for pair in points.windows(2) {
            let (x0, y0) = pair[0];
            let (x1, y1) = pair[1];
            if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
                continue;
            }
            let cx0 = x0.clamp(bx0 as f32 - rad, bx1 as f32 + rad);
            let cy0 = y0.clamp(by0 as f32 - rad, by1 as f32 + rad);
            let cx1 = x1.clamp(bx0 as f32 - rad, bx1 as f32 + rad);
            let cy1 = y1.clamp(by0 as f32 - rad, by1 as f32 + rad);
            let dx = cx1 - cx0;
            let dy = cy1 - cy0;
            let steps = (dx.hypot(dy).ceil() as i32).clamp(1, MAX_SEGMENT_STEPS);
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                stamp_disc(&mut mask, cx0 + dx * t, cy0 + dy * t);
            }
        }
    }

    let r = ((hex >> 16) & 0xFF) as u8;
    let g = ((hex >> 8) & 0xFF) as u8;
    let b = (hex & 0xFF) as u8;
    for ly in 0..box_h {
        let py = by0 + ly as i32;
        let row_off = ly * box_w;
        for lx in 0..box_w {
            if mask[row_off + lx] != 0 {
                blend_px(buf, w, h, bx0 + lx as i32, py, b, g, r, HIGHLIGHT_ALPHA);
            }
        }
    }
}

fn pixelate_rect(buf: &mut [u8], w: u32, h: u32, rect: RectF, block_size: u32) {
    let bs = block_size.max(4) as i32;
    let x0 = (rect.x.floor() as i32).clamp(0, w as i32);
    let y0 = (rect.y.floor() as i32).clamp(0, h as i32);
    let x1 = (rect.right().ceil() as i32).clamp(0, w as i32);
    let y1 = (rect.bottom().ceil() as i32).clamp(0, h as i32);
    let mut by = y0;
    while by < y1 {
        let ey = (by + bs).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let ex = (bx + bs).min(x1);
            let mut sb = 0u32;
            let mut sg = 0u32;
            let mut sr = 0u32;
            let mut cnt = 0u32;
            for py in by..ey {
                for px in bx..ex {
                    let i = ((py as u32 * w + px as u32) * 4) as usize;
                    if i + 3 < buf.len() {
                        sb += buf[i] as u32;
                        sg += buf[i + 1] as u32;
                        sr += buf[i + 2] as u32;
                        cnt += 1;
                    }
                }
            }
            if let (Some(ab), Some(ag), Some(ar)) = (sb.checked_div(cnt), sg.checked_div(cnt), sr.checked_div(cnt)) {
                let (ab, ag, ar) = (ab as u8, ag as u8, ar as u8);
                for py in by..ey {
                    for px in bx..ex {
                        let i = ((py as u32 * w + px as u32) * 4) as usize;
                        if i + 3 < buf.len() {
                            buf[i] = ab;
                            buf[i + 1] = ag;
                            buf[i + 2] = ar;
                            buf[i + 3] = 255;
                        }
                    }
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

/// Rasterizes vector annotations (already in pixel coordinates) onto a mutable PBGRA buffer.
pub fn bake_commands_into_pbgra(w: u32, h: u32, pbgra: &mut [u8], cmds: &[ShotCmd]) {
    for cmd in cmds {
        match cmd {
            ShotCmd::Blur { rect, block_size } => pixelate_rect(pbgra, w, h, *rect, *block_size),
            ShotCmd::Pen { points, color, width } => {
                if points.len() == 1 {
                    draw_disc(pbgra, w, h, points[0].0, points[0].1, (*width * 0.5).max(1.0), *color, 1.0);
                } else {
                    for pair in points.windows(2) {
                        draw_segment(pbgra, w, h, pair[0].0, pair[0].1, pair[1].0, pair[1].1, *color, *width, 1.0);
                    }
                }
            }
            ShotCmd::Highlight { points, color, width } => {
                draw_highlight_masked(pbgra, w, h, points, *color, *width);
            }
            ShotCmd::Rect { rect, color, width } => {
                let (x0, y0, x1, y1) = (rect.x, rect.y, rect.right(), rect.bottom());
                draw_segment(pbgra, w, h, x0, y0, x1, y0, *color, *width, 1.0);
                draw_segment(pbgra, w, h, x1, y0, x1, y1, *color, *width, 1.0);
                draw_segment(pbgra, w, h, x1, y1, x0, y1, *color, *width, 1.0);
                draw_segment(pbgra, w, h, x0, y1, x0, y0, *color, *width, 1.0);
            }
            ShotCmd::Arrow { x0, y0, x1, y1, color, width } => {
                draw_segment(pbgra, w, h, *x0, *y0, *x1, *y1, *color, *width, 1.0);
                let ang = (y1 - y0).atan2(x1 - x0);
                let len = (*width * 3.8).max(12.0);
                let (ax, ay) = (x1 - len * (ang - 0.5).cos(), y1 - len * (ang - 0.5).sin());
                let (bx, by) = (x1 - len * (ang + 0.5).cos(), y1 - len * (ang + 0.5).sin());
                draw_segment(pbgra, w, h, *x1, *y1, ax, ay, *color, *width, 1.0);
                draw_segment(pbgra, w, h, *x1, *y1, bx, by, *color, *width, 1.0);
            }
            ShotCmd::Step { x, y, color, radius, .. } => {
                draw_disc(pbgra, w, h, *x, *y, *radius + 1.5, 0xFFFFFF, 0.95);
                draw_disc(pbgra, w, h, *x, *y, *radius, *color, 1.0);
            }
            ShotCmd::Text { .. } => {
                // Text glyphs are rendered crisply by DirectWrite during overlay capture/display.
            }
        }
    }
}
