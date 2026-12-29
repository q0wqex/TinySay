pub mod autostart;
pub mod dialog;
pub mod hotkey_hook;
pub mod slint_host;
pub mod tray;

use enigo::Key;

pub use self::slint_host::{
    install_ui_platform, minimize_main_window, position_overlay_bottom_center, start_window_drag,
};

/// Returns `(modifier, v_key)` for simulating paste independently of keyboard layout.
/// On macOS this will return `(Key::Meta, Key::Unicode('v'))`.
pub fn paste_shortcut() -> (Key, Key) {
    (Key::Control, Key::Other(0x56)) // VK_V
}
