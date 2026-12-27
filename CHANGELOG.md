# Changelog

## v5.0.0 — Reescritura nativa en Rust (Win32 + Direct2D + SChannel)

- **Arquitectura modular:** 8 crates (`core`, `storage`, `media`, `productivity`, `gaming`, `render`, `platform`, `app`) sin `PushLayer`, sin dependencias pesadas (`reqwest`/`tokio`/`rusqlite`/`openssl`/`regex`) y ventanas secundarias de **0 MB** al cerrar.
- **Rendimiento:** binario release de ~1 MB, ~12–16 MB de RAM privada en reposo, WARP + `DWMWA_USE_HOSTBACKDROPBRUSH`.
- **OTP Estrella:** soporte híbrido WinRT (MSIX + Win32 unpackaged), cliente IMAP IDLE (RFC 2177) nativo con Windows SChannel TLS, banner interactivo `[Pegar]` con `SendInput` + restauración del portapapeles, exclusión Win+V y diagnóstico en vivo.
- **Editor de Capturas 1:1:** 8 herramientas (`1–8`), pixelado real en PBGRA, recorte, zoom, undo/redo, copia `CF_DIB`, WinRT OCR, `Paint`, `Estante` y ventana flotante `Pin`.
- **In-Island UX:** `Quick Ask`, `Game Bar` y `Onboarding` viven dentro del mismo HWND de la isla. `WM_NCHITTEST` ofrece click-through real fuera de la píldora.
- **Hardware & Pantallas:** perfiles de pantalla/audio con cascada de 3 pasos + rollback, HDR, mandos XInput + Sony DualSense/DS4 HID con háptica monotónica y `GameTracker` universal con `SHQueryUserNotificationState`.
- **Integraciones & Seguridad:** Discord Local RPC bajo demanda (Named Pipe), DPAPI para todos los secretos, `zip_writer` endurecido en streaming (64 KB, bloqueo de raíces de unidad) y auto-updater con verificación SHA-256 + reemplazo seguro.
- **Alcance minimalista:** conserva únicamente el modo minimalista (sin modo extendido, sin Modo Bolita, sin Pomodoro ni Tareas).
