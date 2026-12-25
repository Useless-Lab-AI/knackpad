//! AI cells: a prompt template is filled from what the user has selected and
//! the model's reply streams into a window. Also the AI settings window.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::WindowEvent;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

use crate::config::{self, Output};
use crate::i18n::{t, tf};
use crate::llm::{self, Provider, Request, Usage};
use crate::{action, front, secrets, selection};

struct Session {
    title: String,
    request: Request,
    provider: String,
    output: Output,
    /// The window the panel was summoned over; `replace` pastes into it.
    target: isize,
}

/// Open reply windows, keyed by window label.
#[derive(Default)]
pub struct Sessions {
    sessions: Mutex<HashMap<String, Session>>,
    tasks: Mutex<HashMap<String, JoinHandle<()>>>,
}

impl Sessions {
    fn stop(&self, label: &str) {
        if let Some(task) = self.tasks.lock().unwrap().remove(label) {
            task.abort();
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Text { text: String },
    Done { usage: Usage },
    Error { message: String },
}

const PLACEHOLDERS: [&str; 3] = ["{selection}", "{clipboard}", "{files}"];

/// Replace the placeholders of a prompt template in a single pass, so text
/// that is inserted is never itself scanned for placeholders. `value` is only
/// asked for the placeholders the template uses.
fn fill(
    template: &str,
    value: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut filled = String::new();
    let mut rest = template;
    loop {
        let next = PLACEHOLDERS
            .iter()
            .filter_map(|name| rest.find(name).map(|at| (at, *name)))
            .min();
        let Some((at, name)) = next else {
            filled.push_str(rest);
            return Ok(filled);
        };
        filled.push_str(&rest[..at]);
        filled.push_str(&value(name)?);
        rest = &rest[at + name.len()..];
    }
}

fn clipboard() -> Result<arboard::Clipboard, String> {
    arboard::Clipboard::new().map_err(|error| error.to_string())
}

/// The text selected in the foreground window, read by copying it. Text that
/// was on the clipboard before is put back.
fn selected_text() -> Result<String, String> {
    let _pause = crate::clipboard::pause();
    let mut clipboard = clipboard()?;
    let before = clipboard.get_text().ok();
    let sequence = unsafe { GetClipboardSequenceNumber() };
    action::send_keys("ctrl+c")?;
    let deadline = Instant::now() + Duration::from_millis(600);
    while unsafe { GetClipboardSequenceNumber() } == sequence {
        if Instant::now() > deadline {
            return Err(t("ai.noSelection"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let text = clipboard.get_text().map_err(|_| t("ai.selectionNotText"))?;
    if let Some(before) = before {
        let _ = clipboard.set_text(before);
    }
    Ok(text)
}

/// Run a prompt cell: fill its template and open a window that streams the
/// reply. Must be called while the user's window is still in the foreground.
pub fn open(
    app: &AppHandle,
    title: &str,
    prompt: &str,
    system: Option<String>,
    provider: Option<String>,
    output: Output,
) -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);

    let llm = config::get().llm.ok_or_else(|| t("ai.noSection"))?;
    let provider = provider.unwrap_or(llm.default.clone());
    if !llm.providers.contains_key(&provider) {
        return Err(tf("ai.noProvider", &[("name", &provider)]));
    }
    let prompt = fill(prompt, &mut |name| match name {
        "{selection}" => selected_text(),
        "{clipboard}" => clipboard()?
            .get_text()
            .map_err(|_| t("ai.clipboardNotText")),
        _ => Ok(selection::capture()
            .selected
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n")),
    })?;

    let label = format!("ai-{}", NEXT.fetch_add(1, Relaxed));
    let session = Session {
        title: title.to_string(),
        request: Request { system, prompt },
        provider,
        output,
        target: selection::target(),
    };
    app.state::<Sessions>()
        .sessions
        .lock()
        .unwrap()
        .insert(label.clone(), session);

    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("ai/index.html".into()))
        .title(title)
        .inner_size(640.0, 520.0)
        .min_inner_size(420.0, 300.0)
        .center()
        .build()
        .map_err(|error| error.to_string())?;
    let app = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            let sessions = app.state::<Sessions>();
            sessions.stop(&label);
            sessions.sessions.lock().unwrap().remove(&label);
        }
    });
    front::bring(&window)
}

pub fn open_settings(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("settings") {
        return window.set_focus().map_err(|error| error.to_string());
    }
    let window = WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("settings/index.html".into()),
    )
    .title(t("settings.title"))
    .inner_size(720.0, 480.0)
    .min_inner_size(600.0, 420.0)
    .center()
    .build()
    .map_err(|error| error.to_string())?;
    front::bring(&window)
}

fn provider(name: &str) -> Result<Provider, String> {
    config::get()
        .llm
        .and_then(|llm| llm.providers.get(name).cloned())
        .ok_or_else(|| tf("ai.noProvider", &[("name", &name)]))
}

#[derive(Serialize)]
pub struct SessionView {
    title: String,
    output: Output,
    provider: String,
    model: String,
}

#[tauri::command]
pub fn ai_session(window: WebviewWindow, sessions: State<Sessions>) -> Result<SessionView, String> {
    let sessions = sessions.sessions.lock().unwrap();
    let session = sessions
        .get(window.label())
        .ok_or_else(|| t("ai.noSession"))?;
    Ok(SessionView {
        title: session.title.clone(),
        output: session.output,
        provider: session.provider.clone(),
        model: provider(&session.provider)?.model,
    })
}

/// Start (or restart) streaming the reply; progress arrives as `ai-event`.
#[tauri::command]
pub fn ai_start(window: WebviewWindow, sessions: State<Sessions>) -> Result<(), String> {
    let label = window.label().to_string();
    let (request, name) = {
        let sessions = sessions.sessions.lock().unwrap();
        let session = sessions.get(&label).ok_or_else(|| t("ai.noSession"))?;
        (session.request.clone(), session.provider.clone())
    };
    let provider = provider(&name)?;
    let key = secrets::get(&name);

    sessions.stop(&label);
    let target = label.clone();
    let task = tauri::async_runtime::spawn(async move {
        let emit = |event: Event| {
            let _ = window.emit_to(target.as_str(), "ai-event", event);
        };
        let result = llm::stream(&provider, key, request, &mut |text| {
            emit(Event::Text {
                text: text.to_string(),
            });
        })
        .await;
        emit(match result {
            Ok(usage) => Event::Done { usage },
            Err(message) => Event::Error { message },
        });
    });
    sessions.tasks.lock().unwrap().insert(label, task);
    Ok(())
}

#[tauri::command]
pub fn ai_stop(window: WebviewWindow, sessions: State<Sessions>) {
    sessions.stop(window.label());
}

#[tauri::command]
pub fn ai_copy(text: String) -> Result<(), String> {
    clipboard()?
        .set_text(text)
        .map_err(|error| error.to_string())
}

/// Close the reply window and paste the text over the selection in the
/// window the panel was summoned from.
#[tauri::command]
pub fn ai_replace(
    window: WebviewWindow,
    sessions: State<Sessions>,
    text: String,
) -> Result<(), String> {
    let target = sessions
        .sessions
        .lock()
        .unwrap()
        .get(window.label())
        .map(|session| session.target)
        .ok_or_else(|| t("ai.noSession"))?;
    clipboard()?
        .set_text(text)
        .map_err(|error| error.to_string())?;
    window.close().map_err(|error| error.to_string())?;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        unsafe {
            let _ = SetForegroundWindow(HWND(target as *mut c_void));
        }
        std::thread::sleep(Duration::from_millis(150));
        let _ = action::send_keys("ctrl+v");
    });
    Ok(())
}

#[derive(Serialize)]
pub struct ProviderView {
    name: String,
    #[serde(flatten)]
    provider: Provider,
    has_key: bool,
    is_default: bool,
}

#[tauri::command]
pub fn llm_providers() -> Result<Vec<ProviderView>, String> {
    config::reload();
    if let Some(error) = config::error() {
        return Err(format!("config.toml: {error}"));
    }
    let Some(llm) = config::get().llm else {
        return Ok(Vec::new());
    };
    Ok(llm
        .providers
        .into_iter()
        .map(|(name, provider)| ProviderView {
            has_key: secrets::get(&name).is_some(),
            is_default: name == llm.default,
            name,
            provider,
        })
        .collect())
}

/// Add a provider or change an existing one. `key` replaces the stored API
/// key; an empty one removes it.
#[tauri::command]
pub fn llm_save(
    name: String,
    provider: Provider,
    key: Option<String>,
    create: bool,
) -> Result<(), String> {
    if create && self::provider(&name).is_ok() {
        return Err(tf("settings.exists", &[("name", &name)]));
    }
    config::edit(|document| llm::put_provider(document, &name, &provider))?;
    key.map_or(Ok(()), |key| secrets::set(&name, key.trim()))
}

#[tauri::command]
pub fn llm_set_default(name: String) -> Result<(), String> {
    config::edit(|document| llm::set_default(document, &name))
}

/// Remove a provider and its API key, unless a cell asks for it by name.
#[tauri::command]
pub fn llm_delete(name: String) -> Result<(), String> {
    config::reload();
    let config = config::get();
    let cells = config.cells_using(&name);
    if !cells.is_empty() {
        return Err(tf(
            "settings.inUse",
            &[("cells", &cells.join(&t("join.parts")))],
        ));
    }
    config::edit(|document| llm::remove_provider(document, &name))?;
    secrets::set(&name, "")
}

/// Send a tiny request to check a provider's address, key and model before
/// it is saved. Without `key` the stored one is used.
#[tauri::command]
pub async fn llm_test(
    name: String,
    provider: Provider,
    key: Option<String>,
) -> Result<String, String> {
    let key = key
        .map(|key| key.trim().to_string())
        .or_else(|| secrets::get(&name));
    let request = Request {
        system: None,
        prompt: "Reply with the single word: OK".into(),
    };
    let mut reply = String::new();
    llm::stream(&provider, key, request, &mut |text| reply.push_str(text)).await?;
    Ok(reply.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_substitutes_once_and_only_asks_for_what_is_used() {
        let mut asked = Vec::new();
        let filled = fill(
            "Compare {selection} / {selection} [{clipboard}]",
            &mut |name| {
                asked.push(name.to_string());
                // Inserted text that looks like a placeholder must stay as it is.
                Ok(if name == "{selection}" {
                    "a {files} b".into()
                } else {
                    "clip".into()
                })
            },
        )
        .unwrap();
        assert_eq!(filled, "Compare a {files} b / a {files} b [clip]");
        assert_eq!(asked, ["{selection}", "{selection}", "{clipboard}"]);
    }

    #[test]
    fn fill_passes_on_a_failed_placeholder() {
        assert_eq!(
            fill("no placeholders", &mut |_| Err("unused".into())).unwrap(),
            "no placeholders"
        );
        assert_eq!(
            fill("x {selection}", &mut |_| Err("nothing".into())).unwrap_err(),
            "nothing"
        );
    }
}
