//! Global low-level mouse and keyboard hooks.
//!
//! They are installed on the main thread, which pumps messages, so the
//! callbacks run there and can drive the panel directly.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::{CloseHandle, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PWSTR, Result};

use crate::clipboard;
use crate::config::{self, Input, Trigger};
use crate::panel;
use crate::selection;

/// The release of a mouse button that was taken must be taken too.
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);
/// Virtual-key code of the key that was taken and is still down, or 0.
static SWALLOWED_KEY: AtomicU32 = AtomicU32::new(0);

pub fn install() -> Result<()> {
    unsafe {
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0)?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0)?;
    }
    Ok(())
}

/// Exe file name of the foreground window's process, lower-cased.
fn foreground_exe() -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let queried = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        queried.ok()?;
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        Some(path.rsplit('\\').next()?.to_lowercase())
    }
}

fn modifiers_match(trigger: Trigger) -> bool {
    let down = |keys: &[VIRTUAL_KEY]| {
        keys.iter()
            .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
    };
    down(&[VK_CONTROL]) == trigger.ctrl
        && down(&[VK_MENU]) == trigger.alt
        && down(&[VK_SHIFT]) == trigger.shift
        && down(&[VK_LWIN, VK_RWIN]) == trigger.win
}

/// Get ready to open a window over the foreground program. Returns false when
/// that program is excluded and the trigger must keep its normal behaviour.
fn summon() -> bool {
    config::reload();
    let exe = foreground_exe();
    let exclude = config::get().exclude;
    if exe
        .as_ref()
        .is_some_and(|exe| exclude.iter().any(|name| name.eq_ignore_ascii_case(exe)))
    {
        return false;
    }
    selection::remember_foreground(exe);
    true
}

/// Show or hide the panel. Returns false when the trigger is not for us.
fn toggle(at: POINT) -> bool {
    if panel::is_visible() {
        panel::hide();
        return true;
    }
    if !summon() {
        return false;
    }
    panel::show(at);
    true
}

/// Show or hide the clipboard history. Returns false when the trigger is not
/// for us.
fn toggle_clipboard() -> bool {
    // While it is open, the foreground window is the history itself.
    if !clipboard::is_open() && !summon() {
        return false;
    }
    panel::hide();
    clipboard::toggle();
    true
}

/// Returns true when the event must be swallowed.
fn on_mouse(message: u32, info: &MSLLHOOKSTRUCT) -> bool {
    let down = matches!(
        message,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
    );
    let button = match message {
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(Input::Middle),
        WM_XBUTTONDOWN | WM_XBUTTONUP => match info.mouseData >> 16 {
            1 => Some(Input::X1),
            2 => Some(Input::X2),
            _ => None,
        },
        _ => None,
    };
    let trigger = config::get().trigger;
    if button == Some(trigger.input) {
        if !down {
            return SWALLOW_UP.swap(false, Relaxed);
        }
        if modifiers_match(trigger) && toggle(info.pt) {
            SWALLOW_UP.store(true, Relaxed);
            return true;
        }
    }
    if down && panel::is_visible() && !panel::contains(info.pt) {
        panel::hide();
    }
    false
}

/// Returns true when the event must be swallowed.
fn on_key(message: u32, key: u32) -> bool {
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    // Auto-repeat and release of a key that was taken must not get through.
    if SWALLOWED_KEY.load(Relaxed) == key {
        if !down {
            SWALLOWED_KEY.store(0, Relaxed);
        }
        return true;
    }
    if down {
        let config = config::get();
        let pressed =
            |trigger: Trigger| trigger.input == Input::Key(key) && modifiers_match(trigger);
        let mut at = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut at);
        }
        let taken = (pressed(config.trigger) && toggle(at))
            || (config
                .clipboard
                .is_some_and(|clipboard| pressed(clipboard.trigger))
                && toggle_clipboard());
        if taken {
            SWALLOWED_KEY.store(key, Relaxed);
            return true;
        }
    }
    if down && key == VK_ESCAPE.0 as u32 && panel::is_visible() {
        panel::hide();
        return true;
    }
    false
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 != WM_MOUSEMOVE {
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if on_mouse(wparam.0 as u32, info) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if on_key(wparam.0 as u32, info.vkCode) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
