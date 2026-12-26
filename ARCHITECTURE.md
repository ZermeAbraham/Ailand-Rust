# Ailand Native v5 — Architecture

Ailand Native v5 is a ground-up Rust + native Windows composition rewrite of Ailand, developed in parallel alongside the stable Python/PySide6 v4.9.x installation (`../Ailand`).

## Layering Contract (Unidirectional Dependencies — 8 Crates)

```text
ailand-app (thin binary entry point, CLI flags, --smoke-test)
    └── ailand-platform (Win32 HWND, DPI, tray, hotkeys, WM_CLIPBOARDUPDATE, OLE DnD,
                         lazy Settings window & lightweight 2-tab Game Bar overlay)
            ├── ailand-gaming (DisplayConfig/HDR/CoreAudio profiles, Steam/Epic/Playnite,
            │                  passive SetWinEventHook GameTracker, XInput, OTP, Discord IPC)
            ├── ailand-productivity (Clipboard + WIC PNG/DIB, Floating Shelf, lazy Open-Meteo Weather)
            ├── ailand-media (event-driven SMTC + Seek/FocusApp, WIC artwork, WASAPI loopback, LRCLIB)
            ├── ailand-storage (shared winsqlite3.dll wrapper, WAL, quick_check, v0→v1 migrations)
            ├── ailand-render (thread-cached DispatcherQueue, Windows.UI.Composition,
            │                  HostBackdropBlur, D3D11/D2D1/DWrite, boxless Smooth/OLED painter,
            │                  Settings painter, Game Bar 2-tab carousel painter — zero PushLayer)
            └── ailand-core (pure Rust: state, springs, layout, hit-testing, themes, settings,
                             gaming models, OTP extractor, LRC, aura, JSON, SHA-256)
```

### Rules
1. **`ailand-core` has zero OS dependencies.** Everything in `state`, `motion`, `layout`, `theme`, `settings`, and `gaming` is pure, deterministic, and unit-testable anywhere.
2. **`ailand-render` owns all COM/GPU graphics resources.** Higher layers call `RenderEngine` with immutable snapshots of state + geometry; no `ID2D1*` or `Compositor` types leak out. Zero `dc.PushLayer` calls anywhere (keeps WARP RAM ultra-low). A single `DispatcherQueueController` is cached per thread so lazy secondary windows (`Settings`, `Game Bar`) share Windows.UI.Composition cleanly.
3. **`ailand-platform` owns Win32 lifecycle and idle discipline.**
   - Animation timer (`TIMER_ANIM`) runs **only** while springs are unsettled and is immediately killed when settled.
   - Media UI timer (`TIMER_MEDIA_UI`) runs **only** while audio is actively playing.
   - Gamepad combo timer (`TIMER_GP_COMBO`) runs **only** while an XInput controller is connected (`WM_DEVICECHANGE`).
   - OLED Care pixel-shift timer (`TIMER_OLED_SHIFT`, 180 s) runs **only** when `ThemeId::OledPure` and `oled_care` are enabled.
   - `GameTracker` uses passive `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` (0% polling) and hides the island / kills desktop timers during games when configured.
   - `SettingsWindow` and `GameBarWindow` are strictly lazy (`0 MB` overhead when closed).
   - Minute clock timer (`TIMER_MINUTE`) fires exactly once per minute change.
   - The HWND and swapchain shrink to the compact pill bounds + shadow margin when settled in `Compact`/`Orb`, avoiding unnecessary VRAM/RAM and click interception.
4. **No monoliths or heavy dependencies.** Pure `windows 0.62.2` + `winhttp.dll` + `winsqlite3.dll` + `xinput1_4.dll` + WinRT/Win32 APIs.

## Target Directory Outside OneDrive
`.cargo/config.toml` redirects build artifacts to `C:/Users/abrah/.cargo-targets/ailand-rust` so OneDrive never syncs or locks build files.

## Roadmap
- **Milestone 0 (Done):** Visual laboratory — `HostBackdropBrush` + `CLSID_D2D1GaussianBlur`, spring morphs (`Compact` / `Expanded` / `Orb` / `Toast`), 3 themes (`Liquid Glass`, `Album Aura`, `OLED`), dynamic HWND stage, native tray icon, live RAM telemetry, 0% idle CPU.
- **Milestone 1 (Done):** Daily pill & boxless Smooth/OLED hub — WinRT SMTC media + seek/focus, Nusa single-line compact lyrics, album aura wash & colors, WASAPI audio-reactive waves, lyrics sync (`WinHTTP` + `winsqlite3`), clipboard history (`WM_CLIPBOARDUPDATE` + WIC PNG/DIB), OLE Drag & Drop 5-tile Shelf, lazy Open-Meteo weather, mouse wheel tab/list scrolling.
- **Milestone 2 (Done):** Ailand signature features & native Settings — `ailand-gaming` crate (DisplayConfig/HDR/CoreAudio profiles with Python JSON auto-import, Steam/Epic/Playnite library, passive `GameTracker`, XInput joystick + hotplug + haptics, Win+V-excluded OTP clipboard helper, lazy Discord IPC probe), OLED Care pixel-shift, frameless 6-section Settings window (`0 MB` when closed), and lightweight 2-tab Game Bar (`Utilidades`: `Modo TV` + `Playnite` | `Juegos`: animated cover carousel with joystick navigation).
- **Milestone 3:** AI & utilities — Quick Ask (Gemini SSE via `WinHTTP`, instant converter, local search), screenshot editor & OCR, auto-updater.
