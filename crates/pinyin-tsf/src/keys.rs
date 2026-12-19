//! Translating Windows virtual keys into session keys.

use pinyin_core::{Key, Modifiers};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub fn modifiers() -> Modifiers {
    // SAFETY: GetKeyState has no preconditions.
    let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk.0 as i32) } < 0;
    Modifiers { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) }
}

pub fn caps_lock_on() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

/// Maps a virtual key to a session key using the active keyboard layout for
/// printable characters.
pub fn translate(vk: u32, lparam: isize, caps_ignored: bool) -> Option<Key> {
    let v = VIRTUAL_KEY(vk as u16);
    let k = match v {
        VK_SPACE => Key::Space,
        VK_RETURN => Key::Enter,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_ESCAPE => Key::Escape,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_TAB => Key::Tab,
        _ => {
            if (vk as u16) >= b'A' as u16 && (vk as u16) <= b'Z' as u16 {
                let m = modifiers();
                let upper = m.shift ^ (caps_lock_on() && !caps_ignored);
                let c = (b'a' + (vk as u8 - b'A')) as char;
                return Some(Key::Char(if upper { c.to_ascii_uppercase() } else { c }));
            }
            let mut state = [0u8; 256];
            unsafe {
                if GetKeyboardState(&mut state).is_err() {
                    return None;
                }
            }
            // Ignore Ctrl so ToUnicode yields the printable character.
            state[VK_CONTROL.0 as usize] = 0;
            state[VK_LCONTROL.0 as usize] = 0;
            state[VK_RCONTROL.0 as usize] = 0;
            let scan = ((lparam >> 16) & 0xff) as u32;
            let mut buf = [0u16; 4];
            // Flag 4: do not change keyboard state (dead keys), Windows 10 1607+.
            let n = unsafe { ToUnicode(vk, scan, Some(&state), &mut buf, 4) };
            if n == 1 {
                let c = char::from_u32(buf[0] as u32)?;
                if c.is_ascii_graphic() {
                    return Some(Key::Char(c));
                }
            }
            return None;
        }
    };
    Some(k)
}
