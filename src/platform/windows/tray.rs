//! Native Win32 system tray icon (`Shell_NotifyIconW`) + popup menu (`CreatePopupMenu`).
//! Zero external crate dependencies and zero GDI+ dependency.

#![cfg(target_os = "windows")]

use std::iter::once;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    LoadImageW, PostMessageW, SetForegroundWindow, TrackPopupMenuEx, HICON, ICONINFO, IMAGE_ICON,
    LR_DEFAULTSIZE, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
};

use crate::i18n::Strings;

const TRAY_ID: u32 = 1;
const CMD_OPEN: usize = 1001;
const CMD_DICTATE: usize = 1002;
const CMD_QUIT: usize = 1003;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    ToggleDictate,
    Quit,
}

pub type TrayHandle = WinTray;

pub fn create(strings: &'static Strings, on_action: impl Fn(TrayAction) + 'static) -> TrayHandle {
    let hwnd = super::slint_host::control_hwnd();
    let msg = super::slint_host::wm_app_tray();
    let tray = WinTray::new(hwnd, msg, strings);
    // Callback snapshots (active, strings) via thread-local cell with zero borrows across TrackPopupMenuEx.
    TRAY_STATE.with(|s| {
        s.set(TrayMenuState {
            hwnd,
            active: false,
            strings,
        });
    });
    super::slint_host::set_tray_callback(move |lparam| {
        let snap = TRAY_STATE.with(|s| s.get());
        if let Some(action) = handle_tray_event(lparam, snap.hwnd, snap.active, snap.strings) {
            on_action(action);
        }
    });
    tray
}

#[derive(Clone, Copy)]
struct TrayMenuState {
    hwnd: HWND,
    active: bool,
    strings: &'static Strings,
}

thread_local! {
    static TRAY_STATE: std::cell::Cell<TrayMenuState> = const {
        std::cell::Cell::new(TrayMenuState {
            hwnd: std::ptr::null_mut(),
            active: false,
            strings: &crate::i18n::EN_FALLBACK,
        })
    };
}

pub struct WinTray {
    hwnd: HWND,
    callback_msg: u32,
    idle_icon: HICON,
    active_icon: HICON,
    active: bool,
    strings: &'static Strings,
    added: bool,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(once(0)).collect()
}

impl WinTray {
    pub fn new(hwnd: HWND, callback_msg: u32, strings: &'static Strings) -> Self {
        let idle_icon = create_tray_icon(false);
        let active_icon = create_tray_icon(true);
        let mut tray = Self {
            hwnd,
            callback_msg,
            idle_icon,
            active_icon,
            active: false,
            strings,
            added: false,
        };
        tray.add();
        tray
    }

    fn base_nid(&self, icon: HICON) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = self.callback_msg;
        nid.hIcon = icon;
        let tip = to_wide("TinySay");
        let n = tip.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        nid
    }

    fn add(&mut self) {
        let nid = self.base_nid(self.idle_icon);
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
                self.added = true;
            }
        }
    }

    pub fn set_active(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        TRAY_STATE.with(|s| {
            let mut st = s.get();
            st.active = active;
            s.set(st);
        });
        if self.added {
            let icon = if active {
                self.active_icon
            } else {
                self.idle_icon
            };
            let nid = self.base_nid(icon);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    pub fn update_locale(&mut self, strings: &'static Strings) {
        self.strings = strings;
        TRAY_STATE.with(|s| {
            let mut st = s.get();
            st.strings = strings;
            s.set(st);
        });
    }

}

/// Handles a tray callback message WITHOUT holding any borrow on `WinTray` or app state.
/// Safe against re-entrant Win32 messages pumped inside `TrackPopupMenuEx`.
pub fn handle_tray_event(
    lparam: isize,
    hwnd: HWND,
    active: bool,
    strings: &'static Strings,
) -> Option<TrayAction> {
    let event = (lparam & 0xFFFF) as u32;
    match event {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayAction::Open),
        WM_RBUTTONUP => show_context_menu(hwnd, active, strings),
        _ => None,
    }
}

fn show_context_menu(hwnd: HWND, active: bool, strings: &'static Strings) -> Option<TrayAction> {
    use std::cell::Cell;
    thread_local! {
        static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
    }
    if MENU_OPEN.replace(true) {
        return None;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            MENU_OPEN.with(|m| m.set(false));
        }
    }
    let _guard = Guard;

    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let open_w = to_wide(strings.tray_open);
        let dictate_w = to_wide(if active {
            strings.tray_stop
        } else {
            strings.tray_dictate
        });
        let quit_w = to_wide(strings.tray_quit);

        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, open_w.as_ptr());
        let _ = AppendMenuW(menu, MF_STRING, CMD_DICTATE, dictate_w.as_ptr());
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_w.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            hwnd,
            ptr::null(),
        ) as usize;
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        let _ = DestroyMenu(menu);

        match cmd {
            CMD_OPEN => Some(TrayAction::Open),
            CMD_DICTATE => Some(TrayAction::ToggleDictate),
            CMD_QUIT => Some(TrayAction::Quit),
            _ => None,
        }
    }
}

impl Drop for WinTray {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = TRAY_ID;
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if !self.idle_icon.is_null() {
                let _ = DestroyIcon(self.idle_icon);
            }
            if !self.active_icon.is_null() {
                let _ = DestroyIcon(self.active_icon);
            }
        }
    }
}

fn create_tray_icon(active: bool) -> HICON {
    if !active {
        let hmod = unsafe { GetModuleHandleW(ptr::null()) };
        let h = unsafe {
            LoadImageW(
                hmod,
                1usize as *const u16,
                IMAGE_ICON,
                32,
                32,
                LR_DEFAULTSIZE,
            )
        };
        if !h.is_null() {
            return h as HICON;
        }
    }
    draw_icon_hicon(active)
}

fn draw_icon_hicon(active: bool) -> HICON {
    let size = 32i32;
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let set_px = |buf: &mut [u8], x: i32, y: i32, a: u8, r: u8, g: u8, b: u8| {
        if x >= 0 && y >= 0 && x < size && y < size {
            let i = ((y * size + x) * 4) as usize;
            buf[i] = b;
            buf[i + 1] = g;
            buf[i + 2] = r;
            buf[i + 3] = a;
        }
    };
    let blend_px = |buf: &mut [u8], x: i32, y: i32, r: f32, g: f32, b: f32, a: f32| {
        if x < 0 || y < 0 || x >= size || y >= size || a <= 0.0 {
            return;
        }
        let i = ((y * size + x) * 4) as usize;
        let da = buf[i + 3] as f32 / 255.0;
        let oa = a + da * (1.0 - a);
        if oa > 0.0 {
            buf[i] = ((b * a + buf[i] as f32 / 255.0 * da * (1.0 - a)) / oa * 255.0).clamp(0.0, 255.0) as u8;
            buf[i + 1] = ((g * a + buf[i + 1] as f32 / 255.0 * da * (1.0 - a)) / oa * 255.0).clamp(0.0, 255.0) as u8;
            buf[i + 2] = ((r * a + buf[i + 2] as f32 / 255.0 * da * (1.0 - a)) / oa * 255.0).clamp(0.0, 255.0) as u8;
            buf[i + 3] = (oa * 255.0).clamp(0.0, 255.0) as u8;
        }
    };

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5 - 16.0;
            let fy = y as f32 + 0.5 - 16.0;
            let qx = fx.abs() - 8.5;
            let qy = fy.abs() - 8.5;
            let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 6.0;
            if sdf <= 0.5 {
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                if sdf > -1.3 {
                    set_px(&mut buf, x, y, (cov * 255.0) as u8, 0x34, 0x37, 0x3F);
                } else {
                    set_px(&mut buf, x, y, (cov * 255.0) as u8, 0x16, 0x17, 0x1A);
                }
            }
        }
    }

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - 16.0;
            let dy = (y as f32 + 0.5 - 16.0).abs();
            if dx <= 0.2 && dx >= -7.8 && dy <= (dx + 7.8) {
                let a = (7.8 + dx - dy + 0.5).clamp(0.0, 1.0);
                blend_px(&mut buf, x, y, 0.89, 0.90, 0.92, a);
            }
            if dx >= -0.2 && dx <= 8.2 {
                let dist = (dx + dy - 7.8).abs() * 0.707;
                if dist < 1.3 {
                    let a = (1.3 - dist).clamp(0.0, 1.0);
                    blend_px(&mut buf, x, y, 0.89, 0.90, 0.92, a);
                }
            }
        }
    }

    if active {
        for y in 0..size {
            for x in 0..size {
                let d = (x as f32 + 0.5 - 24.5).hypot(y as f32 + 0.5 - 24.5);
                if d <= 6.8 {
                    let a = (6.8 - d).clamp(0.0, 1.0);
                    blend_px(&mut buf, x, y, 0.06, 0.07, 0.09, a);
                }
                if d <= 5.0 {
                    let a = (5.0 - d).clamp(0.0, 1.0);
                    blend_px(&mut buf, x, y, 0.94, 0.27, 0.27, a);
                }
            }
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut core::ffi::c_void = ptr::null_mut();
        let hbm_color = CreateDIBSection(
            ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        if hbm_color.is_null() || bits.is_null() {
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(buf.as_ptr(), bits as *mut u8, buf.len());
        let hbm_mask = CreateBitmap(size, size, 1, 1, ptr::null());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii);
        let _ = DeleteObject(hbm_color);
        if !hbm_mask.is_null() {
            let _ = DeleteObject(hbm_mask);
        }
        hicon
    }
}
