# Ailand Native v5 — Architecture

Ailand Native v5 is a ground-up Rust + native Windows composition rewrite of Ailand, developed in parallel alongside the stable Python/PySide6 v4.9.x installation (`../Ailand`).

## Layering Contract (Unidirectional Dependencies)

```text
ailand-app (thin binary entry point, CLI flags, --smoke-test)
    └── ailand-platform (Win32 HWND, DPI, tray, telemetry, WM_CLIPBOARDUPDATE, OLE Drag & Drop)
            ├── ailand-productivity (Clipboard + WIC PNG/DIB, Floating Shelf, lazy Open-Meteo Weather)
            ├── ailand-media (event-driven SMTC, WIC artwork, WASAPI loopback, LRCLIB)
            ├── ailand-storage (shared winsqlite3.dll wrapper, WAL, quick_check, v0→v1 migrations)
            ├── ailand-render (Windows.UI.Composition, HostBackdropBlur, D3D11, D2D1, DWrite)
            └── ailand-core (pure Rust: state, springs, layout, hit-testing, themes, LRC, aura, JSON, SHA-256)
```

### Rules
1. **`ailand-core` has zero OS dependencies.** Everything in `state`, `motion`, `layout`, and `theme` is pure, deterministic, and unit-testable anywhere.
2. **`ailand-render` owns all COM/GPU graphics resources.** Higher layers call `RenderEngine` with immutable snapshots of state + geometry; no `ID2D1*` or `Compositor` types leak out.
3. **`ailand-platform` owns Win32 lifecycle and idle discipline.**
   - Animation timer (`TIMER_ANIM`) runs **only** while springs are unsettled and is immediately killed when settled.
   - Minute clock timer (`TIMER_MINUTE`) fires exactly once per minute change.
   - The HWND and swapchain shrink to the compact pill bounds + shadow margin when settled in `Compact`/`Orb`, avoiding unnecessary VRAM/RAM and click interception.
4. **No monoliths.** New features live in dedicated modules/crates and are initialized lazily on demand.

## Target Directory Outside OneDrive
`.cargo/config.toml` redirects build artifacts to `C:/Users/abrah/.cargo-targets/ailand-rust` so OneDrive never syncs or locks build files.

## Roadmap
- **Milestone 0 (Done):** Visual laboratory — `HostBackdropBrush` + `CLSID_D2D1GaussianBlur`, spring morphs (`Compact` / `Expanded` / `Orb` / `Toast`), 3 themes (`Liquid Glass`, `Album Aura`, `OLED`), dynamic HWND stage, native tray icon, live RAM telemetry, 0% idle CPU.
- **Milestone 1 (Done):** Daily pill & minimal hub — WinRT SMTC media, album aura colors, WASAPI audio-reactive waves, lyrics sync (`WinHTTP` + `winsqlite3`), clipboard history (`WM_CLIPBOARDUPDATE` + WIC PNG/DIB), OLE Drag & Drop Shelf, and lazy Open-Meteo weather.
- **Milestone 2:** Ailand signature features — Display/Audio/HDR profiles, event-driven Gamepad/BT monitor (`WM_DEVICECHANGE`), Game Tracker & Game Bar, OLED Care, OTP reader (WinRT toasts + IMAP), Discord Local RPC.
- **Milestone 3:** Productivity & polish — Quick Ask (Gemini SSE via `WinHTTP`, instant converter, local search), screenshot editor & OCR, native settings window, auto-updater.
