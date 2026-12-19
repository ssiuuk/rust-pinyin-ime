#!/usr/bin/env bash
# Builds everything and the Windows installer.
#
# On Linux (cross-compiling): needs rustup targets x86_64-pc-windows-gnu and
# i686-pc-windows-gnu, the mingw-w64 gcc packages and nsis (makensis).
# On Windows (Git Bash): set TOOLCHAIN=msvc; needs NSIS on PATH.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${VERSION:-0.3.5}"
TOOLCHAIN="${TOOLCHAIN:-gnu}"
X64="x86_64-pc-windows-$TOOLCHAIN"
X86="i686-pc-windows-$TOOLCHAIN"
RIME="https://raw.githubusercontent.com/iDvel/rime-ice/main"
DIST=dist

echo "== Downloading dictionary sources (rime-ice, GPL-3.0)"
mkdir -p build/dict
for f in 8105 base ext; do
  [ -s "build/dict/$f.dict.yaml" ] || curl -fsSL -o "build/dict/$f.dict.yaml" "$RIME/cn_dicts/$f.dict.yaml"
done
[ -s build/dict/LICENSE ] || curl -fsSL -o build/dict/LICENSE "$RIME/LICENSE"

echo "== Downloading Traditional Chinese tables (OpenCC, Apache-2.0)"
OPENCC="https://raw.githubusercontent.com/BYVoid/OpenCC/master"
mkdir -p build/opencc
for f in STPhrases STCharacters TWVariants HKVariants; do
  [ -s "build/opencc/$f.txt" ] || curl -fsSL -o "build/opencc/$f.txt" "$OPENCC/data/dictionary/$f.txt"
done
[ -s build/opencc/LICENSE ] || curl -fsSL -o build/opencc/LICENSE "$OPENCC/LICENSE"

echo "== Tests"
cargo test --workspace --release

echo "== Building the system dictionary"
cargo build --release -p pinyinctl
mkdir -p "$DIST/data" "$DIST/x64" "$DIST/x86"
HOST_CTL=target/release/pinyinctl
[ -x "$HOST_CTL" ] || HOST_CTL=target/release/pinyinctl.exe
"$HOST_CTL" build-dict "$DIST/data/sys.pyd" build/dict/8105.dict.yaml build/dict/base.dict.yaml build/dict/ext.dict.yaml

"$HOST_CTL" build-s2t "$DIST/data/s2t.txt" build/opencc/STPhrases.txt build/opencc/STCharacters.txt build/opencc/TWVariants.txt build/opencc/HKVariants.txt

echo "== Building Windows binaries ($TOOLCHAIN)"
cargo build --release --target "$X64" -p pinyin-tsf -p pinyinctl -p pinyin-settings
cargo build --release --target "$X86" -p pinyin-tsf
cp "target/$X64/release/rustpinyin.dll" "$DIST/x64/"
cp "target/$X86/release/rustpinyin.dll" "$DIST/x86/"
cp "target/$X64/release/pinyinctl.exe" "$DIST/"
cp "target/$X64/release/RustPinyinSettings.exe" "$DIST/"

echo "== Docs"
cp docs/README.txt "$DIST/README.txt"
cp LICENSE "$DIST/LICENSE.txt"
{
  cat docs/THIRD-PARTY-NOTICES.txt
  echo
  echo "---------------------------------------------------------------------"
  echo "rime-ice LICENSE (applies to data/sys.pyd):"
  echo
  cat build/dict/LICENSE
  echo
  echo "---------------------------------------------------------------------"
  echo "OpenCC LICENSE (applies to data/s2t.txt):"
  echo
  cat build/opencc/LICENSE
} > "$DIST/THIRD-PARTY-NOTICES.txt"

echo "== Installer"
makensis -V2 -DVERSION="$VERSION" -DDIST="../$DIST" installer/setup.nsi
ls -la "$DIST"
