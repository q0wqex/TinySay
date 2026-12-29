# TinySay

Minimalist offline voice dictation for **Windows**, written in Rust + [Slint](https://slint.dev) — no Tauri, no WebView, no Node.js, no GPU driver overhead, no cloud.

> **Platforms:** Windows is supported today. **Linux** and **macOS** support is planned (OS-specific code is already isolated under `src/platform/`).

[Русская версия](README.ru.md)

<p align="center">
  <img src="assets/screenshots/main_window_en.png" alt="TinySay main window" width="480">
</p>

## Features

- **Ultra-low footprint in idle:** ~**57 MB** Private RAM in tray (`--autostart`) / ~**59 MB** with main window open, **0 MB GPU**, **0% CPU**. Uses Slint `renderer-software` with a custom Win32 `UpdateLayeredWindow` (`ULW_ALPHA`) host — zero `wgpu`/DX12/OpenGL overhead and crisp per-pixel rounded transparency.
- **Offline speech recognition** powered by [`tinyasr 0.1.0`](https://crates.io/crates/tinyasr) (38 downloadable language packs; default `en-ru-uk` pack ~38 MB compressed).
- **Direct mirror downloader** with progress bar, `308` redirect following, `.gz` unpacking via atomic `.part` files, integrity checks, and manual file import fallback.
- **Lazy auto language detection (`TinyLID`)** with Silero VAD speech buffering (waits for ~1.2 s of real speech, up to 6 s timeout, falls back to UI language on silence, uses top-2 pack languages when confidence < 0.72). `TinyLID` weights (~33.7 MB in RAM) are loaded only during `Auto` detection and dropped immediately afterward.
- **Global hotkeys with suppression** (`Toggle` and `Hold` / Push-to-Talk modes, layout-independent physical key codes like `CapsLock`, `AltRight`, `ControlRight`, `F8`, or combinations) via Windows `WH_KEYBOARD_LL` hook (swallows trigger key without toggling `CapsLock`, ignores injected input).
- **Switchable transparent overlay** (always-on-top, bottom-center, click-through, non-activating):
  - **Droplet**: compact pulsing RMS droplet with amber processing animation and green/red flashes.
  - **Bar**: compact pill with status dot, RMS mini-waveform, live preview text, and language badge.

| Droplet (`64×64`) | Bar (`432×48`) |
| :---: | :---: |
| <img src="assets/screenshots/overlay_droplet_en.png" alt="Droplet overlay modes" width="380"> | <img src="assets/screenshots/overlay_bar_en.png" alt="Bar overlay modes" width="410"> |

<sub>Overlay previews rendered directly from <code>ui/overlay.slint</code> geometry and palette.</sub>

- **Clipboard auto-paste** (`Ctrl+V` with previous clipboard restore after ~220 ms) and optional **auto-paragraphs (`TinyPar`)**.
- **Native system tray** (`Open`, `Dictate` / `Stop`, `Quit`), `--autostart` registry support, **RU / EN** UI, and per-monitor DPI scaling.

## Idle Footprint

Measured on the same machine (Windows 11 build 26300, 8 cores, 15.75 GB RAM) — native Rust + software Slint release build vs an Electron dictation client in idle:

<p align="center">
  <img src="assets/screenshots/compare_en.png" alt="TinySay v0.1.0 vs Wispr Flow 1.6.1959 idle footprint" width="760">
</p>

## Install (Windows)

Download the latest release from [GitHub Releases](https://github.com/q0wqex/TinySay/releases):

- **Installer (recommended):** `tinysay-setup-windows-x86_64.exe` — installs per-user into `%LOCALAPPDATA%\Programs\TinySay` (no admin rights required), adds a Start Menu shortcut, optionally sets up a Desktop shortcut and autostart, and uninstalls cleanly from **Settings → Apps** (removing the autostart entry and optionally deleting downloaded models and settings).
- **Portable:** `tinysay-portable-windows-x86_64.exe` — standalone executable that stores models (`data\models`) and settings (`data\config.json`) right next to itself. You can also force portable mode for a renamed `tinysay.exe` by placing an empty `portable` or `portable.txt` file next to it.

In standard (installed) mode, downloaded models are stored in `%LOCALAPPDATA%\tinysay\TinySay\data\models` and settings in `%APPDATA%\tinysay\TinySay\config\config.json`.

### Uninstall (portable)

Exit TinySay from the tray, disable autostart if enabled, and delete the portable `.exe` along with the `data` folder next to it.

## Build (Windows)

```powershell
cargo test
cargo build --release
```

To build the Inno Setup installer locally (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```powershell
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "installer\tinysay.iss"
```

Prebuilt Windows binaries (both the installer `tinysay-setup-windows-x86_64.exe` and portable `tinysay-portable-windows-x86_64.exe`) are published automatically via GitHub Actions on `v*` tags.

## Architecture

- `ui/` — declarative Slint UI (`app.slint`, `main.slint`, `overlay.slint`, `theme.slint`).
- `src/` — platform-agnostic app controller (`app.rs`), ASR engine (`engine.rs`), downloader (`models.rs`), audio capture (`audio.rs`), hotkeys (`hotkey.rs`), config (`config.rs`), i18n (`i18n.rs`).
- `src/platform/windows/` — isolated Win32 glue (`slint_host.rs`, `tray.rs`, `hotkey_hook.rs`, `autostart.rs`, `dialog.rs`) behind the `src/platform/mod.rs` contract for future Linux and macOS backends.

## License

Licensed under **GPL-3.0-or-later** (see [LICENSE](LICENSE)).
