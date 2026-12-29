//! Windows custom Slint `Platform` host using `SoftwareRenderer` + `UpdateLayeredWindow`.
//!
//! - Zero GPU driver overhead (0 MB GPU memory, 0 WriteCombine pools).
//! - Owns `slint::Window` + `SoftwareRenderer` directly (no `MinimalSoftwareWindow` indirection),
//!   so `show()`, `hide()`, `request_redraw()`, `set_size()`, and `on_close_requested()` ALWAYS
//!   route through `LayeredWindowAdapter`.
//! - True per-pixel premultiplied alpha transparency (`ULW_ALPHA`) for both the frameless
//!   rounded `MainWindow` and the click-through non-activating `TinySayOverlay`.
//! - Zero idle CPU: only arms a Win32 timer when Slint reports an active animation/timer.

#![cfg(target_os = "windows")]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use arboard::Clipboard;
use slint::platform::software_renderer::{
    PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel,
};
use slint::platform::{
    Key as SlintKey, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
};
use slint::{LogicalPosition, LogicalSize, PhysicalSize, WindowPosition, WindowSize};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, ScreenToClient, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, UpdateLayeredWindow, CW_USEDEFAULT, GWLP_USERDATA,
    HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_MINIMIZE, SW_SHOW, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_APP_QUEUE: u32 = WM_APP + 10;
const WM_APP_TRAY: u32 = WM_APP + 11;
const TIMER_SLINT: usize = 1;

const MAIN_CLASS: &str = "TinySaySlintMain";
const OVERLAY_CLASS: &str = "TinySaySlintOverlay";
const CTRL_CLASS: &str = "TinySaySlintCtrl";
const OVERLAY_TITLE: &str = "TinySayOverlay";

static EVENT_QUEUE: Mutex<VecDeque<Box<dyn FnOnce() + Send>>> = Mutex::new(VecDeque::new());
static CTRL_HWND_BITS: OnceLock<std::sync::atomic::AtomicIsize> = OnceLock::new();

thread_local! {
    static TRAY_CB: RefCell<Option<Rc<dyn Fn(isize)>>> = const { RefCell::new(None) };
    static WINDOWS: RefCell<Vec<Rc<LayeredWindowAdapter>>> = const { RefCell::new(Vec::new()) };
    static PLATFORM_START: Instant = Instant::now();
    static QUIT_FLAG: Cell<bool> = const { Cell::new(false) };
    static TIMER_ARMED: Cell<bool> = const { Cell::new(false) };
    static CTRL_HWND: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
}

pub fn wm_app_tray() -> u32 {
    WM_APP_TRAY
}

pub fn set_tray_callback(cb: impl Fn(isize) + 'static) {
    TRAY_CB.with(|c| {
        *c.borrow_mut() = Some(Rc::new(cb));
    });
}

pub fn control_hwnd() -> HWND {
    CTRL_HWND.with(|c| c.get())
}

pub fn install_ui_platform() -> Result<(), PlatformError> {
    WinSoftwarePlatform::install()
}

pub fn start_window_drag() {
    let hwnd = WINDOWS.with(|list| {
        list.borrow()
            .iter()
            .find(|w| !w.is_overlay.get())
            .map(|w| w.hwnd.get())
    });
    if let Some(h) = hwnd {
        if !h.is_null() {
            unsafe {
                let _ = ReleaseCapture();
                SendMessageW(h, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            }
        }
    }
}

pub fn minimize_main_window() {
    let hwnd = WINDOWS.with(|list| {
        list.borrow()
            .iter()
            .find(|w| !w.is_overlay.get())
            .map(|w| w.hwnd.get())
    });
    if let Some(h) = hwnd {
        if !h.is_null() {
            unsafe {
                ShowWindow(h, SW_MINIMIZE);
            }
        }
    }
}

pub fn position_overlay_bottom_center(logical_w: f32, logical_h: f32) {
    let target = WINDOWS.with(|list| {
        list.borrow()
            .iter()
            .find(|w| w.is_overlay.get())
            .cloned()
    });
    let Some(st) = target else {
        return;
    };
    let hwnd = st.ensure_hwnd();
    if hwnd.is_null() {
        return;
    }
    let scale = st.scale_factor.get();
    let pw = (logical_w * scale).round().max(1.0) as u32;
    let ph = (logical_h * scale).round().max(1.0) as u32;
    let prev = st.size_px.get();
    st.size_px.set(PhysicalSize::new(pw, ph));
    if prev != PhysicalSize::new(pw, ph) {
        st.window.dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(logical_w, logical_h),
        });
        st.needs_redraw.set(true);
    }
    if let Some(work) = get_work_area() {
        let x = work.left + ((work.right - work.left) - pw as i32) / 2;
        let margin = (26.0 * scale).round() as i32;
        let y = work.bottom - ph as i32 - margin;
        st.dst_pos.set(Some((x, y)));
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                pw as i32,
                ph as i32,
                SWP_NOACTIVATE,
            );
        }
    }
}

/// Premultiplied 32-bit BGRA pixel matching Win32 `BI_RGB` 32bpp top-down DIB for `ULW_ALPHA`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct Bgra8 {
    b: u8,
    g: u8,
    r: u8,
    a: u8,
}

impl TargetPixel for Bgra8 {
    fn blend(&mut self, color: PremultipliedRgbaColor) {
        let a = color.alpha as u32;
        if a == 0 {
            return;
        }
        if a == 255 {
            self.r = color.red;
            self.g = color.green;
            self.b = color.blue;
            self.a = 255;
            return;
        }
        let inv = 255 - a;
        self.r = (color.red as u32 + (self.r as u32 * inv + 127) / 255).min(255) as u8;
        self.g = (color.green as u32 + (self.g as u32 * inv + 127) / 255).min(255) as u8;
        self.b = (color.blue as u32 + (self.b as u32 * inv + 127) / 255).min(255) as u8;
        self.a = (a + (self.a as u32 * inv + 127) / 255).min(255) as u8;
    }

    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self { b, g, r, a: 255 }
    }

    fn background() -> Self {
        Self {
            b: 0,
            g: 0,
            r: 0,
            a: 0,
        }
    }
}

struct DibBuffer {
    hdc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut Bgra8,
    width: usize,
    height: usize,
}

impl DibBuffer {
    fn new(width: usize, height: usize) -> Option<Self> {
        let w = width.max(1) as i32;
        let h = height.max(1) as i32;
        unsafe {
            let hdc = CreateCompatibleDC(ptr::null_mut());
            if hdc.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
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
            let mut raw_bits: *mut core::ffi::c_void = ptr::null_mut();
            let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut raw_bits, ptr::null_mut(), 0);
            if hbmp.is_null() || raw_bits.is_null() {
                DeleteDC(hdc);
                return None;
            }
            let old_obj = SelectObject(hdc, hbmp);
            Some(Self {
                hdc,
                hbmp,
                old_obj,
                bits: raw_bits as *mut Bgra8,
                width: w as usize,
                height: h as usize,
            })
        }
    }

    fn as_slice_mut(&mut self) -> &mut [Bgra8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.width * self.height) }
    }

    fn present(&self, hwnd: HWND, dst_pos: Option<(i32, i32)>) {
        let mut pt_dst = POINT {
            x: dst_pos.map_or(0, |p| p.0),
            y: dst_pos.map_or(0, |p| p.1),
        };
        let pt_dst_ptr = if dst_pos.is_some() {
            &mut pt_dst as *mut POINT
        } else {
            ptr::null()
        };
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                ptr::null_mut(),
                pt_dst_ptr,
                &size,
                self.hdc,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for DibBuffer {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_null() {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc, self.old_obj);
                }
                if !self.hbmp.is_null() {
                    DeleteObject(self.hbmp);
                }
                DeleteDC(self.hdc);
            }
        }
    }
}

struct LayeredWindowAdapter {
    window: slint::Window,
    renderer: SoftwareRenderer,
    hwnd: Cell<HWND>,
    is_overlay: Cell<bool>,
    visible: Cell<bool>,
    needs_redraw: Cell<bool>,
    scale_factor: Cell<f32>,
    size_px: Cell<PhysicalSize>,
    dst_pos: Cell<Option<(i32, i32)>>,
    dib: RefCell<Option<DibBuffer>>,
    tracking_mouse: Cell<bool>,
    centered_once: Cell<bool>,
}

impl LayeredWindowAdapter {
    fn new(scale: f32) -> Rc<Self> {
        let init_px = LogicalSize::new(520.0, 452.0).to_physical(scale);
        let adapter = Rc::new_cyclic(|weak| {
            let window = slint::Window::new(weak.clone());
            let renderer = SoftwareRenderer::new();
            renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            Self {
                window,
                renderer,
                hwnd: Cell::new(ptr::null_mut()),
                is_overlay: Cell::new(false),
                visible: Cell::new(false),
                needs_redraw: Cell::new(true),
                scale_factor: Cell::new(scale),
                size_px: Cell::new(init_px),
                dst_pos: Cell::new(None),
                dib: RefCell::new(None),
                tracking_mouse: Cell::new(false),
                centered_once: Cell::new(false),
            }
        });
        adapter
            .window
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        adapter
    }

    fn ensure_hwnd(&self) -> HWND {
        let existing = self.hwnd.get();
        if !existing.is_null() {
            return existing;
        }
        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
        let is_ov = self.is_overlay.get();
        let class_name = to_wide(if is_ov { OVERLAY_CLASS } else { MAIN_CLASS });
        let title = to_wide(if is_ov { OVERLAY_TITLE } else { "TinySay" });
        let ex_style = if is_ov {
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT
        } else {
            WS_EX_LAYERED
        };
        let sz = self.size_px.get();
        let w = sz.width.max(1) as i32;
        let h = sz.height.max(1) as i32;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                w,
                h,
                ptr::null_mut(),
                ptr::null_mut(),
                hinst,
                ptr::null(),
            )
        };
        if !hwnd.is_null() {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
            if (scale - self.scale_factor.get()).abs() > 0.01 {
                self.scale_factor.set(scale);
                self.window
                    .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
            }
            self.hwnd.set(hwnd);
            let raw = self as *const LayeredWindowAdapter as isize;
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw) };
        }
        hwnd
    }

    fn center_if_needed(&self) {
        if self.is_overlay.get() || self.centered_once.get() {
            return;
        }
        if let Some(work) = get_work_area() {
            let sz = self.size_px.get();
            let w = sz.width.max(1) as i32;
            let h = sz.height.max(1) as i32;
            let x = work.left + ((work.right - work.left) - w) / 2;
            let y = work.top + ((work.bottom - work.top) - h) / 2;
            self.dst_pos.set(Some((x, y)));
            self.centered_once.set(true);
            unsafe {
                let _ = SetWindowPos(self.hwnd.get(), ptr::null_mut(), x, y, w, h, SWP_NOACTIVATE);
            }
        }
    }

    fn render_and_present(&self, force: bool) {
        if !self.visible.get() {
            return;
        }
        if !force && !self.needs_redraw.get() {
            return;
        }
        let hwnd = self.ensure_hwnd();
        if hwnd.is_null() {
            return;
        }
        self.needs_redraw.set(false);
        let sz = self.size_px.get();
        let w = sz.width.max(1) as usize;
        let h = sz.height.max(1) as usize;

        let mut dib_guard = self.dib.borrow_mut();
        let recreate = dib_guard
            .as_ref()
            .is_none_or(|d| d.width != w || d.height != h);
        if recreate {
            *dib_guard = DibBuffer::new(w, h);
        }
        if let Some(dib) = dib_guard.as_mut() {
            let pixels = dib.as_slice_mut();
            pixels.fill(Bgra8::background());
            self.renderer.render(pixels, w);
            dib.present(hwnd, self.dst_pos.take());
        }
    }

    fn show_and_present(&self, focus: bool) {
        let hwnd = self.ensure_hwnd();
        if hwnd.is_null() {
            return;
        }
        self.center_if_needed();
        self.visible.set(true);
        self.needs_redraw.set(true);
        self.render_and_present(true);
        unsafe {
            if self.is_overlay.get() {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            } else {
                ShowWindow(hwnd, SW_SHOW);
                if focus {
                    // Bring reliably to front even when restored from tray.
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE,
                    );
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE,
                    );
                    let _ = SetForegroundWindow(hwnd);
                }
            }
        }
    }

    fn hide_and_release_buffer(&self) {
        self.visible.set(false);
        self.needs_redraw.set(false);
        let hwnd = self.hwnd.get();
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        *self.dib.borrow_mut() = None;
    }
}

impl WindowAdapter for LayeredWindowAdapter {
    fn window(&self) -> &slint::Window {
        &self.window
    }

    fn renderer(&self) -> &dyn slint::platform::Renderer {
        &self.renderer
    }

    fn size(&self) -> PhysicalSize {
        self.size_px.get()
    }

    fn set_size(&self, size: WindowSize) {
        let scale = self.scale_factor.get();
        let px = size.to_physical(scale);
        let prev = self.size_px.get();
        if prev != px {
            self.size_px.set(px);
            self.window.dispatch_event(WindowEvent::Resized {
                size: px.to_logical(scale),
            });
            let hwnd = self.hwnd.get();
            if !hwnd.is_null() {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        if self.is_overlay.get() {
                            HWND_TOPMOST
                        } else {
                            ptr::null_mut()
                        },
                        0,
                        0,
                        px.width.max(1) as i32,
                        px.height.max(1) as i32,
                        SWP_NOMOVE | SWP_NOACTIVATE,
                    );
                }
            }
            if self.visible.get() {
                self.needs_redraw.set(true);
                schedule_update();
            }
        }
    }

    fn set_position(&self, position: WindowPosition) {
        let scale = self.scale_factor.get();
        let px = position.to_physical(scale);
        self.dst_pos.set(Some((px.x, px.y)));
        self.centered_once.set(true);
        let hwnd = self.hwnd.get();
        if !hwnd.is_null() {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    if self.is_overlay.get() {
                        HWND_TOPMOST
                    } else {
                        ptr::null_mut()
                    },
                    px.x,
                    px.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn position(&self) -> Option<slint::PhysicalPosition> {
        let hwnd = self.hwnd.get();
        if hwnd.is_null() {
            return None;
        }
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &mut r) } != 0 {
            Some(slint::PhysicalPosition::new(r.left, r.top))
        } else {
            None
        }
    }

    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        if visible {
            self.show_and_present(!self.is_overlay.get());
        } else {
            self.hide_and_release_buffer();
        }
        Ok(())
    }

    fn request_redraw(&self) {
        self.needs_redraw.set(true);
        schedule_update();
    }

    fn update_window_properties(&self, properties: slint::platform::WindowProperties<'_>) {
        if properties.title().as_str() == OVERLAY_TITLE {
            self.is_overlay.set(true);
        }
    }
}

pub struct WinSoftwarePlatform;

impl WinSoftwarePlatform {
    pub fn install() -> Result<(), PlatformError> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        register_window_classes();
        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
        let ctrl_cls = to_wide(CTRL_CLASS);
        let ctrl_hwnd = unsafe {
            CreateWindowExW(
                0,
                ctrl_cls.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                hinst,
                ptr::null(),
            )
        };
        CTRL_HWND.with(|c| c.set(ctrl_hwnd));
        let cell = CTRL_HWND_BITS.get_or_init(|| std::sync::atomic::AtomicIsize::new(0));
        cell.store(ctrl_hwnd as isize, std::sync::atomic::Ordering::Release);

        slint::platform::set_platform(Box::new(Self))
            .map_err(|_| PlatformError::Other("Slint platform already set".into()))
    }
}

impl Platform for WinSoftwarePlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let ctrl = CTRL_HWND.with(|c| c.get());
        let dpi = if ctrl.is_null() {
            96
        } else {
            unsafe { GetDpiForWindow(ctrl) }
        };
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let adapter = LayeredWindowAdapter::new(scale);
        WINDOWS.with(|list| list.borrow_mut().push(Rc::clone(&adapter)));
        Ok(adapter)
    }

    fn duration_since_start(&self) -> Duration {
        PLATFORM_START.with(|s| s.elapsed())
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        QUIT_FLAG.with(|q| q.set(false));
        update_timers_and_paint();

        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while !QUIT_FLAG.with(|q| q.get()) {
                let ret = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
                if ret <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                drain_event_queue();
                update_timers_and_paint();
            }
        }
        Ok(())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(WinEventLoopProxy))
    }

    fn set_clipboard_text(&self, text: &str, _clipboard: slint::platform::Clipboard) {
        if let Ok(mut cb) = Clipboard::new() {
            let _ = cb.set_text(text.to_string());
        }
    }

    fn clipboard_text(&self, _clipboard: slint::platform::Clipboard) -> Option<String> {
        Clipboard::new().ok()?.get_text().ok()
    }
}

struct WinEventLoopProxy;

impl slint::platform::EventLoopProxy for WinEventLoopProxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        if let Some(cell) = CTRL_HWND_BITS.get() {
            let h = cell.load(std::sync::atomic::Ordering::Acquire) as HWND;
            if !h.is_null() {
                unsafe {
                    let _ = PostMessageW(h, WM_APP_QUEUE, 1, 0);
                }
            }
        }
        Ok(())
    }

    fn invoke_from_event_loop(
        &self,
        event: Box<dyn FnOnce() + Send>,
    ) -> Result<(), slint::EventLoopError> {
        if let Ok(mut q) = EVENT_QUEUE.lock() {
            q.push_back(event);
        }
        if let Some(cell) = CTRL_HWND_BITS.get() {
            let h = cell.load(std::sync::atomic::Ordering::Acquire) as HWND;
            if !h.is_null() {
                unsafe {
                    let _ = PostMessageW(h, WM_APP_QUEUE, 0, 0);
                }
            }
        }
        Ok(())
    }
}

fn drain_event_queue() {
    loop {
        let next = EVENT_QUEUE.lock().ok().and_then(|mut q| q.pop_front());
        match next {
            Some(f) => f(),
            None => break,
        }
    }
}

fn schedule_update() {
    let ctrl = CTRL_HWND.with(|c| c.get());
    if !ctrl.is_null() {
        unsafe {
            let _ = PostMessageW(ctrl, WM_APP_QUEUE, 0, 0);
        }
    }
}

fn update_timers_and_paint() {
    slint::platform::update_timers_and_animations();

    let windows: Vec<Rc<LayeredWindowAdapter>> = WINDOWS.with(|l| l.borrow().clone());
    for win in windows {
        win.render_and_present(false);
    }

    let ctrl = CTRL_HWND.with(|c| c.get());
    if ctrl.is_null() {
        return;
    }
    if let Some(dur) = slint::platform::duration_until_next_timer_update() {
        let ms = dur.as_millis().clamp(1, u32::MAX as u128) as u32;
        unsafe {
            let _ = SetTimer(ctrl, TIMER_SLINT, ms, None);
        }
        TIMER_ARMED.with(|t| t.set(true));
    } else if TIMER_ARMED.with(|t| t.replace(false)) {
        unsafe {
            let _ = KillTimer(ctrl, TIMER_SLINT);
        }
    }
}

fn register_window_classes() {
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let cursor = unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) };

    for (name, proc_fn) in [
        (MAIN_CLASS, Some(window_wnd_proc as _)),
        (OVERLAY_CLASS, Some(overlay_wnd_proc as _)),
        (CTRL_CLASS, Some(ctrl_wnd_proc as _)),
    ] {
        let cls_w = to_wide(name);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: proc_fn,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: cursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls_w.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        unsafe {
            RegisterClassExW(&wc);
        }
    }
}

fn lookup_window(hwnd: HWND) -> Option<Rc<LayeredWindowAdapter>> {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if raw == 0 {
        return None;
    }
    WINDOWS.with(|list| {
        list.borrow()
            .iter()
            .find(|w| (Rc::as_ptr(w) as isize) == raw)
            .cloned()
    })
}

fn lo_word(l: isize) -> f32 {
    (l & 0xFFFF) as i16 as f32
}

fn hi_word(l: isize) -> f32 {
    ((l >> 16) & 0xFFFF) as i16 as f32
}

unsafe extern "system" fn ctrl_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_QUEUE => {
            if wparam == 1 {
                QUIT_FLAG.with(|q| q.set(true));
                let _ = PostQuitMessage(0);
                return 0;
            }
            drain_event_queue();
            update_timers_and_paint();
            0
        }
        WM_TIMER if wparam == TIMER_SLINT => {
            update_timers_and_paint();
            0
        }
        WM_APP_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            // Ignore high-frequency hover/move tray messages before invoking Rust callbacks.
            if matches!(
                ev,
                WM_LBUTTONUP | windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDBLCLK | WM_RBUTTONUP
            ) {
                let cb = TRAY_CB.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(lparam);
                }
                update_timers_and_paint();
            }
            0
        }
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn window_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(st) = lookup_window(hwnd) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let scale = st.scale_factor.get().max(0.5);

    match msg {
        WM_CLOSE => {
            st.window.dispatch_event(WindowEvent::CloseRequested);
            0
        }
        WM_MOUSEMOVE => {
            if !st.tracking_mouse.get() {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                st.tracking_mouse.set(true);
            }
            let pos = LogicalPosition::new(lo_word(lparam) / scale, hi_word(lparam) / scale);
            st.window.dispatch_event(WindowEvent::PointerMoved { position: pos });
            0
        }
        WM_MOUSELEAVE => {
            st.tracking_mouse.set(false);
            st.window.dispatch_event(WindowEvent::PointerExited);
            0
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            let pos = LogicalPosition::new(lo_word(lparam) / scale, hi_word(lparam) / scale);
            st.window.dispatch_event(WindowEvent::PointerPressed {
                position: pos,
                button: PointerEventButton::Left,
            });
            0
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let pos = LogicalPosition::new(lo_word(lparam) / scale, hi_word(lparam) / scale);
            st.window.dispatch_event(WindowEvent::PointerReleased {
                position: pos,
                button: PointerEventButton::Left,
            });
            0
        }
        WM_RBUTTONDOWN => {
            let pos = LogicalPosition::new(lo_word(lparam) / scale, hi_word(lparam) / scale);
            st.window.dispatch_event(WindowEvent::PointerPressed {
                position: pos,
                button: PointerEventButton::Right,
            });
            0
        }
        WM_RBUTTONUP => {
            let pos = LogicalPosition::new(lo_word(lparam) / scale, hi_word(lparam) / scale);
            st.window.dispatch_event(WindowEvent::PointerReleased {
                position: pos,
                button: PointerEventButton::Right,
            });
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as f32 / 120.0 * 48.0;
            let mut pt = POINT {
                x: lo_word(lparam) as i32,
                y: hi_word(lparam) as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let pos = LogicalPosition::new(pt.x as f32 / scale, pt.y as f32 / scale);
            st.window.dispatch_event(WindowEvent::PointerScrolled {
                position: pos,
                delta_x: 0.0,
                delta_y: delta,
            });
            0
        }
        WM_KEYDOWN => {
            let ctrl_down = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            if ctrl_down {
                let ch = match wparam {
                    0x41 => Some('a'),
                    0x43 => Some('c'),
                    0x56 => Some('v'),
                    0x58 => Some('x'),
                    _ => None,
                };
                if let Some(c) = ch {
                    let s: slint::SharedString = SlintKey::Control.into();
                    st.window.dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
                    st.window.dispatch_event(WindowEvent::KeyPressed {
                        text: c.to_string().into(),
                    });
                    st.window.dispatch_event(WindowEvent::KeyReleased {
                        text: c.to_string().into(),
                    });
                    st.window.dispatch_event(WindowEvent::KeyReleased { text: s });
                    return 0;
                }
            }
            if let Some(text) = vk_to_slint_text(wparam) {
                st.window.dispatch_event(WindowEvent::KeyPressed { text });
            }
            0
        }
        WM_KEYUP => {
            if let Some(text) = vk_to_slint_text(wparam) {
                st.window.dispatch_event(WindowEvent::KeyReleased { text });
            }
            0
        }
        WM_CHAR => {
            let code = wparam as u32;
            if code >= 0x20 {
                if let Some(ch) = char::from_u32(code) {
                    let text: slint::SharedString = ch.to_string().into();
                    st.window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                    st.window.dispatch_event(WindowEvent::KeyReleased { text });
                }
            }
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            let new_scale = if new_dpi == 0 { 1.0 } else { new_dpi as f32 / 96.0 };
            if (new_scale - st.scale_factor.get()).abs() > 0.01 {
                let logical = st.size_px.get().to_logical(st.scale_factor.get());
                st.scale_factor.set(new_scale);
                let new_px = logical.to_physical(new_scale);
                st.size_px.set(new_px);
                st.window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: new_scale,
                });
                st.needs_redraw.set(true);
                if lparam != 0 {
                    let suggested = &*(lparam as *const RECT);
                    st.dst_pos.set(Some((suggested.left, suggested.top)));
                    let _ = SetWindowPos(
                        hwnd,
                        if st.is_overlay.get() { HWND_TOPMOST } else { ptr::null_mut() },
                        suggested.left,
                        suggested.top,
                        new_px.width.max(1) as i32,
                        new_px.height.max(1) as i32,
                        SWP_NOACTIVATE,
                    );
                }
            }
            0
        }
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn vk_to_slint_text(vk: usize) -> Option<slint::SharedString> {
    let key = match vk {
        0x08 => SlintKey::Backspace,
        0x09 => SlintKey::Tab,
        0x0D => SlintKey::Return,
        0x1B => SlintKey::Escape,
        0x21 => SlintKey::PageUp,
        0x22 => SlintKey::PageDown,
        0x23 => SlintKey::End,
        0x24 => SlintKey::Home,
        0x25 => SlintKey::LeftArrow,
        0x26 => SlintKey::UpArrow,
        0x27 => SlintKey::RightArrow,
        0x28 => SlintKey::DownArrow,
        0x2E => SlintKey::Delete,
        _ => return None,
    };
    Some(key.into())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_work_area() -> Option<RECT> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut rect as *mut _ as *mut core::ffi::c_void,
            0,
        )
    };
    if ok != 0 {
        Some(rect)
    } else {
        None
    }
}
