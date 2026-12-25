//! Clipboard history: records copied texts and images in the background and
//! shows them in a window from which they can be pasted again.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use arboard::{Clipboard, ImageData};
use image::RgbaImage;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent, http,
};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::history::{Content, History, Imported, Item, Kind, Place};
use crate::i18n::t;
use crate::{action, config, front, selection};

const LABEL: &str = "clipboard";
const MAX_TEXT: usize = 2 * 1024 * 1024;
const MAX_PIXELS: usize = 100_000_000;
/// Copied image files are recorded as images, up to this many at once.
const MAX_FILES: usize = 10;
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const IMAGE_FILES: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "gif", "webp"];

static APP: OnceLock<AppHandle> = OnceLock::new();
static HISTORY: Mutex<Option<History>> = Mutex::new(None);
/// How many callers are using the clipboard as a tool, not as the user.
static PAUSED: AtomicUsize = AtomicUsize::new(0);
/// A dialog of the window is open, so losing the focus must not hide it.
static IN_DIALOG: AtomicBool = AtomicBool::new(false);

pub fn with_history<T>(run: impl FnOnce(&History) -> Result<T, String>) -> Result<T, String> {
    let mut history = HISTORY.lock().unwrap();
    if history.is_none() {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        *history = Some(History::open(
            &PathBuf::from(base).join("knackpad").join("clipboard"),
        )?);
    }
    run(history.as_ref().unwrap())
}

/// Nothing is recorded while the returned guard is alive.
pub fn pause() -> impl Drop {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            PAUSED.fetch_sub(1, Relaxed);
        }
    }
    PAUSED.fetch_add(1, Relaxed);
    Guard
}

/// Password managers and the like mark what must not be recorded.
fn is_private() -> bool {
    unsafe {
        let has = |name: PCWSTR| IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok();
        if has(w!("ExcludeClipboardContentFromMonitorProcessing"))
            || has(w!("Clipboard Viewer Ignore"))
        {
            return true;
        }
        // A DWORD; zero asks to be left out.
        let format = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(format).is_err() {
            return false;
        }
        if OpenClipboard(None).is_err() {
            return true;
        }
        let allowed = GetClipboardData(format).is_ok_and(|handle| {
            let memory = HGLOBAL(handle.0);
            let value = GlobalLock(memory) as *const u32;
            let allowed =
                !value.is_null() && GlobalSize(memory) >= 4 && value.read_unaligned() != 0;
            let _ = GlobalUnlock(memory);
            allowed
        });
        let _ = CloseClipboard();
        !allowed
    }
}

fn is_image_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        IMAGE_FILES
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    }) && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES)
}

/// What is on the clipboard now, as far as it may be recorded.
fn read() -> Result<Vec<Imported>, String> {
    if is_private() {
        return Ok(Vec::new());
    }
    let mut clipboard = Clipboard::new().map_err(|error| error.to_string())?;
    // Office programs offer a picture of copied text as well: text wins.
    if let Ok(text) = clipboard.get_text()
        && !text.trim().is_empty()
    {
        return Ok(if text.len() > MAX_TEXT {
            Vec::new()
        } else {
            vec![Imported::Text(text)]
        });
    }
    if let Ok(data) = clipboard.get_image() {
        if data.width * data.height > MAX_PIXELS {
            return Ok(Vec::new());
        }
        let image = RgbaImage::from_raw(
            data.width as u32,
            data.height as u32,
            data.bytes.into_owned(),
        )
        .ok_or("unexpected image size")?;
        return Ok(vec![Imported::Image(image)]);
    }
    let files = clipboard.get().file_list().unwrap_or_default();
    Ok(files
        .iter()
        .filter(|path| is_image_file(path))
        .take(MAX_FILES)
        .filter_map(|path| Some(Imported::Image(image::open(path).ok()?.to_rgba8())))
        .collect())
}

fn record(history: &History, contents: Vec<Imported>) -> Result<(), String> {
    contents.into_iter().try_for_each(|content| match content {
        Imported::Text(text) => history.add_text(&text),
        Imported::Image(image) => history.add_image(image),
    })
}

unsafe extern "system" fn listener_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message != WM_CLIPBOARDUPDATE {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    if let Some(settings) = config::get().clipboard
        && PAUSED.load(Relaxed) == 0
    {
        // Programs often set several formats one after the other.
        std::thread::sleep(Duration::from_millis(50));
        // Read before waiting for the store: the clipboard may change meanwhile.
        let contents = read().unwrap_or_default();
        let recorded = !contents.is_empty()
            && PAUSED.load(Relaxed) == 0
            && with_history(|history| {
                record(history, contents)?;
                history.prune(settings.max_items)
            })
            .is_ok();
        if recorded && let Some(app) = APP.get() {
            let _ = app.emit_to(LABEL, "clipboard-changed", ());
        }
    }
    LRESULT(0)
}

/// Call `listener_proc` on this thread whenever the clipboard changes.
fn listen() -> windows::core::Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(listener_proc),
            lpszClassName: w!("KnackpadClipboard"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        AddClipboardFormatListener(window)?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    std::thread::spawn(listen);
    // Created ahead of time so that it appears at once when asked for.
    if config::get().clipboard.is_some() {
        let app = app.clone();
        std::thread::spawn(move || window(&app).map(|_| ()));
    }
}

/// The history window; created hidden when it does not exist yet.
fn window(app: &AppHandle) -> Result<WebviewWindow, String> {
    static CREATING: Mutex<()> = Mutex::new(());
    let _creating = CREATING.lock().unwrap();
    if let Some(window) = app.get_webview_window(LABEL) {
        return Ok(window);
    }
    let window =
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("clipboard/index.html".into()))
            .title(t("clipboard.title"))
            .inner_size(1020.0, 600.0)
            .min_inner_size(760.0, 400.0)
            // Lets the page drag items onto folders.
            .disable_drag_drop_handler()
            .decorations(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false)
            .build()
            .map_err(|error| error.to_string())?;
    let handle = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Focused(false) if !IN_DIALOG.load(Relaxed) => {
            let _ = handle.hide();
        }
        // Alt+F4 only puts it away.
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = handle.hide();
        }
        _ => {}
    });
    Ok(window)
}

/// The window is kept, so its texts have to follow the language.
pub fn language_changed(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_title(&t("clipboard.title"));
        let _ = window.emit_to(LABEL, "language-changed", ());
    }
}

pub fn open(app: &AppHandle) -> Result<(), String> {
    if config::get().clipboard.is_none() {
        return Err(t("clipboard.noSection"));
    }
    // Never on the main thread: creating the window waits for that thread.
    let app = app.clone();
    std::thread::spawn(move || show(&app));
    Ok(())
}

/// Show the window in the middle of the monitor the mouse is on.
fn show(app: &AppHandle) -> Result<(), String> {
    let window = window(app)?;
    let place = || -> tauri::Result<()> {
        let mouse = app.cursor_position()?;
        if let Some(monitor) = app.monitor_from_point(mouse.x, mouse.y)? {
            // Moving first gives the window its size on that monitor.
            window.set_position(*monitor.position())?;
            let (area, size) = (monitor.work_area(), window.outer_size()?);
            window.set_position(PhysicalPosition::new(
                area.position.x + (area.size.width as i32 - size.width as i32) / 2,
                area.position.y + (area.size.height as i32 - size.height as i32) / 2,
            ))?;
        }
        window.show()
    };
    place().map_err(|error| error.to_string())?;
    front::bring(&window)?;
    window
        .emit_to(LABEL, "clipboard-shown", ())
        .map_err(|error| error.to_string())
}

pub fn is_open() -> bool {
    APP.get()
        .and_then(|app| app.get_webview_window(LABEL))
        .is_some_and(|window| window.is_visible().unwrap_or(false))
}

/// For the keyboard shortcut. Returns at once, as hooks must.
pub fn toggle() {
    let Some(app) = APP.get() else { return };
    let open = is_open();
    std::thread::spawn(move || match app.get_webview_window(LABEL) {
        Some(window) if open => {
            let _ = window.hide();
        }
        _ => {
            let _ = show(app);
        }
    });
}

/// Serves `http://clip.localhost/thumb/<id>` and `/full/<id>` to the window.
pub fn serve(label: &str, path: &str) -> http::Response<Vec<u8>> {
    let file = match path.trim_start_matches('/').split_once('/') {
        Some((size, id)) if label == LABEL => id.parse().ok().and_then(|id| {
            with_history(|history| Ok(history.image_file(id, size == "thumb"))).ok()?
        }),
        _ => None,
    };
    match file.and_then(|file| std::fs::read(file).ok()) {
        Some(bytes) => http::Response::builder()
            .header("Content-Type", "image/png")
            // Ids are never used twice.
            .header("Cache-Control", "max-age=31536000, immutable")
            .body(bytes),
        None => http::Response::builder().status(404).body(Vec::new()),
    }
    .unwrap()
}

/// Put an item on the clipboard; `as_file` offers an image as a PNG file.
fn put(content: Content, as_file: bool) -> Result<(), String> {
    let mut clipboard = Clipboard::new().map_err(|error| error.to_string())?;
    match content {
        Content::Text(text) => clipboard.set_text(text),
        // Setting files leaves what was there before in place.
        Content::Image(path) if as_file => clipboard
            .clear()
            .and_then(|()| clipboard.set().file_list(&[path])),
        Content::Image(path) => {
            let image = image::open(path)
                .map_err(|error| error.to_string())?
                .to_rgba8();
            clipboard.set_image(ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: image.into_raw().into(),
            })
        }
    }
    .map_err(|error| error.to_string())
}

/// Keys still held from the window would change what Ctrl+V means.
fn wait_for_keys_up() {
    let deadline = Instant::now() + Duration::from_secs(1);
    let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_RETURN];
    while keys
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[tauri::command(async)]
pub fn clipboard_list(
    folder: String,
    query: String,
    kind: Option<Kind>,
) -> Result<Vec<Item>, String> {
    with_history(|history| history.list(&folder, &query, kind))
}

#[tauri::command(async)]
pub fn clipboard_folders() -> Result<Vec<String>, String> {
    with_history(History::folders)
}

#[tauri::command(async)]
pub fn clipboard_folder_add(path: String) -> Result<String, String> {
    with_history(|history| history.add_folder(&path))
}

#[tauri::command(async)]
pub fn clipboard_folder_rename(path: String, name: String) -> Result<String, String> {
    with_history(|history| history.rename_folder(&path, &name))
}

#[tauri::command(async)]
pub fn clipboard_folder_move(path: String, target: String, place: Place) -> Result<String, String> {
    with_history(|history| history.move_folder(&path, &target, place))
}

#[tauri::command(async)]
pub fn clipboard_folder_remove(path: String) -> Result<(), String> {
    with_history(|history| history.remove_folder(&path))
}

#[tauri::command(async)]
pub fn clipboard_file_into(id: i64, folder: String) -> Result<(), String> {
    with_history(|history| history.file_into(id, &folder))
}

/// Put an item right above another one, or below it.
#[tauri::command(async)]
pub fn clipboard_move(id: i64, target: i64, below: bool) -> Result<(), String> {
    with_history(|history| history.move_next_to(id, target, below))
}

#[tauri::command(async)]
pub fn clipboard_text(id: i64) -> Result<String, String> {
    match with_history(|history| history.content(id))? {
        Content::Text(text) => Ok(text),
        Content::Image(_) => Err("not a text".into()),
    }
}

#[tauri::command(async)]
pub fn clipboard_text_new(folder: String, text: String) -> Result<i64, String> {
    with_history(|history| history.new_text(&folder, &text))
}

#[tauri::command(async)]
pub fn clipboard_text_set(id: i64, text: String) -> Result<(), String> {
    with_history(|history| history.set_text(id, &text))
}

/// Copy an item, and paste it into the window the user came from.
#[tauri::command(async)]
pub fn clipboard_use(
    window: WebviewWindow,
    id: i64,
    as_file: bool,
    paste: bool,
) -> Result<(), String> {
    put(with_history(|history| history.content(id))?, as_file)?;
    window.hide().map_err(|error| error.to_string())?;
    if !paste {
        return Ok(());
    }
    wait_for_keys_up();
    front::activate(HWND(selection::target() as *mut c_void));
    std::thread::sleep(Duration::from_millis(120));
    action::send_keys("ctrl+v")
}

#[tauri::command(async)]
pub fn clipboard_pin(id: i64, pinned: bool) -> Result<(), String> {
    with_history(|history| history.pin(id, pinned))
}

#[tauri::command(async)]
pub fn clipboard_remove(id: i64) -> Result<(), String> {
    with_history(|history| history.take_out(id))
}

/// Undo the last `clipboard_remove`. `None` when there is nothing to undo.
#[tauri::command(async)]
pub fn clipboard_restore() -> Result<Option<(i64, String)>, String> {
    with_history(History::restore)
}

#[tauri::command(async)]
pub fn clipboard_clear() -> Result<(), String> {
    with_history(History::clear)
}

#[tauri::command]
pub fn clipboard_hide(window: WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|error| error.to_string())
}

/// Ask where to save a PNG file. `None` when the user cancels.
fn ask_save_path(owner: HWND, name: &str) -> windows::core::Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("PNG"),
            pszSpec: w!("*.png"),
        }])?;
        dialog.SetDefaultExtension(w!("png"))?;
        dialog.SetFileName(&HSTRING::from(name))?;
        if dialog.Show(Some(owner)).is_err() {
            return Ok(None);
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let chosen = path.to_string();
        CoTaskMemFree(Some(path.0 as *const c_void));
        Ok(Some(PathBuf::from(chosen?)))
    }
}

/// Save an image under a name the user picks. Returns whether it was saved.
#[tauri::command]
pub async fn clipboard_save(window: WebviewWindow, id: i64) -> Result<bool, String> {
    let Content::Image(file) = with_history(|history| history.content(id))? else {
        return Err("not an image".into());
    };
    let owner = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // The dialog needs a thread of its own that is a COM apartment.
    let (send, answer) = tokio::sync::oneshot::channel();
    IN_DIALOG.store(true, Relaxed);
    std::thread::spawn(move || unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let path = ask_save_path(HWND(owner as *mut c_void), &name);
        if started.is_ok() {
            CoUninitialize();
        }
        let _ = send.send(path.map_err(|error| error.to_string()));
    });
    let path = answer.await.map_err(|error| error.to_string());
    IN_DIALOG.store(false, Relaxed);
    let Some(path) = path?? else {
        return Ok(false);
    };
    std::fs::copy(file, path)
        .map(|_| true)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arboard::SetExtWindows;
    use image::Rgba;

    /// Uses the real clipboard, so it only runs on request, in a session
    /// whose clipboard is nobody's: `cargo test -- --ignored clipboard`.
    #[test]
    #[ignore]
    fn records_and_restores_through_the_real_clipboard() {
        let dir = std::env::temp_dir().join(format!("knackpad-clipboard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let history = History::open(&dir).unwrap();
        let record = || {
            let contents = read().unwrap();
            let any = !contents.is_empty();
            record(&history, contents).unwrap();
            any
        };
        let count = || history.list("", "", None).unwrap().len();
        let latest = || history.list("", "", None).unwrap().remove(0);
        let image = RgbaImage::from_fn(40, 20, |x, y| Rgba([x as u8 * 5, y as u8 * 9, 77, 255]));

        put(Content::Text("你好 clipboard".into()), false).unwrap();
        assert!(record());
        assert_eq!(latest().excerpt, "你好 clipboard");
        put(Content::Text(" \n".into()), false).unwrap();
        assert!(!record());

        Clipboard::new()
            .unwrap()
            .set()
            .exclude_from_monitoring()
            .text("secret")
            .unwrap();
        assert!(!record());
        Clipboard::new()
            .unwrap()
            .set()
            .exclude_from_history()
            .text("secret")
            .unwrap();
        assert!(!record());
        assert_eq!(count(), 1);

        // An image file copied in File Explorer becomes an image.
        let file = dir.join("photo.BMP");
        image.save(&file).unwrap();
        put(Content::Image(file), true).unwrap();
        assert!(record());
        assert_eq!(
            (latest().kind, latest().width, count()),
            (Kind::Image, 40, 2)
        );

        // Using it again, either way, adds nothing new.
        for as_file in [false, true] {
            put(history.content(latest().id).unwrap(), as_file).unwrap();
            assert!(record());
            assert_eq!((latest().kind, count()), (Kind::Image, 2));
            // Nothing of what was copied before is left to be pasted instead.
            assert!(Clipboard::new().unwrap().get_text().is_err());
        }
        put(history.content(latest().id).unwrap(), false).unwrap();
        let back = Clipboard::new().unwrap().get_image().unwrap();
        assert_eq!(back.bytes.as_ref(), image.as_raw().as_slice());
    }

    /// As above, for the whole way from a change of the clipboard to the
    /// store. Run with `--test-threads=1`.
    #[test]
    #[ignore]
    fn listener_records_changes_of_the_real_clipboard() {
        let dir = std::env::temp_dir().join(format!("knackpad-listener-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("knackpad")).unwrap();
        let settings = "trigger = \"f24\"\ncolumns = 1\nrows = 1\n[clipboard]\ntrigger = \"f23\"\n";
        std::fs::write(dir.join("knackpad").join("config.toml"), settings).unwrap();
        unsafe {
            std::env::set_var("APPDATA", &dir);
            std::env::set_var("LOCALAPPDATA", &dir);
        }
        config::reload();
        std::thread::spawn(listen);
        std::thread::sleep(Duration::from_millis(500));

        // The store is slow to answer while the clipboard already changes.
        let busy = HISTORY.lock().unwrap();
        put(Content::Text("heard".into()), false).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let guard = pause();
        put(Content::Text("not for the user".into()), false).unwrap();
        drop(busy);
        std::thread::sleep(Duration::from_millis(1500));
        drop(guard);
        let items = with_history(|history| history.list("", "", None)).unwrap();
        let excerpts: Vec<&str> = items.iter().map(|item| item.excerpt.as_str()).collect();
        assert_eq!(excerpts, ["heard"]);
    }
}
