#![windows_subsystem = "windows"]

mod action;
mod ai;
mod clipboard;
mod config;
mod copyq;
mod front;
mod history;
mod hook;
mod i18n;
mod llm;
mod panel;
mod plugins;
mod secrets;
mod selection;

use serde::Serialize;
use tauri::Manager;
use tauri::Wry;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
use windows::core::{HSTRING, w};

use i18n::t;

const TRAY: &str = "main";
/// Menu ids of languages are this and the code.
const LANGUAGE: &str = "language:";

#[derive(Serialize)]
struct CellView {
    label: String,
    icon: Option<String>,
}

/// The cells of the foreground program.
#[derive(Serialize)]
struct AppView {
    name: String,
    rows: usize,
    cells: Vec<CellView>,
}

#[derive(Serialize)]
struct PanelView {
    columns: usize,
    rows: usize,
    cells: Vec<CellView>,
    app: Option<AppView>,
    error: Option<String>,
    visible: bool,
}

fn cell_views(cells: &[config::Cell], limit: usize) -> Vec<CellView> {
    cells
        .iter()
        .take(limit)
        .map(|cell| CellView {
            label: cell.label.clone(),
            icon: cell.icon.clone(),
        })
        .collect()
}

#[tauri::command]
fn panel_view() -> PanelView {
    let config = config::get();
    let exe = selection::app();
    PanelView {
        columns: config.columns,
        rows: config.rows,
        cells: cell_views(&config.cells, config.columns * config.rows),
        app: config.app_cells(exe.as_deref()).map(|app| AppView {
            name: app.name.clone().or(exe.clone()).unwrap_or_default(),
            rows: config.app_rows(app),
            cells: cell_views(&app.cells, usize::MAX),
        }),
        error: config::error(),
        visible: panel::is_visible(),
    }
}

/// Run a cell of the global grid, or of the foreground program's section.
#[tauri::command]
fn run_cell(app: tauri::AppHandle, index: usize, in_app: bool) {
    let config = config::get();
    let cells = if in_app {
        config
            .app_cells(selection::app().as_deref())
            .map_or(&[][..], |app| &app.cells)
    } else {
        &config.cells
    };
    let Some(cell) = cells.get(index).cloned() else {
        return;
    };
    panel::hide();
    std::thread::spawn(move || {
        // Let the panel fade out before input is sent to the target window.
        std::thread::sleep(std::time::Duration::from_millis(120));
        let result = match &cell.action {
            config::Action::Plugin { plugin } => plugins::open(&app, plugin, selection::capture()),
            config::Action::Prompt {
                prompt,
                system,
                output,
                llm,
            } => ai::open(
                &app,
                &cell.label,
                prompt,
                system.clone(),
                llm.clone(),
                *output,
            ),
            action => action::run(action),
        };
        if let Err(error) = result {
            show_error(&error);
        }
    });
}

#[tauri::command]
fn finish_hide() {
    panel::finish_hide();
}

fn show_error(message: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), w!("Knackpad"), MB_ICONERROR);
    }
}

fn tray_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<Wry>> {
    let item = |id: &str, key: &str| MenuItem::with_id(app, id, t(key), true, None::<&str>);
    let current = config::get().language;
    let languages = Submenu::new(app, t("tray.language"), true)?;
    let add = |code: &str, name: &str| {
        let id = format!("{LANGUAGE}{code}");
        languages.append(&CheckMenuItem::with_id(
            app,
            id,
            name,
            true,
            code == current,
            None::<&str>,
        )?)
    };
    add("auto", &t("tray.auto"))?;
    for (code, name) in i18n::languages() {
        add(code, name)?;
    }
    Menu::with_items(
        app,
        &[
            &item("open-config", "tray.config")?,
            &item("ai-settings", "tray.ai")?,
            &languages,
            &item("quit", "tray.quit")?,
        ],
    )
}

fn refresh_tray(app: &tauri::AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY), tray_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let menu = tray_menu(app.handle())?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip("Knackpad")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open-config" => {
                if let Err(error) = action::open(&config::path().to_string_lossy()) {
                    show_error(&error);
                }
            }
            "ai-settings" => {
                if let Err(error) = ai::open_settings(app) {
                    show_error(&error);
                }
            }
            "quit" => app.exit(0),
            id => {
                let Some(code) = id.strip_prefix(LANGUAGE) else {
                    return;
                };
                let changed = config::edit(|document| {
                    document["language"] = toml_edit::value(code);
                    Ok(())
                });
                if let Err(error) = changed {
                    show_error(&error);
                }
                // Also when nothing changed: a click has moved the check mark.
                refresh_tray(app);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn main() {
    // `knackpad --import-copyq <copyq.exe> [--folders-only]` imports and exits;
    // it may run beside the normal instance.
    let mut args = std::env::args()
        .skip_while(|arg| arg != "--import-copyq")
        .skip(1);
    if let Some(exe) = args.next() {
        let folders_only = args.next().is_some_and(|arg| arg == "--folders-only");
        match clipboard::with_history(|history| copyq::import(&exe, folders_only, history)) {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }

    // A second instance would install a second set of hooks.
    let _instance = unsafe { CreateMutexW(None, true, w!("Knackpad.SingleInstance")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    config::reload();
    tauri::Builder::default()
        // Otherwise the event loop registers for raw input, and Windows no longer
        // calls our hooks while one of our own windows has the focus.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .manage(plugins::Inputs::default())
        .manage(plugins::dedupe::Scans::default())
        .manage(ai::Sessions::default())
        .register_asynchronous_uri_scheme_protocol("clip", |context, request, responder| {
            let (label, path) = (
                context.webview_label().to_string(),
                request.uri().path().to_string(),
            );
            std::thread::spawn(move || responder.respond(clipboard::serve(&label, &path)));
        })
        // The texts of the current language, for pages to load as a script.
        .register_uri_scheme_protocol("i18n", |_, _| {
            tauri::http::Response::builder()
                .header("Content-Type", "text/javascript; charset=utf-8")
                .header("Cache-Control", "no-store")
                .body(i18n::script().into_bytes())
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            panel_view,
            run_cell,
            finish_hide,
            plugins::rename::rename_items,
            plugins::rename::rename_plan,
            plugins::rename::rename_apply,
            plugins::rename::rename_can_undo,
            plugins::rename::rename_undo,
            plugins::dedupe::dedupe_roots,
            plugins::dedupe::dedupe_scan,
            plugins::dedupe::dedupe_trash,
            plugins::dedupe::dedupe_reveal,
            plugins::flatten::flatten_preview,
            plugins::flatten::flatten_apply,
            plugins::flatten::flatten_can_undo,
            plugins::flatten::flatten_undo,
            clipboard::clipboard_list,
            clipboard::clipboard_text,
            clipboard::clipboard_text_new,
            clipboard::clipboard_text_set,
            clipboard::clipboard_restore,
            clipboard::clipboard_folders,
            clipboard::clipboard_folder_add,
            clipboard::clipboard_folder_rename,
            clipboard::clipboard_folder_move,
            clipboard::clipboard_folder_remove,
            clipboard::clipboard_file_into,
            clipboard::clipboard_move,
            clipboard::clipboard_use,
            clipboard::clipboard_pin,
            clipboard::clipboard_remove,
            clipboard::clipboard_clear,
            clipboard::clipboard_hide,
            clipboard::clipboard_save,
            ai::ai_session,
            ai::ai_start,
            ai::ai_stop,
            ai::ai_copy,
            ai::ai_replace,
            ai::llm_providers,
            ai::llm_save,
            ai::llm_set_default,
            ai::llm_delete,
            ai::llm_test,
        ])
        .setup(|app| {
            let window = app
                .get_webview_window("panel")
                .ok_or("panel window missing")?;
            panel::attach(&window)?;
            // Setup runs on the main thread, whose event loop services the hooks.
            hook::install()?;
            build_tray(app)?;
            let handle = app.handle().clone();
            i18n::on_change(move || {
                // May be called from a hook, which must not wait.
                let app = handle.clone();
                std::thread::spawn(move || {
                    refresh_tray(&app);
                    clipboard::language_changed(&app);
                });
            });
            clipboard::start(app.handle());
            // `knackpad --plugin <id> [paths...]` opens a plugin directly.
            let mut args = std::env::args().skip_while(|arg| arg != "--plugin").skip(1);
            if let Some(id) = args.next() {
                let selection = selection::Selection {
                    selected: args.map(Into::into).collect(),
                    folder: None,
                };
                plugins::open(app.handle(), &id, selection)?;
            }
            // `knackpad --prompt <text>` asks the default model directly, and
            // `knackpad --settings` opens the AI settings.
            let mut args = std::env::args().skip_while(|arg| arg != "--prompt").skip(1);
            if let Some(prompt) = args.next() {
                ai::open(
                    app.handle(),
                    "Knackpad",
                    &prompt,
                    None,
                    None,
                    config::Output::Window,
                )?;
            }
            if std::env::args().any(|arg| arg == "--settings") {
                ai::open_settings(app.handle())?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to start Knackpad");
}
