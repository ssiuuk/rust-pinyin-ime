//! Rust Pinyin settings window: output script, switch key, punctuation, page
//! size, dictionary import/export and custom words, Google Drive setup and sync,
//! and online phrase updates.
//!
//! Settings are saved to `settings.ini` as soon as they change; running apps pick
//! them up the next time you start typing. Dictionary, Drive and update actions
//! run `pinyinctl.exe` (installed next to this program) in the background.
//!
//! Started with `--import`, `--export`, `--sync` or `--update` (from the taskbar
//! menu) it opens and runs that action straight away.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The settings window is only available on Windows. Use `pinyinctl` instead.");
}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use pinyin_core::{default_dirs, Script, Settings, SwitchKey};
    use std::cell::RefCell;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT, OPENFILENAMEW,
    };
    use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
    use windows::Win32::UI::WindowsAndMessaging::*;

    const WM_TASK_DONE: u32 = WM_APP + 1;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // Control ids.
    const ID_SCRIPT: i32 = 100;
    const ID_SWITCH: i32 = 101;
    const ID_PUNCT: i32 = 102;
    const ID_ENGLISH_START: i32 = 103;
    const ID_PAGE: i32 = 104;
    /// Fuzzy pinyin checkboxes: ID_FUZZY + index into Fuzzy::OPTIONS.
    const ID_FUZZY: i32 = 110;
    const ID_IMPORT: i32 = 200;
    const ID_EXPORT: i32 = 201;
    const ID_WORD: i32 = 202;
    const ID_PINYIN: i32 = 203;
    const ID_ADD: i32 = 204;
    const ID_DRIVE_SETUP: i32 = 300;
    const ID_SYNC: i32 = 301;
    const ID_BACKUP: i32 = 302;
    const ID_RESTORE: i32 = 303;
    const ID_SIGNOUT: i32 = 304;
    const ID_DRIVE_STATUS: i32 = 305;
    const ID_UPDATE: i32 = 400;
    const ID_STATUS: i32 = 500;
    const ID_CLOSE: i32 = 501;

    const SCRIPTS: [(Script, &str); 4] = [
        (Script::Traditional, "繁體中文 Traditional"),
        (Script::TraditionalTw, "繁體中文（台灣） Traditional, Taiwan"),
        (Script::TraditionalHk, "繁體中文（香港） Traditional, Hong Kong"),
        (Script::Simplified, "简体中文 Simplified"),
    ];

    struct App {
        hwnd: HWND,
        user_dir: PathBuf,
        settings: Settings,
        font: HFONT,
        busy: bool,
        startup_action: Option<i32>,
    }

    thread_local! {
        static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    }

    fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
        APP.with(|a| a.borrow_mut().as_mut().map(f))
    }

    fn wz(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn pinyinctl() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("pinyinctl.exe")))
            .unwrap_or_else(|| PathBuf::from("pinyinctl.exe"))
    }

    pub fn run() {
        // Run by the scheduled task: do the maintenance without any window.
        if std::env::args().nth(1).as_deref() == Some("--maintain") {
            let _ = std::process::Command::new(pinyinctl()).arg("maintain").creation_flags(CREATE_NO_WINDOW).status();
            return;
        }
        let startup_action = std::env::args().nth(1).and_then(|a| match a.as_str() {
            "--import" => Some(ID_IMPORT),
            "--export" => Some(ID_EXPORT),
            "--sync" => Some(ID_SYNC),
            "--update" => Some(ID_UPDATE),
            _ => None,
        });
        // One settings window at a time: bring an existing one forward.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RustPinyinSettings"), PCWSTR::null()) {
                if !h.is_invalid() {
                    let _ = ShowWindow(h, SW_RESTORE);
                    let _ = SetForegroundWindow(h);
                    if let Some(a) = startup_action {
                        let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(a as usize), LPARAM(0));
                    }
                    return;
                }
            }
        }
        let (_, user_dir) = default_dirs();
        let settings = Settings::load(&user_dir);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                hIcon: LoadIconW(Some(hinst.into()), PCWSTR(1 as _)).unwrap_or_default(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                lpszClassName: w!("RustPinyinSettings"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("RustPinyinSettings"),
                w!("Rust Pinyin 設定 Settings"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                100,
                100,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("create window");
            APP.with(|a| {
                *a.borrow_mut() = Some(App { hwnd, user_dir, settings, font: HFONT::default(), busy: false, startup_action })
            });
            build_ui(hwnd);
            let _ = ShowWindow(hwnd, SW_SHOW);
            if let Some(a) = startup_action {
                let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(a as usize), LPARAM(0));
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if !IsDialogMessageW(hwnd, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn child(parent: HWND, class: PCWSTR, text: &str, style: i32, id: i32, x: i32, y: i32, w: i32, h: i32, s: f32) -> HWND {
        let sc = |v: i32| (v as f32 * s).round() as i32;
        let t = wz(text);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR(t.as_ptr()),
            WINDOW_STYLE(style as u32) | WS_CHILD | WS_VISIBLE,
            sc(x),
            sc(y),
            sc(w),
            sc(h),
            Some(parent),
            Some(HMENU(id as isize as *mut _)),
            None,
            None,
        )
        .unwrap_or_default();
        if let Some(font) = with_app(|a| a.font) {
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        hwnd
    }

    unsafe fn build_ui(hwnd: HWND) {
        let dpi = GetDpiForWindow(hwnd);
        let s = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let font = CreateFontW(
            -(12.0 * s).round() as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Microsoft JhengHei UI"),
        );
        with_app(|a| a.font = font);
        let settings = with_app(|a| a.settings.clone()).unwrap_or_default();
        let tab = WS_TABSTOP.0 as i32;
        let btn = BS_PUSHBUTTON | tab;
        let combo = CBS_DROPDOWNLIST | WS_VSCROLL.0 as i32 | tab;
        let check = BS_AUTOCHECKBOX | tab;
        let edit = ES_AUTOHSCROLL | WS_BORDER.0 as i32 | tab;
        let st = 0; // SS_LEFT

        // Typing
        child(hwnd, w!("BUTTON"), "輸入 Typing", BS_GROUPBOX, -1, 12, 8, 456, 196, s);
        child(hwnd, w!("STATIC"), "輸出文字 Output:", st, -1, 24, 32, 150, 20, s);
        let c = child(hwnd, w!("COMBOBOX"), "", combo, ID_SCRIPT, 180, 28, 276, 200, s);
        for (i, (sc, label)) in SCRIPTS.iter().enumerate() {
            let t = wz(label);
            SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
            if *sc == settings.script {
                SendMessageW(c, CB_SETCURSEL, Some(WPARAM(i)), None);
            }
        }
        child(hwnd, w!("STATIC"), "中/英切換 Switch key:", st, -1, 24, 64, 150, 20, s);
        let c = child(hwnd, w!("COMBOBOX"), "", combo, ID_SWITCH, 180, 60, 276, 200, s);
        for (i, k) in SwitchKey::ALL.iter().enumerate() {
            let t = wz(k.label());
            SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
            if *k == settings.switch_key {
                SendMessageW(c, CB_SETCURSEL, Some(WPARAM(i)), None);
            }
        }
        child(hwnd, w!("STATIC"), "每頁候選 Candidates/page:", st, -1, 24, 96, 156, 20, s);
        let c = child(hwnd, w!("COMBOBOX"), "", combo, ID_PAGE, 180, 92, 80, 240, s);
        for n in 3..=9usize {
            let t = wz(&n.to_string());
            SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
        }
        SendMessageW(c, CB_SETCURSEL, Some(WPARAM(settings.page_size.clamp(3, 9) - 3)), None);
        let p = child(hwnd, w!("BUTTON"), "中文標點 Chinese punctuation (Ctrl+.)", check, ID_PUNCT, 24, 124, 240, 22, s);
        set_check(p, settings.full_width_punct);
        let e = child(hwnd, w!("BUTTON"), "預設英文 Start in English", check, ID_ENGLISH_START, 280, 124, 180, 22, s);
        set_check(e, settings.start_in_english);
        child(hwnd, w!("STATIC"), "模糊音 Fuzzy pinyin (treat as the same sound):", st, -1, 24, 152, 420, 20, s);
        for (i, (bit, _, label)) in pinyin_core::syllable::Fuzzy::OPTIONS.iter().enumerate() {
            let h = child(hwnd, w!("BUTTON"), label, check, ID_FUZZY + i as i32, 24 + 62 * i as i32, 174, 60, 22, s);
            set_check(h, settings.fuzzy.has(*bit));
        }

        // Dictionary
        child(hwnd, w!("BUTTON"), "詞庫 Dictionary", BS_GROUPBOX, -1, 12, 212, 456, 100, s);
        child(hwnd, w!("BUTTON"), "匯入 Import…", btn, ID_IMPORT, 24, 234, 140, 28, s);
        child(hwnd, w!("BUTTON"), "匯出 Export…", btn, ID_EXPORT, 172, 234, 140, 28, s);
        child(hwnd, w!("STATIC"), "新詞 Add word:", st, -1, 24, 276, 100, 20, s);
        child(hwnd, w!("EDIT"), "", edit, ID_WORD, 124, 272, 110, 24, s);
        child(hwnd, w!("EDIT"), "", edit, ID_PINYIN, 240, 272, 140, 24, s);
        child(hwnd, w!("BUTTON"), "加入 Add", btn, ID_ADD, 386, 271, 70, 26, s);

        // Google Drive
        child(hwnd, w!("BUTTON"), "Google Drive 同步 Sync", BS_GROUPBOX, -1, 12, 320, 456, 104, s);
        child(hwnd, w!("STATIC"), "", st, ID_DRIVE_STATUS, 24, 342, 432, 20, s);
        child(hwnd, w!("BUTTON"), "設定 Set up…", btn, ID_DRIVE_SETUP, 24, 380, 104, 28, s);
        child(hwnd, w!("BUTTON"), "同步 Sync now", btn, ID_SYNC, 134, 380, 104, 28, s);
        child(hwnd, w!("BUTTON"), "備份 Back up", btn, ID_BACKUP, 244, 380, 70, 28, s);
        child(hwnd, w!("BUTTON"), "還原 Restore", btn, ID_RESTORE, 320, 380, 70, 28, s);
        child(hwnd, w!("BUTTON"), "停用 Turn off", btn, ID_SIGNOUT, 396, 380, 62, 28, s);

        // Updates
        child(hwnd, w!("BUTTON"), "流行詞 Popular phrases", BS_GROUPBOX, -1, 12, 432, 456, 64, s);
        child(hwnd, w!("BUTTON"), "立即更新 Update now", btn, ID_UPDATE, 24, 456, 160, 28, s);
        child(hwnd, w!("STATIC"), "Checked weekly from rime-ice and Sogou.", st, -1, 196, 462, 260, 20, s);

        child(hwnd, w!("STATIC"), "", st, ID_STATUS, 14, 510, 360, 40, s);
        child(hwnd, w!("BUTTON"), "關閉 Close", btn, ID_CLOSE, 384, 510, 84, 28, s);

        // Size the window to fit the client area.
        let mut rc = windows::Win32::Foundation::RECT { left: 0, top: 0, right: (480.0 * s) as i32, bottom: (556.0 * s) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut rc, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, false, WINDOW_EX_STYLE::default(), dpi);
        let _ = SetWindowPos(hwnd, None, 0, 0, rc.right - rc.left, rc.bottom - rc.top, SWP_NOMOVE | SWP_NOZORDER);
        refresh_drive_status();
    }

    unsafe fn set_check(h: HWND, on: bool) {
        SendMessageW(h, BM_SETCHECK, Some(WPARAM(if on { 1 } else { 0 })), None);
    }

    unsafe fn checked(id: i32) -> bool {
        let Some(hwnd) = with_app(|a| a.hwnd) else { return false };
        let h = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        SendMessageW(h, BM_GETCHECK, None, None).0 == 1
    }

    unsafe fn combo_sel(id: i32) -> usize {
        let Some(hwnd) = with_app(|a| a.hwnd) else { return 0 };
        let h = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        SendMessageW(h, CB_GETCURSEL, None, None).0.max(0) as usize
    }

    unsafe fn get_text(id: i32) -> String {
        let Some(hwnd) = with_app(|a| a.hwnd) else { return String::new() };
        let h = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(h, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n]).trim().to_string()
    }

    unsafe fn set_text(id: i32, text: &str) {
        let Some(hwnd) = with_app(|a| a.hwnd) else { return };
        let h = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        let t = wz(text);
        let _ = SetWindowTextW(h, PCWSTR(t.as_ptr()));
    }

    unsafe fn refresh_drive_status() {
        let dir = with_app(|a| a.user_dir.clone()).unwrap_or_default();
        let has_client = dir.join("google_client.json").exists();
        let signed_in = dir.join("google_token.bin").exists();
        let last = std::fs::read_to_string(dir.join("last_sync.txt")).ok().and_then(|s| s.trim().parse::<u64>().ok());
        let folder = pinyin_core::drive_folder::sync_folder(&dir);
        let when = match last {
            Some(t) => format!("Last sync {} UTC. Syncs every 2 hours.", pretty_time(t)),
            None => "Not synced yet.".to_string(),
        };
        if let Some(f) = folder {
            set_text(ID_DRIVE_STATUS, &format!("已連線 Using {}. {when}", f.display()));
            return;
        }
        let text = match (has_client, signed_in) {
            (false, _) | (true, false) => "未設定 Not set up. Click Set up… and choose your Google Drive folder.".to_string(),
            (true, true) => match last {
                Some(t) => format!("已連線 Connected. Last sync {} UTC. Syncs every 2 hours.", pretty_time(t)),
                None => "已連線 Connected. Not synced yet.".to_string(),
            },
        };
        set_text(ID_DRIVE_STATUS, &text);
    }

    fn pretty_time(unix: u64) -> String {
        // "YYYYMMDD-HHMMSS" -> "YYYY-MM-DD HH:MM"
        let s = civil(unix);
        format!("{}-{}-{} {}:{}", &s[0..4], &s[4..6], &s[6..8], &s[9..11], &s[11..13])
    }

    fn civil(unix: u64) -> String {
        let days = (unix / 86400) as i64;
        let secs = unix % 86400;
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
        format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    }

    fn save_settings(f: impl FnOnce(&mut Settings)) {
        let res = with_app(|a| {
            f(&mut a.settings);
            a.settings.save(&a.user_dir)
        });
        let msg = match res {
            Some(Ok(())) => "已儲存 Saved. Applies the next time you start typing.".to_string(),
            Some(Err(e)) => format!("Could not save settings: {e}"),
            None => return,
        };
        unsafe { set_text(ID_STATUS, &msg) };
    }

    /// Runs pinyinctl with `args` on a worker thread; the result comes back as
    /// WM_TASK_DONE.
    fn run_ctl(label: &str, args: Vec<String>) {
        let Some((hwnd, busy)) = with_app(|a| (a.hwnd, a.busy)) else { return };
        if busy {
            unsafe { set_text(ID_STATUS, "Please wait for the current task to finish.") };
            return;
        }
        with_app(|a| a.busy = true);
        unsafe { set_text(ID_STATUS, &format!("{label}…")) };
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            let out = std::process::Command::new(pinyinctl()).args(&args).creation_flags(CREATE_NO_WINDOW).output();
            let (ok, text) = match out {
                Ok(o) => {
                    let mut t = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    if !e.is_empty() {
                        if !t.is_empty() {
                            t.push('\n');
                        }
                        t.push_str(&e);
                    }
                    (o.status.success(), t)
                }
                Err(e) => (false, format!("Could not run pinyinctl.exe: {e}")),
            };
            let boxed = Box::new((ok, text));
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_TASK_DONE,
                    WPARAM(0),
                    LPARAM(Box::into_raw(boxed) as isize),
                );
            }
        });
    }

    unsafe fn file_dialog(save: bool, title: &str, default_name: &str) -> Option<String> {
        let hwnd = with_app(|a| a.hwnd)?;
        let mut buf = [0u16; 1024];
        for (i, c) in default_name.encode_utf16().enumerate().take(1000) {
            buf[i] = c;
        }
        let filter: Vec<u16> = "Word lists (*.tsv;*.txt;*.yaml;*.json)\0*.tsv;*.txt;*.yaml;*.json\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let t = wz(title);
        let ext = wz("tsv");
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: hwnd,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrTitle: PCWSTR(t.as_ptr()),
            lpstrDefExt: PCWSTR(ext.as_ptr()),
            Flags: OFN_EXPLORER | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST },
            ..Default::default()
        };
        let ok = if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) };
        if !ok.as_bool() {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buf[..n]))
    }

    /// Folder picker (the standard Windows one), starting in `start` if given.
    unsafe fn folder_dialog(title: &str, start: Option<&std::path::Path>) -> Option<PathBuf> {
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
            SIGDN_FILESYSPATH,
        };
        let hwnd = with_app(|a| a.hwnd)?;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let t = wz(title);
        let _ = dlg.SetTitle(PCWSTR(t.as_ptr()));
        if let Some(dir) = start {
            let d = wz(&dir.display().to_string());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(d.as_ptr()), None) {
                let _ = dlg.SetFolder(&item);
            }
        }
        dlg.Show(Some(hwnd)).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        path.map(PathBuf::from)
    }

    unsafe fn message(text: &str, caption: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
        let hwnd = with_app(|a| a.hwnd);
        let t = wz(text);
        let c = wz(caption);
        MessageBoxW(hwnd, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), style)
    }

    /// Sync setup: pick the folder that Google Drive for desktop keeps in sync
    /// (normally G:\\My Drive). A RustPinyin folder is used inside it.
    unsafe fn drive_setup() {
        let dir = with_app(|a| a.user_dir.clone()).unwrap_or_default();
        let current = pinyin_core::drive_folder::sync_folder(&dir);
        let start = current
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .or_else(|| pinyin_core::drive_folder::detect_drive_folders().into_iter().next());
        let Some(picked) = folder_dialog("Choose your Google Drive folder (e.g. G:\\My Drive)", start.as_deref()) else { return };
        let target = if picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("RustPinyin")) {
            picked
        } else {
            picked.join("RustPinyin")
        };
        run_ctl("Setting up sync", vec!["drive".into(), "folder".into(), target.display().to_string()]);
    }

    unsafe fn on_command(id: i32, notify: u32) {
        match id {
            ID_SCRIPT if notify == CBN_SELCHANGE => {
                let sc = SCRIPTS[combo_sel(ID_SCRIPT).min(SCRIPTS.len() - 1)].0;
                save_settings(|s| s.script = sc);
            }
            ID_SWITCH if notify == CBN_SELCHANGE => {
                let k = SwitchKey::ALL[combo_sel(ID_SWITCH).min(SwitchKey::ALL.len() - 1)];
                save_settings(|s| s.switch_key = k);
            }
            ID_PAGE if notify == CBN_SELCHANGE => {
                let n = combo_sel(ID_PAGE) + 3;
                save_settings(|s| s.page_size = n);
            }
            ID_PUNCT => {
                let on = checked(ID_PUNCT);
                save_settings(|s| s.full_width_punct = on);
            }
            ID_ENGLISH_START => {
                let on = checked(ID_ENGLISH_START);
                save_settings(|s| s.start_in_english = on);
            }
            id if (ID_FUZZY..ID_FUZZY + 7).contains(&id) => {
                let (bit, _, _) = pinyin_core::syllable::Fuzzy::OPTIONS[(id - ID_FUZZY) as usize];
                let on = checked(id);
                save_settings(|s| {
                    if on {
                        s.fuzzy.0 |= bit
                    } else {
                        s.fuzzy.0 &= !bit
                    }
                });
            }
            ID_IMPORT => {
                if let Some(f) = file_dialog(false, "Import a word list", "") {
                    run_ctl("Importing", vec!["import".into(), f]);
                }
            }
            ID_EXPORT => {
                if let Some(f) = file_dialog(true, "Export your dictionary", "rust-pinyin-words.tsv") {
                    run_ctl("Exporting", vec!["export".into(), f]);
                }
            }
            ID_ADD => {
                let word = get_text(ID_WORD);
                let py = get_text(ID_PINYIN);
                if word.is_empty() {
                    set_text(ID_STATUS, "Type a word, e.g. 張三豐. Pinyin is optional (worked out if left empty).");
                } else {
                    let mut args = vec!["add".to_string(), word];
                    if !py.is_empty() {
                        args.push(py);
                    }
                    run_ctl("Adding", args);
                    set_text(ID_WORD, "");
                    set_text(ID_PINYIN, "");
                }
            }
            ID_DRIVE_SETUP => drive_setup(),
            ID_SYNC => run_ctl("Syncing with Google Drive", vec!["drive".into(), "sync".into()]),
            ID_BACKUP => run_ctl("Backing up to Google Drive", vec!["drive".into(), "backup".into()]),
            ID_RESTORE => {
                if message(
                    "Merge the newest Google Drive backup into your dictionary?",
                    "Restore",
                    MB_OKCANCEL | MB_ICONQUESTION,
                ) == IDOK
                {
                    run_ctl("Restoring", vec!["drive".into(), "restore".into()]);
                }
            }
            ID_SIGNOUT => {
                let dir = with_app(|a| a.user_dir.clone()).unwrap_or_default();
                if pinyin_core::drive_folder::sync_folder(&dir).is_some() {
                    run_ctl("Turning off folder sync", vec!["drive".into(), "folder".into(), "off".into()]);
                } else {
                    run_ctl("Signing out", vec!["drive".into(), "sign-out".into()]);
                }
            }
            ID_UPDATE => run_ctl("Downloading popular phrases", vec!["update".into(), "--force".into()]),
            ID_CLOSE => {
                if let Some(h) = with_app(|a| a.hwnd) {
                    let _ = DestroyWindow(h);
                }
            }
            _ => {}
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_COMMAND => {
                let id = (wp.0 & 0xffff) as i32;
                let notify = ((wp.0 >> 16) & 0xffff) as u32;
                on_command(id, notify);
                LRESULT(0)
            }
            WM_TASK_DONE => {
                // SAFETY: posted by run_ctl with a leaked Box.
                let res = Box::from_raw(lp.0 as *mut (bool, String));
                let (ok, text) = *res;
                with_app(|a| {
                    a.busy = false;
                    a.startup_action = None;
                });
                let short = text.lines().last().unwrap_or("").to_string();
                set_text(ID_STATUS, if ok { if short.is_empty() { "Done." } else { &short } } else { "Failed — see the message." });
                if !ok {
                    message(&text, "Rust Pinyin", MB_OK | MB_ICONWARNING);
                }
                refresh_drive_status();
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC => {
                // Transparent-looking labels on the window background.
                let hdc = HDC(wp.0 as *mut _);
                SetBkMode(hdc, TRANSPARENT);
                LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
