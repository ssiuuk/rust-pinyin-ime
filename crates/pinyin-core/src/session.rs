//! The composition state machine: keys in, preedit text, candidates and commits out.
//!
//! This is platform independent so it can be unit tested; the Windows text service
//! only translates key events and draws what this module reports.

use crate::engine::{Candidate, CandidateKind, Conversion, Engine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable ASCII character as typed (letters, digits, punctuation).
    Char(char),
    Space,
    Enter,
    Backspace,
    Delete,
    Escape,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Tab,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// The key that switches between Chinese and English when tapped alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwitchKey {
    /// Either Shift key (Google Pinyin's default).
    #[default]
    Shift,
    LeftShift,
    RightShift,
    /// Either Ctrl key.
    Ctrl,
    /// Caps Lock (Caps Lock then no longer types capitals).
    CapsLock,
    None,
}

impl SwitchKey {
    pub const ALL: [SwitchKey; 6] =
        [SwitchKey::Shift, SwitchKey::LeftShift, SwitchKey::RightShift, SwitchKey::Ctrl, SwitchKey::CapsLock, SwitchKey::None];

    pub fn as_str(self) -> &'static str {
        match self {
            SwitchKey::Shift => "shift",
            SwitchKey::LeftShift => "lshift",
            SwitchKey::RightShift => "rshift",
            SwitchKey::Ctrl => "ctrl",
            SwitchKey::CapsLock => "capslock",
            SwitchKey::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SwitchKey::Shift => "Shift (either)",
            SwitchKey::LeftShift => "Left Shift",
            SwitchKey::RightShift => "Right Shift",
            SwitchKey::Ctrl => "Ctrl",
            SwitchKey::CapsLock => "Caps Lock",
            SwitchKey::None => "None",
        }
    }

    pub fn parse(s: &str) -> Option<SwitchKey> {
        SwitchKey::ALL.into_iter().find(|k| k.as_str() == s.trim().to_ascii_lowercase())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Candidates per page (1-9).
    pub page_size: usize,
    /// Type Chinese punctuation (，。？) in Chinese mode.
    pub full_width_punct: bool,
    /// Script of the output: Traditional by default.
    pub script: crate::script::Script,
    /// Tapping this key alone switches Chinese/English.
    pub switch_key: SwitchKey,
    /// Start in English mode.
    pub start_in_english: bool,
    /// Fuzzy pinyin options.
    pub fuzzy: crate::syllable::Fuzzy,
}

pub const SETTINGS_FILE: &str = "settings.ini";

impl Settings {
    /// Reads `settings.ini` in the user folder (`page_size=7`,
    /// `full_width_punct=true`). Missing or bad values keep their defaults.
    pub fn load(user_dir: &std::path::Path) -> Self {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(user_dir.join(SETTINGS_FILE)) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match (k.trim(), v.trim()) {
                ("page_size", v) => {
                    if let Ok(n) = v.parse::<usize>() {
                        s.page_size = n.clamp(1, 9);
                    }
                }
                ("full_width_punct", v) => s.full_width_punct = matches!(v, "true" | "1" | "yes"),
                ("script", v) => s.script = crate::script::Script::parse(v).unwrap_or(s.script),
                ("switch_key", v) => s.switch_key = SwitchKey::parse(v).unwrap_or(s.switch_key),
                ("start_in_english", v) => s.start_in_english = matches!(v, "true" | "1" | "yes"),
                ("fuzzy", v) => s.fuzzy = crate::syllable::Fuzzy::parse(v),
                _ => {}
            }
        }
        s
    }

    /// Writes `settings.ini` (atomically, so running apps never read half a file).
    pub fn save(&self, user_dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(user_dir)?;
        let text = format!(
            "# Rust Pinyin settings. Changes apply when you next start typing.\n\
             # script: traditional | traditional-tw | traditional-hk | simplified\n\
             script={}\n\
             # switch_key (tap alone to switch Chinese/English): shift | lshift | rshift | ctrl | capslock | none\n\
             switch_key={}\n\
             start_in_english={}\n\
             page_size={}\n\
             full_width_punct={}\n\
             # fuzzy pinyin, comma separated: z-zh,c-ch,s-sh,n-l,an-ang,en-eng,in-ing\n\
             fuzzy={}\n",
            self.script.as_str(),
            self.switch_key.as_str(),
            self.start_in_english,
            self.page_size,
            self.full_width_punct,
            self.fuzzy.as_string()
        );
        let p = user_dir.join(SETTINGS_FILE);
        let tmp = p.with_extension("ini.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &p).or_else(|_| {
            let _ = std::fs::remove_file(&p);
            std::fs::rename(&tmp, &p)
        })
    }

    /// Modification stamp of the settings file, to notice changes.
    pub fn stamp(user_dir: &std::path::Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(user_dir.join(SETTINGS_FILE)).and_then(|m| m.modified()).ok()
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            page_size: 7,
            full_width_punct: true,
            script: crate::script::Script::default(),
            switch_key: SwitchKey::default(),
            start_in_english: false,
            fuzzy: crate::syllable::Fuzzy::default(),
        }
    }
}

/// What to draw in the candidate window.
#[derive(Debug, Clone)]
pub struct PageView<'a> {
    pub items: Vec<&'a Candidate>,
    pub highlight: usize,
    pub page: usize,
    pub has_prev: bool,
    pub has_next: bool,
}

pub struct Session {
    pub settings: Settings,
    chinese: bool,
    /// Letters typed for the current composition.
    raw: String,
    /// Bytes of `raw` already turned into chosen words.
    consumed: usize,
    choices: Vec<(Candidate, usize)>, // (choice, consumed before it)
    conv: Conversion,
    highlight: usize,
    commit: String,
    double_quote_open: bool,
    single_quote_open: bool,
    after_digit: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl Session {
    pub fn new(settings: Settings) -> Self {
        Session {
            chinese: !settings.start_in_english,
            settings,
            raw: String::new(),
            consumed: 0,
            choices: Vec::new(),
            conv: Conversion::default(),
            highlight: 0,
            commit: String::new(),
            double_quote_open: false,
            single_quote_open: false,
            after_digit: false,
        }
    }

    pub fn is_chinese(&self) -> bool {
        self.chinese
    }

    pub fn is_composing(&self) -> bool {
        !self.raw.is_empty()
    }

    /// Types `text` (e.g. from the punctuation keyboard): any composition is
    /// committed first, as if Space had been pressed.
    pub fn insert_text(&mut self, engine: &mut Engine, text: &str) {
        if self.is_composing() {
            self.commit_best(engine);
            if self.is_composing() {
                let rest = self.raw[self.consumed..].to_string();
                self.commit.push_str(&rest);
                self.reset();
            }
        }
        self.commit.push_str(text);
    }

    /// Text to insert into the document, taken once.
    pub fn take_commit(&mut self) -> Option<String> {
        if self.commit.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.commit))
        }
    }

    /// The text shown inline while composing: chosen words, then remaining pinyin.
    pub fn preedit(&self) -> String {
        let mut s: String = self.choices.iter().map(|(c, _)| c.text.as_str()).collect();
        if self.consumed < self.raw.len() {
            s.push_str(&self.conv.display);
        }
        s
    }

    /// The pinyin still being converted, with syllable separators.
    pub fn remaining_display(&self) -> &str {
        &self.conv.display
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.conv.candidates
    }

    pub fn page_view(&self) -> PageView<'_> {
        let ps = self.settings.page_size.clamp(1, 9);
        let page = self.highlight / ps;
        let start = page * ps;
        let end = (start + ps).min(self.conv.candidates.len());
        PageView {
            items: self.conv.candidates[start.min(end)..end].iter().collect(),
            highlight: self.highlight - start,
            page,
            has_prev: page > 0,
            has_next: end < self.conv.candidates.len(),
        }
    }

    /// Would `process` handle this key? Must not change state: text services ask
    /// this first and only then deliver the key.
    pub fn wants(&self, key: Key, m: Modifiers) -> bool {
        if m.alt {
            return false;
        }
        if self.is_composing() {
            if m.ctrl {
                return matches!(key, Key::Delete | Key::Backspace);
            }
            return true;
        }
        if m.ctrl || !self.chinese {
            return false;
        }
        match key {
            Key::Char(c) if c.is_ascii_lowercase() => true,
            Key::Char(c) => self.settings.full_width_punct && self.punct_for(c).is_some(),
            _ => false,
        }
    }

    /// Handles one key press. Returns true when the key was used.
    pub fn process(&mut self, engine: &mut Engine, key: Key, m: Modifiers) -> bool {
        if !self.wants(key, m) {
            self.after_digit = matches!(key, Key::Char(c) if c.is_ascii_digit());
            return false;
        }
        if !self.is_composing() {
            return match key {
                Key::Char(c) if c.is_ascii_lowercase() => {
                    engine.refresh();
                    self.raw.push(c);
                    self.reconvert(engine);
                    true
                }
                Key::Char(c) => {
                    if let Some(p) = self.punct_for(c) {
                        self.commit.push_str(&p);
                        self.flip_quote(c);
                    }
                    self.after_digit = false;
                    true
                }
                _ => false,
            };
        }

        let ps = self.settings.page_size.clamp(1, 9);
        match key {
            Key::Char(c) if c.is_ascii_alphabetic() => {
                self.raw.push(c.to_ascii_lowercase());
                self.reconvert(engine);
            }
            Key::Char('\'') => {
                if !self.raw.ends_with('\'') && self.consumed < self.raw.len() {
                    self.raw.push('\'');
                    self.reconvert(engine);
                }
            }
            Key::Char(c @ '1'..='9') => {
                let idx = (self.highlight / ps) * ps + (c as usize - '1' as usize);
                if idx < self.conv.candidates.len() && ((c as usize - '1' as usize) < ps) {
                    self.choose(engine, idx);
                }
            }
            Key::Char('-') | Key::PageUp => self.move_page(-1),
            Key::Char('=') | Key::PageDown => self.move_page(1),
            Key::Char(c) if self.punct_for(c).is_some() || c.is_ascii_punctuation() => {
                // Punctuation finishes the composition with the best guess.
                self.commit_best(engine);
                if self.chinese && self.settings.full_width_punct {
                    if let Some(p) = self.punct_for(c) {
                        self.commit.push_str(&p);
                        self.flip_quote(c);
                    }
                } else {
                    self.commit.push(c);
                }
            }
            Key::Char(_) => {}
            Key::Space => {
                if self.conv.candidates.is_empty() {
                    self.finish(engine, true);
                } else {
                    self.choose(engine, self.highlight);
                }
            }
            Key::Enter => {
                // Commit chosen words plus the remaining letters as typed.
                let rest: String = self.raw[self.consumed..].chars().filter(|c| *c != '\'').collect();
                let mut text: String = self.choices.iter().map(|(c, _)| c.text.as_str()).collect();
                text.push_str(&rest);
                self.commit.push_str(&text);
                self.reset();
            }
            Key::Backspace if m.ctrl => self.reset(),
            Key::Backspace => {
                if self.raw.len() > self.consumed {
                    self.raw.pop();
                    if self.raw.len() == self.consumed && !self.choices.is_empty() {
                        // Show the last choice's pinyin again rather than an empty tail.
                        self.undo_choice();
                    }
                } else if !self.choices.is_empty() {
                    self.undo_choice();
                }
                if self.raw.is_empty() {
                    self.reset();
                } else {
                    self.reconvert(engine);
                }
            }
            Key::Delete if m.ctrl => {
                // Ctrl+Delete removes a learned word / hides a dictionary word.
                if let Some(c) = self.conv.candidates.get(self.highlight).cloned() {
                    if c.kind == CandidateKind::Word {
                        engine.forget(&c);
                        self.reconvert(engine);
                    }
                }
            }
            Key::Escape => self.reset(),
            Key::Up | Key::Left => self.highlight = self.highlight.saturating_sub(1),
            Key::Down | Key::Right | Key::Tab => {
                if self.highlight + 1 < self.conv.candidates.len() {
                    self.highlight += 1;
                }
            }
            Key::Home => self.highlight = 0,
            Key::End => self.highlight = self.conv.candidates.len().saturating_sub(1),
            Key::Delete => {}
        }
        true
    }

    /// Chooses the candidate at `index` on the current page (mouse click).
    pub fn choose_on_page(&mut self, engine: &mut Engine, index: usize) {
        let ps = self.settings.page_size.clamp(1, 9);
        let idx = (self.highlight / ps) * ps + index;
        if idx < self.conv.candidates.len() {
            self.choose(engine, idx);
        }
    }

    /// Switches between Chinese and English. A composition in progress is committed
    /// as the letters typed.
    pub fn toggle_mode(&mut self) {
        if self.is_composing() {
            let rest: String = self.raw[self.consumed..].chars().filter(|c| *c != '\'').collect();
            let mut text: String = self.choices.iter().map(|(c, _)| c.text.as_str()).collect();
            text.push_str(&rest);
            self.commit.push_str(&text);
            self.reset();
        }
        self.chinese = !self.chinese;
    }

    pub fn set_chinese(&mut self, on: bool) {
        if self.chinese != on {
            self.toggle_mode();
        }
    }

    /// Drops the composition without committing (focus lost, document changed).
    pub fn reset(&mut self) {
        self.raw.clear();
        self.consumed = 0;
        self.choices.clear();
        self.conv = Conversion::default();
        self.highlight = 0;
    }

    /// Commits whatever the composition would produce now (used when the app
    /// takes focus away mid-composition).
    pub fn commit_best(&mut self, engine: &mut Engine) {
        while self.is_composing() && self.consumed < self.raw.len() && !self.conv.candidates.is_empty() {
            let before = self.consumed;
            self.choose(engine, 0);
            if self.is_composing() && self.consumed == before {
                break;
            }
        }
        if self.is_composing() {
            self.finish(engine, true);
        }
    }

    fn move_page(&mut self, dir: i32) {
        let ps = self.settings.page_size.clamp(1, 9);
        let page = self.highlight / ps;
        if dir < 0 {
            if page > 0 {
                self.highlight = (page - 1) * ps;
            }
        } else if (page + 1) * ps < self.conv.candidates.len() {
            self.highlight = (page + 1) * ps;
        }
    }

    fn choose(&mut self, engine: &mut Engine, idx: usize) {
        let Some(c) = self.conv.candidates.get(idx).cloned() else { return };
        let before = self.consumed;
        self.consumed = (self.consumed + c.consumed).min(self.raw.len());
        self.choices.push((c, before));
        if self.consumed >= self.raw.len() {
            self.finish(engine, true);
        } else {
            self.reconvert(engine);
        }
    }

    fn undo_choice(&mut self) {
        if let Some((_, before)) = self.choices.pop() {
            self.consumed = before;
        }
    }

    fn finish(&mut self, engine: &mut Engine, learn: bool) {
        let choices: Vec<Candidate> = self.choices.iter().map(|(c, _)| c.clone()).collect();
        let mut text: String = choices.iter().map(|c| c.text.as_str()).collect();
        if self.consumed < self.raw.len() {
            text.extend(self.raw[self.consumed..].chars().filter(|c| *c != '\''));
        }
        if learn && !choices.is_empty() && self.consumed >= self.raw.len() {
            engine.learn(&choices);
        }
        self.commit.push_str(&text);
        self.reset();
    }

    /// Applies new settings (keeps the current mode and composition).
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    fn reconvert(&mut self, engine: &mut Engine) {
        engine.script = self.settings.script;
        engine.fuzzy = self.settings.fuzzy;
        self.conv = engine.convert(&self.raw[self.consumed..]);
        self.highlight = 0;
    }

    fn flip_quote(&mut self, c: char) {
        match c {
            '"' => self.double_quote_open = !self.double_quote_open,
            '\'' => self.single_quote_open = !self.single_quote_open,
            _ => {}
        }
    }

    fn punct_for(&self, c: char) -> Option<String> {
        if self.after_digit && matches!(c, '.' | ',' | ':') {
            return None; // keep "3.14" and "10:30" as typed
        }
        let s = match c {
            ',' => "，",
            '.' => "。",
            '?' => "？",
            '!' => "！",
            ';' => "；",
            ':' => "：",
            '\\' => "、",
            '(' => "（",
            ')' => "）",
            '[' => "【",
            ']' => "】",
            '{' => "｛",
            '}' => "｝",
            '<' => "《",
            '>' => "》",
            '^' => "……",
            '_' => "——",
            '$' => "￥",
            '~' => "～",
            '"' => {
                if self.double_quote_open {
                    "\u{201D}"
                } else {
                    "\u{201C}"
                }
            }
            '\'' => {
                if self.single_quote_open {
                    "\u{2019}"
                } else {
                    "\u{2018}"
                }
            }
            _ => return None,
        };
        Some(s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::test_engine;

    fn typ(s: &mut Session, e: &mut Engine, text: &str) {
        for c in text.chars() {
            assert!(s.process(e, Key::Char(c), Modifiers::default()), "key {c}");
        }
    }

    #[test]
    fn type_and_commit_sentence() {
        let mut e = test_engine();
        let mut s = Session::default();
        typ(&mut s, &mut e, "nihaoshijie");
        assert_eq!(s.preedit(), "ni'hao'shi'jie");
        assert_eq!(s.page_view().items[0].text, "你好世界");
        s.process(&mut e, Key::Space, Modifiers::default());
        assert_eq!(s.take_commit().as_deref(), Some("你好世界"));
        assert!(!s.is_composing());
    }

    #[test]
    fn partial_choices_then_learned_phrase() {
        let mut e = test_engine();
        let mut s = Session::default();
        typ(&mut s, &mut e, "zhangsan");
        let idx = s.candidates().iter().position(|c| c.text == "张").unwrap();
        // Use arrow keys + space like a user would.
        for _ in 0..idx {
            s.process(&mut e, Key::Down, Modifiers::default());
        }
        s.process(&mut e, Key::Space, Modifiers::default());
        assert_eq!(s.preedit(), "张san");
        s.process(&mut e, Key::Char('1'), Modifiers::default());
        assert_eq!(s.take_commit().as_deref(), Some("张三"));
        typ(&mut s, &mut e, "zhangsan");
        assert_eq!(s.candidates()[0].text, "张三");
    }

    #[test]
    fn backspace_escape_enter() {
        let mut e = test_engine();
        let mut s = Session::default();
        typ(&mut s, &mut e, "nih");
        s.process(&mut e, Key::Backspace, Modifiers::default());
        assert_eq!(s.preedit(), "ni");
        s.process(&mut e, Key::Escape, Modifiers::default());
        assert!(!s.is_composing());
        assert!(s.take_commit().is_none());
        typ(&mut s, &mut e, "abc");
        s.process(&mut e, Key::Enter, Modifiers::default());
        assert_eq!(s.take_commit().as_deref(), Some("abc"));
    }

    #[test]
    fn punctuation_and_modes() {
        let mut e = test_engine();
        let mut s = Session::default();
        typ(&mut s, &mut e, "nihao,");
        assert_eq!(s.take_commit().as_deref(), Some("你好，"));
        assert!(s.process(&mut e, Key::Char('"'), Modifiers::default()));
        assert!(s.process(&mut e, Key::Char('"'), Modifiers::default()));
        assert_eq!(s.take_commit().as_deref(), Some("\u{201C}\u{201D}"));
        // Digits pass through and keep the following '.' as ASCII.
        assert!(!s.process(&mut e, Key::Char('3'), Modifiers::default()));
        assert!(!s.process(&mut e, Key::Char('.'), Modifiers::default()));
        s.toggle_mode();
        assert!(!s.process(&mut e, Key::Char('a'), Modifiers::default()));
        s.toggle_mode();
        assert!(s.wants(Key::Char('a'), Modifiers::default()));
        assert!(!s.wants(Key::Char('a'), Modifiers { ctrl: true, ..Default::default() }));
    }

    #[test]
    fn paging() {
        let mut e = test_engine();
        let mut s = Session::new(Settings { page_size: 1, ..Default::default() });
        typ(&mut s, &mut e, "shi");
        let first = s.page_view().items[0].text.clone();
        s.process(&mut e, Key::Char('='), Modifiers::default());
        assert_ne!(s.page_view().items[0].text, first);
        assert!(s.page_view().has_prev);
    }
}
