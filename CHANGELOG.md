# Changelog

## v5.2.0 — Reparación modular, sincronización de letras, mandos, foco modal y auto-updater end-to-end

- **Auto-hide en juegos (`game_tracker`, `bridge_ctl`, `timers`, `stage`, `discord_ctl`):** añade `EVENT_OBJECT_SHOW` y `EVENT_OBJECT_LOCATIONCHANGE` (debounce `120 ms`, filtrado al HWND en primer plano) más `recheck_foreground()` para ocultar la isla incluso cuando Steam se cierra antes de que el juego pase a fullscreen.
- **Mandos (`sony_hid`, `gamepad`, `raw_devices`, `gaming_ctl`):** cruza verificación con `SetupDiEnumDeviceInterfaces` y revalida el feature report BT `0x05`/`0x02` contra PDOs fantasma de DualSense; evita que un timeout de `haptics.stop_and_barrier()` (ahora `350 ms`) aborte el descubrimiento de GameSir; añade VID `0x3537` y fallback `HidD_GetProductString`; restaura el botón Home/Guide/PS en escritorio y en juegos manteniendo **0 timers** con 0 mandos conectados.
- **Foco modal no reentrante (`host/modal_focus.rs`):** difiere `force_foreground_hwnd()` fuera del borrow de `RefCell` vía `WM_APP_MODAL_FOCUS`, registra `Esc` también en `GameBar` y garantiza el cierre automático al hacer clic fuera en `GameBar` y `QuickAsk`.
- **Letras sincronizadas (`media/clock.rs`, `smtc`, `lyrics`):** nuevo `PlaybackClock` monotónico con `Instant` + `playback_rate`; separa `LyricsReady` con `timeline_seq` para no rebobinar la línea de tiempo; espera hasta `600 ms` por `duration_ms > 0` y valida duración antes de consultar/cachear en `lyrics_cache`.
- **Auto-updater end-to-end (`updater.rs`, `host/updater_ctl.rs`, Ajustes → Sistema):** corrige `GITHUB_REPO` a `ZermeAbraham/Ailand-Rust` y añade el botón **Descargar e instalar** con verificación SHA-256 y reemplazo seguro en caliente. `ailand-guard` mantiene releases separados en `ZermeAbraham/ailand-guard`.
- **Releases automáticos:** nuevo `.github/workflows/release.yml` para pruebas, `clippy -D warnings`, compilación release, `.sha256` sin BOM, tag y publicación en GitHub Releases.

## v5.1.0 — Bóveda nativa `ailand-vault` (Bitwarden / Vaultwarden + Windows Hello TPM)

- **Nuevo crate `ailand-vault` (MIT clean-room, 0 crates externos nuevos):** protocolo Bitwarden/Vaultwarden sobre `WinHTTP` (TLS 1.2/1.3), Argon2id (RFC 9106) + BLAKE2b (RFC 7693), Windows CNG (`bcrypt.dll`) para AES-256-CBC/GCM, HMAC, PBKDF2, HKDF-Expand (RFC 5869) y CSPRNG, TOTP (RFC 6238 / Base32 / Steam Guard), edición básica y sobre sellado offline (`vault.sealed`).
- **Higiene estricta de secretos:** wrappers `SecretBytes` / `SecretString` / `SecretKey32` / `SymmetricKey` sin `Debug`/`Display`, con `wipe()` / `wipe_units()` volátil y comparación `ct_eq()` en tiempo constante. Sin contraseñas en texto plano en disco ni SQLite y sin módulo de correo.
- **Windows Hello TPM real:** desbloqueo vía `KeyCredentialManager` (firma de reto de 32 bytes para derivar llave AES-256-GCM de sellado, nunca `UserConsentVerifier` booleano), compuerta de clic explícito (`< 3 s`) y fallback limpio a contraseña maestra.
- **Detección contextual Nivel A bajo demanda (0% polling):** captura única con `GetForegroundWindow` + `.exe` + título y lectura de barra de direcciones en navegadores vía `IUIAutomation` (timeout 250 ms), coincidencias exactas primero, copia excluida de `Win+V` con auto-limpieza a 30 s y auto-escritura `SendInput` Unicode tras verificar foco.
- **UI minimalista *lazy* (`HubTab::Vault`, `Ctrl+Alt+K`):** 0 `PushLayer`, `0 MB` en reposo y auto-bloqueo tras inactividad/suspensión.

## v5.0.0 — Reescritura nativa en Rust (Win32 + Direct2D + SChannel)

- **Arquitectura modular:** 8 crates (`core`, `storage`, `media`, `productivity`, `gaming`, `render`, `platform`, `app`) sin `PushLayer`, sin dependencias pesadas (`reqwest`/`tokio`/`rusqlite`/`openssl`/`regex`) y ventanas secundarias de **0 MB** al cerrar.
- **Rendimiento:** binario release de ~1 MB, ~12–16 MB de RAM privada en reposo, WARP + `DWMWA_USE_HOSTBACKDROPBRUSH`.
- **OTP Estrella:** soporte híbrido WinRT (MSIX + Win32 unpackaged), cliente IMAP IDLE (RFC 2177) nativo con Windows SChannel TLS, banner interactivo `[Pegar]` con `SendInput` + restauración del portapapeles, exclusión Win+V y diagnóstico en vivo.
- **Editor de Capturas 1:1:** 8 herramientas (`1–8`), pixelado real en PBGRA, recorte, zoom, undo/redo, copia `CF_DIB`, WinRT OCR, `Paint`, `Estante` y ventana flotante `Pin`.
- **In-Island UX:** `Quick Ask`, `Game Bar` y `Onboarding` viven dentro del mismo HWND de la isla. `WM_NCHITTEST` ofrece click-through real fuera de la píldora.
- **Hardware & Pantallas:** perfiles de pantalla/audio con cascada de 3 pasos + rollback, HDR, mandos XInput + Sony DualSense/DS4 HID con háptica monotónica y `GameTracker` universal con `SHQueryUserNotificationState`.
- **Integraciones & Seguridad:** Discord Local RPC bajo demanda (Named Pipe), DPAPI para todos los secretos, `zip_writer` endurecido en streaming (64 KB, bloqueo de raíces de unidad) y auto-updater con verificación SHA-256 + reemplazo seguro.
- **Alcance minimalista:** conserva únicamente el modo minimalista (sin modo extendido, sin Modo Bolita, sin Pomodoro ni Tareas).
