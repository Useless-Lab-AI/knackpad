# Knackpad

<p align="center">
  <strong>Your actions, one click away</strong>
</p>

<p align="center">
  <strong>English</strong> | <a href="README_zh.md">简体中文</a> | <a href="README_zh-TW.md">繁體中文</a> | <a href="README_ja.md">日本語</a>
</p>

<p align="center">
  <a href="https://github.com/Useless-Lab-AI/knackpad/releases/latest"><img src="https://img.shields.io/github/v/release/Useless-Lab-AI/knackpad" alt="Release" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4.svg" alt="Windows 10 | 11" />
  <img src="https://img.shields.io/badge/Rust-2024-dea584.svg" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/Tauri-2-24c8db.svg" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT" />
</p>

<p align="center">
  <a href="docs/demo-en.mp4"><img src="docs/demo-en.gif" alt="Knackpad demo" width="850" /></a>
  <br />
  <em>Click the picture for the full-size video.</em>
</p>

Knackpad is a small panel of actions for Windows. Click the mouse wheel anywhere and it opens in the middle of your screen; click a cell and it runs. The panel never takes the focus, so an action works on the text or files you had selected.

It is written in Rust, runs from one `.exe`, and keeps its settings in a plain text file.

## ✨ Features

- 🖱️ **Always in the same place**: open the panel with the mouse wheel, a side button, or any key you choose. It appears in the middle of the screen, so your hand learns where each cell is.
- 🧩 **Cells for the app you are in**: put global actions on top, and add others that only show up in File Explorer, your browser, or your editor.
- 🤖 **AI on your selection**: translate, polish, or run your own prompt on the selected text, then read the reply or paste it back over the selection. Works with Claude and any OpenAI-compatible service, including local models through Ollama.
- 📋 **Clipboard manager**: search what you copied, both text and images. Edit it, pin it, sort it into folders, and paste it back with a double-click.
- ✏️ **Batch rename**: edit file names like text, with multiple cursors and find and replace, or use a template such as `Kyoto_{n:2}`. You see every change first and can undo the last batch.
- 🧹 **Duplicate finder**: finds files with identical content and moves the extra copies to the Recycle Bin. One copy of each always stays.
- 📤 **Flatten folders**: moves all files out of nested folders and removes the empty ones. This can be undone too.
- 🌐 **Four languages**: English, 简体中文, 繁體中文 and 日本語. Knackpad follows Windows, and you can switch from the tray icon.

## 🚀 Getting started

1. Download `knackpad.exe` from the [latest release](https://github.com/Useless-Lab-AI/knackpad/releases/latest) and run it. There is nothing to install.
2. Click the mouse wheel. The panel opens with a few sample cells.
3. Right-click the tray icon to edit the settings, add an AI provider, change the language, or quit.

The program is not signed, so Windows SmartScreen may warn you the first time. Choose **More info → Run anyway**, or build it yourself. To start Knackpad with Windows, put a shortcut to it in the folder that `shell:startup` opens.

## ⚙️ Make it yours

The settings are in `%APPDATA%\knackpad\config.toml`. Save the file and open the panel again to see the change.

```toml
trigger = "middle"          # or "x1", "ctrl+space", "f8" ...

[[cells]]
label = "Translate"
icon = "🌐"
action = "prompt"
prompt = "Translate into English: {selection}"

[[apps]]                    # only in these programs
exe = ["explorer.exe"]

[[apps.cells]]
label = "Batch rename"
icon = "✏️"
action = "plugin"
plugin = "rename"
```

A cell can start a program, open a file, folder or web page, press keys, type text, ask AI, or open a built-in tool. See the [configuration guide](docs/configuration.md) for all options, clipboard shortcuts, and importing from CopyQ.

## 🔒 Privacy

- Clipboard history stays on your computer, in `%LOCALAPPDATA%\knackpad`. It is not encrypted. Content that password managers mark as private is not recorded.
- API keys are stored in the Windows Credential Manager, never in the settings file.
- Knackpad only connects to the AI services you add, and only when you use them. It has no telemetry.

## 🛠️ Build from source

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Useless-Lab-AI/knackpad.git
cd knackpad
cargo build --release
target\release\knackpad.exe
```

To add a tool of your own, see [Writing a plugin](docs/configuration.md#writing-a-plugin). Issues and pull requests are welcome.

## 📄 License

[MIT](LICENSE)
