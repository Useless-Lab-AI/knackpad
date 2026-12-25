//! Visibility and placement of the panel window.
//!
//! The web view draws the grid; showing and hiding go through Win32 directly
//! so the panel never takes the focus from the window the user was working in.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, SHADOW};
use crate::selection;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(false);
static DPI: AtomicU32 = AtomicU32::new(96);
static APP: OnceLock<AppHandle> = OnceLock::new();

fn hwnd() -> HWND {
    HWND(PANEL.load(Relaxed) as *mut c_void)
}

fn px(points: f32) -> i32 {
    (points * DPI.load(Relaxed) as f32 / 96.0).round() as i32
}

fn emit(event: &str) {
    if let Some(app) = APP.get() {
        let _ = app.emit(event, ());
    }
}

pub fn attach(window: &WebviewWindow) -> tauri::Result<()> {
    PANEL.store(window.hwnd()?.0 as isize, Relaxed);
    let _ = APP.set(window.app_handle().clone());
    unsafe {
        let style = GetWindowLongPtrW(hwnd(), GWL_EXSTYLE);
        let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
        SetWindowLongPtrW(hwnd(), GWL_EXSTYLE, style | extra);
    }
    Ok(())
}

pub fn is_visible() -> bool {
    VISIBLE.load(Relaxed)
}

/// Whether a screen point is on the visible panel (not its shadow border).
pub fn contains(at: POINT) -> bool {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(), &mut rect);
    }
    let inset = px(SHADOW);
    (rect.left + inset..rect.right - inset).contains(&at.x)
        && (rect.top + inset..rect.bottom - inset).contains(&at.y)
}

/// Show the panel centred on the monitor that contains `at`.
pub fn show(at: POINT) {
    unsafe {
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        DPI.store(dpi, Relaxed);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let area = info.rcWork;
        let config = config::get();
        let (w, h) = config.panel_size(config.app_cells(selection::app().as_deref()));
        let (w, h) = (px(w + SHADOW * 2.0), px(h + SHADOW * 2.0));
        VISIBLE.store(true, Relaxed);
        let _ = SetWindowPos(
            hwnd(),
            Some(HWND_TOPMOST),
            (area.left + area.right - w) / 2,
            (area.top + area.bottom - h) / 2,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS,
        );
    }
    emit("panel-shown");
}

/// Start hiding: the web view fades the panel out, then calls `finish_hide`.
pub fn hide() {
    VISIBLE.store(false, Relaxed);
    emit("panel-hidden");
}

/// Hide the window, unless the panel was summoned again during the fade-out.
pub fn finish_hide() {
    if !is_visible() {
        unsafe {
            let _ = ShowWindowAsync(hwnd(), SW_HIDE);
        }
    }
}
