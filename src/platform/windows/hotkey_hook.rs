use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::hotkey::{HotkeyEvent, PhysicalKey, SharedHotkeyState};

pub struct HotkeyHookHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

static HOOK_STATE: Mutex<Option<Arc<Mutex<SharedHotkeyState>>>> = Mutex::new(None);
static mut HOOK_HANDLE: HHOOK = std::ptr::null_mut();

pub fn start(shared: Arc<Mutex<SharedHotkeyState>>) -> HotkeyHookHandle {
    if let Ok(mut guard) = HOOK_STATE.lock() {
        *guard = Some(Arc::clone(&shared));
    }

    let (tid_tx, tid_rx) = mpsc::channel();
    let join = std::thread::Builder::new()
        .name("tinysay-win-hook".into())
        .spawn(move || unsafe {
            let tid = GetCurrentThreadId();
            let hmod = GetModuleHandleW(std::ptr::null());
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hmod, 0);
            HOOK_HANDLE = hook;
            let _ = tid_tx.send(tid);
            if hook.is_null() {
                if let Ok(st) = shared.lock() {
                    st.emit(HotkeyEvent::BackendWarning(
                        "Failed to install WH_KEYBOARD_LL hook".to_string(),
                    ));
                }
                return;
            }

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}

            UnhookWindowsHookEx(hook);
            HOOK_HANDLE = std::ptr::null_mut();
        })
        .ok();

    let thread_id = tid_rx.recv().unwrap_or(0);
    HotkeyHookHandle { thread_id, join }
}

impl Drop for HotkeyHookHandle {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        if let Ok(mut guard) = HOOK_STATE.lock() {
            *guard = None;
        }
    }
}

unsafe extern "system" fn ll_keyboard_proc(
    code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
        // Ignore injected input (including our own Ctrl+V auto-paste).
        if kb.flags & LLKHF_INJECTED == 0 {
            let is_down = matches!(w_param as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let is_up = matches!(w_param as u32, WM_KEYUP | WM_SYSKEYUP);
            if is_down || is_up {
                let extended = kb.flags & LLKHF_EXTENDED != 0;
                if let Some(key) = map_vk_to_physical(kb.vkCode, extended) {
                    let swallow = HOOK_STATE
                        .lock()
                        .ok()
                        .and_then(|g| g.clone())
                        .and_then(|arc| arc.lock().ok().map(|mut st| st.handle_key(key, is_down)))
                        .unwrap_or(false);
                    if swallow {
                        return 1;
                    }
                }
            }
        }
    }
    CallNextHookEx(HOOK_HANDLE, code, w_param, l_param)
}

fn map_vk_to_physical(vk: u32, extended: bool) -> Option<PhysicalKey> {
    let k = match vk as u16 {
        VK_CAPITAL => PhysicalKey::CapsLock,
        VK_LCONTROL => PhysicalKey::ControlLeft,
        VK_RCONTROL => PhysicalKey::ControlRight,
        VK_CONTROL => {
            if extended {
                PhysicalKey::ControlRight
            } else {
                PhysicalKey::ControlLeft
            }
        }
        VK_LSHIFT => PhysicalKey::ShiftLeft,
        VK_RSHIFT => PhysicalKey::ShiftRight,
        VK_SHIFT => PhysicalKey::ShiftLeft,
        VK_LMENU => PhysicalKey::AltLeft,
        VK_RMENU => PhysicalKey::AltRight,
        VK_MENU => {
            if extended {
                PhysicalKey::AltRight
            } else {
                PhysicalKey::AltLeft
            }
        }
        VK_LWIN => PhysicalKey::SuperLeft,
        VK_RWIN => PhysicalKey::SuperRight,
        VK_SPACE => PhysicalKey::Space,
        VK_TAB => PhysicalKey::Tab,
        VK_RETURN => PhysicalKey::Enter,
        VK_BACK => PhysicalKey::Backspace,
        VK_ESCAPE => PhysicalKey::Escape,
        VK_INSERT => PhysicalKey::Insert,
        VK_DELETE => PhysicalKey::Delete,
        VK_HOME => PhysicalKey::Home,
        VK_END => PhysicalKey::End,
        VK_PRIOR => PhysicalKey::PageUp,
        VK_NEXT => PhysicalKey::PageDown,
        VK_OEM_3 => PhysicalKey::Backquote,
        VK_OEM_MINUS => PhysicalKey::Minus,
        VK_OEM_PLUS => PhysicalKey::Equal,
        VK_OEM_4 => PhysicalKey::BracketLeft,
        VK_OEM_6 => PhysicalKey::BracketRight,
        VK_OEM_5 => PhysicalKey::Backslash,
        VK_OEM_1 => PhysicalKey::Semicolon,
        VK_OEM_7 => PhysicalKey::Quote,
        VK_OEM_COMMA => PhysicalKey::Comma,
        VK_OEM_PERIOD => PhysicalKey::Period,
        VK_OEM_2 => PhysicalKey::Slash,
        VK_F1 => PhysicalKey::F1,
        VK_F2 => PhysicalKey::F2,
        VK_F3 => PhysicalKey::F3,
        VK_F4 => PhysicalKey::F4,
        VK_F5 => PhysicalKey::F5,
        VK_F6 => PhysicalKey::F6,
        VK_F7 => PhysicalKey::F7,
        VK_F8 => PhysicalKey::F8,
        VK_F9 => PhysicalKey::F9,
        VK_F10 => PhysicalKey::F10,
        VK_F11 => PhysicalKey::F11,
        VK_F12 => PhysicalKey::F12,
        0x41 => PhysicalKey::KeyA,
        0x42 => PhysicalKey::KeyB,
        0x43 => PhysicalKey::KeyC,
        0x44 => PhysicalKey::KeyD,
        0x45 => PhysicalKey::KeyE,
        0x46 => PhysicalKey::KeyF,
        0x47 => PhysicalKey::KeyG,
        0x48 => PhysicalKey::KeyH,
        0x49 => PhysicalKey::KeyI,
        0x4A => PhysicalKey::KeyJ,
        0x4B => PhysicalKey::KeyK,
        0x4C => PhysicalKey::KeyL,
        0x4D => PhysicalKey::KeyM,
        0x4E => PhysicalKey::KeyN,
        0x4F => PhysicalKey::KeyO,
        0x50 => PhysicalKey::KeyP,
        0x51 => PhysicalKey::KeyQ,
        0x52 => PhysicalKey::KeyR,
        0x53 => PhysicalKey::KeyS,
        0x54 => PhysicalKey::KeyT,
        0x55 => PhysicalKey::KeyU,
        0x56 => PhysicalKey::KeyV,
        0x57 => PhysicalKey::KeyW,
        0x58 => PhysicalKey::KeyX,
        0x59 => PhysicalKey::KeyY,
        0x5A => PhysicalKey::KeyZ,
        0x30 => PhysicalKey::Digit0,
        0x31 => PhysicalKey::Digit1,
        0x32 => PhysicalKey::Digit2,
        0x33 => PhysicalKey::Digit3,
        0x34 => PhysicalKey::Digit4,
        0x35 => PhysicalKey::Digit5,
        0x36 => PhysicalKey::Digit6,
        0x37 => PhysicalKey::Digit7,
        0x38 => PhysicalKey::Digit8,
        0x39 => PhysicalKey::Digit9,
        _ => return None,
    };
    Some(k)
}
