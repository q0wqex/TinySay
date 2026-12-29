use std::time::Duration;

use arboard::Clipboard;
use enigo::{Direction, Enigo, Keyboard, Settings};

pub fn paste_or_copy(text: &str, auto_paste: bool) -> Result<(), String> {
    if text.trim().is_empty() {
        return Ok(());
    }

    let mut clipboard = Clipboard::new().map_err(|e| format!("clipboard open: {e}"))?;
    let previous = if auto_paste {
        clipboard.get_text().ok()
    } else {
        None
    };

    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("clipboard write: {e}"))?;
    drop(clipboard);

    if !auto_paste {
        return Ok(());
    }

    // Small settle delay so target app sees the updated clipboard content.
    std::thread::sleep(Duration::from_millis(35));

    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("enigo init: {e}"))?;

    let (mod_key, v_key) = crate::platform::paste_shortcut();

    let ctrl_down = enigo.key(mod_key, Direction::Press);
    let v_click = enigo.key(v_key, Direction::Click);
    let ctrl_up = enigo.key(mod_key, Direction::Release);

    if let Err(e) = ctrl_down.and(v_click).and(ctrl_up) {
        return Err(format!("send Ctrl+V: {e}"));
    }

    if let Some(prev_text) = previous {
        let _ = std::thread::Builder::new()
            .name("tinysay-clip-restore".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(220));
                if let Ok(mut cb) = Clipboard::new() {
                    let _ = cb.set_text(prev_text);
                }
            });
    }

    Ok(())
}
