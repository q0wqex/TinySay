//! Platform abstraction boundary.
//!
//! Currently only `windows` is built. To add Linux or macOS later, implement a sibling
//! submodule (`linux/` or `macos/`) exposing the same interface and select it here with `#[cfg]`.
//!
//! Required surface for a platform backend:
//! - `install_ui_platform() -> Result<(), slint::PlatformError>`
//! - `start_window_drag()`
//! - `minimize_main_window()`
//! - `position_overlay_bottom_center(logical_w: f32, logical_h: f32)`
//! - `paste_shortcut() -> (enigo::Key, enigo::Key)` (modifier, paste key)
//! - `autostart::{is_enabled() -> bool, set_enabled(bool) -> Result<(), String>}`
//! - `dialog::pick_model_files() -> Vec<std::path::PathBuf>`
//! - `hotkey_hook::{HotkeyHookHandle, start(state) -> HotkeyHookHandle}`
//! - `tray::{TrayAction, TrayHandle, create(strings, on_event) -> TrayHandle}`

mod windows;

pub use self::windows::*;
