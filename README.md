# TinySay

Minimalist offline voice dictation for **Windows**, written in Rust + [Slint](https://slint.dev) — no Tauri, no WebView, no Node.js, no GPU driver overhead, no cloud.

> **Platforms:** Windows is supported today. **Linux** and **macOS** support is planned (OS-specific code is already isolated under `src/platform/`).

[Русская версия](README.ru.md)

## Features

- **Ultra-low footprint in idle:** ~**57 MB** Private RAM in tray (`--autostart`) / ~**59 MB** with main window open, **0 MB GPU**, **0% CPU**. Uses Slint `renderer-software` with a custom Win32 `UpdateLayeredWindow` (`ULW_ALPHA`) host — zero `wgpu`/DX12/OpenGL overhead and crisp per-pixel rounded transparency.
- **Offline speech recognition** powered by [`tinyasr 0.1.0`](https://crates.io/crates/tinyasr) (38 downloadable language packs; default `en-ru-uk` pack ~38 MB compressed).
- **Direct mirror downloader** with progress bar, `308` redirect following, `.gz` unpacking via atomic `.part` files, integrity checks, and manual file import fallback.
- **Lazy auto language detection (`TinyLID`)** with Silero VAD speech buffering (waits for ~1.2 s of real speech, up to 6 s timeout, falls back to UI language on silence, uses top-2 pack languages when confidence < 0.72). `TinyLID` weights (~33.7 MB in RAM) are loaded only during `Auto` detection and dropped immediately afterward.
- **Global hotkeys with suppression** (`Toggle` and `Hold` / Push-to-Talk modes, layout-independent physical key codes like `CapsLock`, `AltRight`, `ControlRight`, `F8`, or combinations) via Windows `WH_KEYBOARD_LL` hook (swallows trigger key without toggling `CapsLock`, ignores injected input).
- **Switchable transparent overlay** (always-on-top, bottom-center, click-through, non-activating):
  - **Droplet**: compact pulsing RMS droplet with amber processing animation and green/red flashes.
  - **Bar**: compact pill with status dot, RMS mini-waveform, live preview text, and language badge.
- **Clipboard auto-paste** (`Ctrl+V` with previous clipboard restore after ~220 ms) and optional **auto-paragraphs (`TinyPar`)**.
- **Native system tray** (`Open`, `Dictate` / `Stop`, `Quit`), `--autostart` registry support, **RU / EN** UI, and per-monitor DPI scaling.

## Build (Windows)

```powershell
cargo test
cargo build --release
```

Prebuilt Windows binaries are published automatically via GitHub Actions on `v*` tags (`tinysay-windows-x86_64.exe`).

## Architecture

- `ui/` — declarative Slint UI (`app.slint`, `main.slint`, `overlay.slint`, `theme.slint`).
- `src/` — platform-agnostic app controller (`app.rs`), ASR engine (`engine.rs`), downloader (`models.rs`), audio capture (`audio.rs`), hotkeys (`hotkey.rs`), config (`config.rs`), i18n (`i18n.rs`).
- `src/platform/windows/` — isolated Win32 glue (`slint_host.rs`, `tray.rs`, `hotkey_hook.rs`, `autostart.rs`, `dialog.rs`) behind the `src/platform/mod.rs` contract for future Linux and macOS backends.

## License

Licensed under **GPL-3.0-or-later** (see [LICENSE](LICENSE)).
