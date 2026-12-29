use std::fmt;
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::HotkeyMode;
use crate::wake::WakeHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhysicalKey {
    CapsLock,
    ControlLeft,
    ControlRight,
    ShiftLeft,
    ShiftRight,
    AltLeft,
    AltRight,
    SuperLeft,
    SuperRight,
    Space,
    Tab,
    Enter,
    Backspace,
    Escape,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Backquote,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
}

impl PhysicalKey {
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::ControlLeft
                | Self::ControlRight
                | Self::ShiftLeft
                | Self::ShiftRight
                | Self::AltLeft
                | Self::AltRight
                | Self::SuperLeft
                | Self::SuperRight
        )
    }

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::CapsLock => "CapsLock",
            Self::ControlLeft => "ControlLeft",
            Self::ControlRight => "ControlRight",
            Self::ShiftLeft => "ShiftLeft",
            Self::ShiftRight => "ShiftRight",
            Self::AltLeft => "AltLeft",
            Self::AltRight => "AltRight",
            Self::SuperLeft => "SuperLeft",
            Self::SuperRight => "SuperRight",
            Self::Space => "Space",
            Self::Tab => "Tab",
            Self::Enter => "Enter",
            Self::Backspace => "Backspace",
            Self::Escape => "Escape",
            Self::Insert => "Insert",
            Self::Delete => "Delete",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::Backquote => "Backquote",
            Self::Minus => "Minus",
            Self::Equal => "Equal",
            Self::BracketLeft => "BracketLeft",
            Self::BracketRight => "BracketRight",
            Self::Backslash => "Backslash",
            Self::Semicolon => "Semicolon",
            Self::Quote => "Quote",
            Self::Comma => "Comma",
            Self::Period => "Period",
            Self::Slash => "Slash",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::KeyA => "KeyA",
            Self::KeyB => "KeyB",
            Self::KeyC => "KeyC",
            Self::KeyD => "KeyD",
            Self::KeyE => "KeyE",
            Self::KeyF => "KeyF",
            Self::KeyG => "KeyG",
            Self::KeyH => "KeyH",
            Self::KeyI => "KeyI",
            Self::KeyJ => "KeyJ",
            Self::KeyK => "KeyK",
            Self::KeyL => "KeyL",
            Self::KeyM => "KeyM",
            Self::KeyN => "KeyN",
            Self::KeyO => "KeyO",
            Self::KeyP => "KeyP",
            Self::KeyQ => "KeyQ",
            Self::KeyR => "KeyR",
            Self::KeyS => "KeyS",
            Self::KeyT => "KeyT",
            Self::KeyU => "KeyU",
            Self::KeyV => "KeyV",
            Self::KeyW => "KeyW",
            Self::KeyX => "KeyX",
            Self::KeyY => "KeyY",
            Self::KeyZ => "KeyZ",
            Self::Digit0 => "Digit0",
            Self::Digit1 => "Digit1",
            Self::Digit2 => "Digit2",
            Self::Digit3 => "Digit3",
            Self::Digit4 => "Digit4",
            Self::Digit5 => "Digit5",
            Self::Digit6 => "Digit6",
            Self::Digit7 => "Digit7",
            Self::Digit8 => "Digit8",
            Self::Digit9 => "Digit9",
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::CapsLock => "CapsLock",
            Self::ControlLeft => "LCtrl",
            Self::ControlRight => "RCtrl",
            Self::ShiftLeft => "LShift",
            Self::ShiftRight => "RShift",
            Self::AltLeft => "LAlt",
            Self::AltRight => "RAlt",
            Self::SuperLeft => "LWin",
            Self::SuperRight => "RWin",
            Self::Backquote => "`",
            Self::Minus => "-",
            Self::Equal => "=",
            Self::BracketLeft => "[",
            Self::BracketRight => "]",
            Self::Backslash => "\\",
            Self::Semicolon => ";",
            Self::Quote => "'",
            Self::Comma => ",",
            Self::Period => ".",
            Self::Slash => "/",
            Self::KeyA => "A",
            Self::KeyB => "B",
            Self::KeyC => "C",
            Self::KeyD => "D",
            Self::KeyE => "E",
            Self::KeyF => "F",
            Self::KeyG => "G",
            Self::KeyH => "H",
            Self::KeyI => "I",
            Self::KeyJ => "J",
            Self::KeyK => "K",
            Self::KeyL => "L",
            Self::KeyM => "M",
            Self::KeyN => "N",
            Self::KeyO => "O",
            Self::KeyP => "P",
            Self::KeyQ => "Q",
            Self::KeyR => "R",
            Self::KeyS => "S",
            Self::KeyT => "T",
            Self::KeyU => "U",
            Self::KeyV => "V",
            Self::KeyW => "W",
            Self::KeyX => "X",
            Self::KeyY => "Y",
            Self::KeyZ => "Z",
            Self::Digit0 => "0",
            Self::Digit1 => "1",
            Self::Digit2 => "2",
            Self::Digit3 => "3",
            Self::Digit4 => "4",
            Self::Digit5 => "5",
            Self::Digit6 => "6",
            Self::Digit7 => "7",
            Self::Digit8 => "8",
            Self::Digit9 => "9",
            other => other.canonical_name(),
        }
    }
}

impl FromStr for PhysicalKey {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let s = raw.trim().to_ascii_lowercase();
        let k = match s.as_str() {
            "capslock" | "caps" => Self::CapsLock,
            "controlleft" | "lctrl" | "ctrl" | "control" => Self::ControlLeft,
            "controlright" | "rctrl" => Self::ControlRight,
            "shiftleft" | "lshift" | "shift" => Self::ShiftLeft,
            "shiftright" | "rshift" => Self::ShiftRight,
            "altleft" | "lalt" | "alt" => Self::AltLeft,
            "altright" | "ralt" | "altgr" => Self::AltRight,
            "superleft" | "lwin" | "win" | "meta" | "super" => Self::SuperLeft,
            "superright" | "rwin" => Self::SuperRight,
            "space" => Self::Space,
            "tab" => Self::Tab,
            "enter" | "return" => Self::Enter,
            "backspace" => Self::Backspace,
            "escape" | "esc" => Self::Escape,
            "insert" | "ins" => Self::Insert,
            "delete" | "del" => Self::Delete,
            "home" => Self::Home,
            "end" => Self::End,
            "pageup" | "pgup" => Self::PageUp,
            "pagedown" | "pgdn" => Self::PageDown,
            "backquote" | "`" | "grave" => Self::Backquote,
            "minus" | "-" => Self::Minus,
            "equal" | "=" => Self::Equal,
            "bracketleft" | "[" => Self::BracketLeft,
            "bracketright" | "]" => Self::BracketRight,
            "backslash" | "\\" => Self::Backslash,
            "semicolon" | ";" => Self::Semicolon,
            "quote" | "'" => Self::Quote,
            "comma" | "," => Self::Comma,
            "period" | "." => Self::Period,
            "slash" | "/" => Self::Slash,
            "f1" => Self::F1,
            "f2" => Self::F2,
            "f3" => Self::F3,
            "f4" => Self::F4,
            "f5" => Self::F5,
            "f6" => Self::F6,
            "f7" => Self::F7,
            "f8" => Self::F8,
            "f9" => Self::F9,
            "f10" => Self::F10,
            "f11" => Self::F11,
            "f12" => Self::F12,
            "keya" | "a" => Self::KeyA,
            "keyb" | "b" => Self::KeyB,
            "keyc" | "c" => Self::KeyC,
            "keyd" | "d" => Self::KeyD,
            "keye" | "e" => Self::KeyE,
            "keyf" | "f" => Self::KeyF,
            "keyg" | "g" => Self::KeyG,
            "keyh" | "h" => Self::KeyH,
            "keyi" | "i" => Self::KeyI,
            "keyj" | "j" => Self::KeyJ,
            "keyk" | "k" => Self::KeyK,
            "keyl" | "l" => Self::KeyL,
            "keym" | "m" => Self::KeyM,
            "keyn" | "n" => Self::KeyN,
            "keyo" | "o" => Self::KeyO,
            "keyp" | "p" => Self::KeyP,
            "keyq" | "q" => Self::KeyQ,
            "keyr" | "r" => Self::KeyR,
            "keys" | "s" => Self::KeyS,
            "keyt" | "t" => Self::KeyT,
            "keyu" | "u" => Self::KeyU,
            "keyv" | "v" => Self::KeyV,
            "keyw" | "w" => Self::KeyW,
            "keyx" | "x" => Self::KeyX,
            "keyy" | "y" => Self::KeyY,
            "keyz" | "z" => Self::KeyZ,
            "digit0" | "0" => Self::Digit0,
            "digit1" | "1" => Self::Digit1,
            "digit2" | "2" => Self::Digit2,
            "digit3" | "3" => Self::Digit3,
            "digit4" | "4" => Self::Digit4,
            "digit5" | "5" => Self::Digit5,
            "digit6" | "6" => Self::Digit6,
            "digit7" | "7" => Self::Digit7,
            "digit8" | "8" => Self::Digit8,
            "digit9" | "9" => Self::Digit9,
            _ => return Err(format!("unknown key: {raw}")),
        };
        Ok(k)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub modifiers: Vec<PhysicalKey>,
    pub key: PhysicalKey,
}

impl HotkeyBinding {
    pub fn default_binding() -> Self {
        Self {
            modifiers: Vec::new(),
            key: PhysicalKey::F8,
        }
    }

    pub fn new(mut modifiers: Vec<PhysicalKey>, key: PhysicalKey) -> Self {
        modifiers.retain(|m| *m != key);
        modifiers.sort_by_key(|m| modifier_rank(*m));
        modifiers.dedup();
        Self { modifiers, key }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let parts: Vec<&str> = raw
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return Err("empty hotkey".to_string());
        }
        let mut parsed = Vec::with_capacity(parts.len());
        for part in parts {
            parsed.push(part.parse::<PhysicalKey>()?);
        }
        let key = parsed.pop().expect("non-empty");
        for m in &parsed {
            if !m.is_modifier() {
                return Err(format!("non-modifier before main key: {}", m.canonical_name()));
            }
        }
        Ok(Self::new(parsed, key))
    }

    pub fn badges(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .modifiers
            .iter()
            .map(|m| m.badge_label().to_string())
            .collect();
        out.push(self.key.badge_label().to_string());
        out
    }

    pub fn matches_modifiers(&self, pressed: &[PhysicalKey]) -> bool {
        let req_ctrl = self
            .modifiers
            .iter()
            .any(|m| matches!(m, PhysicalKey::ControlLeft | PhysicalKey::ControlRight));
        let req_shift = self
            .modifiers
            .iter()
            .any(|m| matches!(m, PhysicalKey::ShiftLeft | PhysicalKey::ShiftRight));
        let req_alt = self
            .modifiers
            .iter()
            .any(|m| matches!(m, PhysicalKey::AltLeft | PhysicalKey::AltRight));
        let req_super = self
            .modifiers
            .iter()
            .any(|m| matches!(m, PhysicalKey::SuperLeft | PhysicalKey::SuperRight));

        for m in &self.modifiers {
            if !pressed.contains(m) {
                // Allow Ctrl/Shift/AltLeft shorthand when the matching right-side key isn't required.
                let alt_ok = match m {
                    PhysicalKey::ControlLeft => pressed.contains(&PhysicalKey::ControlRight),
                    PhysicalKey::ShiftLeft => pressed.contains(&PhysicalKey::ShiftRight),
                    PhysicalKey::AltLeft => pressed.contains(&PhysicalKey::AltRight),
                    PhysicalKey::SuperLeft => pressed.contains(&PhysicalKey::SuperRight),
                    _ => false,
                };
                if !alt_ok {
                    return false;
                }
            }
        }

        let has_ctrl = pressed
            .iter()
            .any(|k| matches!(k, PhysicalKey::ControlLeft | PhysicalKey::ControlRight));
        let has_shift = pressed
            .iter()
            .any(|k| matches!(k, PhysicalKey::ShiftLeft | PhysicalKey::ShiftRight));
        let has_alt = pressed
            .iter()
            .any(|k| matches!(k, PhysicalKey::AltLeft | PhysicalKey::AltRight));
        let has_super = pressed
            .iter()
            .any(|k| matches!(k, PhysicalKey::SuperLeft | PhysicalKey::SuperRight));

        if !self.modifiers.is_empty() {
            has_ctrl == req_ctrl
                && has_shift == req_shift
                && has_alt == req_alt
                && has_super == req_super
        } else {
            true
        }
    }
}

fn modifier_rank(k: PhysicalKey) -> u8 {
    match k {
        PhysicalKey::ControlLeft => 0,
        PhysicalKey::ControlRight => 1,
        PhysicalKey::AltLeft => 2,
        PhysicalKey::AltRight => 3,
        PhysicalKey::ShiftLeft => 4,
        PhysicalKey::ShiftRight => 5,
        PhysicalKey::SuperLeft => 6,
        PhysicalKey::SuperRight => 7,
        _ => 9,
    }
}

impl fmt::Display for HotkeyBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{}+", m.canonical_name())?;
        }
        write!(f, "{}", self.key.canonical_name())
    }
}

impl Serialize for HotkeyBinding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for HotkeyBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::parse(&s).unwrap_or_else(|_| Self::default_binding()))
    }
}

#[derive(Debug, Clone)]
pub enum HotkeyEvent {
    Toggle,
    HoldStart,
    HoldStop,
    Recorded(HotkeyBinding),
    RecordingCancelled,
    BackendWarning(String),
}

pub(crate) struct SharedHotkeyState {
    binding: HotkeyBinding,
    mode: HotkeyMode,
    recording: bool,
    hold_active: bool,
    pressed: Vec<PhysicalKey>,
    suppressed_down: Vec<PhysicalKey>,
    pending_mod_record: Option<PhysicalKey>,
    tx: Sender<HotkeyEvent>,
    wake: WakeHandle,
}

impl SharedHotkeyState {
    pub(crate) fn emit(&self, ev: HotkeyEvent) {
        let _ = self.tx.send(ev);
        self.wake.wake();
    }

    /// Processes a physical key edge. Returns `true` if the event should be swallowed.
    pub(crate) fn handle_key(&mut self, key: PhysicalKey, is_down: bool) -> bool {
        if self.recording {
            return self.handle_recording(key, is_down);
        }

        if is_down {
            // Ignore OS key auto-repeat while key is already held.
            if self.pressed.contains(&key) {
                return self.suppressed_down.contains(&key);
            }
            self.pressed.push(key);

            let mods_without_key: Vec<PhysicalKey> =
                self.pressed.iter().copied().filter(|k| *k != key).collect();

            let matched = if self.binding.modifiers.is_empty() {
                key == self.binding.key
            } else {
                key == self.binding.key && self.binding.matches_modifiers(&mods_without_key)
            };

            if matched {
                self.suppressed_down.push(key);
                match self.mode {
                    HotkeyMode::Toggle => self.emit(HotkeyEvent::Toggle),
                    HotkeyMode::Hold => {
                        if !self.hold_active {
                            self.hold_active = true;
                            self.emit(HotkeyEvent::HoldStart);
                        }
                    }
                }
                return true;
            }
            false
        } else {
            self.pressed.retain(|k| *k != key);
            let was_suppressed = if let Some(pos) = self.suppressed_down.iter().position(|k| *k == key)
            {
                self.suppressed_down.swap_remove(pos);
                true
            } else {
                false
            };

            if self.hold_active && key == self.binding.key {
                self.hold_active = false;
                self.emit(HotkeyEvent::HoldStop);
            }
            was_suppressed
        }
    }

    fn handle_recording(&mut self, key: PhysicalKey, is_down: bool) -> bool {
        if is_down {
            if self.pressed.contains(&key) {
                return key == PhysicalKey::CapsLock;
            }
            self.pressed.push(key);

            if key == PhysicalKey::Escape {
                self.recording = false;
                self.pending_mod_record = None;
                self.pressed.clear();
                self.emit(HotkeyEvent::RecordingCancelled);
                return true;
            }

            if key.is_modifier() {
                self.pending_mod_record = Some(key);
                return false;
            }

            let mods: Vec<PhysicalKey> = self
                .pressed
                .iter()
                .copied()
                .filter(|k| k.is_modifier() && *k != key)
                .collect();
            let binding = HotkeyBinding::new(mods, key);
            self.recording = false;
            self.pending_mod_record = None;
            self.pressed.clear();
            self.suppressed_down.clear();
            self.binding = binding.clone();
            self.emit(HotkeyEvent::Recorded(binding));
            true
        } else {
            self.pressed.retain(|k| *k != key);
            if let Some(pending) = self.pending_mod_record {
                if key == pending {
                    let binding = HotkeyBinding::new(Vec::new(), pending);
                    self.recording = false;
                    self.pending_mod_record = None;
                    self.pressed.clear();
                    self.suppressed_down.clear();
                    self.binding = binding.clone();
                    self.emit(HotkeyEvent::Recorded(binding));
                }
            }
            key == PhysicalKey::CapsLock
        }
    }
}

pub struct HotkeyManager {
    pub rx: Receiver<HotkeyEvent>,
    shared: Arc<Mutex<SharedHotkeyState>>,
    _hook: crate::platform::hotkey_hook::HotkeyHookHandle,
}

impl HotkeyManager {
    pub fn start(binding: HotkeyBinding, mode: HotkeyMode, wake: WakeHandle) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(SharedHotkeyState {
            binding,
            mode,
            recording: false,
            hold_active: false,
            pressed: Vec::new(),
            suppressed_down: Vec::new(),
            pending_mod_record: None,
            tx,
            wake,
        }));

        let _hook = crate::platform::hotkey_hook::start(Arc::clone(&shared));

        Self { rx, shared, _hook }
    }

    pub fn set_mode(&self, mode: HotkeyMode) {
        if let Ok(mut st) = self.shared.lock() {
            st.mode = mode;
            st.hold_active = false;
        }
    }

    pub fn set_recording(&self, recording: bool) {
        if let Ok(mut st) = self.shared.lock() {
            st.recording = recording;
            st.pending_mod_record = None;
            st.pressed.clear();
            st.suppressed_down.clear();
            st.hold_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_and_combo_hotkeys() {
        let caps = HotkeyBinding::parse("CapsLock").unwrap();
        assert!(caps.modifiers.is_empty());
        assert_eq!(caps.key, PhysicalKey::CapsLock);
        assert_eq!(caps.to_string(), "CapsLock");

        let ralt = HotkeyBinding::parse("AltRight").unwrap();
        assert_eq!(ralt.key, PhysicalKey::AltRight);

        let combo = HotkeyBinding::parse("Ctrl+Shift+Space").unwrap();
        assert_eq!(
            combo.modifiers,
            vec![PhysicalKey::ControlLeft, PhysicalKey::ShiftLeft]
        );
        assert_eq!(combo.key, PhysicalKey::Space);
        assert_eq!(combo.to_string(), "ControlLeft+ShiftLeft+Space");

        let rctrl_combo = HotkeyBinding::parse("ControlRight+KeyV").unwrap();
        assert_eq!(rctrl_combo.modifiers, vec![PhysicalKey::ControlRight]);
        assert_eq!(rctrl_combo.key, PhysicalKey::KeyV);

        assert!(HotkeyBinding::parse("").is_err());
        assert!(HotkeyBinding::parse("KeyA+Space").is_err());
    }

    #[test]
    fn suppression_state_handles_repeat_and_hold() {
        let (tx, rx) = mpsc::channel();
        let wake = WakeHandle::new();
        let mut st = SharedHotkeyState {
            binding: HotkeyBinding::parse("CapsLock").unwrap(),
            mode: HotkeyMode::Hold,
            recording: false,
            hold_active: false,
            pressed: Vec::new(),
            suppressed_down: Vec::new(),
            pending_mod_record: None,
            tx,
            wake,
        };
        assert!(st.handle_key(PhysicalKey::CapsLock, true));
        assert!(matches!(rx.try_recv(), Ok(HotkeyEvent::HoldStart)));
        // Key repeat must be swallowed without re-emitting.
        assert!(st.handle_key(PhysicalKey::CapsLock, true));
        assert!(rx.try_recv().is_err());
        // Release must be swallowed and emit HoldStop.
        assert!(st.handle_key(PhysicalKey::CapsLock, false));
        assert!(matches!(rx.try_recv(), Ok(HotkeyEvent::HoldStop)));
    }
}
