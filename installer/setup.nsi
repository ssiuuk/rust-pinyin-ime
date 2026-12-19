; Rust Pinyin IME installer (NSIS 3). Built by scripts/build-release.sh.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !define VERSION "0.3.4"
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
!define MUI_FINISHPAGE_TEXT "Rust Pinyin is installed and added to your keyboards (Chinese, Traditional).$\r$\n$\r$\nPress Win+Space to switch to it. Tap Shift to switch Chinese/English. Ctrl+Shift+F switches Traditional/Simplified.$\r$\n$\r$\nRight-click the 繁 icon in the taskbar for the menu, or open Rust Pinyin Settings from the Start menu.$\r$\n$\r$\nNo restart needed. Apps that were already open use the new version once you reopen them."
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

; Upgrading without a restart: the text service DLL is loaded into every running
; app that takes text input, and Windows won't let a loaded file be overwritten
; or deleted, but it can be renamed. So the old file is renamed out of the way
; (a unique name, so several upgrades in a row work), the new one is written,
; and apps pick it up the next time they start. Old copies are deleted by the
; next install once nothing uses them. No restart is scheduled.
!macro ReplaceInUse SRC DEST
  Delete "${DEST}"
  IfFileExists "${DEST}" 0 +3
    System::Call 'kernel32::GetTickCount()i.r9'
    Rename "${DEST}" "${DEST}.old-$9"
  File "/oname=${DEST}" "${SRC}"
!macroend

; Deletes old copies left by earlier upgrades, skipping any still in use.
!macro DeleteOldCopies DIR
  Push $0
  Push $1
  FindFirst $0 $1 "${DIR}\*.old*"
  ${DoWhile} $1 != ""
    Delete "${DIR}\$1"
    FindNext $0 $1
  ${Loop}
  FindClose $0
  Pop $1
  Pop $0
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
  !insertmacro DeleteOldCopies "$INSTDIR\x64"
  !insertmacro DeleteOldCopies "$INSTDIR\x86"
  !insertmacro DeleteOldCopies "$INSTDIR\data"
  !insertmacro DeleteOldCopies "$INSTDIR"
  !insertmacro ReplaceInUse "${DIST}\x64\rustpinyin.dll" "$INSTDIR\x64\rustpinyin.dll"
  !insertmacro ReplaceInUse "${DIST}\x86\rustpinyin.dll" "$INSTDIR\x86\rustpinyin.dll"
  !insertmacro ReplaceInUse "${DIST}\data\sys.pyd" "$INSTDIR\data\sys.pyd"
  !insertmacro ReplaceInUse "${DIST}\data\s2t.txt" "$INSTDIR\data\s2t.txt"
  ; The settings window or the scheduled job may be running too.
  !insertmacro ReplaceInUse "${DIST}\pinyinctl.exe" "$INSTDIR\pinyinctl.exe"
  !insertmacro ReplaceInUse "${DIST}\RustPinyinSettings.exe" "$INSTDIR\RustPinyinSettings.exe"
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

  ; Add to the keyboard list and schedule the update/sync job (sign-in and every 2 hours).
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
  Delete /REBOOTOK "$INSTDIR\x64\rustpinyin.dll.old*"
  Delete /REBOOTOK "$INSTDIR\x86\rustpinyin.dll.old*"
  Delete /REBOOTOK "$INSTDIR\data\sys.pyd"
  Delete /REBOOTOK "$INSTDIR\data\*.old*"
  Delete /REBOOTOK "$INSTDIR\*.old*"
  Delete /REBOOTOK "$INSTDIR\pinyinctl.exe"
  Delete /REBOOTOK "$INSTDIR\RustPinyinSettings.exe"
  Delete "$INSTDIR\data\s2t.txt"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /REBOOTOK "$INSTDIR\x64"
  RMDir /REBOOTOK "$INSTDIR\x86"
  RMDir /REBOOTOK "$INSTDIR\data"
  RMDir /REBOOTOK "$INSTDIR"
  SetShellVarContext current
  RMDir /r "$SMPROGRAMS\Rust Pinyin"
  DeleteRegKey HKLM "${UNINST_KEY}"
  ; Your learned words in %APPDATA%\RustPinyin are kept.
  ; Files still loaded by open apps are removed at the next restart, whenever
  ; that is: the text service is already unregistered, so there is no need to
  ; ask for a restart now.
  SetRebootFlag false
  ${EnableX64FSRedirection}
SectionEnd
