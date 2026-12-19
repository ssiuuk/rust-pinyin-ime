# Rust Pinyin 拼音输入法

A modern pinyin input method for Windows 10/11 that types Traditional Chinese by
default (standard, Taiwan or Hong Kong forms, via OpenCC tables) or Simplified, written in Rust as
a replacement for the discontinued Google Pinyin IME. See
[docs/ANALYSIS.md](docs/ANALYSIS.md) for how Google Pinyin 2.7 worked and what changed,
and [docs/README.txt](docs/README.txt) for the user guide.

## Features
- **Traditional or Simplified output**: Traditional by default; Ctrl+Shift+F switches.
  Registered under both Chinese (Traditional, Taiwan) and Chinese (Simplified, PRC).
- **Switch keys like Google Pinyin**: tap Shift for English (or Left/Right Shift, Ctrl,
  Caps Lock), Ctrl+. for punctuation.
- **Taskbar menu and settings window**: the 繁/简/英 icon switches modes on click and
  opens a menu on right-click; `RustPinyinSettings.exe` covers script, keys, page size,
  import/export, custom words, Google Drive setup/sync and phrase updates.
- **Windows 11 native**: a Text Services Framework (TSF) text service, 64-bit and 32-bit,
  registered for desktop, Store (immersive) and taskbar/Start search contexts, with a
  Windows 11 style candidate window (rounded corners, dark mode, per-monitor DPI).
- **Sentence forming** from an 890k-word dictionary: full pinyin (`nihaoshijie` → 你好世界),
  abbreviations (`bj` → 北京, `zhg` → 中国), partial syllables while typing, `'` separators.
- **Learning**: chosen words rank higher; phrases built from several choices are learned
  and formed automatically next time; custom words; Ctrl+Delete forgets a word.
  Safe with many apps learning at once (append-only journal shared between processes).
- **Export / import** in plain UTF-8 TSV; imports Google Pinyin, Sogou, QQ and Rime text
  exports, in Traditional or Simplified (your Traditional spelling is kept). **Google Drive**
  two-way sync, dated backups and restore: through a Google Drive for desktop folder (no setup),
  or the Drive API (OAuth 2.0, `drive.file`).
- **No pinyin needed** to add or import words: readings come from the `pinyin` crate
  (mozillazg/rust-pinyin), with the dictionary choosing between readings (长城 → chang cheng).
- **Fuzzy pinyin** options: z/zh, c/ch, s/sh, n/l, an/ang, en/eng, in/ing.
- **New popular phrases** from the internet weekly (rime-ice updates, Sogou's
  "网络流行新词" list; configurable in `sources.txt`), plus drop-in word lists.

## Layout
| Crate | What |
|---|---|
| `crates/pinyin-core` | Platform-independent engine: syllables, memory-mapped dictionary format, sentence forming (Viterbi), user dictionary + journal, typing session, update parsers (Rime, text, Sogou `.scel`) |
| `crates/pinyin-tsf` | `rustpinyin.dll`: the TSF text service, candidate window, COM registration |
| `crates/pinyin-sync` | Google Drive OAuth + sync/backup/restore |
| `crates/pinyinctl` | Companion CLI: build dictionaries, update, sync, import/export, scheduling |
| `crates/pinyin-settings` | `RustPinyinSettings.exe`, the settings window |
| `installer/setup.nsi` | NSIS installer |

## Build
```sh
# Linux (cross-compile) – Ubuntu packages: gcc-mingw-w64-x86-64 gcc-mingw-w64-i686 nsis
rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu
./scripts/build-release.sh          # -> dist/RustPinyin-Setup-<version>.exe

# Windows (Git Bash, Visual Studio Build Tools + NSIS)
rustup target add x86_64-pc-windows-msvc i686-pc-windows-msvc
TOOLCHAIN=msvc ./scripts/build-release.sh
```
### Releases (GitHub Actions)
`.github/workflows/build.yml` cross-builds on Ubuntu:

- **Push to `main` / pull request:** runs the tests and builds the installer
  (downloadable from the run's *Artifacts* for 14 days, versioned `X.Y.Z-dev.N`).
- **Publishing a release:** create a release on GitHub with a tag such as
  `v0.2.2` and press *Publish*. The workflow builds that version and attaches
  `RustPinyin-Setup-0.2.2.exe` and a `.zip` of it to the release (a few minutes).

Remember to bump `version` in `Cargo.toml` and `crates/pinyin-tsf/rustpinyin.rc`
so the DLL's file version matches the release.

Try the engine on any OS:
```sh
cargo run --release -p pinyinctl -- build-dict /tmp/sys.pyd build/dict/*.dict.yaml
PINYIN_SYS_DIR=/tmp PINYIN_USER_DIR=/tmp/u cargo run --release -p pinyinctl -- try nihaoshijie bj
```

## Manual install (without the installer)
```bat
regsvr32 C:\path\x64\rustpinyin.dll
%windir%\SysWOW64\regsvr32 C:\path\x86\rustpinyin.dll
pinyinctl enable
```
The DLL looks for `sys.pyd` in `%ProgramFiles%\RustPinyin\data` (override with `PINYIN_SYS_DIR`).

## Licenses
Code: MIT. Built-in dictionary data: GPL-3.0 (rime-ice). Traditional tables: Apache-2.0 (OpenCC). No Google code or data is used.
