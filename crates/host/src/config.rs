use std::path::PathBuf;
use std::sync::RwLock;

use serde::Deserialize;
use toml_edit::{DocumentMut, TomlError};

use crate::i18n;

pub const CELL_W: f32 = 92.0;
pub const CELL_H: f32 = 64.0;
pub const GAP: f32 = 6.0;
pub const MARGIN: f32 = 10.0;
/// Height of the heading above the cells of the foreground program; keep
/// equal to `.section-head` in ui/style.css.
pub const SECTION_HEAD: f32 = 26.0;
/// Transparent border around the panel that holds its drop shadow; keep equal
/// to `--shadow` in ui/style.css.
pub const SHADOW: f32 = 28.0;

const EXAMPLE: &str = include_str!("../config.example.toml");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Input {
    Middle,
    X1,
    X2,
    /// A keyboard key, as a Windows virtual-key code.
    Key(u32),
}

/// What summons the panel: optional modifiers plus a mouse button or a key,
/// written like `middle`, `ctrl+middle` or `ctrl+alt+k`.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(try_from = "String")]
pub struct Trigger {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub input: Input,
}

impl TryFrom<String> for Trigger {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let lower = text.to_lowercase();
        let mut names: Vec<&str> = lower.split('+').map(str::trim).collect();
        let input = match names.pop().unwrap_or_default() {
            "middle" => Input::Middle,
            "x1" => Input::X1,
            "x2" => Input::X2,
            "space" => Input::Key(0x20),
            "`" => Input::Key(0xC0),
            name => Input::Key(key_code(name).ok_or(format!("unknown trigger: {text}"))?),
        };
        let mut trigger = Trigger {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            input,
        };
        for name in names {
            match name {
                "ctrl" => trigger.ctrl = true,
                "alt" => trigger.alt = true,
                "shift" => trigger.shift = true,
                "win" => trigger.win = true,
                _ => return Err(format!("unknown trigger modifier: {name}")),
            }
        }
        Ok(trigger)
    }
}

/// Virtual-key code of a letter, a digit or F1-F24.
fn key_code(name: &str) -> Option<u32> {
    if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&number).then(|| 0x70 + number - 1);
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u32),
        _ => None,
    }
}

/// What happens with the reply of a prompt cell once it is complete. The
/// reply is always shown in a window while it streams.
#[derive(Deserialize, serde::Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    /// Leave it in the window.
    #[default]
    Window,
    /// Also copy it to the clipboard.
    Copy,
    /// Paste it over the selection and close the window.
    Replace,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Action {
    Run {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Open {
        target: String,
    },
    Keys {
        keys: String,
    },
    Text {
        text: String,
    },
    /// Open a built-in plugin on the files selected in File Explorer.
    Plugin {
        plugin: String,
    },
    /// Ask a language model. The prompt may contain `{selection}`,
    /// `{clipboard}` and `{files}`.
    Prompt {
        prompt: String,
        system: Option<String>,
        #[serde(default)]
        output: Output,
        /// Name of the `[llm.providers]` entry to use instead of the default.
        llm: Option<String>,
    },
}

#[derive(Deserialize, Clone, Debug)]
pub struct Cell {
    pub label: String,
    /// An emoji or other short glyph shown above the label.
    pub icon: Option<String>,
    #[serde(flatten)]
    pub action: Action,
}

/// Cells that are only shown while one of the given programs is in the
/// foreground.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct AppCells {
    /// Exe names of the programs, compared without regard to case.
    pub exe: Vec<String>,
    /// Heading shown above the cells; defaults to the exe name.
    pub name: Option<String>,
    #[serde(default)]
    pub cells: Vec<Cell>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Code of the language of the user interface, or `auto`.
    #[serde(default = "auto")]
    pub language: String,
    pub trigger: Trigger,
    #[serde(default)]
    pub exclude: Vec<String>,
    pub columns: usize,
    pub rows: usize,
    #[serde(default)]
    pub cells: Vec<Cell>,
    #[serde(default)]
    pub apps: Vec<AppCells>,
    pub llm: Option<crate::llm::Llm>,
    /// The clipboard is only recorded when this section exists.
    pub clipboard: Option<Clipboard>,
}

#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(deny_unknown_fields)]
pub struct Clipboard {
    /// Key combination that shows the history.
    pub trigger: Trigger,
    #[serde(default = "default_max_items")]
    pub max_items: usize,
}

fn auto() -> String {
    "auto".into()
}

fn default_max_items() -> usize {
    500
}

impl Config {
    /// Labels of the cells that ask for a provider by name.
    pub fn cells_using(&self, provider: &str) -> Vec<&str> {
        self.cells
            .iter()
            .chain(self.apps.iter().flat_map(|app| &app.cells))
            .filter(|cell| {
                matches!(&cell.action, Action::Prompt { llm: Some(name), .. } if name == provider)
            })
            .map(|cell| cell.label.as_str())
            .collect()
    }

    /// The cells configured for a program, given its exe name.
    pub fn app_cells(&self, exe: Option<&str>) -> Option<&AppCells> {
        let exe = exe?;
        self.apps
            .iter()
            .find(|app| app.exe.iter().any(|name| name.eq_ignore_ascii_case(exe)))
    }

    /// Rows needed to show all cells of a program.
    pub fn app_rows(&self, app: &AppCells) -> usize {
        app.cells.len().div_ceil(self.columns).max(1)
    }

    /// Size of the visible panel in logical points, without the shadow border.
    /// `app` adds the section for the foreground program below the grid.
    pub fn panel_size(&self, app: Option<&AppCells>) -> (f32, f32) {
        let span = |n: usize, cell: f32| n as f32 * cell + (n as f32 - 1.0) * GAP;
        let app_height = app.map_or(0.0, |app| SECTION_HEAD + span(self.app_rows(app), CELL_H));
        (
            MARGIN * 2.0 + span(self.columns, CELL_W),
            MARGIN * 2.0 + span(self.rows, CELL_H) + app_height,
        )
    }
}

struct State {
    config: Config,
    error: Option<String>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);

pub fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA").expect("APPDATA is not set");
    PathBuf::from(base).join("knackpad").join("config.toml")
}

fn parse(text: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
    if config.columns == 0 || config.rows == 0 {
        return Err("columns and rows must be at least 1".into());
    }
    let language = config.language.as_str();
    if language != "auto" && !i18n::languages().any(|(code, _)| code == language) {
        return Err(format!("unknown language: {language}"));
    }
    if let Some(llm) = &config.llm {
        llm.validate()?;
    }
    if let Some(clipboard) = &config.clipboard {
        if !matches!(clipboard.trigger.input, Input::Key(_)) {
            return Err("clipboard.trigger must be a key".into());
        }
        if clipboard.trigger == config.trigger {
            return Err("clipboard.trigger is the same as trigger".into());
        }
    }
    Ok(config)
}

fn load() -> Result<Config, String> {
    let path = path();
    if !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        i18n::set(None);
        std::fs::write(&path, i18n::localise_config(EXAMPLE)).map_err(|e| e.to_string())?;
    }
    parse(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)
}

/// Change the config file in place, keeping the user's comments and layout.
/// Nothing is written unless the result is a valid config.
pub fn edit(change: impl FnOnce(&mut DocumentMut) -> Result<(), String>) -> Result<(), String> {
    let path = path();
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut document: DocumentMut = text.parse().map_err(|e: TomlError| e.to_string())?;
    change(&mut document)?;
    let text = document.to_string();
    parse(&text)?;
    // Written beside the file and swapped in, so it is never half-written.
    let new = path.with_extension("toml.new");
    std::fs::write(&new, text).map_err(|e| e.to_string())?;
    std::fs::rename(&new, &path).map_err(|e| e.to_string())?;
    reload();
    Ok(())
}

/// Re-read the config file. A broken file keeps the last good config and
/// records the error so the panel can show it.
pub fn reload() {
    let loaded = load();
    let mut state = STATE.write().unwrap();
    let previous = state.take().map(|s| s.config);
    *state = Some(match loaded {
        Ok(config) => State {
            config,
            error: None,
        },
        Err(error) => State {
            config: previous.unwrap_or_else(|| parse(EXAMPLE).expect("built-in example is valid")),
            error: Some(error),
        },
    });
    let language = state.as_ref().unwrap().config.language.clone();
    drop(state);
    i18n::set(Some(&language));
}

pub fn get() -> Config {
    STATE
        .read()
        .unwrap()
        .as_ref()
        .expect("config loaded")
        .config
        .clone()
}

pub fn error() -> Option<String> {
    STATE.read().unwrap().as_ref().and_then(|s| s.error.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let config = parse(EXAMPLE).unwrap();
        assert_eq!(config.trigger.input, Input::Middle);
        assert_eq!((config.columns, config.rows), (4, 3));
        assert_eq!(config.cells.len(), 7);
        let clipboard = config.clipboard.unwrap();
        assert_eq!(
            (clipboard.trigger.input, clipboard.max_items),
            (Input::Key('V' as u32), 500)
        );
        assert!(matches!(
            &config.cells[5].action,
            Action::Prompt {
                output: Output::Replace,
                llm: None,
                ..
            }
        ));
        let llm = config.llm.unwrap();
        assert_eq!(llm.default, "claude");
        assert_eq!(llm.providers["claude"].model, "claude-opus-5-6");
        assert_eq!(
            config.cells[2].action,
            Action::Keys {
                keys: "ctrl+a".into()
            }
        );
    }

    #[test]
    fn unknown_action_is_rejected() {
        let text = "trigger = \"middle\"\ncolumns = 1\nrows = 1\n[[cells]]\nlabel = \"x\"\naction = \"nope\"\n";
        assert!(parse(text).is_err());
    }

    #[test]
    fn trigger_accepts_modifiers_and_keys() {
        let parse = |text: &str| Trigger::try_from(text.to_string());
        let combo = parse("Ctrl + Alt+k").unwrap();
        assert!(combo.ctrl && combo.alt && !combo.shift && !combo.win);
        assert_eq!(combo.input, Input::Key('K' as u32));
        assert_eq!(parse("f8").unwrap().input, Input::Key(0x77));
        assert_eq!(parse("ctrl+`").unwrap().input, Input::Key(0xC0));
        assert_eq!(parse("shift+x2").unwrap().input, Input::X2);
        assert!(parse("ctrl+banana").is_err());
        assert!(parse("hyper+middle").is_err());
    }

    #[test]
    fn the_example_is_valid_in_every_language() {
        let labels = |text: &str| -> Vec<String> {
            let config = parse(text).unwrap();
            let cells = config.cells.iter().chain(&config.apps[0].cells);
            cells.map(|cell| cell.label.clone()).collect()
        };
        let english = labels(EXAMPLE);
        for (code, _) in i18n::languages() {
            let text = i18n::localise_config_to(code, EXAMPLE);
            assert_eq!(text.lines().count(), EXAMPLE.lines().count());
            let local = labels(&text);
            assert_eq!(local.len(), english.len());
            let same = local
                .iter()
                .zip(&english)
                .filter(|(local, english)| local == english)
                .count();
            assert_eq!(same, if code == "en" { english.len() } else { 0 }, "{code}");
            assert_eq!(text.contains("the text below"), code == "en", "{code}");
        }
        assert!(parse("language = \"xx\"\ntrigger = \"x1\"\ncolumns = 1\nrows = 1\n").is_err());
    }

    #[test]
    fn zero_grid_is_rejected() {
        assert!(parse("trigger = \"x1\"\ncolumns = 0\nrows = 1\n").is_err());
    }

    #[test]
    fn panel_size_covers_cells_gaps_and_margins() {
        let config = parse("trigger = \"x1\"\ncolumns = 2\nrows = 1\n").unwrap();
        assert_eq!(
            config.panel_size(None),
            (MARGIN * 2.0 + CELL_W * 2.0 + GAP, MARGIN * 2.0 + CELL_H)
        );
    }

    #[test]
    fn app_cells_match_by_exe_and_extend_the_panel() {
        let config = parse(EXAMPLE).unwrap();
        assert!(config.app_cells(None).is_none());
        assert!(config.app_cells(Some("notepad.exe")).is_none());
        let explorer = config.app_cells(Some("Explorer.EXE")).unwrap();
        assert_eq!(explorer.cells.len(), 3);
        assert_eq!(
            explorer.cells[1].action,
            Action::Plugin {
                plugin: "dedupe".into()
            }
        );
        assert_eq!(config.app_rows(explorer), 1);
        assert_eq!(
            config.panel_size(Some(explorer)).1,
            config.panel_size(None).1 + SECTION_HEAD + CELL_H
        );
    }
}
