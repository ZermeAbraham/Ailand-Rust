//! Modular 1:1 Screenshot Editor overlay layout & hit-testing (zero `dc.PushLayer`).

mod bake;
mod draw_cmds;
mod painter;

use ailand_core::{RectF, ShotEditorModel, ShotTool, SHOT_COLORS, SHOT_STROKES};

pub use bake::bake_text_and_steps_into_pbgra;
pub use painter::{paint_pin_frame, paint_screenshot_frame};

#[derive(Debug, Clone)]
pub struct MagnifierPatch {
    pub cursor_dip: (f32, f32),
    pub hex: String,
    pub center_rgb: u32,
    pub grid_rgb: [u32; 121],
}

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
    // Pre-selection quick actions
    CaptureFullScreen,
    PickColor,
    ToggleOcrMode,
    NextMonitor,
}

pub struct ScreenshotViewState<'a> {
    pub width_dip: f32,
    pub height_dip: f32,
    pub selection: Option<RectF>,
    pub editor: &'a ShotEditorModel,
    pub status: &'a str,
    pub hovered_window: Option<RectF>,
    pub ocr_mode: bool,
    pub monitor_idx: usize,
    pub monitor_count: usize,
    pub is_active_monitor: bool,
    pub magnifier: Option<&'a MagnifierPatch>,
}

pub(super) const MAX_PRESELECT_BTNS: usize = 5;
pub(super) const MAX_TOOLBAR_TOOLS: usize = 9;

pub(super) enum PreselectLabel {
    Static(&'static str),
    Monitor(usize, usize),
}

pub(super) struct PreselectBar {
    pub container: RectF,
    pub buttons: [(ShotAction, PreselectLabel, RectF); MAX_PRESELECT_BTNS],
    pub count: usize,
}

pub(super) fn compute_preselect_bar(
    screen_w: f32,
    ocr_mode: bool,
    monitor_idx: usize,
    monitor_count: usize,
) -> PreselectBar {
    let mut defs: [(ShotAction, PreselectLabel, f32); MAX_PRESELECT_BTNS] = [
        (ShotAction::CaptureFullScreen, PreselectLabel::Static("Pantalla (F)"), 92.0),
        (ShotAction::PickColor, PreselectLabel::Static("Gotero #HEX (C)"), 116.0),
        (
            ShotAction::ToggleOcrMode,
            PreselectLabel::Static(if ocr_mode { "OCR activo (T)" } else { "Modo OCR (T)" }),
            106.0,
        ),
        (ShotAction::Cancel, PreselectLabel::Static("Esc"), 48.0),
        (ShotAction::Cancel, PreselectLabel::Static(""), 0.0),
    ];
    let count = if monitor_count > 1 {
        defs[3] = (
            ShotAction::NextMonitor,
            PreselectLabel::Monitor(monitor_idx + 1, monitor_count),
            128.0,
        );
        defs[4] = (ShotAction::Cancel, PreselectLabel::Static("Esc"), 48.0);
        5
    } else {
        4
    };
    let gap = 6.0;
    let pad = 10.0;
    let mut total_w = gap * (count - 1) as f32 + pad * 2.0;
    for d in &defs[..count] {
        total_w += d.2;
    }
    let x0 = ((screen_w - total_w) * 0.5).max(8.0);
    let y0 = 22.0;
    let mut cx = x0 + pad;
    let mut buttons: [(ShotAction, PreselectLabel, RectF); MAX_PRESELECT_BTNS] = [
        (ShotAction::Cancel, PreselectLabel::Static(""), RectF::empty()),
        (ShotAction::Cancel, PreselectLabel::Static(""), RectF::empty()),
        (ShotAction::Cancel, PreselectLabel::Static(""), RectF::empty()),
        (ShotAction::Cancel, PreselectLabel::Static(""), RectF::empty()),
        (ShotAction::Cancel, PreselectLabel::Static(""), RectF::empty()),
    ];
    for i in 0..count {
        let (act, lbl, w) = std::mem::replace(&mut defs[i], (ShotAction::Cancel, PreselectLabel::Static(""), 0.0));
        buttons[i] = (act, lbl, RectF::new(cx, y0 + 6.0, w, 24.0));
        cx += w + gap;
    }
    PreselectBar {
        container: RectF::new(x0, y0, total_w, 36.0),
        buttons,
        count,
    }
}

pub fn hit_test_screenshot_preselect(st: &ScreenshotViewState<'_>, px: f32, py: f32) -> Option<ShotAction> {
    if st.selection.is_some() || !st.is_active_monitor {
        return None;
    }
    let bar = compute_preselect_bar(st.width_dip, st.ocr_mode, st.monitor_idx, st.monitor_count);
    if !bar.container.contains(px, py) {
        return None;
    }
    bar.buttons[..bar.count].iter().find(|(_, _, r)| r.contains(px, py)).map(|(a, _, _)| *a)
}

pub(super) struct ToolbarLayout {
    pub container: RectF,
    pub placed_above: bool,
    pub row1_tools: [(ShotAction, &'static str, RectF); MAX_TOOLBAR_TOOLS],
    pub row1_count: usize,
    pub apply_crop: Option<RectF>,
    pub strokes: [(ShotAction, &'static str, RectF); 3],
    pub colors: [(ShotAction, u32, RectF); 6],
    pub row2: [(ShotAction, &'static str, RectF, bool); 10],
    pub zoom_pct: i32,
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

    let zoom_pct = (ed.zoom * 100.0).round() as i32;
    let r2_defs: [(ShotAction, &'static str, f32, bool); 10] = [
        (ShotAction::ResetZoom, "", 46.0, true),
        (ShotAction::Undo, "Deshacer", 66.0, ed.can_undo()),
        (ShotAction::Redo, "Rehacer", 58.0, ed.can_redo()),
        (ShotAction::Ocr, "OCR", 44.0, true),
        (ShotAction::Pin, "Fijar", 44.0, true),
        (ShotAction::Copy, "Copiar", 52.0, true),
        (ShotAction::ToShelf, "Estante", 56.0, true),
        (ShotAction::OpenPaint, "Paint", 46.0, true),
        (ShotAction::Save, "Guardar", 62.0, true),
        (ShotAction::Cancel, "×", 28.0, true),
    ];
    let row2_w: f32 = r2_defs.iter().map(|i| i.2).sum::<f32>() + gap * 9.0 + pad * 2.0;
    let total_w = row1_w.max(row2_w);
    let bar_h = 70.0;

    let zoom = ed.zoom.clamp(0.5, 4.0);
    let (pan_x, pan_y) = ed.pan;
    let vis = RectF::new(
        sel.x * zoom + pan_x,
        sel.y * zoom + pan_y,
        sel.w * zoom,
        sel.h * zoom,
    );
    let bar_x = (vis.center_x() - total_w * 0.5).clamp(8.0, (screen_w - total_w - 8.0).max(8.0));
    let (bar_y, placed_above) = if vis.bottom() + bar_h + 14.0 <= screen_h {
        ((vis.bottom() + 8.0).max(8.0), false)
    } else {
        (
            (vis.y - bar_h - 8.0).clamp(8.0, (screen_h - bar_h - 8.0).max(8.0)),
            true,
        )
    };

    let y1 = bar_y + 7.0;
    let mut cx = bar_x + pad;
    let mut row1_tools = [(ShotAction::Cancel, "", RectF::empty()); MAX_TOOLBAR_TOOLS];
    let mut row1_count = 0usize;
    for (tool, lbl, _) in ShotTool::ALL {
        if row1_count < MAX_TOOLBAR_TOOLS {
            row1_tools[row1_count] = (ShotAction::Tool(tool), lbl, RectF::new(cx, y1, 54.0, 24.0));
            row1_count += 1;
        }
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
    let mut row2 = [(ShotAction::Cancel, "", RectF::empty(), false); 10];
    for (i, (act, lbl, w, en)) in r2_defs.into_iter().enumerate() {
        row2[i] = (act, lbl, RectF::new(cx2, y2, w, 24.0), en);
        cx2 += w + gap;
    }

    ToolbarLayout {
        container: RectF::new(bar_x, bar_y, total_w, bar_h),
        placed_above,
        row1_tools,
        row1_count,
        apply_crop,
        strokes,
        colors,
        row2,
        zoom_pct,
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
    for (act, _, r) in &tb.row1_tools[..tb.row1_count] { if r.contains(px, py) { return Some(*act); } }
    if let Some(ar) = tb.apply_crop { if ar.contains(px, py) { return Some(ShotAction::ApplyCrop); } }
    for (act, _, r) in &tb.strokes { if r.contains(px, py) { return Some(*act); } }
    for (act, _, r) in &tb.colors { if r.contains(px, py) { return Some(*act); } }
    for (act, _, r, en) in &tb.row2 { if *en && r.contains(px, py) { return Some(*act); } }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preselect_hit_test_ignores_inactive_monitor() {
        let ed = ShotEditorModel::new();
        let bar = compute_preselect_bar(1920.0, false, 0, 2);
        let btn = bar.buttons[0].2;
        let inactive = ScreenshotViewState {
            width_dip: 1920.0,
            height_dip: 1080.0,
            selection: None,
            editor: &ed,
            status: "",
            hovered_window: None,
            ocr_mode: false,
            monitor_idx: 1,
            monitor_count: 2,
            is_active_monitor: false,
            magnifier: None,
        };
        assert_eq!(hit_test_screenshot_preselect(&inactive, btn.center_x(), btn.center_y()), None);
        let active = ScreenshotViewState { is_active_monitor: true, ..inactive };
        assert_eq!(
            hit_test_screenshot_preselect(&active, btn.center_x(), btn.center_y()),
            Some(ShotAction::CaptureFullScreen)
        );
    }

    #[test]
    fn toolbar_follows_zoom_pan_and_flips_above_near_bottom() {
        let mut ed = ShotEditorModel::new();
        let sel = RectF::new(100.0, 100.0, 200.0, 120.0);
        let base = compute_toolbar_layout(sel, 1920.0, 1080.0, &ed);
        assert!(!base.placed_above);

        ed.zoom = 2.0;
        ed.pan = (40.0, 60.0);
        let zoomed = compute_toolbar_layout(sel, 1920.0, 1080.0, &ed);
        // vis.bottom() = (100 + 120) * 2 + 60 = 500 -> bar_y = 508
        assert!((zoomed.container.y - 508.0).abs() < 0.5);
        assert!(!zoomed.placed_above);

        ed.zoom = 1.0;
        ed.pan = (0.0, 0.0);
        let bottom_sel = RectF::new(200.0, 820.0, 300.0, 240.0);
        let above = compute_toolbar_layout(bottom_sel, 1920.0, 1080.0, &ed);
        assert!(above.placed_above);
        assert!(above.container.bottom() <= bottom_sel.y);
    }
}
