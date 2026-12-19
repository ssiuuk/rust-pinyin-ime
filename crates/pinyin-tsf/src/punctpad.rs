//! The punctuation keyboard: a small non-activating window with Chinese
//! punctuation laid out like the keyboard. Click a symbol, or press the key
//! shown on it, to type it. Opened and closed with Ctrl+Shift+K (or Esc).

use std::cell::RefCell;
use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: PCWSTR = w!("RustPinyinPunctuationPad");

/// The keys, row by row, as on a QWERTY keyboard, with the symbol each types.
pub const KEYS: [&[(char, &str)]; 4] = [
    &[('1', "，"), ('2', "。"), ('3', "、"), ('4', "；"), ('5', "："), ('6', "？"), ('7', "！"), ('8', "……"), ('9', "——"), ('0', "·")],
    &[('q', "「"), ('w', "」"), ('e', "『"), ('r', "』"), ('t', "（"), ('y', "）"), ('u', "【"), ('i', "】"), ('o', "《"), ('p', "》")],
    &[('a', "“"), ('s', "”"), ('d', "‘"), ('f', "’"), ('g', "〈"), ('h', "〉"), ('j', "〔"), ('k', "〕"), ('l', "～")],
    &[('z', "￥"), ('x', "＠"), ('c', "＃"), ('v', "％"), ('b', "＆"), ('n', "※"), ('m', "〇")],
];

/// The symbol for a typed key, if it is on the pad.
pub fn symbol_for(key: char) -> Option<&'static str> {
    let key = key.to_ascii_lowercase();
    KEYS.iter().flat_map(|r| r.iter()).find(|(k, _)| *k == key).map(|(_, s)| *s)
}

struct State {
    cells: Vec<(RECT, &'static str)>,
    close: RECT,
    title: RECT,
    on_pick: Option<Box<dyn Fn(Option<&'static str>)>>,
}

pub struct PunctPad {
    hwnd: HWND,
    state: Box<RefCell<State>>,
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
            hCursor: unsafe { LoadCursorW(None, IDC_HAND).unwrap_or_default() },
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });
}

fn inside(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

impl PunctPad {
    pub fn new() -> Option<Self> {
        register_class();
        let state = Box::new(RefCell::new(State { cells: Vec::new(), close: RECT::default(), title: RECT::default(), on_pick: None }));
        // SAFETY: the class is registered; the state box outlives the window.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME,
                w!("標點 Punctuation"),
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
        Some(PunctPad { hwnd, state })
    }

    /// The callback gets the symbol picked, or None when the pad is closed.
    pub fn set_on_pick(&self, f: Option<Box<dyn Fn(Option<&'static str>)>>) {
        self.state.borrow_mut().on_pick = f;
    }

    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    fn scale(&self) -> f32 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    /// Shows the pad below `anchor` (the caret), kept on screen.
    pub fn show(&self, anchor: RECT) {
        let s = self.scale();
        let px = |v: f32| (v * s).round() as i32;
        let (cell, gap, pad, head) = (px(40.0), px(4.0), px(8.0), px(26.0));
        let mut st = self.state.borrow_mut();
        st.cells.clear();
        for (row, keys) in KEYS.iter().enumerate() {
            // Stagger the rows like a keyboard.
            let indent = pad + row as i32 * px(10.0);
            for (col, (_, sym)) in keys.iter().enumerate() {
                let x = indent + col as i32 * (cell + gap);
                let y = pad + head + row as i32 * (cell + gap);
                st.cells.push((RECT { left: x, top: y, right: x + cell, bottom: y + cell }, sym));
            }
        }
        let width = pad * 2 + 10 * cell + 9 * gap + px(30.0);
        let height = pad * 2 + head + 4 * cell + 3 * gap;
        st.close = RECT { left: width - pad - px(22.0), top: pad - px(2.0), right: width - pad, bottom: pad + px(20.0) };
        st.title = RECT { left: 0, top: 0, right: st.close.left, bottom: pad + head };
        drop(st);
        unsafe {
            let mut x = anchor.left;
            let mut y = anchor.bottom + px(48.0);
            let mon = MonitorFromPoint(POINT { x: anchor.left, y: anchor.bottom }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let wa = mi.rcWork;
                x = x.clamp(wa.left, (wa.right - width).max(wa.left));
                if y + height > wa.bottom {
                    y = (anchor.top - height - px(8.0)).max(wa.top);
                }
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for PunctPad {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn font(px: f32, scale: f32) -> HFONT {
    unsafe {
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
            w!("Microsoft JhengHei UI"),
        )
    }
}

fn paint(hwnd: HWND, st: &State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
        let old_bmp = SelectObject(mem, bmp.into());
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let th = crate::candwin::theme();
        let big = font(20.0, scale);
        let small = font(11.0, scale);
        let title = font(13.0, scale);

        let bg = CreateSolidBrush(th.bg);
        FillRect(mem, &rc, bg);
        let _ = DeleteObject(bg.into());
        let pen = CreatePen(PS_SOLID, 1, th.border);
        let old_pen = SelectObject(mem, pen.into());
        let old_brush = SelectObject(mem, GetStockObject(NULL_BRUSH));
        let _ = Rectangle(mem, 0, 0, rc.right, rc.bottom);
        SetBkMode(mem, TRANSPARENT);

        SelectObject(mem, title.into());
        SetTextColor(mem, th.dim);
        let pad = (8.0 * scale) as i32;
        let _ = TextOutW(mem, pad, pad, &wide("標點符號 Punctuation   (Ctrl+Shift+K / Esc 關閉 close)"));
        let mut close = st.close;
        let _ = DrawTextW(mem, &mut wide("✕"), &mut close, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

        let radius = (6.0 * scale) as i32;
        let keys = KEYS.iter().flat_map(|r| r.iter());
        for ((r, sym), (key, _)) in st.cells.iter().zip(keys) {
            let _ = RoundRect(mem, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(mem, small.into());
            SetTextColor(mem, th.dim);
            let _ = TextOutW(mem, r.left + (3.0 * scale) as i32, r.top + (1.0 * scale) as i32, &wide(&key.to_ascii_uppercase().to_string()));
            SelectObject(mem, big.into());
            SetTextColor(mem, th.text);
            let mut cell = *r;
            cell.top += (4.0 * scale) as i32;
            let _ = DrawTextW(mem, &mut wide(sym), &mut cell, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        SelectObject(mem, old_brush);
        SelectObject(mem, old_pen);
        let _ = DeleteObject(pen.into());

        let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = DeleteObject(big.into());
        let _ = DeleteObject(small.into());
        let _ = DeleteObject(title.into());
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT if !ptr.is_null() => {
            if let Ok(st) = (*ptr).try_borrow() {
                paint(hwnd, &st);
                return LRESULT(0);
            }
        }
        // Drag the pad by its title row (moving doesn't activate it).
        WM_NCHITTEST if !ptr.is_null() => {
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            if let Ok(st) = (*ptr).try_borrow() {
                if inside(&st.title, pt) {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            return LRESULT(HTCLIENT as isize);
        }
        WM_LBUTTONUP if !ptr.is_null() => {
            let pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let pick = (*ptr).try_borrow().ok().and_then(|st| {
                if inside(&st.close, pt) {
                    Some(None)
                } else {
                    st.cells.iter().find(|(r, _)| inside(r, pt)).map(|(_, s)| Some(*s))
                }
            });
            if let Some(pick) = pick {
                if pick.is_none() {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                // Take the callback out while it runs: it may re-enter show()/hide().
                let cb = (*ptr).borrow_mut().on_pick.take();
                if let Some(cb) = cb {
                    cb(pick);
                    let mut st = (*ptr).borrow_mut();
                    if st.on_pick.is_none() {
                        st.on_pick = Some(cb);
                    }
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    #[test]
    fn symbols() {
        assert_eq!(super::symbol_for('1'), Some("，"));
        assert_eq!(super::symbol_for('Q'), Some("「"));
        assert_eq!(super::symbol_for(';'), None);
    }
}
