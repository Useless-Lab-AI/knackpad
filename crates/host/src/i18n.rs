//! The languages of the user interface. All texts are in `locales/*.json`; the
//! pages get those of the current language as a script (see `script`).

use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use serde_json::{Map, Value};
use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows::core::PWSTR;

/// Code (also the name of the file), own name and texts.
const LANGUAGES: [(&str, &str, &str); 4] = [
    ("en", "English", include_str!("../locales/en.json")),
    ("zh-CN", "简体中文", include_str!("../locales/zh-CN.json")),
    ("zh-TW", "繁體中文", include_str!("../locales/zh-TW.json")),
    ("ja", "日本語", include_str!("../locales/ja.json")),
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static ON_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Codes and names of all languages.
pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    LANGUAGES.iter().map(|(code, name, _)| (*code, *name))
}

fn messages(language: usize) -> &'static Map<String, Value> {
    static ALL: OnceLock<Vec<Map<String, Value>>> = OnceLock::new();
    &ALL.get_or_init(|| {
        LANGUAGES
            .iter()
            .map(|(code, _, texts)| serde_json::from_str(texts).expect(code))
            .collect()
    })[language]
}

/// The language that suits a Windows language name such as `zh-Hant-HK`.
fn matching(name: &str) -> usize {
    let name = name.to_lowercase();
    let code = match name.split('-').next().unwrap_or_default() {
        "zh" if ["hant", "tw", "hk", "mo"]
            .iter()
            .any(|part| name.split('-').any(|p| p == *part)) =>
        {
            "zh-TW"
        }
        "zh" => "zh-CN",
        "ja" => "ja",
        _ => "en",
    };
    languages()
        .position(|(known, _)| known == code)
        .unwrap_or(0)
}

/// The display language of Windows.
fn system() -> usize {
    let (mut count, mut length) = (0, 0);
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length).is_err() {
            return 0;
        }
        let mut names = vec![0u16; length as usize];
        let buffer = Some(PWSTR(names.as_mut_ptr()));
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buffer, &mut length).is_err()
        {
            return 0;
        }
        // Null-terminated names, the preferred one first.
        let end = names.iter().position(|unit| *unit == 0).unwrap_or(0);
        matching(&String::from_utf16_lossy(&names[..end]))
    }
}

/// Use the language with this code, or that of Windows.
pub fn set(code: Option<&str>) {
    let language = code
        .and_then(|code| languages().position(|(known, _)| known == code))
        .unwrap_or_else(system);
    if CURRENT.swap(language, Relaxed) != language
        && let Some(changed) = ON_CHANGE.get()
    {
        changed();
    }
}

/// `changed` is called whenever another language is used from now on.
pub fn on_change(changed: impl Fn() + Send + Sync + 'static) {
    let _ = ON_CHANGE.set(Box::new(changed));
}

pub fn t(key: &str) -> String {
    messages(CURRENT.load(Relaxed))
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(key)
        .to_string()
}

/// A text in which `{name}` stands for a value.
pub fn tf(key: &str, values: &[(&str, &dyn Display)]) -> String {
    values.iter().fold(t(key), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), &value.to_string())
    })
}

/// Put the texts of the current language in place of the English ones that a
/// config file contains.
pub fn localise_config(config: &str) -> String {
    localise_config_to(LANGUAGES[CURRENT.load(Relaxed)].0, config)
}

pub fn localise_config_to(code: &str, config: &str) -> String {
    let local = messages(
        languages()
            .position(|(known, _)| known == code)
            .unwrap_or(0),
    );
    messages(0)
        .iter()
        .filter(|(key, _)| key.starts_with("config."))
        .fold(config.to_string(), |config, (key, english)| {
            let (english, local) = (english.as_str().unwrap(), local[key].as_str().unwrap());
            // A whole string, or a line of a longer one.
            let quoted = format!("\"{english}\"");
            if config.contains(&quoted) {
                config.replace(&quoted, &format!("\"{local}\""))
            } else {
                config.replace(english, local)
            }
        })
}

/// Defines the texts for `ui/shared/i18n.js`.
pub fn script() -> String {
    let language = CURRENT.load(Relaxed);
    let texts = serde_json::json!({
        "language": LANGUAGES[language].0,
        "messages": messages(language),
    });
    format!("window.KNACKPAD_I18N = {texts};")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_languages_are_matched() {
        for (name, code) in [
            ("zh-CN", "zh-CN"),
            ("zh-Hans-SG", "zh-CN"),
            ("zh-Hant-HK", "zh-TW"),
            ("zh-TW", "zh-TW"),
            ("ja-JP", "ja"),
            ("en-GB", "en"),
            ("fr-FR", "en"),
        ] {
            assert_eq!(LANGUAGES[matching(name)].0, code, "{name}");
        }
    }

    #[test]
    fn all_languages_have_the_same_texts_with_the_same_values() {
        let values = |text: &Value| {
            let text = text.to_string();
            let mut names: Vec<String> = text
                .split('{')
                .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_string()))
                .filter(|name| name.chars().all(char::is_alphanumeric))
                .collect();
            names.sort();
            names.dedup();
            names
        };
        for (index, (code, ..)) in LANGUAGES.iter().enumerate() {
            let texts = messages(index);
            assert!(texts.keys().eq(messages(0).keys()), "{code}");
            for (key, english) in messages(0) {
                assert_eq!(values(&texts[key]), values(english), "{code} {key}");
            }
        }
    }

    #[test]
    fn every_text_the_code_asks_for_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        let mut folders = vec![root.join("src"), root.join("ui")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if !path.ends_with("i18n.rs") && !path.to_string_lossy().contains("vendor") {
                    files.push(path);
                }
            }
        }
        let mut found = 0;
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for start in [
                "t(\"",
                "tf(\"",
                "data-i18n=\"",
                "data-i18n-title=\"",
                "data-i18n-placeholder=\"",
                "data-i18n-aria-label=\"",
            ] {
                for (at, _) in text.match_indices(start) {
                    // Part of a longer name, such as `invoke("…")`.
                    let before = text[..at].chars().next_back().unwrap_or(' ');
                    if before.is_alphanumeric() || before == '_' || before == '.' {
                        continue;
                    }
                    let key = text[at + start.len()..].split('"').next().unwrap();
                    assert!(messages(0).contains_key(key), "{}: {key}", file.display());
                    found += 1;
                }
            }
        }
        assert!(found > 100, "{found}");
    }
}
