//! Pure vector model and PBGRA rasterizer for the 1:1 Screenshot Editor.
//! Supports 8 tools (`Pen`, `Highlight`, `Arrow`, `Rect`, `Blur`, `Crop`, `Step`, `Text`),
//! 6 colors, 3 stroke widths, zoom/pan, and bounded Undo/Redo (zero OS dependencies).

use crate::layout::RectF;

pub const SHOT_MAX_UNDO: usize = 60;

/// Palette `(hex_rgb, label)` matching the 6 colors of the screenshot editor.
pub const SHOT_COLORS: [(u32, &str); 6] = [
    (0xE0526D, "Vino"),
    (0xEF4444, "Rojo"),
    (0xF59E0B, "Ámbar"),
    (0x22C55E, "Verde"),
    (0x38BDF8, "Cian"),
    (0xFFFFFF, "Blanco"),
];

/// Stroke presets `(label, width_dip)`.
pub const SHOT_STROKES: [(&str, f32); 3] = [("S", 2.2), ("M", 3.8), ("L", 6.2)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShotTool {
    #[default]
    Select,
    Pen,
    Highlight,
    Arrow,
    Rect,
    Blur,
    Crop,
    Step,
    Text,
}

impl ShotTool {
    pub const ALL: [(ShotTool, &'static str, &'static str); 8] = [
        (ShotTool::Pen, "Lápiz", "1"),
        (ShotTool::Highlight, "Marc.", "2"),
        (ShotTool::Arrow, "Flecha", "3"),
        (ShotTool::Rect, "Rect.", "4"),
        (ShotTool::Blur, "Difum.", "5"),
        (ShotTool::Crop, "Recort.", "6"),
        (ShotTool::Step, "Pasos", "7"),
        (ShotTool::Text, "Texto", "8"),
    ];

    pub fn from_digit_key(vk: usize) -> Option<Self> {
        match vk {
            0x31 => Some(ShotTool::Pen),
            0x32 => Some(ShotTool::Highlight),
            0x33 => Some(ShotTool::Arrow),
            0x34 => Some(ShotTool::Rect),
            0x35 => Some(ShotTool::Blur),
            0x36 => Some(ShotTool::Crop),
            0x37 => Some(ShotTool::Step),
            0x38 => Some(ShotTool::Text),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShotCmd {
    Pen { points: Vec<(f32, f32)>, color: u32, width: f32 },
    Highlight { points: Vec<(f32, f32)>, color: u32, width: f32 },
    Arrow { x0: f32, y0: f32, x1: f32, y1: f32, color: u32, width: f32 },
    Rect { rect: RectF, color: u32, width: f32 },
    Blur { rect: RectF, block_size: u32 },
    Step { x: f32, y: f32, number: u32, color: u32, radius: f32 },
    Text { x: f32, y: f32, text: String, color: u32, size: f32 },
}

/// Pure editing state for the screenshot annotation overlay.
#[derive(Debug, Clone)]
pub struct ShotEditorModel {
    pub tool: ShotTool,
    pub color_idx: usize,
    pub stroke_idx: usize,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub crop_rect: Option<RectF>,
    pub next_step: u32,
    pub undo_stack: Vec<ShotCmd>,
    pub redo_stack: Vec<ShotCmd>,
    pub active_cmd: Option<ShotCmd>,
    pub text_editing: Option<(f32, f32, String)>,
}

impl Default for ShotEditorModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ShotEditorModel {
    pub fn new() -> Self {
        Self {
            tool: ShotTool::Select,
            color_idx: 0,
            stroke_idx: 1,
            zoom: 1.0,
            pan: (0.0, 0.0),
            crop_rect: None,
            next_step: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            active_cmd: None,
            text_editing: None,
        }
    }

    pub fn active_color_hex(&self) -> u32 {
        SHOT_COLORS[self.color_idx.min(SHOT_COLORS.len() - 1)].0
    }

    pub fn active_stroke_w(&self) -> f32 {
        SHOT_STROKES[self.stroke_idx.min(SHOT_STROKES.len() - 1)].1
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn push_cmd(&mut self, cmd: ShotCmd) {
        if let ShotCmd::Step { number, .. } = cmd {
            self.next_step = self.next_step.max(number + 1);
        }
        self.undo_stack.push(cmd);
        if self.undo_stack.len() > SHOT_MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        if let Some(cmd) = self.undo_stack.pop() {
            if let ShotCmd::Step { .. } = cmd {
                self.next_step = self.next_step.saturating_sub(1).max(1);
            }
            self.redo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(cmd) = self.redo_stack.pop() {
            if let ShotCmd::Step { number, .. } = cmd {
                self.next_step = self.next_step.max(number + 1);
            }
            self.undo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
    }

    pub fn adjust_zoom(&mut self, step_up: bool) {
        let factor = if step_up { 1.15 } else { 1.0 / 1.15 };
        self.zoom = (self.zoom * factor).clamp(0.5, 4.0);
        if (self.zoom - 1.0).abs() < 0.04 {
            self.zoom = 1.0;
            self.pan = (0.0, 0.0);
        }
    }

    /// Commits the current `crop_rect` inside `current_sel`, clamping to valid bounds.
    pub fn commit_crop(&mut self, current_sel: RectF) -> Option<RectF> {
        let cr = self.crop_rect.take()?;
        let x0 = cr.x.max(current_sel.x);
        let y0 = cr.y.max(current_sel.y);
        let x1 = cr.right().min(current_sel.right());
        let y1 = cr.bottom().min(current_sel.bottom());
        if x1 - x0 < 12.0 || y1 - y0 < 12.0 {
            return None;
        }
        Some(RectF::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.undo_stack.shrink_to_fit();
        self.redo_stack.clear();
        self.redo_stack.shrink_to_fit();
        self.active_cmd = None;
        self.text_editing = None;
        self.crop_rect = None;
    }
}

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
    let r = ((hex >> 16) & 0xFF) as u8;
    let g = ((hex >> 8) & 0xFF) as u8;
    let b = (hex & 0xFF) as u8;
    let ri = rad.ceil() as i32;
    let r2 = rad * rad;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            if (dx * dx + dy * dy) as f32 <= r2 {
                blend_px(buf, w, h, cx.round() as i32 + dx, cy.round() as i32 + dy, b, g, r, alpha);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_segment(buf: &mut [u8], w: u32, h: u32, x0: f32, y0: f32, x1: f32, y1: f32, hex: u32, width: f32, alpha: f32) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.hypot(dy).ceil().max(1.0) as i32;
    let rad = (width * 0.5).max(1.0);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        draw_disc(buf, w, h, x0 + dx * t, y0 + dy * t, rad, hex, alpha);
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
                for pair in points.windows(2) {
                    draw_segment(pbgra, w, h, pair[0].0, pair[0].1, pair[1].0, pair[1].1, *color, *width, 1.0);
                }
            }
            ShotCmd::Highlight { points, color, width } => {
                for pair in points.windows(2) {
                    draw_segment(pbgra, w, h, pair[0].0, pair[0].1, pair[1].0, pair[1].1, *color, *width * 3.0, 0.34);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_zoom_and_crop_work_cleanly() {
        let mut ed = ShotEditorModel::new();
        ed.push_cmd(ShotCmd::Step { x: 10.0, y: 10.0, number: 1, color: 0xEF4444, radius: 12.0 });
        assert_eq!(ed.next_step, 2);
        assert!(ed.undo());
        assert_eq!(ed.next_step, 1);
        assert!(ed.redo());
        assert_eq!(ed.next_step, 2);

        for _ in 0..20 {
            ed.adjust_zoom(true);
        }
        assert!((ed.zoom - 4.0).abs() < 0.01);
        ed.reset_zoom();
        assert_eq!(ed.zoom, 1.0);

        ed.crop_rect = Some(RectF::new(20.0, 20.0, 80.0, 60.0));
        let res = ed.commit_crop(RectF::new(0.0, 0.0, 100.0, 100.0));
        assert_eq!(res, Some(RectF::new(20.0, 20.0, 80.0, 60.0)));
    }

    #[test]
    fn blur_pixelates_region_uniformly() {
        let (w, h) = (16u32, 16u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                buf[i] = (x * 16) as u8;
                buf[i + 1] = 100;
                buf[i + 2] = (y * 16) as u8;
                buf[i + 3] = 255;
            }
        }
        bake_commands_into_pbgra(w, h, &mut buf, &[ShotCmd::Blur { rect: RectF::new(0.0, 0.0, 8.0, 8.0), block_size: 8 }]);
        assert_eq!(buf[0], buf[4]);
        assert_eq!(buf[0], buf[((7 * w + 7) * 4) as usize]);
    }
}
