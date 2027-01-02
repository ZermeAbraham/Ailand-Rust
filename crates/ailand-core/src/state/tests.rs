//! Unit tests for the IslandModel state machine, morphs, Quick Ask, Game Bar, and OLED aura.

use super::*;
use crate::gaming::{GameEntry, GAMEBAR_H, GAMEBAR_W};
use crate::layout::{
    compute_compact_media_width, compute_stage_bounds_for_mode,
    compute_target_pill, hit_test_expanded_hub_full, rounded_rect_contains, stage_size_for_mode,
    ExpandedAction, ExpandedButtons, HubTab, RectF, ScreenRect, StageMode, COMPACT_H,
    COMPACT_MEDIA_MAX_W, COMPACT_MEDIA_MIN_W, COMPACT_MEDIA_W, COMPACT_W, EXPANDED_H, EXPANDED_W,
    HOVER_POP_H, HOVER_POP_W, OVERSHOOT_PAD, PEEK_H, PEEK_W, QUICK_ASK_H, QUICK_ASK_W,
    SHADOW_MARGIN, TOP_MARGIN,
};
use crate::settings::ModuleFlags;
use crate::media::MediaSnapshot;
use crate::motion::{Spring1D, SPRING_COLLAPSE, SPRING_EXPAND, SPRING_LYRIC_GLIDE};
use crate::theme::{theme_spec, ThemeId};

#[test]
fn spring_converges_and_settles() {
    let mut s = Spring1D::new(0.0);
    s.set_target(100.0);
    for _ in 0..240 {
        s.step(1.0 / 60.0, SPRING_EXPAND);
    }
    assert!(s.is_settled(0.2, 0.5), "spring did not settle: {s:?}");
    assert!((s.value - 100.0).abs() < 0.2);
}

#[test]
fn rounded_rect_hit_test_rejects_corners() {
    let r = RectF::new(10.0, 10.0, 100.0, 40.0);
    assert!(rounded_rect_contains(r, 20.0, 60.0, 30.0));
    assert!(!rounded_rect_contains(r, 20.0, 11.0, 11.0));
    assert!(!rounded_rect_contains(r, 20.0, 5.0, 30.0));
}

#[test]
fn stage_shrinks_when_settled_compact_and_expands_for_hub() {
    let screen = ScreenRect {
        left: 0,
        top: 0,
        width: 2560,
        height: 1440,
    };
    let (cx, _cy, cw, ch) = compute_stage_bounds_for_mode(StageMode::TightCompact, screen, 1.0, 0.0);
    let (ex, _ey, ew, eh) = compute_stage_bounds_for_mode(StageMode::FullStage, screen, 1.0, 0.0);
    assert!(cw < ew);
    assert!(ch < eh);
    assert_eq!(cw as f32, COMPACT_W + 76.0 + HOVER_POP_W + SHADOW_MARGIN * 2.0);
    assert_eq!(ch as f32, COMPACT_H + HOVER_POP_H + SHADOW_MARGIN * 2.0 + TOP_MARGIN);
    assert_eq!(ew as f32, EXPANDED_W + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0);
    assert_eq!(eh as f32, EXPANDED_H + OVERSHOOT_PAD * 2.0 + SHADOW_MARGIN * 2.0 + TOP_MARGIN);
    assert_eq!(cx + cw / 2, 1280);
    assert_eq!(ex + ew / 2, 1280);
}

#[test]
fn hovering_compact_then_expanding_always_requests_full_stage() {
    let mut model = IslandModel::new();
    assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
    model.set_hovered(true);
    model.step(1.0 / 60.0);
    assert!(model.hover_pop_spring.value > 0.0);
    assert_eq!(model.required_stage_mode(), StageMode::TightCompact);

    model.transition_to(IslandState::Expanded);
    assert_eq!(model.required_stage_mode(), StageMode::FullStage);
    assert!(model.wants_max_stage());
}

#[test]
fn expand_overshoot_fits_inside_full_stage() {
    let mut model = IslandModel::new();
    model.transition_to(IslandState::Expanded);
    let (sw, sh) = stage_size_for_mode(StageMode::FullStage);
    let mut max_w = 0.0f32;
    let mut max_h = 0.0f32;
    while model.step(1.0 / 60.0) {
        let r = model.current_pill().rect;
        max_w = max_w.max(r.w);
        max_h = max_h.max(r.h);
        assert!(r.x >= 0.0 && r.right() <= sw, "horizontal clip: {r:?} in {sw}");
        assert!(r.y >= 0.0 && r.bottom() <= sh, "vertical clip: {r:?} in {sh}");
    }
    assert!(max_w > EXPANDED_W);
    assert!(max_h > EXPANDED_H);
}

#[test]
fn media_widens_compact_pill_and_enables_media_buttons() {
    let mut model = IslandModel::new();
    let snap = MediaSnapshot {
        has_media: true,
        is_playing: true,
        title: "15 Step".into(),
        artist: "Radiohead".into(),
        ..Default::default()
    };
    model.apply_media_snapshot(snap);
    while model.step(1.0 / 60.0) {}
    assert!((model.current_pill().rect.w - COMPACT_MEDIA_W).abs() < 0.5);
    assert_eq!(model.required_stage_mode(), StageMode::TightCompactMedia);

    let (sw, _) = stage_size_for_mode(StageMode::FullStage);
    let pill = compute_target_pill(IslandState::Expanded, sw, SHADOW_MARGIN).rect;
    let btns = ExpandedButtons::for_pill(pill);
    assert_eq!(
        hit_test_expanded_hub_full(
            pill, HubTab::Home, true, false, 0, 0, false, 0, false, false, false,
            ModuleFlags::default_hub(), btns.media_play.center_x(), btns.media_play.center_y(),
        ),
        Some(ExpandedAction::MediaPlayPause)
    );
    assert_eq!(
        hit_test_expanded_hub_full(
            pill, HubTab::Home, false, false, 0, 0, false, 0, false, false, false,
            ModuleFlags::default_hub(), btns.media_play.center_x(), btns.media_play.center_y(),
        ),
        None
    );
}

#[test]
fn full_state_cycle_and_toast_expiry() {
    let mut model = IslandModel::new();
    model.transition_to(IslandState::Expanded);
    while model.step(1.0 / 60.0) {}
    assert!((model.current_pill().rect.w - EXPANDED_W).abs() < 0.5);

    model.transition_to(IslandState::Peek);
    while model.step(1.0 / 60.0) {}
    assert!((model.current_pill().rect.w - PEEK_W).abs() < 0.5);
    assert!((model.current_pill().rect.h - PEEK_H).abs() < 0.5);
    assert_eq!(model.required_stage_mode(), StageMode::TightPeek);

    let screen = ScreenRect { left: 0, top: 0, width: 2560, height: 1440 };
    let (_px, py, _pw, _ph) = compute_stage_bounds_for_mode(StageMode::TightPeek, screen, 1.0, 0.0);
    let (_cx, cy, _cw, _ch) = compute_stage_bounds_for_mode(StageMode::TightCompact, screen, 1.0, 0.0);
    assert_eq!(py, screen.top);
    assert_eq!(cy, screen.top);

    model.trigger_toast("Hi", "Test", 1.0);
    for _ in 0..200 {
        if !model.step(1.0 / 60.0) {
            break;
        }
    }
    assert_eq!(model.state, IslandState::Peek);
    assert!(model.toast.is_none());
}

#[test]
fn gamebar_morph_fits_stage_and_releases_resources() {
    let mut model = IslandModel::new();
    model.gamebar.set_games(vec![GameEntry {
        appid: "1".into(),
        title: "Test Game".into(),
        playtime_minutes: 60,
        last_played: 10,
        cover_path: String::new(),
        launch_uri: String::new(),
        store: "steam".into(),
        cover: None,
        accent: None,
    }]);
    model.transition_to(IslandState::GameBar);
    assert_eq!(model.required_stage_mode(), StageMode::GameBarStage);
    let (sw, sh) = stage_size_for_mode(StageMode::GameBarStage);
    while model.step(1.0 / 60.0) {
        let r = model.current_pill().rect;
        assert!(r.x >= 0.0 && r.right() <= sw, "gamebar horiz clip: {r:?} in {sw}");
        assert!(r.y >= 0.0 && r.bottom() <= sh, "gamebar vert clip: {r:?} in {sh}");
    }
    assert!((model.current_pill().rect.w - GAMEBAR_W).abs() < 0.5);
    assert!((model.current_pill().rect.h - GAMEBAR_H).abs() < 0.5);

    model.release_gamebar_resources();
    assert!(model.gamebar.games.is_empty());
    model.transition_to(IslandState::Compact);
    while model.step(1.0 / 60.0) {}
    assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
}

#[test]
fn quick_ask_morph_fits_stage_and_releases_resources() {
    let mut model = IslandModel::new();
    model.quick_ask.query = "100 usd a mxn".into();
    model.quick_ask.ai_loading = true;
    model.quick_ask.ai_text = "Respuesta temporal".into();
    model.quick_ask.ai_error = "Error temporal".into();
    model.quick_ask.local_hits.push(QuickAskHit {
        name: "Notepad".into(),
        subtitle: "App".into(),
        path: "notepad.exe".into(),
    });
    model.transition_to(IslandState::QuickAsk);
    assert_eq!(model.required_stage_mode(), StageMode::QuickAskStage);
    let (sw, sh) = stage_size_for_mode(StageMode::QuickAskStage);
    while model.step(1.0 / 60.0) {
        let r = model.current_pill().rect;
        assert!(r.x >= 0.0 && r.right() <= sw, "quick_ask horiz clip: {r:?} in {sw}");
        assert!(r.y >= 0.0 && r.bottom() <= sh, "quick_ask vert clip: {r:?} in {sh}");
    }
    assert!((model.current_pill().rect.w - QUICK_ASK_W).abs() < 0.5);
    assert!((model.current_pill().rect.h - QUICK_ASK_H).abs() < 0.5);

    model.release_quick_ask_resources();
    assert!(model.quick_ask.query.is_empty());
    assert!(!model.quick_ask.ai_loading);
    assert!(model.quick_ask.ai_text.is_empty());
    assert!(model.quick_ask.ai_error.is_empty());
    assert!(model.quick_ask.local_hits.is_empty());
    assert_eq!(model.quick_ask.query.capacity(), 0);
    assert_eq!(model.quick_ask.local_hits.capacity(), 0);
    model.transition_to(IslandState::Compact);
    while model.step(1.0 / 60.0) {}
    assert_eq!(model.required_stage_mode(), StageMode::TightCompact);
}

#[test]
fn oled_theme_supports_album_aura_without_backdrop_blur() {
    assert!(!ThemeId::OledPure.uses_backdrop_blur());
    assert!(ThemeId::OledPure.supports_album_aura());
    assert!(ThemeId::AlbumAura.supports_album_aura());
    assert!(!ThemeId::LiquidGlass.supports_album_aura());
}

#[test]
fn compact_media_width_clamps_and_stays_continuous() {
    assert_eq!(compute_compact_media_width(0.0), COMPACT_MEDIA_MIN_W);
    assert_eq!(compute_compact_media_width(40.0), COMPACT_MEDIA_MIN_W);
    let mid = compute_compact_media_width(221.0);
    assert_eq!(mid, 285.0);
    assert_eq!(compute_compact_media_width(900.0), COMPACT_MEDIA_MAX_W);
}

#[test]
fn app_launch_from_expanded_restores_expanded_radius() {
    let mut model = IslandModel::new();
    model.transition_to(IslandState::Expanded);
    while model.step(1.0 / 60.0) {}
    model.trigger_app_launch(crate::app_launch::AppLaunchSpec {
        display_name: "Test".into(),
        subtitle: "Launching".into(),
        accent: ColorRgba::from_hex(0x3B82F6, 1.0),
        kind: crate::app_launch::AppLaunchKind::Full,
        duration_sec: 1.0,
        icon: None,
    });
    if let Some(ref mut l) = model.app_launch {
        l.elapsed_sec = l.total_sec;
    }
    model.step(1.0 / 60.0);
    assert_eq!(model.state, IslandState::Expanded);
    assert!((model.current_pill().radius - crate::layout::EXPANDED_RADIUS).abs() < 0.01);
}

#[test]
fn lyric_fade_progresses_and_settles() {
    let mut model = IslandModel::new();
    model.lyric_fade = 0.0;
    assert!(!model.is_settled());
    while model.step(1.0 / 60.0) {}
    assert_eq!(model.lyric_fade, 1.0);
    assert!(model.is_settled());
}

#[test]
fn lyric_glide_and_collapse_preserve_dynamic_width() {
    let mut model = IslandModel::new();
    model.apply_media_snapshot(MediaSnapshot {
        has_media: true,
        is_playing: true,
        title: "All I Need".into(),
        artist: "Radiohead".into(),
        ..Default::default()
    });
    while model.step(1.0 / 60.0) {}

    model.set_compact_media_width(412.0);
    assert_eq!(model.active_spring, SPRING_LYRIC_GLIDE);
    while model.step(1.0 / 60.0) {}
    assert!((model.current_pill().rect.w - 412.0).abs() < 0.5);

    model.transition_to(IslandState::Expanded);
    while model.step(1.0 / 60.0) {}
    model.transition_to(IslandState::Compact);
    model.step(1.0 / 60.0);
    assert_eq!(model.active_spring, SPRING_COLLAPSE);
    model.set_compact_media_width(380.0);
    assert_eq!(model.active_spring, SPRING_COLLAPSE);
    while model.step(1.0 / 60.0) {}
    assert!((model.current_pill().rect.w - 380.0).abs() < 0.5);
}

#[test]
fn idle_album_aura_falls_back_to_neutral_liquid_glass() {
    let mut model = IslandModel::new();
    assert_eq!(model.effective_theme_id(), ThemeId::LiquidGlass);
    let glass_acc = theme_spec(ThemeId::LiquidGlass).accent;
    assert_eq!(model.effective_accent(), glass_acc);

    model.theme = ThemeId::AlbumAura;
    assert!(!model.media.has_media);
    assert_eq!(model.effective_theme_id(), ThemeId::LiquidGlass);
    assert_eq!(model.effective_accent(), glass_acc);
}

#[test]
fn oled_shift_is_unified_and_clamped_in_tight_peek() {
    let mut model = IslandModel::new();
    model.theme = ThemeId::OledPure;
    model.settings.oled_care = true;
    model.snap_to_state(IslandState::Peek);
    model.oled_shift_dip = (1.5, -3.0);
    let geom = model.current_pill();
    assert!(geom.rect.y >= 0.0, "negative oy must be clamped in TightPeek: {:?}", geom.rect);
}

#[test]
fn stage_bounds_include_quick_ask_and_onboarding() {
    let screen = ScreenRect { left: 0, top: 0, width: 1920, height: 1080 };
    let (_, _, qw, qh) = compute_stage_bounds_for_mode(StageMode::QuickAskStage, screen, 1.0, 0.0);
    let (exp_qw, exp_qh) = stage_size_for_mode(StageMode::QuickAskStage);
    assert_eq!((qw as f32, qh as f32), (exp_qw, exp_qh));

    let (_, _, ow, oh) = compute_stage_bounds_for_mode(StageMode::FullStage, screen, 1.0, 0.0);
    let (exp_ow, exp_oh) = stage_size_for_mode(StageMode::FullStage);
    assert_eq!((ow as f32, oh as f32), (exp_ow, exp_oh));
}

#[test]
fn app_launch_preserves_gamebar_stage_and_rebases_on_resize() {
    let mut model = IslandModel::new();
    model.transition_to(IslandState::GameBar);
    while model.step(1.0 / 60.0) {}
    model.trigger_app_launch(crate::app_launch::AppLaunchSpec {
        display_name: "Game".into(),
        subtitle: "Launching".into(),
        accent: ColorRgba::from_hex(0x3B82F6, 1.0),
        kind: crate::app_launch::AppLaunchKind::Full,
        duration_sec: 1.0,
        icon: None,
    });
    assert_eq!(model.required_stage_mode(), StageMode::GameBarStage);
    let before = model.app_launch.as_ref().unwrap().start_rect.x;
    let old_w = model.stage_w_dip;
    model.sync_stage_size(old_w + 40.0, model.stage_h_dip);
    let after = model.app_launch.as_ref().unwrap().start_rect.x;
    assert!((after - (before + 20.0)).abs() < 0.01);
}

#[test]
fn eco_mode_activates_from_setting_or_battery_saver_and_softens_motion() {
    let mut model = IslandModel::new();
    model.theme = ThemeId::LiquidGlass;
    model.settings.audio_reactive_waves = true;
    assert!(!model.is_eco_mode());
    assert!(model.effective_audio_waves());
    assert!(model.effective_uses_backdrop_blur());

    model.system_battery_saver = true;
    assert!(model.is_eco_mode());
    assert!(!model.effective_audio_waves());
    assert!(!model.effective_uses_backdrop_blur());

    model.system_battery_saver = false;
    model.settings.eco_mode = true;
    assert!(model.is_eco_mode());
    assert!(!model.effective_audio_waves());
    assert!(!model.effective_uses_backdrop_blur());

    model.transition_to(IslandState::Expanded);
    let mut max_w = 0.0f32;
    while model.step(1.0 / 60.0) {
        max_w = max_w.max(model.current_pill().rect.w);
    }
    assert!(max_w <= EXPANDED_W + 0.5, "eco expand overshot to {max_w}");
    assert!(model.is_settled());
}

#[test]
fn hybrid_composition_gating_respects_organic_d2d_eco_oled_and_reduced_motion() {
    let mut model = IslandModel::new();
    model.theme = ThemeId::LiquidGlass;
    model.transition_to(IslandState::Expanded);
    assert!(model.should_use_composition_spring_morph());
    assert!(model.remaining_settle_sec() > 0.0);

    // OLED has no Composition backdrop blur -> direct D2D path
    model.theme = ThemeId::OledPure;
    assert!(!model.should_use_composition_spring_morph());
    model.theme = ThemeId::LiquidGlass;

    // Eco Mode uses softened overdamped spring -> direct path
    model.settings.eco_mode = true;
    assert!(!model.should_use_composition_spring_morph());
    model.settings.eco_mode = false;

    // WASAPI reactive waves keep hybrid D2D mode active
    model.media.has_media = true;
    model.media.is_playing = true;
    model.settings.audio_reactive_waves = true;
    assert!(model.has_organic_d2d_motion());
    assert!(!model.should_use_composition_spring_morph());
    model.media.is_playing = false;
    assert!(!model.has_organic_d2d_motion());
    assert!(model.should_use_composition_spring_morph());

    // Settle completely -> remaining_settle_sec == 0, Composition spring stops
    while model.step(1.0 / 60.0) {}
    assert!(!model.should_use_composition_spring_morph());
    assert_eq!(model.remaining_settle_sec(), 0.0);

    // Toast transition uses Composition spring morph
    model.trigger_toast("Aviso", "Morph GPU", 1.5);
    assert!(model.should_use_composition_spring_morph());
    while model.step(1.0 / 60.0) {}

    // Ferrofluid retract/drop forces hybrid D2D mode
    model.transition_to(IslandState::Peek);
    assert!(model.has_organic_d2d_motion());
    assert!(!model.should_use_composition_spring_morph());
    while model.step(1.0 / 60.0) {}
    model.transition_to(IslandState::Compact);
    assert!(model.has_organic_d2d_motion());
    assert!(!model.should_use_composition_spring_morph());

    // System reduced motion snaps standard transitions instantly (0 spring wakeups)
    let mut reduced = IslandModel::new();
    reduced.system_reduced_motion = true;
    reduced.transition_to(IslandState::Expanded);
    assert!(!reduced.needs_animation_timer());
    assert!(!reduced.should_use_composition_spring_morph());
    assert_eq!(reduced.remaining_settle_sec(), 0.0);
    assert!((reduced.current_pill().rect.w - EXPANDED_W).abs() < 0.01);
}

#[test]
fn hidden_peek_and_non_home_suspend_media_and_wasapi_waves() {
    let mut model = IslandModel::new();
    model.theme = ThemeId::AlbumAura;
    model.settings.audio_reactive_waves = true;
    model.media.has_media = true;
    model.media.is_playing = true;

    model.state = IslandState::Compact;
    assert!(!model.is_media_visually_suspended());
    assert!(model.needs_live_audio_waves());

    model.state = IslandState::Expanded;
    model.active_tab = HubTab::Home;
    assert!(!model.is_media_visually_suspended());
    assert!(model.needs_live_audio_waves());

    model.active_tab = HubTab::Clipboard;
    assert!(model.is_media_visually_suspended());
    assert!(!model.needs_live_audio_waves());

    model.active_tab = HubTab::Home;
    model.state = IslandState::Peek;
    assert!(model.is_media_visually_suspended());
    assert!(!model.needs_live_audio_waves());

    model.state = IslandState::Compact;
    model.in_game_hidden = true;
    assert!(model.is_media_visually_suspended());
    assert!(!model.needs_live_audio_waves());

    model.in_game_hidden = false;
    model.media.is_playing = false;
    assert!(!model.needs_live_audio_waves());

    model.media.is_playing = true;
    model.settings.eco_mode = true;
    assert!(!model.needs_live_audio_waves());
}
