//! The text service: receives keys from TSF, drives the typing session and writes
//! the composition and committed text into the document.

use crate::candwin::{CandidateWindow, View};
use crate::display::{AttributeEnum, InputAttribute};
use crate::edit::EditSession;
use crate::keys;
use crate::langbar::{cmd, track_menu, ButtonEvent, ModeButton, ModeState};
use crate::punctpad::PunctPad;
use pinyin_core::{default_dirs, Engine, Script, Session, Settings, SwitchKey};
use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::SystemTime;
use windows::core::{implement, ComObject, IUnknownImpl, Interface, Ref, Result, BOOL, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, E_UNEXPECTED, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LSHIFT, VK_OEM_PERIOD, VK_RCONTROL, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::TextServices::*;

/// One engine per process, shared by every text service instance (one per UI
/// thread). Dictionaries are memory-mapped, so processes share the big files too.
fn engine() -> MutexGuard<'static, Engine> {
    static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
    let m = ENGINE.get_or_init(|| {
        let (sys, user) = default_dirs();
        Mutex::new(Engine::load(&sys, &user))
    });
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Which modifier tap is in progress (pressed with no other key yet).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tap {
    None,
    LeftShift,
    RightShift,
    Ctrl,
}

struct Inner {
    thread_mgr: Option<ITfThreadMgr>,
    client_id: u32,
    thread_mgr_cookie: Option<u32>,
    composition: Option<ITfComposition>,
    session: Session,
    window: Option<CandidateWindow>,
    pad: Option<PunctPad>,
    button: Option<ComObject<ModeButton>>,
    tap: Tap,
    attr_atom: Option<u32>,
    user_dir: PathBuf,
    settings_stamp: Option<SystemTime>,
}

#[implement(ITfTextInputProcessorEx, ITfKeyEventSink, ITfCompositionSink, ITfThreadMgrEventSink, ITfDisplayAttributeProvider)]
pub struct TextService {
    inner: crate::sta::Sta<RefCell<Inner>>,
}

impl TextService {
    pub fn new() -> Self {
        crate::dll::REFS.fetch_add(1, Ordering::SeqCst);
        let (_, user_dir) = default_dirs();
        TextService {
            inner: crate::sta::Sta::new(RefCell::new(Inner {
                thread_mgr: None,
                client_id: 0,
                thread_mgr_cookie: None,
                composition: None,
                session: Session::new(Settings::load(&user_dir)),
                window: None,
                pad: None,
                button: None,
                tap: Tap::None,
                attr_atom: None,
                settings_stamp: Settings::stamp(&user_dir),
                user_dir,
            })),
        }
    }
}

impl Drop for TextService {
    fn drop(&mut self) {
        crate::dll::REFS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Key diagnostics: written to %APPDATA%\\RustPinyin\\keylog.txt only when
/// that file already exists (create an empty one to turn it on).
fn keylog(msg: &str) {
    use std::io::Write;
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let path = PATH.get_or_init(|| {
        let p = default_dirs().1.join("keylog.txt");
        p.exists().then_some(p)
    });
    if let Some(p) = path {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(p) {
            let pid = std::process::id();
            let _ = writeln!(f, "{pid} {msg}");
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn i4_variant(v: i32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_I4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { lVal: v },
            }),
        },
    }
}

/// The system caret of the focused window, in screen coordinates.
fn caret_rect() -> RECT {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetGUIThreadInfo, GUITHREADINFO};
    unsafe {
        let mut gti = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(0, &mut gti).is_ok() && !gti.hwndCaret.is_invalid() {
            let mut tl = POINT { x: gti.rcCaret.left, y: gti.rcCaret.top };
            let mut br = POINT { x: gti.rcCaret.right, y: gti.rcCaret.bottom };
            let _ = ClientToScreen(gti.hwndCaret, &mut tl);
            let _ = ClientToScreen(gti.hwndCaret, &mut br);
            return RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        RECT { left: p.x, top: p.y, right: p.x, bottom: p.y + 16 }
    }
}

/// Moves the caret to the end of `range`.
unsafe fn caret_to_end(ec: u32, ctx: &ITfContext, range: &ITfRange) -> Result<()> {
    let r = range.Clone()?;
    r.Collapse(ec, TF_ANCHOR_END)?;
    let sel = TF_SELECTION {
        range: ManuallyDrop::new(Some(r)),
        style: TF_SELECTIONSTYLE { ase: TF_AE_NONE, fInterimChar: false.into() },
    };
    let res = ctx.SetSelection(ec, std::slice::from_ref(&sel));
    drop(ManuallyDrop::into_inner(sel.range));
    res
}

/// The install folder (the DLL lives in its x64 or x86 subfolder).
fn install_dir() -> Option<PathBuf> {
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetModuleFileNameW(Some(crate::dll::module().into()), &mut buf) } as usize;
    let p = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    Some(p.parent()?.parent()?.to_path_buf())
}

/// Opens the settings app, optionally straight into an action.
fn launch_settings(arg: Option<&str>) {
    let Some(dir) = install_dir() else { return };
    let mut c = std::process::Command::new(dir.join("RustPinyinSettings.exe"));
    if let Some(a) = arg {
        c.arg(a);
    }
    let _ = c.spawn();
}

impl TextService_Impl {
    fn this(&self) -> ComObject<TextService> {
        self.to_object()
    }

    /// Starts an edit session that brings the document in line with the session:
    /// commits finished text, updates the composition, moves the candidate window.
    fn sync_document(&self, ctx: &ITfContext) -> Result<()> {
        let client_id = self.inner.borrow().client_id;
        let this = self.this();
        let ctx2 = ctx.clone();
        let es = EditSession::create(move |ec| this.update_document(ec, &ctx2));
        // SAFETY: ctx is a live context; es is a valid edit session.
        unsafe { ctx.RequestEditSession(client_id, &es, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE)?.ok() }
    }

    fn update_document(&self, ec: u32, ctx: &ITfContext) -> Result<()> {
        let (commit, composing, preedit, attr) = {
            let mut i = self.inner.borrow_mut();
            (i.session.take_commit(), i.session.is_composing(), i.session.preedit(), i.attr_atom)
        };
        unsafe {
            if let Some(text) = commit {
                let comp = self.inner.borrow_mut().composition.take();
                if let Some(comp) = comp {
                    let range = comp.GetRange()?;
                    range.SetText(ec, 0, &wide(&text))?;
                    if let Ok(prop) = ctx.GetProperty(&GUID_PROP_ATTRIBUTE) {
                        let _ = prop.Clear(ec, &range);
                    }
                    caret_to_end(ec, ctx, &range)?;
                    comp.EndComposition(ec)?;
                } else {
                    let ias: ITfInsertAtSelection = ctx.cast()?;
                    let range = ias.InsertTextAtSelection(ec, INSERT_TEXT_AT_SELECTION_FLAGS(0), &wide(&text))?;
                    caret_to_end(ec, ctx, &range)?;
                }
            }

            if composing {
                let existing = self.inner.borrow().composition.clone();
                let comp = match existing {
                    Some(c) => c,
                    None => {
                        let ias: ITfInsertAtSelection = ctx.cast()?;
                        let range = ias.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
                        let cc: ITfContextComposition = ctx.cast()?;
                        let sink: ITfCompositionSink = self.to_interface();
                        let c = cc.StartComposition(ec, &range, &sink)?;
                        self.inner.borrow_mut().composition = Some(c.clone());
                        c
                    }
                };
                let range = comp.GetRange()?;
                range.SetText(ec, 0, &wide(&preedit))?;
                if let (Some(atom), Ok(prop)) = (attr, ctx.GetProperty(&GUID_PROP_ATTRIBUTE)) {
                    let v = i4_variant(atom as i32);
                    let _ = prop.SetValue(ec, &range, &v);
                }
                caret_to_end(ec, ctx, &range)?;

                let mut rect = RECT::default();
                let mut clipped = BOOL::default();
                if let Ok(view) = ctx.GetActiveView() {
                    let _ = view.GetTextExt(ec, &range, &mut rect, &mut clipped);
                }
                if rect.right == rect.left && rect.bottom == rect.top {
                    // Some apps report no layout yet; fall back to the caret.
                    rect = caret_rect();
                }
                self.show_candidates(rect);
            } else {
                let comp = self.inner.borrow_mut().composition.take();
                if let Some(comp) = comp {
                    // Composition cancelled (Escape/Backspace): remove the preedit.
                    let range = comp.GetRange()?;
                    range.SetText(ec, 0, &[])?;
                    comp.EndComposition(ec)?;
                }
                self.hide_candidates();
            }
        }
        Ok(())
    }

    fn show_candidates(&self, anchor: RECT) {
        let i = self.inner.borrow();
        let Some(w) = &i.window else { return };
        let pv = i.session.page_view();
        let view = View {
            pinyin: i.session.remaining_display().to_string(),
            items: pv.items.iter().map(|c| c.text.clone()).collect(),
            highlight: pv.highlight,
            has_prev: pv.has_prev,
            has_next: pv.has_next,
        };
        w.show(view, anchor);
    }

    fn hide_candidates(&self) {
        if let Some(w) = &self.inner.borrow().window {
            w.hide();
        }
    }

    fn flash(&self, text: &str) {
        if let Some(w) = &self.inner.borrow().window {
            w.flash(text, caret_rect());
        }
    }

    fn mode_state(&self) -> ModeState {
        let i = self.inner.borrow();
        ModeState {
            chinese: i.session.is_chinese(),
            script: i.session.settings.script,
            full_width_punct: i.session.settings.full_width_punct,
        }
    }

    /// Pushes the current mode to the taskbar button and the TSF compartments.
    fn publish_mode(&self) {
        let s = self.mode_state();
        let (button, tm, tid) = {
            let i = self.inner.borrow();
            (i.button.clone(), i.thread_mgr.clone(), i.client_id)
        };
        if let Some(b) = button {
            b.set_state(s);
        }
        if let Some(tm) = tm {
            unsafe {
                if let Ok(cm) = tm.cast::<ITfCompartmentMgr>() {
                    if let Ok(c) = cm.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) {
                        let v = i4_variant(if s.chinese { TF_CONVERSIONMODE_NATIVE as i32 } else { 0 });
                        let _ = c.SetValue(tid, &v);
                    }
                    if let Ok(c) = cm.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                        let _ = c.SetValue(tid, &i4_variant(1));
                    }
                }
            }
        }
    }

    /// Reloads settings.ini if another app or the settings window changed it.
    fn reload_settings_if_changed(&self) {
        let mut i = self.inner.borrow_mut();
        let stamp = Settings::stamp(&i.user_dir);
        if stamp != i.settings_stamp {
            i.settings_stamp = stamp;
            let s = Settings::load(&i.user_dir);
            i.session.set_settings(s);
            drop(i);
            self.publish_mode();
        }
    }

    /// Saves a settings change so every app (and the next session) uses it.
    fn change_settings(&self, f: impl FnOnce(&mut Settings)) {
        {
            let mut i = self.inner.borrow_mut();
            let mut s = i.session.settings.clone();
            f(&mut s);
            let _ = s.save(&i.user_dir);
            i.settings_stamp = Settings::stamp(&i.user_dir);
            i.session.set_settings(s);
        }
        self.publish_mode();
    }

    fn toggle_mode(&self, ctx: Option<&ITfContext>) {
        let (composing, chinese) = {
            let mut i = self.inner.borrow_mut();
            let was = i.session.is_composing();
            i.session.toggle_mode();
            (was, i.session.is_chinese())
        };
        if composing {
            let ctx = ctx.cloned().or_else(|| self.composition_context());
            if let Some(ctx) = ctx {
                let _ = self.sync_document(&ctx);
            }
        }
        // Windows does not show this mode by itself while typing; flash it.
        let script = self.inner.borrow().session.settings.script;
        self.flash(match (chinese, script.is_traditional()) {
            (false, _) => "英 English",
            (true, true) => "繁 中文",
            (true, false) => "简 中文",
        });
        self.publish_mode();
    }

    fn set_script(&self, script: Script) {
        self.change_settings(|s| s.script = script);
        self.flash(if script.is_traditional() { "繁體中文" } else { "简体中文" });
    }

    fn run_command(&self, id: u32) {
        match id {
            cmd::TOGGLE_MODE => self.toggle_mode(None),
            cmd::SCRIPT_TRAD => self.set_script(Script::Traditional),
            cmd::SCRIPT_TW => self.set_script(Script::TraditionalTw),
            cmd::SCRIPT_HK => self.set_script(Script::TraditionalHk),
            cmd::SCRIPT_SIMP => self.set_script(Script::Simplified),
            cmd::PUNCT => {
                self.change_settings(|s| s.full_width_punct = !s.full_width_punct);
                let on = self.inner.borrow().session.settings.full_width_punct;
                self.flash(if on { "，。 中文標點" } else { ",. English punctuation" });
            }
            cmd::PUNCT_PAD => self.toggle_pad(),
            cmd::SETTINGS => launch_settings(None),
            cmd::IMPORT => launch_settings(Some("--import")),
            cmd::EXPORT => launch_settings(Some("--export")),
            cmd::SYNC => launch_settings(Some("--sync")),
            cmd::UPDATE => launch_settings(Some("--update")),
            cmd::USER_FOLDER => {
                let dir = self.inner.borrow().user_dir.clone();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
            }
            _ => {}
        }
    }

    /// Opens or closes the punctuation keyboard.
    fn toggle_pad(&self) {
        let visible = self.inner.borrow().pad.as_ref().is_some_and(|p| p.is_visible());
        if visible {
            if let Some(p) = &self.inner.borrow().pad {
                p.hide();
            }
            return;
        }
        if self.inner.borrow().pad.is_none() {
            let pad = PunctPad::new();
            if let Some(p) = &pad {
                // The pad holds a reference back to us; dropped in deactivate().
                let this = self.this();
                p.set_on_pick(Some(Box::new(move |sym| {
                    if let Some(sym) = sym {
                        this.insert_text(None, sym);
                    }
                })));
            }
            self.inner.borrow_mut().pad = pad;
        }
        if let Some(p) = &self.inner.borrow().pad {
            p.show(caret_rect());
        }
    }

    fn pad_open(&self) -> bool {
        self.inner.borrow().pad.as_ref().is_some_and(|p| p.is_visible())
    }

    /// The context that has the keyboard focus in this thread.
    fn focused_context(&self) -> Option<ITfContext> {
        let tm = self.inner.borrow().thread_mgr.clone()?;
        unsafe { tm.GetFocus().ok()?.GetTop().ok() }
    }

    /// Types text into the document (committing any composition first).
    fn insert_text(&self, ctx: Option<&ITfContext>, text: &str) {
        {
            let mut i = self.inner.borrow_mut();
            let mut e = engine();
            i.session.insert_text(&mut e, text);
        }
        let ctx = ctx.cloned().or_else(|| self.composition_context()).or_else(|| self.focused_context());
        if let Some(ctx) = ctx {
            let _ = self.sync_document(&ctx);
        }
    }

    fn on_button(&self, e: ButtonEvent) {
        match e {
            ButtonEvent::ToggleMode => self.toggle_mode(None),
            ButtonEvent::Command(id) => self.run_command(id),
            ButtonEvent::ShowMenu(pt) => {
                let owner = self.inner.borrow().window.as_ref().map(|w| w.hwnd());
                if let Some(owner) = owner {
                    let id = track_menu(owner, pt, self.mode_state());
                    if id != 0 {
                        self.run_command(id);
                    }
                }
            }
        }
    }

    /// The context of the current composition, if any.
    fn composition_context(&self) -> Option<ITfContext> {
        let comp = self.inner.borrow().composition.clone()?;
        unsafe { comp.GetRange().ok()?.GetContext().ok() }
    }

    /// Ends a composition without a key (focus moved): keeps the typed text.
    fn abandon_composition(&self) {
        let ctx = self.composition_context();
        self.inner.borrow_mut().session.reset();
        self.hide_candidates();
        let Some(ctx) = ctx else { return };
        let client_id = self.inner.borrow().client_id;
        let this = self.this();
        let es = EditSession::create(move |ec| {
            let comp = this.inner.borrow_mut().composition.take();
            if let Some(comp) = comp {
                unsafe { comp.EndComposition(ec)? };
            }
            Ok(())
        });
        unsafe {
            let _ = ctx.RequestEditSession(client_id, &es, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE);
        }
    }

    fn on_candidate_click(&self, index: usize) {
        {
            let mut i = self.inner.borrow_mut();
            let mut e = engine();
            i.session.choose_on_page(&mut e, index);
        }
        if let Some(ctx) = self.composition_context() {
            let _ = self.sync_document(&ctx);
        }
    }

    fn activate(&self, tm: &ITfThreadMgr, tid: u32) -> Result<()> {
        {
            let mut i = self.inner.borrow_mut();
            i.thread_mgr = Some(tm.clone());
            i.client_id = tid;
        }
        unsafe {
            let source: ITfSource = tm.cast()?;
            let sink: ITfThreadMgrEventSink = self.to_interface();
            let cookie = source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink)?;
            self.inner.borrow_mut().thread_mgr_cookie = Some(cookie);

            let km: ITfKeystrokeMgr = tm.cast()?;
            let ks: ITfKeyEventSink = self.to_interface();
            km.AdviseKeyEventSink(tid, &ks, true)?;

            if let Ok(cats) = CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
                if let Ok(atom) = cats.RegisterGUID(&GUID::from_u128(crate::GUID_DISPLAY_ATTRIBUTE_INPUT)) {
                    self.inner.borrow_mut().attr_atom = Some(atom);
                }
            }
        }
        let window = CandidateWindow::new();
        if let Some(w) = &window {
            // The window holds a reference back to us; dropped in deactivate().
            let this = self.this();
            w.set_on_click(Some(Box::new(move |i| this.on_candidate_click(i))));
        }
        self.inner.borrow_mut().window = window;

        // Taskbar input-mode button (繁/简/英) with the menu.
        let button = ComObject::new(ModeButton::new(self.mode_state()));
        let this = self.this();
        button.set_handler(Some(Box::new(move |e| this.on_button(e))));
        unsafe {
            if let Ok(lbm) = tm.cast::<ITfLangBarItemMgr>() {
                let item: ITfLangBarItem = button.to_interface::<ITfLangBarItemButton>().cast()?;
                let _ = lbm.AddItem(&item);
            }
        }
        self.inner.borrow_mut().button = Some(button);
        self.publish_mode();
        // Load dictionaries now rather than on the first key press.
        drop(engine());
        Ok(())
    }

    fn deactivate(&self) -> Result<()> {
        self.abandon_composition();
        let (tm, tid, cookie, window, button, pad) = {
            let mut i = self.inner.borrow_mut();
            (i.thread_mgr.take(), i.client_id, i.thread_mgr_cookie.take(), i.window.take(), i.button.take(), i.pad.take())
        };
        if let Some(p) = pad {
            p.set_on_pick(None);
            drop(p);
        }
        if let Some(w) = window {
            w.set_on_click(None);
            drop(w);
        }
        if let Some(b) = &button {
            b.set_handler(None);
        }
        if let Some(tm) = tm {
            unsafe {
                if let Some(b) = &button {
                    if let (Ok(lbm), Ok(item)) =
                        (tm.cast::<ITfLangBarItemMgr>(), b.to_interface::<ITfLangBarItemButton>().cast::<ITfLangBarItem>())
                    {
                        let _ = lbm.RemoveItem(&item);
                    }
                }
                if let Ok(km) = tm.cast::<ITfKeystrokeMgr>() {
                    let _ = km.UnadviseKeyEventSink(tid);
                }
                if let (Some(c), Ok(src)) = (cookie, tm.cast::<ITfSource>()) {
                    let _ = src.UnadviseSink(c);
                }
            }
        }
        let _ = engine().user.compact();
        Ok(())
    }

    /// Which tap a modifier key-down starts, given lparam's scan code.
    fn tap_for(vk: u32, lparam: isize) -> Tap {
        let scan = (lparam >> 16) & 0xff;
        if vk == VK_SHIFT.0 as u32 {
            if scan == 0x36 {
                Tap::RightShift
            } else {
                Tap::LeftShift
            }
        } else if vk == VK_LSHIFT.0 as u32 {
            Tap::LeftShift
        } else if vk == VK_RSHIFT.0 as u32 {
            Tap::RightShift
        } else if vk == VK_CONTROL.0 as u32 || vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32 {
            Tap::Ctrl
        } else {
            Tap::None
        }
    }

    fn tap_matches(tap: Tap, key: SwitchKey) -> bool {
        matches!(
            (key, tap),
            (SwitchKey::Shift, Tap::LeftShift | Tap::RightShift)
                | (SwitchKey::LeftShift, Tap::LeftShift)
                | (SwitchKey::RightShift, Tap::RightShift)
                | (SwitchKey::Ctrl, Tap::Ctrl)
        )
    }

    /// Ctrl+Shift+F (Traditional/Simplified) and Ctrl+. (punctuation), as in
    /// Google Pinyin.
    fn hotkey(vk: u32) -> Option<u32> {
        let m = keys::modifiers();
        if !m.ctrl || m.alt {
            return None;
        }
        if m.shift && vk == b'F' as u32 {
            Some(cmd::SCRIPT_TRAD) // toggled in OnKeyDown
        } else if m.shift && vk == b'K' as u32 {
            Some(cmd::PUNCT_PAD)
        } else if !m.shift && vk == VK_OEM_PERIOD.0 as u32 {
            Some(cmd::PUNCT)
        } else {
            None
        }
    }

    /// Is the key of this tap still held down?
    fn tap_key_down(tap: Tap) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
        let vk = match tap {
            Tap::LeftShift => VK_LSHIFT,
            Tap::RightShift => VK_RSHIFT,
            Tap::Ctrl => VK_CONTROL,
            Tap::None => return false,
        };
        unsafe { GetKeyState(vk.0 as i32) < 0 }
    }

    /// A modifier key went up: if it was tapped alone and it is the switch
    /// key, toggle Chinese/English. TSF may deliver a key-up to OnTestKeyUp,
    /// OnKeyUp or both, so this runs from both and acts once.
    fn modifier_up(&self, ctx: Option<&ITfContext>, wparam: WPARAM, lparam: LPARAM) {
        let vk = wparam.0 as u32;
        let tap = Self::tap_for(vk, lparam.0);
        if tap == Tap::None {
            return;
        }
        let (pending, key) = {
            let mut i = self.inner.borrow_mut();
            let p = std::mem::replace(&mut i.tap, Tap::None);
            (p, i.session.settings.switch_key)
        };
        keylog(&format!("up vk={vk:#x} tap={tap:?} pending={pending:?} switch={key:?}"));
        if pending == tap && Self::tap_matches(tap, key) {
            self.toggle_mode(ctx);
        }
    }

    fn test_key(&self, wparam: WPARAM, lparam: LPARAM) -> bool {
        let vk = wparam.0 as u32;
        let tap = Self::tap_for(vk, lparam.0);
        if tap != Tap::None {
            let mut i = self.inner.borrow_mut();
            // A modifier going down: a tap if released before any other key.
            // (Key repeat sends more downs of the same key; keep the tap.)
            if i.tap != tap {
                i.tap = if i.tap == Tap::None { tap } else { Tap::None };
            }
            keylog(&format!("down vk={vk:#x} tap={:?}", i.tap));
            return false;
        }
        // Some apps never pass the modifier's key-up to input methods. If a tap
        // is still pending but its key is no longer held, it was a tap: switch
        // now, before this key is typed.
        let (pending, key) = {
            let mut i = self.inner.borrow_mut();
            (std::mem::replace(&mut i.tap, Tap::None), i.session.settings.switch_key)
        };
        if pending != Tap::None && !Self::tap_key_down(pending) && Self::tap_matches(pending, key) {
            keylog(&format!("late tap {pending:?} before vk={vk:#x}"));
            self.toggle_mode(None);
        }
        let i = self.inner.borrow_mut();
        if vk == VK_CAPITAL.0 as u32 && i.session.settings.switch_key == SwitchKey::CapsLock {
            return true;
        }
        if Self::hotkey(vk).is_some() {
            return true;
        }
        let caps_ignored = i.session.settings.switch_key == SwitchKey::CapsLock;
        let key = keys::translate(vk, lparam.0, caps_ignored);
        drop(i);
        if let Some(k) = key {
            if self.pad_key(k).is_some() {
                return true;
            }
        }
        let i = self.inner.borrow();
        match key {
            Some(k) => i.session.wants(k, keys::modifiers()),
            None => false,
        }
    }

    /// What a key does while the punctuation keyboard is open (and nothing is
    /// being composed): Some(Some(symbol)) types it, Some(None) closes the pad.
    fn pad_key(&self, k: pinyin_core::Key) -> Option<Option<&'static str>> {
        if !self.pad_open() || self.inner.borrow().session.is_composing() {
            return None;
        }
        let m = keys::modifiers();
        if m.ctrl || m.alt {
            return None;
        }
        match k {
            pinyin_core::Key::Escape => Some(None),
            pinyin_core::Key::Char(c) => crate::punctpad::symbol_for(c).map(Some),
            _ => None,
        }
    }
}

impl ITfTextInputProcessor_Impl for TextService_Impl {
    fn Activate(&self, ptim: Ref<ITfThreadMgr>, tid: u32) -> Result<()> {
        let tm = ptim.ok()?;
        self.activate(tm, tid)
    }
    fn Deactivate(&self) -> Result<()> {
        self.deactivate()
    }
}

impl ITfTextInputProcessorEx_Impl for TextService_Impl {
    fn ActivateEx(&self, ptim: Ref<ITfThreadMgr>, tid: u32, _flags: u32) -> Result<()> {
        let tm = ptim.ok()?;
        self.activate(tm, tid)
    }
}

impl ITfKeyEventSink_Impl for TextService_Impl {
    fn OnSetFocus(&self, foreground: BOOL) -> Result<()> {
        if !foreground.as_bool() {
            self.hide_candidates();
            if let Some(p) = &self.inner.borrow().pad {
                p.hide();
            }
        } else {
            engine().refresh();
            self.reload_settings_if_changed();
            self.publish_mode();
        }
        Ok(())
    }

    fn OnTestKeyDown(&self, _pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        Ok(self.test_key(wparam, lparam).into())
    }

    fn OnKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        if !self.test_key(wparam, lparam) {
            return Ok(false.into());
        }
        let vk = wparam.0 as u32;
        if vk == VK_CAPITAL.0 as u32 {
            self.toggle_mode(pic.ok().ok());
            // Let Caps Lock through so its light stays in step.
            return Ok(false.into());
        }
        if let Some(c) = Self::hotkey(vk) {
            if c == cmd::SCRIPT_TRAD {
                let cur = self.inner.borrow().session.settings.script;
                self.set_script(if cur.is_traditional() { Script::Simplified } else { Script::Traditional });
            } else {
                self.run_command(c);
            }
            return Ok(true.into());
        }
        if !self.inner.borrow().session.is_composing() {
            self.reload_settings_if_changed();
        }
        let caps_ignored = self.inner.borrow().session.settings.switch_key == SwitchKey::CapsLock;
        let Some(key) = keys::translate(vk, lparam.0, caps_ignored) else { return Ok(false.into()) };
        match self.pad_key(key) {
            Some(Some(sym)) => {
                self.insert_text(pic.ok().ok(), sym);
                return Ok(true.into());
            }
            Some(None) => {
                if let Some(p) = &self.inner.borrow().pad {
                    p.hide();
                }
                return Ok(true.into());
            }
            None => {}
        }
        let handled = {
            let mut i = self.inner.borrow_mut();
            let mut e = engine();
            i.session.process(&mut e, key, keys::modifiers())
        };
        if handled {
            if let Ok(ctx) = pic.ok() {
                self.sync_document(ctx)?;
            }
        }
        Ok(handled.into())
    }

    fn OnTestKeyUp(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        // Tapping the switch key alone toggles Chinese/English. The key-up itself
        // is passed on so apps never see the modifier stuck down.
        self.modifier_up(pic.ok().ok(), wparam, lparam);
        Ok(false.into())
    }

    fn OnKeyUp(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        self.modifier_up(pic.ok().ok(), wparam, lparam);
        Ok(false.into())
    }

    fn OnPreservedKey(&self, _pic: Ref<ITfContext>, _rguid: *const GUID) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl ITfCompositionSink_Impl for TextService_Impl {
    fn OnCompositionTerminated(&self, _ec: u32, _comp: Ref<ITfComposition>) -> Result<()> {
        // The app ended the composition (clicked elsewhere, etc.).
        let mut i = self.inner.borrow_mut();
        i.composition = None;
        i.session.reset();
        drop(i);
        self.hide_candidates();
        Ok(())
    }
}

impl ITfThreadMgrEventSink_Impl for TextService_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnSetFocus(&self, _focus: Ref<ITfDocumentMgr>, _prev: Ref<ITfDocumentMgr>) -> Result<()> {
        if self.inner.borrow().composition.is_some() {
            self.abandon_composition();
        } else {
            self.hide_candidates();
        }
        Ok(())
    }
    fn OnPushContext(&self, _pic: Ref<ITfContext>) -> Result<()> {
        Ok(())
    }
    fn OnPopContext(&self, _pic: Ref<ITfContext>) -> Result<()> {
        Ok(())
    }
}

impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(AttributeEnum::create())
    }
    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        if guid.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: checked non-null.
        if unsafe { *guid } == GUID::from_u128(crate::GUID_DISPLAY_ATTRIBUTE_INPUT) {
            Ok(InputAttribute.into())
        } else {
            Err(E_UNEXPECTED.into())
        }
    }
}
