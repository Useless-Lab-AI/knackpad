# Configuration

`%APPDATA%\knackpad\config.toml` is created on first run (see
[config.example.toml](../crates/host/config.example.toml)) and re-read every time
the panel is summoned.

| Action | Fields | Effect |
|--------|--------|--------|
| `run`  | `program`, `args` | Start a program |
| `open` | `target` | Open a file, folder or URL |
| `keys` | `keys` | Send a key combination such as `ctrl+shift+s` |
| `text` | `text` | Type text into the window that was active |
| `plugin` | `plugin` | Open a built-in tool on the files selected in File Explorer |
| `prompt` | `prompt`, optional `system`, `output`, `llm` | Ask a language model |

Every cell has a `label` and an optional `icon` (an emoji).

`[[cells]]` are shown everywhere. `[[apps]]` sections (`exe = ["explorer.exe"]`,
optional `name`, then `[[apps.cells]]`) add cells below them that only appear
while one of those programs is in the foreground.

`language` is `auto` (that of Windows), `en`, `zh-CN`, `zh-TW` or `ja`; the tray
icon's menu changes it too.

`trigger` is a mouse button (`middle`, `x1`, `x2`) or a key (a letter, a digit,
`space`, `` ` ``, `f1`..`f24`), optionally with modifiers: `ctrl+middle`, `ctrl+alt+k`.
`exclude` lists exe names in which the trigger keeps its normal behaviour.

## Language models

A `prompt` cell sends its text to a model and streams the reply into a window.
The prompt may contain `{selection}` (the selected text), `{clipboard}` and
`{files}` (the files selected in File Explorer). `output` is `window` (default),
`copy` (also copy the reply) or `replace` (paste the reply over the selection).

Add providers in **AI settings** (tray icon): Claude, or any service with an
OpenAI-compatible API (DeepSeek, Ollama, ...). They are written to `[llm]` in the
config file, where they can also be edited by hand; API keys are kept in the
Windows Credential Manager. A cell picks a provider with `llm = "name"`,
otherwise the default one is used.

## Clipboard history

With a `[clipboard]` section in the config file, copied texts and images are
recorded (newest `max_items`, images up to 500 MB) and `trigger` shows them:

| Key | Action |
|-----|--------|
| `Enter` / `Shift+Enter` | Paste into the previous window / paste an image as a PNG file |
| `Ctrl+C` / `Ctrl+S` | Copy only / save an image |
| `F4` / `Ctrl+N` | Edit a text / write a new one (`Ctrl+S` saves, `Esc` cancels) |
| `Ctrl+P` / `Delete` | Pin / remove |
| `Ctrl+Z` | Bring back what was removed |
| `Tab` | All, texts, images |
| `Ctrl+↑` / `Ctrl+↓` / `F2` | Change folder / rename it |

Folders on the left form a tree and keep what you put into them (drag an item, or
pick the folder below the preview). Drag items up and down to sort them;
drag folders to sort them or, onto the middle of another one, to move them into it.
Neither `max_items` nor clearing touches them.
`knackpad --import-copyq <path to copyq.exe>` imports the tabs and items of a
running [CopyQ](https://github.com/hluk/CopyQ), which is only read. Add
`--folders-only` to leave out its clipboard history. It can be repeated without
making duplicates.

Formatting is not kept. Image files copied in File Explorer are recorded as
images. Content that password managers mark as private is skipped. The history is
stored unencrypted in `%LOCALAPPDATA%\knackpad\clipboard`.

## Plugins

| Plugin | What it does |
|--------|--------------|
| `rename` | Batch rename: edit one name per line (multiple cursors, Alt-drag column selection, find/replace), apply a template with `{name}`, `{n:2}`, `{date}`, `{mdate}`, preview every change, undo the last batch. Never overwrites a file. |
| `dedupe` | Find files with identical content in the selected folders (or the folder being viewed) and move the copies you tick to the Recycle Bin. One copy of each file always stays. On drives without a Recycle Bin (many network and removable ones) Windows deletes for good. |
| `flatten` | Move every file in the selected folders, at any depth, up beside the folder and remove the emptied folders. Name conflicts are skipped, renamed or replaced (the old file goes to the Recycle Bin). Can be undone. |

## Writing a plugin

A plugin is a Rust module in `crates/host/src/plugins/` with Tauri commands, a
page in `crates/host/ui/plugins/<id>/`, its texts in `crates/host/locales/`
(named `<id>.…`, in every language) and an entry in `PLUGINS`. A plugin can
also be opened directly: `knackpad --plugin rename C:\a.txt C:\b.txt`.

`crates/host/ui/vendor/` holds bundles of CodeMirror, marked and DOMPurify.
Rebuild them with `pnpm install && pnpm run build` in `tools/vendor`.
