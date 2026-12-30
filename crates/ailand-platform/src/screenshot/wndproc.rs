//! Win32 message procedure for multi-monitor screenshot overlays, supporting
//! 1-click capture, Shift+Click window capture, Ctrl+Wheel zoom (0.5..=4.0),
//! Middle/Space-drag pan, safe `SetCapture`/`ReleaseCapture`, and `SetForegroundWindow`.

use std::rc::Rc;

use ailand_core::{RectF, ShotCmd, ShotTool};
use ailand_render::{
    hit_test_screenshot_preselect, hit_test_screenshot_toolbar, ScreenshotViewState, ShotAction,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetWindowLongPtrW, SetForegroundWindow, SetWindowLongPtrW, GWLP_USERDATA,
    WM_CANCELMODE, WM_CHAR, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
};

use super::actions::ShotActOutcome;
use super::capture::sample_magnifier;
use super::{
    dismiss_all_overlays, dismiss_sibling_overlays, ScreenshotEvent, SessionShared, ShotOverlay,
};

const WM_CAPTURECHANGED_MSG: u32 = 0x0215;
const VK_BACK: usize = 0x08;
const VK_TAB: usize = 0x09;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_0: usize = 0x30;
const VK_C: usize = 0x43;
const VK_E: usize = 0x45;
const VK_F: usize = 0x46;
const VK_S: usize = 0x53;
const VK_T: usize = 0x54;
const VK_Y: usize = 0x59;
const VK_Z: usize = 0x5A;

pub(super) unsafe extern "system" fn shot_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle WM_DESTROY strictly BEFORE taking `&mut ShotOverlay` (zero aliasing/UAF!).
    if msg == WM_DESTROY {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ShotOverlay;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        if !ptr.is_null() {
            let mut boxed = unsafe { Box::from_raw(ptr) };
            boxed.crop_undo_stack.clear();
            boxed.crop_undo_stack.shrink_to_fit();
            let shared = Rc::clone(&boxed.shared);
            drop(boxed);
            let emit_closed = {
                let mut s = shared.borrow_mut();
                s.live_count = s.live_count.saturating_sub(1);
                s.live_count == 0
            };
            if emit_closed {
                shared.borrow().emit(ScreenshotEvent::Closed);
            }
        }
        return LRESULT(0);
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ShotOverlay;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    enum PostAct {
        None,
        CloseAll(Rc<std::cell::RefCell<SessionShared>>),
        CloseSiblings(Rc<std::cell::RefCell<SessionShared>>, HWND),
        SwitchMonitor { old: Option<HWND>, new: HWND },
    }

    let outcome_to_post = |shared: &Rc<std::cell::RefCell<SessionShared>>, out: ShotActOutcome| -> PostAct {
        match out {
            ShotActOutcome::Continue => PostAct::None,
            ShotActOutcome::CloseAll => PostAct::CloseAll(Rc::clone(shared)),
            ShotActOutcome::FocusMonitor(target) => PostAct::SwitchMonitor { old: None, new: target },
        }
    };

    let (handled, post_act) = {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_CAPTURECHANGED_MSG | WM_CANCELMODE => {
                st.panning_origin = None;
                st.dragging_sel = None;
                st.drag_origin = None;
                st.tool_drag_origin = None;
                if let Some(cmd) = st.editor.active_cmd.take() {
                    st.editor.push_cmd(cmd);
                    st.paint();
                }
                (true, PostAct::None)
            }
            WM_MBUTTONDOWN => {
                if st.selection.is_some() {
                    let sx = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                    let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                    st.panning_origin = Some((sx, sy, st.editor.pan.0, st.editor.pan.1));
                    unsafe { SetCapture(hwnd); }
                }
                (true, PostAct::None)
            }
            WM_MBUTTONUP => {
                if st.panning_origin.take().is_some() {
                    unsafe { let _ = ReleaseCapture(); }
                }
                (true, PostAct::None)
            }
            WM_LBUTTONDOWN => {
                let sx = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                let (is_active, ocr_mode) = {
                    let s = st.shared.borrow();
                    (s.active_idx == st.monitor_idx, s.ocr_mode)
                };
                let view = ScreenshotViewState {
                    width_dip: st.width_dip,
                    height_dip: st.height_dip,
                    selection: st.selection,
                    editor: &st.editor,
                    status: &st.status,
                    hovered_window: st.hovered_window,
                    ocr_mode,
                    monitor_idx: st.monitor_idx,
                    monitor_count: st.monitor_count,
                    is_active_monitor: is_active,
                    magnifier: st.magnifier.as_ref(),
                };
                if let Some(act) = hit_test_screenshot_preselect(&view, sx, sy)
                    .or_else(|| hit_test_screenshot_toolbar(&view, sx, sy))
                {
                    let out = st.run_action(act);
                    let post = outcome_to_post(&st.shared, out);
                    (true, post)
                } else {
                    let space_held = unsafe { (GetKeyState(VK_SPACE.0 as i32) as u16) & 0x8000 != 0 };
                    if space_held && st.selection.is_some() {
                        st.panning_origin = Some((sx, sy, st.editor.pan.0, st.editor.pan.1));
                        unsafe { SetCapture(hwnd); }
                        return LRESULT(0);
                    }
                    let (px, py) = st.screen_to_canvas(sx, sy);
                    let mut began_drag = false;
                    match st.editor.tool {
                        ShotTool::Select => {
                            st.drag_origin = Some((px, py));
                            st.dragging_sel = Some((px, py));
                            st.selection = Some(RectF::new(px, py, 0.0, 0.0));
                            began_drag = true;
                        }
                        ShotTool::Step => st.editor.push_cmd(ShotCmd::Step {
                            x: px, y: py, number: st.editor.next_step,
                            color: st.editor.active_color_hex(),
                            radius: 11.0 + st.editor.stroke_idx as f32 * 2.0,
                        }),
                        ShotTool::Text => { st.commit_text_edit(); st.editor.text_editing = Some((px, py, String::new())); }
                        ShotTool::Pen => {
                            st.editor.active_cmd = Some(ShotCmd::Pen { points: vec![(px, py)], color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() });
                            began_drag = true;
                        }
                        ShotTool::Highlight => {
                            st.editor.active_cmd = Some(ShotCmd::Highlight { points: vec![(px, py)], color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() });
                            began_drag = true;
                        }
                        ShotTool::Arrow => {
                            st.editor.active_cmd = Some(ShotCmd::Arrow { x0: px, y0: py, x1: px, y1: py, color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() });
                            began_drag = true;
                        }
                        ShotTool::Rect => {
                            st.tool_drag_origin = Some((px, py));
                            st.editor.active_cmd = Some(ShotCmd::Rect { rect: RectF::new(px, py, 0.0, 0.0), color: st.editor.active_color_hex(), width: st.editor.active_stroke_w() });
                            began_drag = true;
                        }
                        ShotTool::Blur => {
                            st.tool_drag_origin = Some((px, py));
                            st.editor.active_cmd = Some(ShotCmd::Blur { rect: RectF::new(px, py, 0.0, 0.0), block_size: 12 });
                            began_drag = true;
                        }
                        ShotTool::Crop => {
                            st.dragging_sel = Some((px, py));
                            st.editor.crop_rect = Some(RectF::new(px, py, 0.0, 0.0));
                            began_drag = true;
                        }
                    }
                    if began_drag {
                        unsafe { SetCapture(hwnd); }
                    }
                    st.paint();
                    (true, PostAct::None)
                }
            }
            WM_MOUSEMOVE => {
                let sx = (lparam.0 & 0xFFFF) as i16 as f32 / st.scale;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / st.scale;
                if let Some((ox, oy, pan0_x, pan0_y)) = st.panning_origin {
                    st.editor.pan = (pan0_x + (sx - ox), pan0_y + (sy - oy));
                    st.clamp_pan();
                    let due = st
                        .last_paint
                        .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(16));
                    if due {
                        st.paint();
                    }
                    return LRESULT(0);
                }
                let switched_old = {
                    let mut s = st.shared.borrow_mut();
                    if s.active_idx != st.monitor_idx && st.selection.is_none() {
                        let old = s.hwnds.get(s.active_idx).copied();
                        s.active_idx = st.monitor_idx;
                        Some(old)
                    } else {
                        None
                    }
                };
                let (px, py) = st.screen_to_canvas(sx, sy);
                let mut mag = sample_magnifier(&st.bg_art, st.scale, px, py);
                mag.cursor_dip = (sx, sy);
                st.magnifier = Some(mag);
                if let Some((ox, oy)) = st.dragging_sel {
                    let r = RectF::new(ox.min(px), oy.min(py), (px - ox).abs(), (py - oy).abs());
                    if st.editor.tool == ShotTool::Crop { st.editor.crop_rect = Some(r); } else { st.selection = Some(r); }
                } else if let Some(ref mut cmd) = st.editor.active_cmd {
                    match cmd {
                        ShotCmd::Pen { points, .. } | ShotCmd::Highlight { points, .. } => points.push((px, py)),
                        ShotCmd::Arrow { x1, y1, .. } => { *x1 = px; *y1 = py; }
                        ShotCmd::Rect { rect, .. } | ShotCmd::Blur { rect, .. } => {
                            let (ox, oy) = st.tool_drag_origin.unwrap_or((rect.x, rect.y));
                            *rect = RectF::new(ox.min(px), oy.min(py), (px - ox).abs(), (py - oy).abs());
                        }
                        _ => {}
                    }
                } else if st.selection.is_none() {
                    st.hovered_window = st.window_rects.iter().copied().find(|r| r.contains(px, py));
                }
                let due = switched_old.is_some()
                    || st
                        .last_paint
                        .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(16));
                if due {
                    st.paint();
                }
                let post = match switched_old {
                    Some(old) => PostAct::SwitchMonitor { old, new: hwnd },
                    None => PostAct::None,
                };
                (true, post)
            }
            WM_LBUTTONUP => {
                unsafe { let _ = ReleaseCapture(); }
                if st.panning_origin.take().is_some() {
                    return LRESULT(0);
                }
                let had_drag_origin = st.drag_origin.take();
                st.tool_drag_origin = None;
                st.dragging_sel = None;
                if let Some(cmd) = st.editor.active_cmd.take() {
                    st.editor.push_cmd(cmd);
                    st.paint();
                    (true, PostAct::None)
                } else if let Some((ox, oy)) = had_drag_origin {
                    let sel = st.selection.unwrap_or(RectF::empty());
                    if sel.w < 8.0 && sel.h < 8.0 {
                        let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0 };
                        let chosen = if shift {
                            st.window_rects.iter().copied().find(|r| r.contains(ox, oy))
                                .unwrap_or_else(|| RectF::new(0.0, 0.0, st.width_dip, st.height_dip))
                        } else {
                            RectF::new(0.0, 0.0, st.width_dip, st.height_dip)
                        };
                        st.emit_full_monitor_save(chosen);
                        (true, PostAct::CloseAll(Rc::clone(&st.shared)))
                    } else if st.shared.borrow().ocr_mode {
                        let (w, h, buf) = st.export_current();
                        st.shared.borrow().emit(ScreenshotEvent::OcrRequest { width: w, height: h, pbgra: buf });
                        (true, PostAct::CloseAll(Rc::clone(&st.shared)))
                    } else {
                        st.paint();
                        (true, PostAct::CloseSiblings(Rc::clone(&st.shared), hwnd))
                    }
                } else {
                    st.paint();
                    (true, PostAct::None)
                }
            }
            WM_MOUSEWHEEL => {
                if st.selection.is_some()
                    && unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 }
                {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
                    let old_z = st.editor.zoom.clamp(0.5, 4.0);
                    let factor = if delta > 0 { 1.15 } else { 1.0 / 1.15 };
                    let new_z = (old_z * factor).clamp(0.5, 4.0);
                    let cx = st.width_dip * 0.5;
                    let cy = st.height_dip * 0.5;
                    let ratio = new_z / old_z;
                    st.editor.pan.0 = cx - (cx - st.editor.pan.0) * ratio;
                    st.editor.pan.1 = cy - (cy - st.editor.pan.1) * ratio;
                    st.editor.zoom = new_z;
                    st.clamp_pan();
                    st.paint();
                }
                (true, PostAct::None)
            }
            WM_CHAR => {
                if let Some((_, _, ref mut txt)) = st.editor.text_editing {
                    if let Some(c) = char::from_u32(wparam.0 as u32) {
                        if !c.is_control() && txt.chars().count() < 120 { txt.push(c); st.paint(); }
                    }
                    (true, PostAct::None)
                } else {
                    (false, PostAct::None)
                }
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
                let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0 };
                if st.editor.text_editing.is_some() {
                    match wparam.0 {
                        VK_ESCAPE => { st.editor.text_editing = None; st.paint(); }
                        VK_RETURN => { st.commit_text_edit(); st.paint(); }
                        VK_BACK => { if let Some((_, _, ref mut t)) = st.editor.text_editing { t.pop(); } st.paint(); }
                        _ => {}
                    }
                    (true, PostAct::None)
                } else {
                    let out = match wparam.0 {
                        VK_ESCAPE => ShotActOutcome::CloseAll,
                        VK_TAB if !ctrl && st.selection.is_none() => st.run_action(ShotAction::NextMonitor),
                        VK_F if !ctrl => st.run_action(ShotAction::CaptureFullScreen),
                        VK_T if !ctrl => st.run_action(ShotAction::ToggleOcrMode),
                        VK_C if !ctrl && st.selection.is_none() => st.run_action(ShotAction::PickColor),
                        VK_RETURN if st.editor.crop_rect.is_some() => st.run_action(ShotAction::ApplyCrop),
                        VK_Z if ctrl && shift => st.run_action(ShotAction::Redo),
                        VK_Z if ctrl => st.run_action(ShotAction::Undo),
                        VK_Y if ctrl => st.run_action(ShotAction::Redo),
                        VK_E if ctrl => st.run_action(ShotAction::Ocr),
                        VK_C if ctrl => st.run_action(ShotAction::Copy),
                        VK_S if ctrl => st.run_action(ShotAction::Save),
                        VK_0 if ctrl => st.run_action(ShotAction::ResetZoom),
                        vk => {
                            if let Some(t) = ShotTool::from_digit_key(vk) {
                                st.run_action(ShotAction::Tool(t))
                            } else {
                                ShotActOutcome::Continue
                            }
                        }
                    };
                    let post = outcome_to_post(&st.shared, out);
                    (true, post)
                }
            }
            WM_RBUTTONUP => (true, PostAct::CloseAll(Rc::clone(&st.shared))),
            _ => (false, PostAct::None),
        }
    };

    match post_act {
        PostAct::CloseAll(shared) => dismiss_all_overlays(&shared),
        PostAct::CloseSiblings(shared, keep) => dismiss_sibling_overlays(&shared, keep),
        PostAct::SwitchMonitor { old, new } => {
            if let Some(o) = old {
                ShotOverlay::repaint_sibling(o);
            }
            ShotOverlay::repaint_sibling(new);
            unsafe { let _ = SetForegroundWindow(new); }
        }
        PostAct::None => {}
    }
    if handled {
        LRESULT(0)
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}
