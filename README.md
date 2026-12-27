# Ailand v5 (Native Rust)

Dynamic Island 100% nativa para Windows 10/11 construida en Rust sobre Win32, Direct2D/DirectWrite y Windows.UI.Composition (**< 1 MB**, ~12–16 MB de RAM privada en reposo, **0 dependencias pesadas**, **0 polling en reposo**).

## Características principales

- **Píldora minimalista inteligente:** `Live Glass` (`HostBackdrop` real), `Album Aura` y `OLED` (base negra pura + aura reactiva del álbum + pixel-shift).
- **Click-through real (`WM_NCHITTEST`):** todos los píxeles transparentes alrededor y debajo de la isla pasan clics directo a las ventanas debajo.
- **Repliegue inteligente (`Peek`) & GameTracker universal:** se repliega sobre navegadores con pestañas superiores y solo oculta la isla en juegos/emuladores reales (`SHQueryUserNotificationState`), respetando Explorador y shells de escritorio externos.
- **Lector OTP (2FA) instantáneo:** modo híbrido WinRT (`NotificationChanged` + fallback Win32 sin MSIX) + cliente **IMAP IDLE (RFC 2177)** nativo con TLS SChannel de Windows (solo lectura, `EXAMINE INBOX`), banner interactivo **`[Pegar]`** con `SendInput` Ctrl+V, exclusión Win+V/nube y restauración automática del portapapeles.
- **Quick Ask integrado en la isla:** conversor instantáneo de matemáticas/unidades/divisas, búsqueda local perezosa y streaming Gemini SSE (API key cifrada con DPAPI).
- **Editor de Capturas 1:1 + OCR + Pin:** 8 herramientas (`1–8`: Lápiz, Marcador, Flecha, Rectángulo, Difuminar/Pixelar, Recortar, Pasos ①②③, Texto), grosores `S/M/L`, 6 colores, zoom, undo/redo, copia real `CF_DIB`, WinRT OCR (`Ctrl+E`), `Paint`, `Estante` y ventana flotante **`Pin`**.
- **Game Bar integrada + Mandos:** 2 pestañas (`Utilidades`: Modo TV/HDR y Playnite; `Juegos`: carrusel con resorte), soporte **XInput + Sony DualSense/DS4 HID** con háptica calibrada y perfiles pantalla/audio con rollback de seguridad.
- **Discord Local RPC (bajo demanda):** Named Pipe `discord-ipc-0..9`, mute/estado de voz y enlace rápido a canales al abrir juegos configurados.
- **Productividad minimalista:** Portapapeles con historial SQLite y deduplicación SHA-256, Estante Drag & Drop con compresión ZIP en streaming (64 KB, sin raíces de unidad, cancelable) y Clima Open-Meteo bajo demanda.
- **Privacidad y seguridad:** cero telemetría, credenciales cifradas exclusivamente con **Windows DPAPI**, notificaciones/OTP/IMAP opt-in, y auto-updater con allowlist HTTPS + verificación SHA-256.

## Atajos predeterminados (personalizables en Configuración → Atajos)

| Atajo | Acción |
|---|---|
| `Ctrl + Alt + Espacio` | Quick Ask (Gemini / Conversor / Apps) |
| `Ctrl + Alt + P` | Captura de pantalla + Editor 1:1 + OCR |
| `Ctrl + Alt + G` / Botón Home | Game Bar integrada |
| `Ctrl + Alt + S` | Replegar / restaurar borde (`Peek`) |
| `Ctrl + Alt + O` | Pegar último OTP activo |
| `Ctrl + Alt + D` | Discord Voz (Mute / Abrir canal) |
| `Ctrl + Alt + Shift + H` | Alternar HDR |
| `Ctrl + Alt + 1..5` | Perfiles de pantalla y audio |

## Compilar desde fuente

```powershell
cargo test --workspace
cargo build --release
```

El ejecutable queda en `target/release/ailand.exe`. Puedes personalizar el repositorio del auto-updater en tiempo de compilación mediante la variable de entorno `AILAND_GITHUB_REPO` (`owner/repo`).

## Licencia

MIT
