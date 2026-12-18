# How Google Pinyin 2.7 worked (installer analysis)

Source: `GooglePinyinInstaller.exe`, version 2.7.25.128 (signed by Google Inc., built June 2014).

## Installer
- A WTL wizard (`ime_goopy::installer`) with the payload as a **7-Zip archive in PE resource `BIN/102`** (15 MB).
- Contents: IME binaries, dictionaries, 30 skins (`*.gskin`), a Lua extension script, doodle images, and protobuf indexes for downloadable "cell" dictionaries.

## Components
| File | Role |
|---|---|
| `GooglePinyin2.ime`, `GooglePinyin2_x64.ime` | The input method. Exports both **IMM32** (`ImeInquire`, `ImeProcessKey`, `ImeToAsciiEx`, ...) and **COM/TSF** (`DllGetClassObject`; implements `ITfTextInputProcessorEx`, `ITfKeyEventSink`, `ITfCompositionSink`, `ITfDisplayAttributeProvider`, `ITfCandidateListUIElement`). TSF CLSID `{4966A555-1B67-45C0-B82F-627FD19AAD22}`. |
| `GooglePinyinService.exe` | Holds the decoder and dictionaries in **one process**; the IME talks to it through shared memory and events (`g_ipc_shared_mem`, `g_ipc_request_event`, ...), so each app does not load 30 MB of data. |
| `GooglePinyinDaemon.exe`, `GooglePinyinNetUtil.exe` | Auto-update of the program and the system dictionary (`Autoupdate Sysdict`, `delta_sysdict`), usage pings, cloud cell-dictionary downloads from `clients2.google.com/ime/pinyin/dicts`. |
| `GooglePinyinOptions.exe`, `...Dictionary.exe`, `...Dashboard.exe` | Settings, dictionary manager, statistics UI. |
| `gpy_dict_api.dll` | `ExportDictionary` / `ImportDictionary` for user dictionaries (via `ImmEscape`). |
| `GooglePinyinSet(_x64).exe` | Registers the IME (`ImmInstallIMEW`). |

## Data
- `sysdict.00000` (15 MB) system dictionary, `model.00000` (11.8 MB) language model used to form sentences, `english`, `bihua` (stroke input), `component`, `customtoken`, and cell dictionaries (proverbs, poetry, place names). Proprietary binary formats with a shared header; **not reused**.
- User data: `userdict` (learned words), settings in `HKCU\Software\Google\Google Pinyin 2`.

## Sync
Registry values `SyncEmail`, `SyncAuthToken`, `SyncMID`, `SyncInterval`, `SyncLanguageModel` and the `goopy` service in Google Accounts URLs show it synced the user dictionary and personal language model through **Google Account ClientLogin**, an API Google shut down in 2015. That is one reason the product cannot work today.

## What the rewrite keeps and changes
| Google Pinyin | Rust Pinyin |
|---|---|
| IMM32 `.ime` + TSF | TSF only (the path Windows 8-11 use for all apps, including Store apps) |
| Service process + shared memory | Memory-mapped dictionary files, shared through the OS page cache; no IPC, no extra process |
| Proprietary dictionary + n-gram model | Open rime-ice dictionary (890k words) and unigram sentence forming with user boosts |
| Learned words in a binary user dict | Plain-text `userdict.tsv` + append-only journal (safe with many apps at once) |
| ClientLogin sync | OAuth 2.0 + Google Drive API (`drive.file` scope) |
| Cloud cell dictionaries from Google | Configurable sources: rime-ice updates and Sogou's weekly popular-new-words list |
| Lua extensions, skins, stroke input | Not carried over (yet) |
