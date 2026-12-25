# Knackpad

<p align="center">
  <strong>よく使う操作を、ワンクリックで</strong>
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_zh.md">简体中文</a> | <a href="README_zh-TW.md">繁體中文</a> | <strong>日本語</strong>
</p>

<p align="center">
  <a href="https://github.com/Useless-Lab-AI/knackpad/releases/latest"><img src="https://img.shields.io/github/v/release/Useless-Lab-AI/knackpad" alt="Release" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4.svg" alt="Windows 10 | 11" />
  <img src="https://img.shields.io/badge/Rust-2024-dea584.svg" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/Tauri-2-24c8db.svg" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT" />
</p>

<p align="center">
  <a href="docs/demo-ja.mp4"><img src="docs/demo-ja.gif" alt="Knackpad のデモ" width="850" /></a>
  <br />
  <em>画像をクリックすると、フルサイズの動画を見られます。</em>
</p>

Knackpad は Windows 用の小さな操作パネルです。どこでもマウスホイールをクリックすれば画面の中央に開き、セルをクリックするとその操作が実行されます。パネルはフォーカスを奪わないので、直前に選択していたテキストやファイルにそのまま使えます。

Rust で書かれていて、`.exe` ひとつで動きます。設定は 1 つのテキストファイルに保存されます。

## ✨ 機能

- 🖱️ **いつも同じ場所に**：ホイール、サイドボタン、または好きなキーで呼び出せます。必ず画面の中央に開くので、セルの位置を手が覚えます。
- 🧩 **アプリごとのセル**：共通の操作に加えて、エクスプローラーやブラウザー、エディターを使っているときだけ表示される操作を追加できます。
- 🤖 **選択したテキストに AI を**：翻訳や推敲、自分で書いたプロンプトを実行し、結果をウィンドウで読むか、選択部分と置き換えられます。Claude のほか、OpenAI 互換のサービスなら何でも使えます。Ollama 経由のローカルモデルにも対応しています。
- 📋 **クリップボード管理**：コピーしたテキストや画像を検索、編集、固定、フォルダー分けでき、ダブルクリックで貼り付けられます。
- ✏️ **一括リネーム**：ファイル名をテキストのように編集できます。マルチカーソルや検索と置換、`京都_{n:2}` のようなテンプレートも使えます。変更はすべて事前に確認でき、直前のリネームは元に戻せます。
- 🧹 **重複ファイルの整理**：内容がまったく同じファイルを探し、余分なものをごみ箱に移します。必ず 1 つは残ります。
- 📤 **フォルダーの解体**：入れ子になったフォルダーからファイルをすべて取り出し、空になったフォルダーを削除します。これも元に戻せます。
- 🌐 **4 つの言語**：English、简体中文、繁體中文、日本語。Windows の言語に合わせて表示され、トレイアイコンから切り替えられます。

## 🚀 はじめに

1. [最新リリース](https://github.com/Useless-Lab-AI/knackpad/releases/latest)から `knackpad.exe` をダウンロードして実行します。インストールは不要です。
2. マウスホイールをクリックすると、サンプルのセルが入ったパネルが開きます。
3. トレイアイコンを右クリックすると、設定の編集、AI プロバイダーの追加、言語の切り替え、終了ができます。

コード署名をしていないため、初回の実行時に Windows SmartScreen の警告が出ることがあります。**詳細情報 → 実行**を選ぶか、ご自身でビルドしてください。Windows と同時に起動するには、`shell:startup` で開くフォルダーにショートカットを置きます。

## ⚙️ 自分用に変える

設定ファイルは `%APPDATA%\knackpad\config.toml` です。保存してパネルを開き直すと反映されます。

```toml
trigger = "middle"          # "x1"、"ctrl+space"、"f8" なども可

[[cells]]
label = "翻訳"
icon = "🌐"
action = "prompt"
prompt = "日本語に翻訳してください：{selection}"

[[apps]]                    # このアプリでだけ表示
exe = ["explorer.exe"]

[[apps.cells]]
label = "一括リネーム"
icon = "✏️"
action = "plugin"
plugin = "rename"
```

セルでできるのは、プログラムの起動、ファイルやフォルダー、Web ページを開くこと、キー操作の送信、テキストの入力、AI への依頼、内蔵ツールの起動です。すべての項目、クリップボードのショートカット、CopyQ からの取り込みについては[設定ガイド](docs/configuration.md)（英語）をご覧ください。

## 🔒 プライバシー

- クリップボードの履歴は、お使いの PC の `%LOCALAPPDATA%\knackpad` にだけ保存されます。暗号化はされていません。パスワードマネージャーが非公開と指定した内容は記録しません。
- API キーは Windows の資格情報マネージャーに保存され、設定ファイルには書き込まれません。
- Knackpad が接続するのは、追加した AI サービスを使うときだけです。テレメトリーはありません。

## 🛠️ ソースからビルド

[Rust](https://rustup.rs) と Visual Studio C++ ビルドツールが必要です。

```powershell
git clone https://github.com/Useless-Lab-AI/knackpad.git
cd knackpad
cargo build --release
target\release\knackpad.exe
```

ツールを自作するには [Writing a plugin](docs/configuration.md#writing-a-plugin)（英語）をご覧ください。Issue や Pull Request を歓迎します。

## 📄 ライセンス

[MIT](LICENSE)
