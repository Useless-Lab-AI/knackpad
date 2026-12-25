# Knackpad

<p align="center">
  <strong>常用操作，一点就到</strong>
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong> | <a href="README_zh-TW.md">繁體中文</a> | <a href="README_ja.md">日本語</a>
</p>

<p align="center">
  <a href="https://github.com/Useless-Lab-AI/knackpad/releases/latest"><img src="https://img.shields.io/github/v/release/Useless-Lab-AI/knackpad" alt="Release" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4.svg" alt="Windows 10 | 11" />
  <img src="https://img.shields.io/badge/Rust-2024-dea584.svg" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/Tauri-2-24c8db.svg" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT" />
</p>

<p align="center">
  <a href="docs/demo-zh-CN.mp4"><img src="docs/demo-zh-CN.gif" alt="Knackpad 演示" width="850" /></a>
  <br />
  <em>点击图片可看完整清晰度的视频。</em>
</p>

Knackpad 是一个 Windows 快捷操作面板。在任何地方按一下鼠标中键，它就出现在屏幕中间；点一个格子，对应的操作就会执行。面板不会抢走焦点，所以操作可以直接用在你刚才选中的文字或文件上。

它用 Rust 编写，只有一个 `.exe`，设置保存在一个纯文本文件里。

## ✨ 功能

- 🖱️ **位置固定**：用鼠标中键、侧键或你自己指定的按键呼出。面板总在屏幕中间，用几次手就记住了每个格子的位置。
- 🧩 **格子跟着软件变**：上面放通用操作，下面可以加只在资源管理器、浏览器或编辑器里才出现的操作。
- 🤖 **选中文字就能用 AI**：翻译、润色，或者执行你自己写的提示词；结果可以在窗口里看，也可以直接替换选中的文字。支持 Claude 和任何兼容 OpenAI 接口的服务，包括通过 Ollama 运行的本地模型。
- 📋 **剪贴板管理**：复制过的文字和图片都能搜到，可以编辑、固定、放进分类，双击就粘贴回去。
- ✏️ **批量重命名**：像编辑文本一样改文件名，支持多光标和查找替换，也可以用 `京都_{n:2}` 这样的模板。改之前能看到每一处变化，改完还能撤回。
- 🧹 **清理重复文件**：找出内容完全相同的文件，把多余的移到回收站，每组一定会留下一份。
- 📤 **解散文件夹**：把层层嵌套的文件夹里的文件全部移出来，再删掉空文件夹，同样可以撤回。
- 🌐 **四种语言**：English、简体中文、繁體中文、日本語。默认跟随 Windows，也可以在托盘图标里切换。

## 🚀 快速开始

1. 从[最新版本](https://github.com/Useless-Lab-AI/knackpad/releases/latest)下载 `knackpad.exe` 并运行，不需要安装。
2. 按一下鼠标中键，面板就会出现，里面已经有几个示例格子。
3. 右键点击托盘图标，可以修改设置、添加 AI 服务商、切换语言或退出。

程序没有代码签名，第一次运行时 Windows SmartScreen 可能会拦截，点**更多信息 → 仍要运行**即可，也可以自己编译。想开机自动启动，就把它的快捷方式放进 `shell:startup` 打开的文件夹。

## ⚙️ 改成你自己的

设置文件是 `%APPDATA%\knackpad\config.toml`。保存后重新呼出面板，改动就会生效。

```toml
trigger = "middle"          # 也可以是 "x1"、"ctrl+space"、"f8" ……

[[cells]]
label = "翻译"
icon = "🌐"
action = "prompt"
prompt = "翻译成中文：{selection}"

[[apps]]                    # 只在这些软件里出现
exe = ["explorer.exe"]

[[apps.cells]]
label = "批量重命名"
icon = "✏️"
action = "plugin"
plugin = "rename"
```

一个格子可以启动程序，打开文件、文件夹或网页，发送按键，输入文字，调用 AI，或者打开内置工具。全部选项、剪贴板快捷键和从 CopyQ 导入的方法见[配置说明](docs/configuration.md)（英文）。

## 🔒 隐私

- 剪贴板历史只保存在你的电脑上，位置是 `%LOCALAPPDATA%\knackpad`，没有加密。密码管理器标记为私密的内容不会记录。
- API 密钥保存在 Windows 凭据管理器里，不会写进设置文件。
- Knackpad 只会连接你添加的 AI 服务，而且只在你使用时连接。没有任何遥测。

## 🛠️ 从源码编译

需要 [Rust](https://rustup.rs) 和 Visual Studio C++ 生成工具。

```powershell
git clone https://github.com/Useless-Lab-AI/knackpad.git
cd knackpad
cargo build --release
target\release\knackpad.exe
```

想加入自己的工具，见 [Writing a plugin](docs/configuration.md#writing-a-plugin)（英文）。欢迎提 issue 和 pull request。

## 📄 许可证

[MIT](LICENSE)
