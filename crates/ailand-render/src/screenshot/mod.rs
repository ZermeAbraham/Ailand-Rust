//! Modular 1:1 Screenshot Editor overlay layout & hit-testing (zero `dc.PushLayer`).

mod painter;

use ailand_core::{RectF, ShotEditorModel, ShotTool, SHOT_COLORS, SHOT_STROKES};

pub use painter::{paint_pin_frame, paint_screenshot_frame};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotAction {
    Tool(ShotTool),
    ApplyCrop,
    Stroke(usize),
    Color(usize),
    ResetZoom,
    Undo,
    Redo,
    Ocr,
    Pin,
    Copy,
    ToShelf,
    OpenPaint,
    Save,
    Cancel,
}

pub struct ScreenshotViewState<'a> {
    pub width_dip: f32,
    pub height_dip: f32,
    pub selection: Option<RectF>,
    pub editor: &'a ShotEditorModel,
    pub status: &'a str,
}

pub(super) struct ToolbarLayout {
    pub container: RectF,
    pub row1_tools: Vec<(ShotAction, &'static str, RectF)>,
    pub apply_crop: Option<RectF>,
    pub strokes: [(ShotAction, &'static str, RectF); 3],
    pub colors: [(ShotAction, u32, RectF); 6],
    pub row2: Vec<(ShotAction, String, RectF, bool)>,
}

pub(super) fn compute_toolbar_layout(
    sel: RectF,
    screen_w: f32,
    screen_h: f32,
    ed: &ShotEditorModel,
) -> ToolbarLayout {
    let gap = 5.0;
    let pad = 10.0;
    let show_apply = ed.crop_rect.is_some();

    let mut row1_w = pad * 2.0;
    for (_, _, _) in ShotTool::ALL {
        row1_w += 54.0 + gap;
    }
    if show_apply {
        row1_w += 84.0 + gap;
    }
    row1_w += 10.0 + 3.0 * (26.0 + 3.0) + 10.0 + 6.0 * (18.0 + 5.0);

    let zoom_lbl = format!("{}%", (ed.zoom * 100.0).round() as i32);
    let r2_defs: [(ShotAction, String, f32, bool); 10] = [
        (ShotAction::ResetZoom, zoom_lbl, 46.0, true),
        (ShotAction::Undo, "Deshacer".into(), 66.0, ed.can_undo()),
        (ShotAction::Redo, "Rehacer".into(), 58.0, ed.can_redo()),
        (ShotAction::Ocr, "OCR".into(), 44.0, true),
        (ShotAction::Pin, "Fijar".into(), 44.0, true),
        (ShotAction::Copy, "Copiar".into(), 52.0, true),
        (ShotAction::ToShelf, "Estante".into(), 56.0, true),
        (ShotAction::OpenPaint, "Paint".into(), 46.0, true),
        (ShotAction::Save, "Guardar".into(), 62.0, true),
        (ShotAction::Cancel, "×".into(), 28.0, true),
    ];
    let row2_w: f32 = r2_defs.iter().map(|i| i.2).sum::<f32>() + gap * 9.0 + pad * 2.0;
    let total_w = row1_w.max(row2_w);
    let bar_h = 70.0;
    let bar_x = (sel.center_x() - total_w * 0.5).clamp(8.0, (screen_w - total_w - 8.0).max(8.0));
    let bar_y = if sel.bottom() + bar_h + 14.0 <= screen_h {
        sel.bottom() + 8.0
    } else {
        (sel.y - bar_h - 8.0).max(8.0)
    };

    let y1 = bar_y + 7.0;
    let mut cx = bar_x + pad;
    let mut row1_tools = Vec::with_capacity(8);
    for (tool, lbl, _) in ShotTool::ALL {
        row1_tools.push((ShotAction::Tool(tool), lbl, RectF::new(cx, y1, 54.0, 24.0)));
        cx += 54.0 + gap;
    }
    let apply_crop = if show_apply {
        let r = RectF::new(cx, y1, 84.0, 24.0);
        cx += 84.0 + gap;
        Some(r)
    } else {
        None
    };
    cx += 10.0;
    let mut strokes = [(ShotAction::Stroke(0), "", RectF::empty()); 3];
    for (i, (lbl, _)) in SHOT_STROKES.iter().enumerate() {
        strokes[i] = (ShotAction::Stroke(i), *lbl, RectF::new(cx, y1, 26.0, 24.0));
        cx += 26.0 + 3.0;
    }
    cx += 10.0;
    let mut colors = [(ShotAction::Color(0), 0u32, RectF::empty()); 6];
    for (i, &(hex, _)) in SHOT_COLORS.iter().enumerate() {
        colors[i] = (ShotAction::Color(i), hex, RectF::new(cx, y1 + 3.0, 18.0, 18.0));
        cx += 18.0 + 5.0;
    }

    let y2 = bar_y + 38.0;
    let mut cx2 = bar_x + pad;
    let mut row2 = Vec::with_capacity(10);
    for (act, lbl, w, en) in r2_defs {
        row2.push((act, lbl, RectF::new(cx2, y2, w, 24.0), en));
        cx2 += w + gap;
    }

    ToolbarLayout {
        container: RectF::new(bar_x, bar_y, total_w, bar_h),
        row1_tools,
        apply_crop,
        strokes,
        colors,
        row2,
    }
}

pub fn hit_test_screenshot_toolbar(st: &ScreenshotViewState<'_>, px: f32, py: f32) -> Option<ShotAction> {
    let sel = st.selection?;
    if sel.w < 12.0 || sel.h < 12.0 {
        return None;
    }
    let tb = compute_toolbar_layout(sel, st.width_dip, st.height_dip, st.editor);
    if !tb.container.contains(px, py) {
        return None;
    }
    for (act, _, r) in &tb.row1_tools {
        if r.contains(px, py) {
            return Some(*act);
        }
    }
    if let Some(ar) = tb.apply_crop {
        if ar.contains(px, py) {
            return Some(ShotAction::ApplyCrop);
        }
    }
    for (act, _, r) in &tb.strokes {
        if r.contains(px, py) {
            return Some(*act);
        }
    }
    for (act, _, r) in &tb.colors {
        if r.contains(px, py) {
            return Some(*act);
        }
    }
    for (act, _, r, enabled) in &tb.row2 {
        if *enabled && r.contains(px, py) {
            return Some(*act);
        }
    }
    None
}
