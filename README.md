# TinySay

Minimalist offline voice dictation for **Windows** and **Linux**, written in pure Rust (`eframe` / `egui`) — no Tauri, no WebView, no Node.js, no cloud.

[Русская версия](README.ru.md)

## Features

- **Offline speech recognition** powered by [`tinyasr 0.1.0`](https://crates.io/crates/tinyasr) (`en`, `ru`, `uk` pack, ~38 MB total compressed download).
- **Direct mirror downloader** with progress bar, `308` redirect following, `.gz` unpacking via atomic `.part` files, integrity checks, and manual file import fallback.
- **Auto language detection (`TinyLID`)** with Silero VAD speech buffering (waits for ~1.2 s of real speech, up to 6 s timeout, falls back to UI language on silence, and uses top-2 pack languages when confidence < 0.72).
- **Global hotkeys with suppression** (`Toggle` and `Hold` / Push-to-Talk modes, layout-independent physical key codes like `CapsLock`, `AltRight`, `ControlRight`, `F8`, or combinations):
  - Windows: `WH_KEYBOARD_LL` hook returning `LRESULT(1)` to swallow the trigger key without toggling `CapsLock`.
  - Linux: X11 `XGrabKey` with safe fallback on Wayland.
- **Switchable transparent overlay** (always-on-top, bottom-center, non-activating):
  - **Droplet** (default): compact pulsing RMS droplet with amber processing glow and green/red flashes.
  - **Text bar**: compact pill with status dot, RMS mini-waveform, live preview text, and language badge.
- **Clipboard auto-paste** (`Ctrl+V` with previous clipboard restore after ~220 ms) and optional **auto-paragraphs (`TinyPar`)**.
- **System tray** (`Open`, `Dictate` / `Stop`, `Quit`) and **RU / EN** UI.

## Build

```bash
cargo test
cargo build --release
```

On Ubuntu/Debian install system dev packages first:

```bash
sudo apt-get install -y libasound2-dev libx11-dev libxcb1-dev libxkbcommon-dev libdbus-1-dev libgl1-mesa-dev pkg-config
```

## License

Licensed under **GPL-3.0-or-later** (see [LICENSE](LICENSE)) due to `tinyasr`.
