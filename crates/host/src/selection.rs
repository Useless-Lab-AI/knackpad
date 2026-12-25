//! What the user had selected in File Explorer when the panel was summoned.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellItemArray, IShellWindows, IWebBrowserApp,
    SHGetPathFromIDListW, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};
use windows::core::{Interface, Result};

static TARGET: AtomicIsize = AtomicIsize::new(0);
static APP: Mutex<Option<String>> = Mutex::new(None);

#[derive(Default, Debug)]
pub struct Selection {
    /// Selected files and folders.
    pub selected: Vec<PathBuf>,
    /// The folder the Explorer window is showing.
    pub folder: Option<PathBuf>,
}

/// Remember the foreground window and the exe name of its program; called
/// just before the panel is shown.
pub fn remember_foreground(exe: Option<String>) {
    TARGET.store(unsafe { GetForegroundWindow() }.0 as isize, Relaxed);
    *APP.lock().unwrap() = exe;
}

/// Handle of the window the panel was summoned over.
pub fn target() -> isize {
    TARGET.load(Relaxed)
}

/// Exe name (lower-cased) of the program the panel was summoned over.
pub fn app() -> Option<String> {
    APP.lock().unwrap().clone()
}

/// Selection of the remembered window. Empty when it is not an Explorer
/// window or the desktop. Must run on a thread without a COM apartment.
pub fn capture() -> Selection {
    let target = TARGET.load(Relaxed);
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return Selection::default();
        }
        let selection = read(target).unwrap_or_default();
        CoUninitialize();
        selection
    }
}

unsafe fn class_name(window: isize) -> String {
    let mut buffer = [0u16; 64];
    let len = unsafe { GetClassNameW(HWND(window as *mut c_void), &mut buffer) };
    String::from_utf16_lossy(&buffer[..len as usize])
}

unsafe fn read(target: isize) -> Result<Selection> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let dispatch = if matches!(class_name(target).as_str(), "Progman" | "WorkerW") {
            let mut handle = 0;
            windows.FindWindowSW(
                &VARIANT::default(),
                &VARIANT::default(),
                SWC_DESKTOP,
                &mut handle,
                SWFO_NEEDDISPATCH,
            )?
        } else {
            let mut found = None;
            for index in 0..windows.Count()? {
                let Ok(item) = windows.Item(&VARIANT::from(index)) else {
                    continue;
                };
                let Ok(browser) = item.cast::<IWebBrowserApp>() else {
                    continue;
                };
                if browser.HWND().is_ok_and(|handle| handle.0 == target) {
                    found = Some(item);
                    break;
                }
            }
            match found {
                Some(item) => item,
                None => return Ok(Selection::default()),
            }
        };
        read_view(&dispatch)
    }
}

unsafe fn read_view(dispatch: &IDispatch) -> Result<Selection> {
    unsafe {
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;

        let mut selection = Selection::default();
        // Fails when nothing is selected.
        if let Ok(items) = view.Items::<IShellItemArray>(SVGIO_SELECTION) {
            for index in 0..items.GetCount()? {
                // Items without a file-system path (e.g. "This PC") are skipped.
                if let Ok(name) = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH) {
                    selection.selected.push(PathBuf::from(name.to_string()?));
                    CoTaskMemFree(Some(name.0 as *const c_void));
                }
            }
        }
        if let Ok(folder) = view.GetFolder::<IPersistFolder2>() {
            let id_list = folder.GetCurFolder()?;
            let mut buffer = [0u16; 260];
            if SHGetPathFromIDListW(id_list, &mut buffer).as_bool() {
                let len = buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
                selection.folder = Some(PathBuf::from(String::from_utf16_lossy(&buffer[..len])));
            }
            CoTaskMemFree(Some(id_list as *const c_void));
        }
        Ok(selection)
    }
}
