//! Built-in tools that open in their own window and work on a set of files.
//!
//! A plugin is a Rust module with Tauri commands (registered in `main.rs`),
//! a page under `ui/plugins/<id>/`, texts named `<id>.…` in `locales/`, and an
//! entry in `PLUGINS`.

pub mod dedupe;
pub mod flatten;
pub mod rename;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::clipboard;
use crate::front;
use crate::i18n::t;
use crate::selection::Selection;

struct Plugin {
    id: &'static str,
    size: (f64, f64),
}

const PLUGINS: &[Plugin] = &[
    Plugin {
        id: "rename",
        size: (920.0, 620.0),
    },
    Plugin {
        id: "dedupe",
        size: (920.0, 660.0),
    },
    Plugin {
        id: "flatten",
        size: (760.0, 560.0),
    },
];

/// The files each open plugin window works on, keyed by window label.
#[derive(Default)]
pub struct Inputs(Mutex<HashMap<String, Vec<PathBuf>>>);

impl Inputs {
    pub fn get(&self, label: &str) -> Vec<PathBuf> {
        self.0
            .lock()
            .unwrap()
            .get(label)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set(&self, label: &str, paths: Vec<PathBuf>) {
        self.0.lock().unwrap().insert(label.to_string(), paths);
    }
}

pub fn open(app: &AppHandle, id: &str, selection: Selection) -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);

    // Has a single window that is kept ready.
    if id == "clipboard" {
        return clipboard::open(app);
    }
    let plugin = PLUGINS
        .iter()
        .find(|plugin| plugin.id == id)
        .ok_or(format!("unknown plugin: {id}"))?;
    // Duplicates are looked for in the selected items, or in the folder being
    // viewed when nothing is selected.
    let paths = match selection.folder {
        Some(folder) if id == "dedupe" && selection.selected.is_empty() => vec![folder],
        _ => selection.selected,
    };
    let label = format!("{id}-{}", NEXT.fetch_add(1, Relaxed));
    app.state::<Inputs>().set(&label, paths);

    let url = WebviewUrl::App(format!("plugins/{id}/index.html").into());
    let window = WebviewWindowBuilder::new(app, &label, url)
        .title(t(&format!("{id}.title")))
        .inner_size(plugin.size.0, plugin.size.1)
        .min_inner_size(640.0, 420.0)
        .center()
        .build()
        .map_err(|e| e.to_string())?;

    let app = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            app.state::<Inputs>().0.lock().unwrap().remove(&label);
            app.state::<dedupe::Scans>()
                .0
                .lock()
                .unwrap()
                .remove(&label);
        }
    });
    front::bring(&window)
}
