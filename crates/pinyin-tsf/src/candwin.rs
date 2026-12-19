//! The candidate window: a borderless, non-activating popup drawn with GDI in the
//! Windows 11 style (rounded corners, light/dark theme, accent highlight).

use std::cell::RefCell;
use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: PCWSTR = w!("RustPinyinCandidateWindow");

/// What the window shows.
#[derive(Default, Clone)]
pub struct View {
    pub pinyin: String,
    pub items: Vec<String>,
    pub highlight: usize,
    pub has_prev: bool,
    pub has_next: bool,
}

const FLASH_TIMER: usize = 1;

struct State {
    view: View,
    item_rects: Vec<RECT>,
    on_click: Option<Box<dyn Fn(usize)>>,
}

pub struct CandidateWindow {
    hwnd: HWND,
    state: Box<RefCell<State>>,
}

pub(crate) struct Theme {
    pub bg: COLORREF,
    pub text: COLORREF,
    pub dim: COLORREF,
    pub hl_bg: COLORREF,
    pub hl_text: COLORREF,
    pub border: COLORREF,
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

pub(crate) fn theme() -> Theme {
    let mut light: u32 = 1;
    let mut size = 4u32;
    // SAFETY: valid out buffers for a REG_DWORD.
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut _),
            Some(&mut size),
        );
    }
    if light == 0 {
        Theme {
            bg: rgb(0x2b, 0x2b, 0x2b),
            text: rgb(0xf3, 0xf3, 0xf3),
            dim: rgb(0x9e, 0x9e, 0x9e),
            hl_bg: rgb(0x4c, 0xc2, 0xff),
            hl_text: rgb(0x00, 0x00, 0x00),
            border: rgb(0x45, 0x45, 0x45),
        }
    } else {
        Theme {
            bg: rgb(0xff, 0xff, 0xff),
            text: rgb(0x1a, 0x1a, 0x1a),
            dim: rgb(0x70, 0x70, 0x70),
            hl_bg: rgb(0x00, 0x5f, 0xb8),
            hl_text: rgb(0xff, 0xff, 0xff),
            border: rgb(0xd6, 0xd6, 0xd6),
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn register_class() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW | CS_HREDRAW | CS_VREDRAW | CS_IME,
            lpfnWndProc: Some(wndproc),
            hInstance: crate::dll::module(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });
}

impl CandidateWindow {
    pub fn new() -> Option<Self> {
        register_class();
        let state = Box::new(RefCell::new(State { view: View::default(), item_rects: Vec::new(), on_click: None }));
        // SAFETY: the class is registered; the state box outlives the window
        // (destroyed in Drop before the box).
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(crate::dll::module()),
                None,
            )
        }
        .ok()?;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const RefCell<State> as _);
            let pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const _,
                std::mem::size_of_val(&pref) as u32,
            );
        }
        Some(CandidateWindow { hwnd, state })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn set_on_click(&self, f: Option<Box<dyn Fn(usize)>>) {
        self.state.borrow_mut().on_click = f;
    }

    /// Shows the window under `anchor` (the composition's screen rectangle).
    pub fn show(&self, view: View, anchor: RECT) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), FLASH_TIMER);
        }
        self.state.borrow_mut().view = view;
        let size = self.measure();
        // Keep the window on the monitor's work area; flip above the text if needed.
        let mut x = anchor.left;
        let mut y = anchor.bottom + 4;
        unsafe {
            let mon = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let wa = mi.rcWork;
                if x + size.cx > wa.right {
                    x = wa.right - size.cx;
                }
                if x < wa.left {
                    x = wa.left;
                }
                if y + size.cy > wa.bottom {
                    y = anchor.top - size.cy - 4;
                }
                if y < wa.top {
                    y = wa.top;
                }
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, size.cx, size.cy, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    /// Shows a short message (the input mode) for about a second.
    pub fn flash(&self, text: &str, anchor: RECT) {
        self.show(View { pinyin: text.to_string(), ..Default::default() }, anchor);
        unsafe {
            SetTimer(Some(self.hwnd), FLASH_TIMER, 900, None);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn scale(&self) -> f32 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    fn measure(&self) -> SIZE {
        let hdc = unsafe { GetDC(Some(self.hwnd)) };
        let size = layout(&mut self.state.borrow_mut(), hdc, self.scale());
        unsafe { ReleaseDC(Some(self.hwnd), hdc) };
        size
    }
}

impl Drop for CandidateWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Fonts {
    main: HFONT,
    small: HFONT,
}

impl Fonts {
    fn new(scale: f32) -> Self {
        let make = |px: f32| unsafe {
            CreateFontW(
                -(px * scale).round() as i32,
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
                w!("Microsoft YaHei UI"),
            )
        };
        Fonts { main: make(19.0), small: make(14.0) }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.main.into());
            let _ = DeleteObject(self.small.into());
        }
    }
}

fn text_size(hdc: HDC, s: &str) -> SIZE {
    let mut sz = SIZE::default();
    unsafe {
        let _ = GetTextExtentPoint32W(hdc, &wide(s), &mut sz);
    }
    sz
}

struct Metrics {
    pad: i32,
    gap: i32,
    num_gap: i32,
}

fn metrics(scale: f32) -> Metrics {
    let s = |v: f32| (v * scale).round() as i32;
    Metrics { pad: s(10.0), gap: s(14.0), num_gap: s(4.0) }
}

/// Computes item rectangles and the window size.
fn layout(st: &mut State, hdc: HDC, scale: f32) -> SIZE {
    let fonts = Fonts::new(scale);
    let m = metrics(scale);
    unsafe { SelectObject(hdc, fonts.small.into()) };
    let flash = st.view.items.is_empty();
    if flash {
        unsafe { SelectObject(hdc, fonts.main.into()) };
    }
    let py_size = text_size(hdc, &st.view.pinyin);
    let mut x = m.pad;
    let top = m.pad + py_size.cy + m.num_gap;
    let mut rects = Vec::new();
    let mut line_h = 0;
    for (i, item) in st.view.items.iter().enumerate() {
        unsafe { SelectObject(hdc, fonts.small.into()) };
        let num = text_size(hdc, &format!("{}", i + 1));
        unsafe { SelectObject(hdc, fonts.main.into()) };
        let t = text_size(hdc, item);
        let w = num.cx + m.num_gap + t.cx + m.pad;
        line_h = line_h.max(t.cy);
        rects.push(RECT { left: x - m.pad / 2, top, right: x + w - m.pad / 2, bottom: top });
        x += w + m.gap - m.pad;
    }
    let arrows = if st.view.has_prev || st.view.has_next {
        unsafe { SelectObject(hdc, fonts.small.into()) };
        text_size(hdc, " ‹ › ").cx
    } else {
        0
    };
    for r in &mut rects {
        r.top = top - m.num_gap;
        r.bottom = top + line_h + m.num_gap;
    }
    st.item_rects = rects;
    let width = (x + arrows + m.pad).max(py_size.cx + 2 * m.pad);
    let height = if flash { py_size.cy + 2 * m.pad } else { top + line_h + m.pad + m.num_gap };
    SIZE { cx: width, cy: height }
}

fn paint(hwnd: HWND, st: &mut State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        // Double-buffer to avoid flicker while typing.
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
        let old_bmp = SelectObject(mem, bmp.into());
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        layout(st, mem, scale);
        let th = theme();
        let fonts = Fonts::new(scale);
        let m = metrics(scale);

        let bg = CreateSolidBrush(th.bg);
        FillRect(mem, &rc, bg);
        let _ = DeleteObject(bg.into());
        let pen = CreatePen(PS_SOLID, 1, th.border);
        let old_pen = SelectObject(mem, pen.into());
        let old_brush = SelectObject(mem, GetStockObject(NULL_BRUSH));
        let _ = Rectangle(mem, 0, 0, rc.right, rc.bottom);
        SelectObject(mem, old_brush);
        SelectObject(mem, old_pen);
        let _ = DeleteObject(pen.into());

        SetBkMode(mem, TRANSPARENT);
        if st.view.items.is_empty() {
            SelectObject(mem, fonts.main.into());
            SetTextColor(mem, th.text);
            let _ = TextOutW(mem, m.pad, m.pad, &wide(&st.view.pinyin));
        } else {
            SelectObject(mem, fonts.small.into());
            SetTextColor(mem, th.dim);
            let _ = TextOutW(mem, m.pad, m.pad - m.num_gap / 2, &wide(&st.view.pinyin));
        }

        let radius = (6.0 * scale) as i32;
        for (i, item) in st.view.items.iter().enumerate() {
            let r = st.item_rects[i];
            let selected = i == st.view.highlight;
            if selected {
                let b = CreateSolidBrush(th.hl_bg);
                let p = CreatePen(PS_SOLID, 1, th.hl_bg);
                let ob = SelectObject(mem, b.into());
                let op = SelectObject(mem, p.into());
                let _ = RoundRect(mem, r.left, r.top, r.right, r.bottom, radius, radius);
                SelectObject(mem, ob);
                SelectObject(mem, op);
                let _ = DeleteObject(b.into());
                let _ = DeleteObject(p.into());
            }
            let x = r.left + m.pad / 2;
            SelectObject(mem, fonts.small.into());
            SetTextColor(mem, if selected { th.hl_text } else { th.dim });
            let num = format!("{}", i + 1);
            let nsz = text_size(mem, &num);
            SelectObject(mem, fonts.main.into());
            let tsz = text_size(mem, item);
            let base = r.top + m.num_gap;
            SelectObject(mem, fonts.small.into());
            let _ = TextOutW(mem, x, base + (tsz.cy - nsz.cy) / 2, &wide(&num));
            SelectObject(mem, fonts.main.into());
            SetTextColor(mem, if selected { th.hl_text } else { th.text });
            let _ = TextOutW(mem, x + nsz.cx + m.num_gap, base, &wide(item));
        }
        if st.view.has_prev || st.view.has_next {
            SelectObject(mem, fonts.small.into());
            let arrows = format!(" {} {} ", if st.view.has_prev { "‹" } else { " " }, if st.view.has_next { "›" } else { " " });
            let w = text_size(mem, &arrows);
            let last = st.item_rects.last().map(|r| r.top).unwrap_or(m.pad);
            SetTextColor(mem, th.dim);
            let _ = TextOutW(mem, rc.right - m.pad - w.cx, last + m.num_gap * 2, &wide(&arrows));
        }

        let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if wp.0 == FLASH_TIMER => {
            let _ = KillTimer(Some(hwnd), FLASH_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
            return LRESULT(0);
        }
        WM_PAINT if !ptr.is_null() => {
            if let Ok(mut st) = (*ptr).try_borrow_mut() {
                paint(hwnd, &mut st);
                return LRESULT(0);
            }
        }
        WM_LBUTTONUP if !ptr.is_null() => {
            let pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let hit = (*ptr).try_borrow().ok().and_then(|st| {
                st.item_rects.iter().position(|r| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
            });
            if let Some(i) = hit {
                // Take the callback out while it runs: it re-enters show()/hide().
                let cb = (*ptr).borrow_mut().on_click.take();
                if let Some(cb) = cb {
                    cb(i);
                    let mut st = (*ptr).borrow_mut();
                    if st.on_click.is_none() {
                        st.on_click = Some(cb);
                    }
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
