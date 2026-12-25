//! Bringing a newly opened window in front of the program the user was in.

use tauri::WebviewWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

/// Activate `window`.
///
/// Windows only lets the process that received the last input do this. The
/// panel never takes the focus and clicks on it go to the web view's process,
/// so Knackpad does not qualify and its windows would open behind the others.
/// An empty mouse event (no movement, no button) makes it qualify.
pub fn bring(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    activate(HWND(hwnd.0));
    Ok(())
}

/// Give the focus to a window of any program; see `bring`.
pub fn activate(hwnd: HWND) {
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    unsafe {
        SendInput(&[nothing], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
    }
}
