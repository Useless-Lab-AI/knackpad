use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::config::Action;

pub fn run(action: &Action) -> Result<(), String> {
    match action {
        Action::Run { program, args } => std::process::Command::new(program)
            .args(args)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("{program}: {e}")),
        Action::Open { target } => open(target),
        Action::Keys { keys } => send_keys(keys),
        Action::Text { text } => enigo()?.text(text).map_err(|e| e.to_string()),
        Action::Plugin { .. } | Action::Prompt { .. } => {
            Err("this action is run by the host".into())
        }
    }
}

pub fn open(target: &str) -> Result<(), String> {
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW reports success with a value greater than 32.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(format!("cannot open {target}"))
    }
}

fn enigo() -> Result<Enigo, String> {
    Enigo::new(&Settings::default()).map_err(|e| e.to_string())
}

pub fn send_keys(combo: &str) -> Result<(), String> {
    let keys = parse_keys(combo)?;
    let mut enigo = enigo()?;
    let (last, modifiers) = keys.split_last().ok_or("empty key combination")?;
    for key in modifiers {
        enigo
            .key(*key, Direction::Press)
            .map_err(|e| e.to_string())?;
    }
    let clicked = enigo.key(*last, Direction::Click);
    for key in modifiers.iter().rev() {
        enigo
            .key(*key, Direction::Release)
            .map_err(|e| e.to_string())?;
    }
    clicked.map_err(|e| e.to_string())
}

fn parse_keys(combo: &str) -> Result<Vec<Key>, String> {
    combo
        .split('+')
        .map(|name| parse_key(name.trim()))
        .collect()
}

fn parse_key(name: &str) -> Result<Key, String> {
    let lower = name.to_lowercase();
    Ok(match lower.as_str() {
        "ctrl" => Key::Control,
        "shift" => Key::Shift,
        "alt" => Key::Alt,
        "win" => Key::Meta,
        "enter" => Key::Return,
        "tab" => Key::Tab,
        "esc" => Key::Escape,
        "space" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        other => {
            let mut chars = other.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Unicode(c),
                _ => return Err(format!("unknown key: {name}")),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifier_combo() {
        assert_eq!(
            parse_keys("Ctrl + Shift+s").unwrap(),
            vec![Key::Control, Key::Shift, Key::Unicode('s')]
        );
    }

    #[test]
    fn rejects_unknown_key() {
        assert!(parse_keys("ctrl+banana").is_err());
    }
}
