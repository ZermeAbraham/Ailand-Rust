//! Pure vector model for the 1:1 Screenshot Editor.
//! Supports 8 tools (`Pen`, `Highlight`, `Arrow`, `Rect`, `Blur`, `Crop`, `Step`, `Text`),
//! 6 colors, 3 stroke widths, zoom/pan, and bounded Undo/Redo (zero OS dependencies).

mod raster;

pub use raster::bake_commands_into_pbgra;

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
        self.next_step = 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_zoom_crop_and_clear_work_cleanly() {
        let mut ed = ShotEditorModel::new();
        ed.push_cmd(ShotCmd::Step { x: 10.0, y: 10.0, number: 1, color: 0xEF4444, radius: 12.0 });
        assert_eq!(ed.next_step, 2);
        assert!(ed.undo());
        assert_eq!(ed.next_step, 1);
        assert!(ed.redo());
        assert_eq!(ed.next_step, 2);

        ed.clear();
        assert_eq!(ed.next_step, 1);
        assert!(!ed.can_undo());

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

    #[test]
    fn highlight_uses_single_coverage_pass_even_with_overlap() {
        let (w, h) = (24u32, 24u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for px in buf.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        // Pass over the exact same spot 5 times in a single highlight stroke.
        let pts = vec![(4.0, 12.0), (20.0, 12.0), (4.0, 12.0), (20.0, 12.0), (4.0, 12.0)];
        bake_commands_into_pbgra(w, h, &mut buf, &[ShotCmd::Highlight { points: pts, color: 0xFFFFFF, width: 2.0 }]);
        let center = ((12 * w + 12) * 4) as usize;
        // Single 0.34 pass over black yields ~87 (0.34 * 255 = 86.7), NOT saturated near 255.
        assert!((buf[center] as i32 - 87).abs() <= 2, "got {}", buf[center]);
        assert_eq!(buf[center], buf[center + 2]);
    }

    #[test]
    fn single_point_strokes_and_huge_coords_are_safe() {
        let (w, h) = (16u32, 16u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        bake_commands_into_pbgra(
            w,
            h,
            &mut buf,
            &[
                ShotCmd::Pen { points: vec![(8.0, 8.0)], color: 0xFF0000, width: 4.0 },
                ShotCmd::Highlight { points: vec![(3.0, 3.0)], color: 0x00FF00, width: 2.0 },
            ],
        );
        let pen_idx = ((8 * w + 8) * 4) as usize;
        assert_eq!(buf[pen_idx + 2], 255);
        let hl_idx = ((3 * w + 3) * 4) as usize;
        assert!(buf[hl_idx + 1] > 50);

        // Huge out-of-bounds coordinates must not panic or hang.
        bake_commands_into_pbgra(
            w,
            h,
            &mut buf,
            &[
                ShotCmd::Pen { points: vec![(-5000.0, -5000.0), (1e9, 1e9)], color: 0x0000FF, width: 2.0 },
                ShotCmd::Highlight { points: vec![(-1e6, -1e6), (1e6, 1e6)], color: 0xFFFFFF, width: 2.0 },
                ShotCmd::Pen { points: vec![(f32::NAN, 0.0), (f32::INFINITY, 1.0)], color: 0xFFFFFF, width: 2.0 },
            ],
        );
    }
}
