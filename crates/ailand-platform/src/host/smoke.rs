//! Deterministic smoke test and synthetic demo data for media/productivity previews.

use std::time::Instant;

use ailand_core::{
    build_aura_wash, compute_stage_bounds_for_mode, extract_aura_palette, extract_dominant_color,
    parse_lrc, ClipboardItem, ClipboardItemKind, GameBarTab, GameEntry, HubTab, IslandModel,
    IslandState, MediaArtwork, MediaSnapshot, ShelfItem, ShelfKind, StageMode, ThemeId,
    WeatherDay, WeatherHour, WeatherSnapshot,
};
use ailand_render::RenderBackend;
use windows::core::Result;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetWindowRect, ShowWindow, SW_SHOWNOACTIVATE};

use crate::dnd::OleGuard;
use crate::monitor::{enable_per_monitor_dpi, primary_monitor_metrics};
use crate::telemetry::sample_memory;

use super::wndproc::create_island_hwnd;
use super::AppState;

pub(super) fn synthetic_media_snapshot() -> MediaSnapshot {
    let dim = 64u32;
    let mut pbgra = vec![0u8; (dim * dim * 4) as usize];
    for y in 0..dim {
        for x in 0..dim {
            let idx = ((y * dim + x) * 4) as usize;
            let r = 180 + (x * 75 / dim) as u8;
            let g = 40 + (y * 110 / dim) as u8;
            let b = 140 + ((dim - x) * 80 / dim) as u8;
            pbgra[idx] = b;
            pbgra[idx + 1] = g;
            pbgra[idx + 2] = r;
            pbgra[idx + 3] = 255;
        }
    }
    let aura = extract_dominant_color(&pbgra);
    let palette = extract_aura_palette(&pbgra);
    let wash = build_aura_wash(&pbgra, dim, dim, 999);
    MediaSnapshot {
        has_media: true,
        is_playing: true,
        title: "All I Need".into(),
        artist: "Radiohead".into(),
        album: "In Rainbows".into(),
        source_app_id: "Spotify.exe".into(),
        position_ms: 42_000,
        duration_ms: 229_000,
        timeline_seq: 1,
        playback_rate: 1.0,
        aura_color: aura,
        aura_palette: palette,
        aura_wash: wash,
        artwork: Some(MediaArtwork {
            id: 999,
            width: dim,
            height: dim,
            pbgra,
        }),
        lyrics: parse_lrc(
            "[00:25.000]<00:25.000>I'm <00:25.900>the <00:26.600>next <00:27.500>act <00:28.800>waiting <00:30.600>in <00:31.400>the <00:32.300>wings<00:34.500>\n[00:35.000]<00:35.000>I <00:36.200>only <00:38.000>stick <00:39.600>with <00:41.000>you <00:42.800>because <00:45.200>there <00:46.800>are <00:48.000>no <00:49.300>others<00:51.200>\n[00:52.000]<00:52.000>You <00:53.500>are <00:55.000>all <00:56.800>I <00:58.200>need<01:02.000>",
        ),
        lyrics_track_key: "radiohead|all i need".into(),
        audio_bars: [0.68, 0.90, 0.72, 0.86, 0.58],
        session_count: 1,
        active_session_idx: 0,
    }
}

pub(super) fn populate_synthetic_productivity(model: &mut IslandModel) {
    let recent = ClipboardItem {
        id: 1,
        kind: ClipboardItemKind::Text,
        content_text: "https://example.com/ailand".into(),
        image_path: String::new(),
        content_hash: "demo1".into(),
        width: 0,
        height: 0,
        pinned: true,
        created_at: 1_700_000_400,
    };
    model.recent_clip = Some(recent.clone());
    model.clipboard_items = vec![
        recent,
        ClipboardItem {
            id: 2,
            kind: ClipboardItemKind::Image,
            content_text: "Imagen 1920×1080 px".into(),
            image_path: String::new(),
            content_hash: "demo2".into(),
            width: 1920,
            height: 1080,
            pinned: false,
            created_at: 1_700_000_300,
        },
        ClipboardItem {
            id: 3,
            kind: ClipboardItemKind::Text,
            content_text: "cargo clippy --workspace --all-targets -- -D warnings".into(),
            image_path: String::new(),
            content_hash: "demo3".into(),
            width: 0,
            height: 0,
            pinned: false,
            created_at: 1_700_000_200,
        },
        ClipboardItem {
            id: 4,
            kind: ClipboardItemKind::Text,
            content_text: "Reunión de arquitectura hoy a las 16:00 — revisar Hito 2".into(),
            image_path: String::new(),
            content_hash: "demo4".into(),
            width: 0,
            height: 0,
            pinned: false,
            created_at: 1_700_000_100,
        },
    ];

    model.shelf_items = vec![
        ShelfItem {
            id: "d1".into(),
            kind: ShelfKind::Folder,
            name: "Releases_v5".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 0,
            temporary: false,
        },
        ShelfItem {
            id: "d2".into(),
            kind: ShelfKind::Image,
            name: "mockup_glass.png".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 428_500,
            temporary: false,
        },
        ShelfItem {
            id: "d3".into(),
            kind: ShelfKind::File,
            name: "Especificacion.pdf".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 2_140_000,
            temporary: false,
        },
        ShelfItem {
            id: "d4".into(),
            kind: ShelfKind::Text,
            name: "Nota_rapida.txt".into(),
            path: String::new(),
            preview_text: "Idea: micro-blur nativo en DWM".into(),
            size_bytes: 128,
            temporary: true,
        },
        ShelfItem {
            id: "d5".into(),
            kind: ShelfKind::File,
            name: "ailand-rust.zip".into(),
            path: String::new(),
            preview_text: String::new(),
            size_bytes: 342_000,
            temporary: false,
        },
    ];

    model.weather = Some(WeatherSnapshot {
        city: "Ciudad de México".into(),
        region: "CDMX, México".into(),
        latitude: 19.4326,
        longitude: -99.1332,
        temp_c: 23,
        feels_like_c: 22,
        humidity: 44,
        wind_kmh: 14,
        is_day: true,
        code: 2,
        condition: "Parcialmente nublado".into(),
        hourly: vec![
            WeatherHour { hour: "14:00".into(), temp_c: 23, code: 2, is_day: true },
            WeatherHour { hour: "15:00".into(), temp_c: 24, code: 1, is_day: true },
            WeatherHour { hour: "16:00".into(), temp_c: 23, code: 2, is_day: true },
            WeatherHour { hour: "17:00".into(), temp_c: 21, code: 3, is_day: true },
            WeatherHour { hour: "18:00".into(), temp_c: 19, code: 61, is_day: false },
            WeatherHour { hour: "19:00".into(), temp_c: 17, code: 0, is_day: false },
        ],
        daily: vec![
            WeatherDay { day: "Hoy".into(), date: "2026-12-26".into(), code: 2, max_c: 24, min_c: 11, rain_prob: 20 },
            WeatherDay { day: "Dom".into(), date: "2026-12-27".into(), code: 0, max_c: 25, min_c: 12, rain_prob: 5 },
            WeatherDay { day: "Lun".into(), date: "2026-12-28".into(), code: 61, max_c: 20, min_c: 10, rain_prob: 70 },
            WeatherDay { day: "Mar".into(), date: "2026-12-29".into(), code: 95, max_c: 19, min_c: 9, rain_prob: 85 },
            WeatherDay { day: "Mié".into(), date: "2026-12-30".into(), code: 1, max_c: 23, min_c: 11, rain_prob: 10 },
        ],
        updated_at: 1_700_000_000,
        updated_str: "14:25".into(),
        offline: false,
    });
}

/// Executes a deterministic GPU + DirectComposition + Media/Productivity/Hito2 smoke test.
pub(super) fn run_smoke_test(backend: RenderBackend) -> Result<String> {
    enable_per_monitor_dpi();
    let _ole = OleGuard::init()?;
    let metrics = primary_monitor_metrics();
    let (x, y, w, h) = compute_stage_bounds_for_mode(
        StageMode::TightCompact,
        metrics.screen,
        metrics.scale,
        0.0,
    );
    let hwnd = create_island_hwnd(x, y, w, h)?;

    let mut state = AppState::new(
        hwnd,
        metrics.screen,
        metrics.dpi,
        metrics.scale,
        backend,
        false,
        ThemeId::LiquidGlass,
        HubTab::Home,
    )?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }

    let backdrop = state.render.backdrop_mode();
    let backend_name = state.render.backend_name();
    let mut frames = 0u32;
    let mut render_ns: u128 = 0;

    let mut timed_render = |st: &mut AppState| -> Result<()> {
        let t0 = Instant::now();
        st.render.render(&st.model, false)?;
        render_ns += t0.elapsed().as_nanos();
        frames += 1;
        Ok(())
    };

    // Idle compact frame + hover pop bounce
    timed_render(&mut state)?;
    state.model.set_hovered(true);
    state.model.step(1.0 / 60.0);
    timed_render(&mut state)?;

    // Synthetic media + AlbumAura wash + single-line Nusa lyric + dynamic pill width
    state.ensure_stage_mode(StageMode::TightCompactMedia);
    state.model.theme = ThemeId::AlbumAura;
    state.model.apply_media_snapshot(synthetic_media_snapshot());
    populate_synthetic_productivity(&mut state.model);
    state.sync_compact_media_width();
    for _ in 0..45 {
        state.model.update_audio_aura(1.0 / 60.0);
        let active = state.model.step(1.0 / 60.0);
        timed_render(&mut state)?;
        if !active {
            break;
        }
    }

    // Morph cycle: Compact (media) -> Expanded -> Peek -> GameBar -> Toast -> Compact (idle)
    for target in [
        IslandState::Expanded,
        IslandState::Peek,
        IslandState::GameBar,
        IslandState::Toast,
        IslandState::Compact,
    ] {
        let stage = if target == IslandState::GameBar {
            StageMode::GameBarStage
        } else {
            StageMode::FullStage
        };
        state.ensure_stage_mode(stage);
        if target == IslandState::Compact {
            state.model.apply_media_snapshot(MediaSnapshot::default());
        }
        if target == IslandState::GameBar {
            state.model.gamebar.active_tab = GameBarTab::Utilities;
            state.model.gamebar.set_games(vec![GameEntry {
                appid: "smoke_1".into(),
                title: "Smoke Game".into(),
                playtime_minutes: 120,
                last_played: 100,
                cover_path: String::new(),
                launch_uri: String::new(),
                store: "steam".into(),
                cover: None,
                accent: None,
            }]);
        }
        if target == IslandState::Toast {
            state.model.trigger_toast("Smoke", "Testing toast morph", 0.5);
        } else {
            state.model.transition_to(target);
        }
        for _ in 0..110 {
            let active = state.model.step(1.0 / 60.0);
            timed_render(&mut state)?;
            if !active {
                break;
            }
        }
        if target == IslandState::GameBar {
            state.model.gamebar.active_tab = GameBarTab::Games;
            timed_render(&mut state)?;
            state.model.release_gamebar_resources();
            state.render.clear_game_covers();
        }
        if target == IslandState::Expanded {
            for tab in HubTab::ALL {
                state.model.active_tab = tab;
                timed_render(&mut state)?;
            }
            state.model.active_tab = HubTab::Shelf;
            state.model.drag_active = true;
            state.model.drag_pos_dip = Some((260.0, 140.0));
            timed_render(&mut state)?;
            state.model.trigger_drop_burst(Some((260.0, 140.0)));
            for _ in 0..10 {
                state.model.step(0.05);
                timed_render(&mut state)?;
            }
            state.model.drop_burst_progress = 0.0;
            state.model.active_tab = HubTab::Home;
        }
        if !state.model.wants_max_stage() {
            state.model.set_hovered(false);
            state.ensure_stage_mode(state.model.required_stage_mode());
        }
    }

    state.model.theme = ThemeId::AlbumAura;
    timed_render(&mut state)?;
    state.model.theme = ThemeId::OledPure;
    timed_render(&mut state)?;
    state.model.theme = ThemeId::LiquidGlass;
    timed_render(&mut state)?;

    state.trim_idle_resources();
    let mut final_rect = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut final_rect) };
    let mem = sample_memory();
    let avg_frame_ms = if frames > 0 {
        (render_ns as f64 / frames as f64) / 1_000_000.0
    } else {
        0.0
    };

    let summary = format!(
        "SMOKE_OK | backend={backend_name} | backdrop={backdrop} | private_mb={:.2} | ws_mb={:.2} | avg_frame_ms={avg_frame_ms:.2} | frames={frames} | final_hwnd={}x{} | dpi={:.0}",
        mem.private_mb,
        mem.working_set_mb,
        final_rect.right - final_rect.left,
        final_rect.bottom - final_rect.top,
        metrics.dpi,
    );

    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    drop(state);
    Ok(summary)
}
