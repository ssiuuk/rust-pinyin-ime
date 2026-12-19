//! The input-mode button: the "繁 / 简 / 英" icon Windows shows in the taskbar
//! next to the language indicator. Left click switches Chinese/English; right
//! click opens the Rust Pinyin menu (script, punctuation, settings, dictionary,
//! Google Drive, updates).

use crate::sta::Sta;
use pinyin_core::Script;
use std::cell::{Cell, RefCell};
use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, BSTR, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, POINT, RECT};
use windows::Win32::System::Ole::{CONNECT_E_ADVISELIMIT, CONNECT_E_CANNOTCONNECT, CONNECT_E_NOCONNECTION};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Menu command ids, shared by the taskbar menu and the legacy language bar.
pub mod cmd {
    pub const TOGGLE_MODE: u32 = 1;
    pub const SCRIPT_TRAD: u32 = 10;
    pub const SCRIPT_TW: u32 = 11;
    pub const SCRIPT_HK: u32 = 12;
    pub const SCRIPT_SIMP: u32 = 13;
    pub const PUNCT: u32 = 20;
    pub const PUNCT_PAD: u32 = 21;
    pub const SETTINGS: u32 = 30;
    pub const IMPORT: u32 = 31;
    pub const EXPORT: u32 = 32;
    pub const SYNC: u32 = 33;
    pub const UPDATE: u32 = 34;
    pub const USER_FOLDER: u32 = 35;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ModeState {
    pub chinese: bool,
    pub script: Script,
    pub full_width_punct: bool,
}

pub enum MenuEntry {
    Item { id: u32, label: &'static str, checked: bool, radio: bool },
    Separator,
}

pub fn menu_entries(s: ModeState) -> Vec<MenuEntry> {
    use MenuEntry::*;
    vec![
        Item { id: cmd::TOGGLE_MODE, label: "中文輸入  Chinese mode\tShift", checked: s.chinese, radio: false },
        Separator,
        Item { id: cmd::SCRIPT_TRAD, label: "繁體中文  Traditional", checked: s.script == Script::Traditional, radio: true },
        Item { id: cmd::SCRIPT_TW, label: "繁體中文（台灣）  Traditional, Taiwan", checked: s.script == Script::TraditionalTw, radio: true },
        Item { id: cmd::SCRIPT_HK, label: "繁體中文（香港）  Traditional, Hong Kong", checked: s.script == Script::TraditionalHk, radio: true },
        Item { id: cmd::SCRIPT_SIMP, label: "简体中文  Simplified", checked: s.script == Script::Simplified, radio: true },
        Separator,
        Item { id: cmd::PUNCT, label: "中文標點  Chinese punctuation\tCtrl+.", checked: s.full_width_punct, radio: false },
        Item { id: cmd::PUNCT_PAD, label: "標點符號鍵盤  Punctuation keyboard\tCtrl+Shift+K", checked: false, radio: false },
        Separator,
        Item { id: cmd::IMPORT, label: "匯入詞庫…  Import dictionary…", checked: false, radio: false },
        Item { id: cmd::EXPORT, label: "匯出詞庫…  Export dictionary…", checked: false, radio: false },
        Item { id: cmd::SYNC, label: "同步 Google Drive  Sync with Google Drive", checked: false, radio: false },
        Item { id: cmd::UPDATE, label: "更新流行詞  Update popular phrases", checked: false, radio: false },
        Item { id: cmd::USER_FOLDER, label: "開啟使用者資料夾  Open user folder", checked: false, radio: false },
        Separator,
        Item { id: cmd::SETTINGS, label: "設定…  Settings…", checked: false, radio: false },
    ]
}

/// What the button asks the text service to do.
pub enum ButtonEvent {
    ToggleMode,
    /// Right click: show the menu at this screen point.
    ShowMenu(POINT),
    Command(u32),
}

#[implement(ITfLangBarItemButton, ITfSource)]
#[allow(clippy::type_complexity)]
pub struct ModeButton {
    state: Sta<Cell<ModeState>>,
    sink: Sta<RefCell<Option<ITfLangBarItemSink>>>,
    on_event: Sta<RefCell<Option<Box<dyn Fn(ButtonEvent)>>>>,
}

const SINK_COOKIE: u32 = 0x5250_4e59;

impl ModeButton {
    pub fn new(state: ModeState) -> Self {
        ModeButton {
            state: Sta::new(Cell::new(state)),
            sink: Sta::new(RefCell::new(None)),
            on_event: Sta::new(RefCell::new(None)),
        }
    }

    pub fn set_handler(&self, f: Option<Box<dyn Fn(ButtonEvent)>>) {
        *self.on_event.borrow_mut() = f;
    }

    /// Updates the icon and tooltip after a mode change.
    pub fn set_state(&self, s: ModeState) {
        if self.state.get() == s {
            return;
        }
        self.state.set(s);
        let sink = self.sink.borrow().clone();
        if let Some(sink) = sink {
            unsafe {
                let _ = sink.OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
            }
        }
    }

    fn emit(&self, e: ButtonEvent) {
        // Take the handler out while it runs: it may call set_state().
        let f = self.on_event.borrow_mut().take();
        if let Some(f) = f {
            f(e);
            let mut slot = self.on_event.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
    }

    fn label(&self) -> &'static str {
        let s = self.state.get();
        if !s.chinese {
            "英"
        } else if s.script.is_traditional() {
            "繁"
        } else {
            "简"
        }
    }
}

fn wide_fixed<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0u16; N];
    for (i, c) in s.encode_utf16().take(N - 1).enumerate() {
        out[i] = c;
    }
    out
}

impl ITfLangBarItem_Impl for ModeButton_Impl {
    fn GetInfo(&self, pinfo: *mut TF_LANGBARITEMINFO) -> Result<()> {
        if pinfo.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: checked non-null.
        unsafe {
            *pinfo = TF_LANGBARITEMINFO {
                clsidService: GUID::from_u128(crate::CLSID_TEXT_SERVICE),
                guidItem: GUID_LBI_INPUTMODE,
                dwStyle: TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY,
                ulSort: 0,
                szDescription: wide_fixed("Rust Pinyin input mode"),
            };
        }
        Ok(())
    }
    fn GetStatus(&self) -> Result<u32> {
        Ok(0)
    }
    fn Show(&self, _fshow: BOOL) -> Result<()> {
        Ok(())
    }
    fn GetTooltipString(&self) -> Result<BSTR> {
        let s = self.state.get();
        let mode = if !s.chinese {
            "English"
        } else {
            match s.script {
                Script::Simplified => "中文 简体 (Simplified)",
                Script::TraditionalTw => "中文 繁體 (Traditional, Taiwan)",
                Script::TraditionalHk => "中文 繁體 (Traditional, Hong Kong)",
                Script::Traditional => "中文 繁體 (Traditional)",
            }
        };
        Ok(BSTR::from(format!("Rust Pinyin: {mode}. Click to switch, right-click for the menu.")))
    }
}

impl ITfLangBarItemButton_Impl for ModeButton_Impl {
    fn OnClick(&self, click: TfLBIClick, pt: &POINT, _area: *const RECT) -> Result<()> {
        if click == TF_LBI_CLK_RIGHT {
            self.emit(ButtonEvent::ShowMenu(*pt));
        } else {
            self.emit(ButtonEvent::ToggleMode);
        }
        Ok(())
    }

    fn InitMenu(&self, pmenu: Ref<ITfMenu>) -> Result<()> {
        // Used by the classic floating language bar.
        let menu = pmenu.ok()?;
        for e in menu_entries(self.state.get()) {
            unsafe {
                match e {
                    MenuEntry::Separator => {
                        menu.AddMenuItem(0, TF_LBMENUF_SEPARATOR, HBITMAP::default(), HBITMAP::default(), &[], std::ptr::null_mut())?
                    }
                    MenuEntry::Item { id, label, checked, radio } => {
                        let flags = match (checked, radio) {
                            (true, true) => TF_LBMENUF_RADIOCHECKED,
                            (true, false) => TF_LBMENUF_CHECKED,
                            _ => 0,
                        };
                        let text: Vec<u16> = label.replace('\t', "  ").encode_utf16().collect();
                        menu.AddMenuItem(id, flags, HBITMAP::default(), HBITMAP::default(), &text, std::ptr::null_mut())?
                    }
                }
            }
        }
        Ok(())
    }

    fn OnMenuSelect(&self, wid: u32) -> Result<()> {
        self.emit(ButtonEvent::Command(wid));
        Ok(())
    }

    fn GetIcon(&self) -> Result<HICON> {
        // TSF takes ownership of the returned icon.
        Ok(make_icon(self.label()))
    }

    fn GetText(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.label()))
    }
}

impl ITfSource_Impl for ModeButton_Impl {
    fn AdviseSink(&self, riid: *const GUID, punk: Ref<IUnknown>) -> Result<u32> {
        if riid.is_null() || unsafe { *riid } != ITfLangBarItemSink::IID {
            return Err(CONNECT_E_CANNOTCONNECT.into());
        }
        if self.sink.borrow().is_some() {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        let sink: ITfLangBarItemSink = punk.ok()?.cast()?;
        *self.sink.borrow_mut() = Some(sink);
        Ok(SINK_COOKIE)
    }

    fn UnadviseSink(&self, cookie: u32) -> Result<()> {
        if cookie != SINK_COOKIE || self.sink.borrow_mut().take().is_none() {
            return Err(CONNECT_E_NOCONNECTION.into());
        }
        Ok(())
    }
}

fn taskbar_is_dark() -> bool {
    let mut light: u32 = 0;
    let mut size = 4u32;
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows::core::w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut _),
            Some(&mut size),
        );
        r.is_err() || light == 0
    }
}

/// Draws a one-character icon in the taskbar's text colour.
pub fn make_icon(text: &str) -> HICON {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let (r, g, b) = if taskbar_is_dark() { (255u32, 255, 255) } else { (0, 0, 0) };
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return HICON::default();
        };
        let old = SelectObject(mem, color.into());
        // Draw white-on-black, then turn brightness into alpha.
        let font = CreateFontW(
            -(size * 15 / 16),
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
            ANTIALIASED_QUALITY,
            0,
            windows::core::w!("Microsoft YaHei UI"),
        );
        let oldf = SelectObject(mem, font.into());
        SetBkColor(mem, windows::Win32::Foundation::COLORREF(0));
        SetTextColor(mem, windows::Win32::Foundation::COLORREF(0x00ff_ffff));
        let mut rc = RECT { left: 0, top: 0, right: size, bottom: size };
        let mut w: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(mem, &mut w, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(mem, oldf);
        let _ = DeleteObject(font.into());
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in px.iter_mut() {
            let a = *p & 0xff; // blue channel = coverage
            // Straight (not premultiplied) BGRA, as icons expect.
            *p = (a << 24) | (r << 16) | (g << 8) | b;
        }
        SelectObject(mem, old);
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        icon
    }
}

/// Shows the menu as a popup and returns the chosen command (0 if none).
pub fn track_menu(owner: windows::Win32::Foundation::HWND, pt: POINT, s: ModeState) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for e in menu_entries(s) {
            match e {
                MenuEntry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                }
                MenuEntry::Item { id, label, checked, .. } => {
                    let w: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
                    let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    let _ = AppendMenuW(menu, flags, id as usize, windows::core::PCWSTR(w.as_ptr()));
                }
            }
        }
        let _ = SetForegroundWindow(owner);
        let r = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0, pt.x, pt.y, owner, None);
        let _ = DestroyMenu(menu);
        r.0 as u32
    }
}
