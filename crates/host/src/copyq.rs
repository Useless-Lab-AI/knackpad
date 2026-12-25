//! Imports tabs and items from CopyQ through its own command line, which only
//! reads. CopyQ must be running.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Deserialize;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::history::{History, Imported};

/// Runs inside CopyQ, below a line that sets `foldersOnly`. Prints every tab with its items, first one on top.
const SCRIPT: &str = r#"
var clipboardTab = str(config("clipboard_tab"));
var out = [];
var names = tab();
for (var i in names) {
  if (foldersOnly && names[i] === clipboardTab)
    continue;
  tab(names[i]);
  var items = [];
  for (var row = 0; row < size(); ++row) {
    var formats = str(read("?", row)).split("\n");
    var has = function (format) { return formats.indexOf(format) >= 0; };
    var utf8 = "text/plain;charset=utf-8";
    if (has(utf8) || has("text/plain"))
      items.push({ text: str(read(has(utf8) ? utf8 : "text/plain", row)) });
    else if (has("image/png"))
      items.push({ png: str(toBase64(read("image/png", row))) });
    else
      items.push({});
  }
  out.push({ name: names[i], history: names[i] === clipboardTab, items: items });
}
print(JSON.stringify(out));
"#;

#[derive(Deserialize)]
struct Tab {
    name: String,
    /// The tab that records the clipboard.
    history: bool,
    items: Vec<TabItem>,
}

#[derive(Deserialize)]
struct TabItem {
    text: Option<String>,
    png: Option<String>,
}

/// `&` marks the shortcut letter in a tab name: `Work&shop`, `剪贴板(&C)`.
fn plain_name(name: &str) -> String {
    let name = match name.find("(&") {
        Some(at) if name[at..].ends_with(')') && name[at..].chars().count() == 4 => &name[..at],
        _ => name,
    };
    name.replace('&', "")
}

fn store(tabs: Vec<Tab>, history: &History) -> Result<String, String> {
    let (mut folders, mut added, mut known, mut skipped) = (0, 0, 0, 0);
    for tab in tabs {
        let folder = if tab.history {
            String::new()
        } else {
            folders += 1;
            history.add_folder(&plain_name(&tab.name))?
        };
        let total = tab.items.len();
        let contents: Vec<Imported> = tab
            .items
            .into_iter()
            .filter_map(|item| match (item.text, item.png) {
                (Some(text), _) if !text.trim().is_empty() => Some(Imported::Text(text)),
                (_, Some(png)) => {
                    let bytes = BASE64_STANDARD.decode(png).ok()?;
                    Some(Imported::Image(
                        image::load_from_memory(&bytes).ok()?.to_rgba8(),
                    ))
                }
                _ => None,
            })
            .collect();
        skipped += total - contents.len();
        let usable = contents.len();
        let new = history.import(&folder, contents)?;
        added += new;
        known += usable - new;
    }
    Ok(format!(
        "folders: {folders}, added: {added}, already there: {known}, skipped: {skipped}"
    ))
}

/// Import from the CopyQ installed as `exe`; `folders_only` does not even read
/// its clipboard history.
pub fn import(exe: &str, folders_only: bool, history: &History) -> Result<String, String> {
    let text = |error: std::io::Error| format!("{exe}: {error}");
    let mut copyq = Command::new(exe)
        .args(["eval", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(text)?;
    let script = format!("var foldersOnly = {folders_only};\n{SCRIPT}");
    copyq
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .map_err(text)?;
    let output = copyq.wait_with_output().map_err(text)?;
    let tabs = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("CopyQ gave no usable answer; is it running? ({error})"))?;
    store(tabs, history)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_become_folders_and_the_clipboard_tab_the_history() {
        assert_eq!(plain_name("剪贴板(&C)"), "剪贴板");
        assert_eq!(plain_name("Work&shop/a (b)"), "Workshop/a (b)");

        let dir = std::env::temp_dir().join(format!("knackpad-copyq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let history = History::open(&dir).unwrap();
        let tabs = r#"[
            {"name": "剪贴板(&C)", "history": true, "items": [{"text": "a"}, {}, {"text": "b"}]},
            {"name": "AI/prompt", "history": false, "items": [{"text": "a"}]},
            {"name": "AI", "history": false, "items": []}
        ]"#;
        let run = || store(serde_json::from_str(tabs).unwrap(), &history).unwrap();
        assert_eq!(run(), "folders: 2, added: 3, already there: 0, skipped: 1");
        assert_eq!(run(), "folders: 2, added: 0, already there: 3, skipped: 1");
        assert_eq!(history.folders().unwrap(), ["AI", "AI/prompt"]);
        assert_eq!(history.list("", "", None).unwrap()[0].excerpt, "a");
    }
}
