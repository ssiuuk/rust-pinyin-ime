; Rust Pinyin IME installer (NSIS 3). Built by scripts/build-release.sh.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !define VERSION "0.3.0"
!endif
!ifndef DIST
  !define DIST "..\dist"
!endif

Name "Rust Pinyin 拼音輸入法"
OutFile "${DIST}\RustPinyin-Setup-${VERSION}.exe"
InstallDir "$PROGRAMFILES64\RustPinyin"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "Rust Pinyin ${VERSION}"
; Crisp text on high-DPI screens, and the Windows 10/11 UI fonts instead of
; NSIS's default "MS Shell Dlg" (Tahoma/MS Sans Serif with SimSun fallback).
ManifestDPIAware true
ManifestSupportedOS all

!define MUI_ICON "..\assets\rustpinyin.ico"
!define MUI_UNICON "..\assets\rustpinyin.ico"
!define MUI_FINISHPAGE_TEXT "Rust Pinyin is installed and added to your keyboards (Chinese, Traditional).$\r$\n$\r$\nPress Win+Space to switch to it. Tap Shift to switch Chinese/English. Ctrl+Shift+F switches Traditional/Simplified.$\r$\n$\r$\nRight-click the 繁 icon in the taskbar for the menu, or open Rust Pinyin Settings from the Start menu."
!define MUI_FINISHPAGE_SHOWREADME "$INSTDIR\README.txt"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${DIST}\LICENSE.txt"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "TradChinese"
!insertmacro MUI_LANGUAGE "SimpChinese"
; Microsoft JhengHei UI / YaHei UI ship with every Windows 10/11 and pair
; Segoe-style Latin letters with the standard Chinese UI glyphs.
SetFont /LANG=${LANG_ENGLISH} "Microsoft JhengHei UI" 9
SetFont /LANG=${LANG_TRADCHINESE} "Microsoft JhengHei UI" 9
SetFont /LANG=${LANG_SIMPCHINESE} "Microsoft YaHei UI" 9

!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustPinyin"

; Files in use by running apps cannot be overwritten, but can be renamed.
!macro ReplaceInUse SRC DEST
  IfFileExists "${DEST}" 0 +4
    Delete "${DEST}.old"
    Rename "${DEST}" "${DEST}.old"
    Delete /REBOOTOK "${DEST}.old"
  File "/oname=${DEST}" "${SRC}"
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Rust Pinyin needs 64-bit Windows 10 or 11."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Section "Install"
  ${DisableX64FSRedirection}
  CreateDirectory "$INSTDIR\x64"
  CreateDirectory "$INSTDIR\x86"
  CreateDirectory "$INSTDIR\data"
  SetOutPath "$INSTDIR"
  !insertmacro ReplaceInUse "${DIST}\x64\rustpinyin.dll" "$INSTDIR\x64\rustpinyin.dll"
  !insertmacro ReplaceInUse "${DIST}\x86\rustpinyin.dll" "$INSTDIR\x86\rustpinyin.dll"
  !insertmacro ReplaceInUse "${DIST}\data\sys.pyd" "$INSTDIR\data\sys.pyd"
  SetOutPath "$INSTDIR\data"
  File "${DIST}\data\s2t.txt"
  SetOutPath "$INSTDIR"
  File "${DIST}\pinyinctl.exe"
  File "${DIST}\RustPinyinSettings.exe"
  File "${DIST}\README.txt"
  File "${DIST}\LICENSE.txt"
  File "${DIST}\THIRD-PARTY-NOTICES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Register the text service for 64-bit and 32-bit apps.
  ExecWait '"$WINDIR\System32\regsvr32.exe" /s "$INSTDIR\x64\rustpinyin.dll"' $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "Registering the 64-bit text service failed (code $0)."
  ${EndIf}
  ExecWait '"$WINDIR\SysWOW64\regsvr32.exe" /s "$INSTDIR\x86\rustpinyin.dll"' $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "Registering the 32-bit text service failed (code $0)."
  ${EndIf}

  ; User data folder. Store apps run in AppContainers, which need explicit access
  ; to read the dictionary and record learned words.
  SetShellVarContext current
  CreateDirectory "$APPDATA\RustPinyin"
  nsExec::Exec 'icacls "$APPDATA\RustPinyin" /grant *S-1-15-2-1:(OI)(CI)M *S-1-15-2-2:(OI)(CI)M /T /Q'
  nsExec::Exec 'icacls "$INSTDIR" /grant *S-1-15-2-1:(OI)(CI)RX *S-1-15-2-2:(OI)(CI)RX /T /Q'

  ; Add to the keyboard list and schedule the daily update/sync job.
  nsExec::Exec '"$INSTDIR\pinyinctl.exe" enable'
  nsExec::Exec '"$INSTDIR\pinyinctl.exe" schedule install'

  CreateDirectory "$SMPROGRAMS\Rust Pinyin"
  CreateShortcut "$SMPROGRAMS\Rust Pinyin\Rust Pinyin Settings.lnk" "$INSTDIR\RustPinyinSettings.exe"
  CreateShortcut "$SMPROGRAMS\Rust Pinyin\Rust Pinyin README.lnk" "$INSTDIR\README.txt"
  CreateShortcut "$SMPROGRAMS\Rust Pinyin\Rust Pinyin user folder.lnk" "$APPDATA\RustPinyin"

  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "Rust Pinyin 拼音輸入法"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "Rust Pinyin"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\x64\rustpinyin.dll,0"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1
  ${EnableX64FSRedirection}
SectionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Section "Uninstall"
  ${DisableX64FSRedirection}
  nsExec::Exec '"$INSTDIR\pinyinctl.exe" disable'
  nsExec::Exec '"$INSTDIR\pinyinctl.exe" schedule remove'
  ExecWait '"$WINDIR\System32\regsvr32.exe" /u /s "$INSTDIR\x64\rustpinyin.dll"'
  ExecWait '"$WINDIR\SysWOW64\regsvr32.exe" /u /s "$INSTDIR\x86\rustpinyin.dll"'
  Delete /REBOOTOK "$INSTDIR\x64\rustpinyin.dll"
  Delete /REBOOTOK "$INSTDIR\x86\rustpinyin.dll"
  Delete /REBOOTOK "$INSTDIR\x64\rustpinyin.dll.old"
  Delete /REBOOTOK "$INSTDIR\x86\rustpinyin.dll.old"
  Delete /REBOOTOK "$INSTDIR\data\sys.pyd"
  Delete /REBOOTOK "$INSTDIR\data\sys.pyd.old"
  Delete "$INSTDIR\pinyinctl.exe"
  Delete "$INSTDIR\RustPinyinSettings.exe"
  Delete "$INSTDIR\data\s2t.txt"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR\x64"
  RMDir "$INSTDIR\x86"
  RMDir "$INSTDIR\data"
  RMDir "$INSTDIR"
  SetShellVarContext current
  RMDir /r "$SMPROGRAMS\Rust Pinyin"
  DeleteRegKey HKLM "${UNINST_KEY}"
  ; Your learned words in %APPDATA%\RustPinyin are kept.
  ${EnableX64FSRedirection}
SectionEnd
