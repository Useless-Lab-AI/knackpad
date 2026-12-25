# Knackpad

<p align="center">
  <strong>常用操作，一點就到</strong>
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_zh.md">简体中文</a> | <strong>繁體中文</strong> | <a href="README_ja.md">日本語</a>
</p>

<p align="center">
  <a href="https://github.com/Useless-Lab-AI/knackpad/releases/latest"><img src="https://img.shields.io/github/v/release/Useless-Lab-AI/knackpad" alt="Release" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4.svg" alt="Windows 10 | 11" />
  <img src="https://img.shields.io/badge/Rust-2024-dea584.svg" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/Tauri-2-24c8db.svg" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT" />
</p>

<p align="center">
  <a href="docs/demo-zh-TW.mp4"><img src="docs/demo-zh-TW.gif" alt="Knackpad 示範" width="850" /></a>
  <br />
  <em>點一下圖片可看完整畫質的影片。</em>
</p>

Knackpad 是一個 Windows 快捷操作面板。在任何地方按一下滑鼠中鍵，它就出現在螢幕中間；點一個格子，對應的操作就會執行。面板不會搶走焦點，所以操作可以直接用在你剛才選取的文字或檔案上。

它用 Rust 撰寫，只有一個 `.exe`，設定儲存在一個純文字檔裡。

## ✨ 功能

- 🖱️ **位置固定**：用滑鼠中鍵、側鍵或你自己指定的按鍵叫出。面板總在螢幕中間，用幾次手就記住了每個格子的位置。
- 🧩 **格子跟著軟體變**：上面放通用操作，下面可以加只在檔案總管、瀏覽器或編輯器裡才出現的操作。
- 🤖 **選取文字就能用 AI**：翻譯、潤飾，或執行你自己寫的提示詞；結果可以在視窗裡看，也可以直接取代選取的文字。支援 Claude 和任何相容 OpenAI 介面的服務，包括透過 Ollama 執行的本機模型。
- 📋 **剪貼簿管理**：複製過的文字和圖片都能搜尋，可以編輯、釘選、放進分類，按兩下就貼回去。
- ✏️ **批次重新命名**：像編輯文字一樣改檔名，支援多重游標和尋找取代，也可以用 `京都_{n:2}` 這樣的範本。改之前能看到每一處變化，改完還能復原。
- 🧹 **清理重複檔案**：找出內容完全相同的檔案，把多餘的移到資源回收筒，每組一定會留下一份。
- 📤 **解散資料夾**：把層層巢狀的資料夾裡的檔案全部移出來，再刪掉空資料夾，同樣可以復原。
- 🌐 **四種語言**：English、简体中文、繁體中文、日本語。預設跟隨 Windows，也可以在系統匣圖示裡切換。

## 🚀 快速開始

1. 從[最新版本](https://github.com/Useless-Lab-AI/knackpad/releases/latest)下載 `knackpad.exe` 並執行，不需要安裝。
2. 按一下滑鼠中鍵，面板就會出現，裡面已經有幾個範例格子。
3. 在系統匣圖示上按右鍵，可以修改設定、新增 AI 服務商、切換語言或結束程式。

程式沒有程式碼簽章，第一次執行時 Windows SmartScreen 可能會攔下，點**其他資訊 → 仍要執行**即可，也可以自己編譯。想在開機時自動啟動，就把它的捷徑放進 `shell:startup` 開啟的資料夾。

## ⚙️ 改成你自己的

設定檔是 `%APPDATA%\knackpad\config.toml`。儲存後重新叫出面板，改動就會生效。

```toml
trigger = "middle"          # 也可以是 "x1"、"ctrl+space"、"f8" ……

[[cells]]
label = "翻譯"
icon = "🌐"
action = "prompt"
prompt = "翻譯成繁體中文：{selection}"

[[apps]]                    # 只在這些軟體裡出現
exe = ["explorer.exe"]

[[apps.cells]]
label = "批次重新命名"
icon = "✏️"
action = "plugin"
plugin = "rename"
```

一個格子可以啟動程式，開啟檔案、資料夾或網頁，送出按鍵，輸入文字，呼叫 AI，或開啟內建工具。全部選項、剪貼簿快速鍵和從 CopyQ 匯入的方法見[設定說明](docs/configuration.md)（英文）。

## 🔒 隱私

- 剪貼簿歷史只儲存在你的電腦上，位置是 `%LOCALAPPDATA%\knackpad`，沒有加密。密碼管理員標記為私密的內容不會記錄。
- API 金鑰儲存在 Windows 認證管理員裡，不會寫進設定檔。
- Knackpad 只會連線到你新增的 AI 服務，而且只在你使用時連線。沒有任何遙測。

## 🛠️ 從原始碼編譯

需要 [Rust](https://rustup.rs) 和 Visual Studio C++ 建置工具。

```powershell
git clone https://github.com/Useless-Lab-AI/knackpad.git
cd knackpad
cargo build --release
target\release\knackpad.exe
```

想加入自己的工具，見 [Writing a plugin](docs/configuration.md#writing-a-plugin)（英文）。歡迎提 issue 和 pull request。

## 📄 授權

[MIT](LICENSE)
