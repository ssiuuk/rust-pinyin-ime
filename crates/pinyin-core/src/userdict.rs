//! The user's dictionary: learned words, custom words and hidden words.
//!
//! The IME runs inside every application's process, so several processes learn at
//! once. Each process appends small events to `journal.log` and tails that file to
//! pick up what other processes learned. `userdict.tsv` is the compacted snapshot;
//! `compact` folds the journal into it under a file lock. Both files are plain
//! UTF-8 text so they are easy to back up, diff and sync.
//!
//! `userdict.tsv` lines: `word<TAB>pinyin<TAB>count<TAB>last_used<TAB>flags`, where
//! pinyin is space separated, last_used is Unix seconds and flags holds `c` for a
//! custom word and `d` for a hidden (deleted) word.

use crate::lexicon::MemDict;
use crate::syllable::{format_key, parse_key, SylId};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const USERDICT_FILE: &str = "userdict.tsv";
pub const JOURNAL_FILE: &str = "journal.log";
const LOCK_FILE: &str = "userdict.lock";
const HEADER: &str = "# rust-pinyin userdict v1: word\tpinyin\tcount\tlast_used\tflags";

/// What the user did with a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// Chose the word as a candidate (or formed it from several choices).
    Learn,
    /// Added the word by hand.
    Add,
    /// Removed the word, or hid a system word.
    Delete,
}

impl Op {
    fn code(self) -> &'static str {
        match self {
            Op::Learn => "learn",
            Op::Add => "add",
            Op::Delete => "del",
        }
    }
    fn parse(s: &str) -> Option<Op> {
        match s {
            "learn" => Some(Op::Learn),
            "add" => Some(Op::Add),
            "del" => Some(Op::Delete),
            _ => None,
        }
    }
}

/// One user dictionary record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UserEntry {
    pub count: u32,
    pub last_used: u64,
    pub custom: bool,
    pub deleted: bool,
}

pub type EntryKey = (Vec<SylId>, String);

/// The user dictionary contents, independent of files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserData {
    pub entries: HashMap<EntryKey, UserEntry>,
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl UserData {
    pub fn apply(&mut self, op: Op, word: &str, key: &[SylId], ts: u64) {
        let e = self.entries.entry((key.to_vec(), word.to_string())).or_default();
        match op {
            Op::Learn => {
                e.count = e.count.saturating_add(1);
                e.deleted = false;
            }
            Op::Add => {
                e.custom = true;
                e.count = e.count.max(1);
                e.deleted = false;
            }
            Op::Delete => {
                e.deleted = true;
                e.custom = false;
                e.count = 0;
            }
        }
        e.last_used = e.last_used.max(ts);
    }

    pub fn get(&self, key: &[SylId], word: &str) -> Option<&UserEntry> {
        // Avoid allocating a key for the common miss case.
        if self.entries.is_empty() {
            return None;
        }
        self.entries.get(&(key.to_vec(), word.to_string()))
    }

    /// Merges two copies (for example local and Google Drive). For each word the
    /// most recently used record decides whether it is custom or hidden; counts
    /// take the larger value so learning on either machine is kept.
    pub fn merge(&self, other: &UserData) -> UserData {
        let mut out = self.clone();
        for (k, theirs) in &other.entries {
            match out.entries.get_mut(k) {
                None => {
                    out.entries.insert(k.clone(), *theirs);
                }
                Some(mine) => {
                    let newer = if theirs.last_used > mine.last_used { *theirs } else { *mine };
                    let count = if newer.deleted { 0 } else { mine.count.max(theirs.count) };
                    *mine = UserEntry { count, last_used: mine.last_used.max(theirs.last_used), ..newer };
                }
            }
        }
        out
    }

    /// Serialises to the `userdict.tsv` format, sorted for stable diffs.
    pub fn to_tsv(&self) -> String {
        let mut rows: Vec<_> = self.entries.iter().collect();
        rows.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| a.0 .1.cmp(&b.0 .1)));
        let mut s = String::with_capacity(rows.len() * 32 + 80);
        s.push_str(HEADER);
        s.push('\n');
        for ((key, word), e) in rows {
            let mut flags = String::new();
            if e.custom {
                flags.push('c');
            }
            if e.deleted {
                flags.push('d');
            }
            s.push_str(&format!("{word}\t{}\t{}\t{}\t{flags}\n", format_key(key), e.count, e.last_used));
        }
        s
    }

    /// Parses the `userdict.tsv` format. Malformed lines are skipped.
    pub fn from_tsv(text: &str) -> UserData {
        let mut d = UserData::default();
        for line in text.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 2 {
                continue;
            }
            let Some(key) = parse_key(f[1]) else { continue };
            let count = f.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
            let last_used = f.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
            let flags = f.get(4).copied().unwrap_or("");
            d.entries.insert(
                (key, f[0].to_string()),
                UserEntry { count, last_used, custom: flags.contains('c'), deleted: flags.contains('d') },
            );
        }
        d
    }

    /// Active (not hidden) entries.
    pub fn active(&self) -> impl Iterator<Item = (&EntryKey, &UserEntry)> {
        self.entries.iter().filter(|(_, e)| !e.deleted)
    }
}

/// Score boost for a learned word, added on top of its dictionary probability.
pub fn user_boost(e: &UserEntry) -> f32 {
    let c = if e.custom { e.count.max(3) } else { e.count };
    2.5 * (1.0 + c as f32).ln()
}

/// Probability floor given to user words that the dictionary does not know, and to
/// rare dictionary words that the user picked, so that learning has visible effect.
pub const USER_FLOOR_LOGP: f32 = -9.0;

/// The user dictionary bound to a folder on disk.
pub struct UserStore {
    dir: Option<PathBuf>,
    data: UserData,
    lexicon: MemDict,
    journal_offset: u64,
    snapshot_stamp: Option<(u64, SystemTime)>,
}

impl UserStore {
    /// A store that lives only in memory (tests, or when no folder is writable).
    pub fn in_memory() -> Self {
        UserStore {
            dir: None,
            data: UserData::default(),
            lexicon: MemDict::new(),
            journal_offset: 0,
            snapshot_stamp: None,
        }
    }

    /// Opens (creating if needed) the user dictionary in `dir`.
    pub fn open(dir: &Path) -> Self {
        let _ = fs::create_dir_all(dir);
        let mut s = UserStore { dir: Some(dir.to_path_buf()), ..Self::in_memory() };
        s.reload();
        s
    }

    pub fn data(&self) -> &UserData {
        &self.data
    }

    /// The learned words as a lexicon, for candidate search.
    pub fn lexicon(&self) -> &MemDict {
        &self.lexicon
    }

    pub fn get(&self, key: &[SylId], word: &str) -> Option<&UserEntry> {
        self.data.get(key, word)
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(name))
    }

    fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
        let m = fs::metadata(path).ok()?;
        Some((m.len(), m.modified().ok()?))
    }

    /// Re-reads the snapshot and the whole journal.
    pub fn reload(&mut self) {
        let mut data = UserData::default();
        if let Some(p) = self.path(USERDICT_FILE) {
            if let Ok(text) = fs::read_to_string(&p) {
                data = UserData::from_tsv(&text);
            }
            self.snapshot_stamp = Self::stamp(&p);
        }
        self.data = data;
        self.journal_offset = 0;
        self.tail_journal();
        self.rebuild_lexicon();
    }

    /// Picks up changes other processes made. Cheap when nothing changed; call it
    /// whenever the IME is activated or a composition starts.
    pub fn refresh(&mut self) {
        let Some(snap) = self.path(USERDICT_FILE) else { return };
        if Self::stamp(&snap) != self.snapshot_stamp {
            self.reload();
            return;
        }
        if self.tail_journal() {
            self.rebuild_lexicon();
        }
    }

    /// Applies journal lines past the last offset. Returns true if any were applied.
    fn tail_journal(&mut self) -> bool {
        let Some(p) = self.path(JOURNAL_FILE) else { return false };
        let Ok(mut f) = File::open(&p) else { return false };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.journal_offset {
            // Compacted by someone else: the snapshot holds everything; restart.
            self.journal_offset = 0;
        }
        if len == self.journal_offset {
            return false;
        }
        if f.seek(SeekFrom::Start(self.journal_offset)).is_err() {
            return false;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return false;
        }
        // Only consume complete lines; a writer may be mid-line.
        let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else { return false };
        let mut changed = false;
        for line in String::from_utf8_lossy(&buf[..=last_nl]).lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 4 {
                continue;
            }
            let (Some(op), Some(key), Ok(ts)) = (Op::parse(f[0]), parse_key(f[2]), f[3].parse()) else {
                continue;
            };
            self.data.apply(op, f[1], &key, ts);
            changed = true;
        }
        self.journal_offset += last_nl as u64 + 1;
        changed
    }

    fn rebuild_lexicon(&mut self) {
        self.lexicon = MemDict::from_entries(
            self.data.active().map(|((k, w), e)| (w.clone(), k.clone(), USER_FLOOR_LOGP + user_boost(e))),
        );
    }

    /// Records an event in memory and appends it to the journal. File errors are
    /// ignored (some sandboxed apps cannot write); the event still applies here.
    pub fn record(&mut self, op: Op, word: &str, key: &[SylId]) {
        if word.is_empty() || key.is_empty() || word.contains(['\t', '\n', '\r']) {
            return;
        }
        // Read others' events first so our offset stays in step with the file.
        self.refresh();
        let ts = now_unix();
        self.data.apply(op, word, key, ts);
        if let Some(p) = self.path(JOURNAL_FILE) {
            let line = format!("{}\t{}\t{}\t{}\n", op.code(), word, format_key(key), ts);
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
                if f.write_all(line.as_bytes()).is_ok() {
                    // If nobody else wrote in between, skip past our own line.
                    if let Ok(m) = f.metadata() {
                        if m.len() == self.journal_offset + line.len() as u64 {
                            self.journal_offset = m.len();
                        }
                    }
                }
            }
        }
        // Keep the lexicon in step without a full rebuild.
        let e = self.data.get(key, word).copied().unwrap_or_default();
        if e.deleted {
            self.lexicon.remove(word, key);
        } else {
            self.lexicon.upsert(word, key, USER_FLOOR_LOGP + user_boost(&e));
        }
    }

    /// Replaces the whole dictionary (used by import and sync), then compacts.
    pub fn replace_all(&mut self, data: UserData) -> io::Result<()> {
        self.data = data;
        self.rebuild_lexicon();
        self.write_snapshot(true)
    }

    /// Folds the journal into `userdict.tsv` under an exclusive lock.
    pub fn compact(&mut self) -> io::Result<()> {
        self.write_snapshot(false)
    }

    fn write_snapshot(&mut self, replace: bool) -> io::Result<()> {
        let (Some(snap), Some(journal), Some(lockp)) =
            (self.path(USERDICT_FILE), self.path(JOURNAL_FILE), self.path(LOCK_FILE))
        else {
            return Ok(());
        };
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(&lockp)?;
        lock.lock()?;
        let result = (|| {
            if !replace {
                // Pick up everything on disk before writing it back.
                let mut fresh = UserStore::in_memory();
                fresh.dir = self.dir.clone();
                fresh.reload();
                self.data = fresh.data.merge(&self.data);
            } else {
                // Events logged since our last read still count.
                self.tail_journal();
            }
            let tmp = snap.with_extension("tsv.tmp");
            fs::write(&tmp, self.data.to_tsv())?;
            fs::rename(&tmp, &snap)?;
            File::create(&journal)?; // truncate
            self.journal_offset = 0;
            self.snapshot_stamp = Self::stamp(&snap);
            Ok(())
        })();
        let _ = lock.unlock();
        self.rebuild_lexicon();
        result
    }
}

/// Reads a whole text file that may be UTF-8 (with or without BOM) or UTF-16.
pub fn read_text_any(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(decode_text(&bytes))
}

/// Decodes bytes that may be UTF-8 (with or without BOM) or UTF-16 with a BOM.
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    let utf16 = |le: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return utf16(true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return utf16(false);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parses a word list in any common text format: this IME's TSV, Rime `.dict.yaml`,
/// or exports from other IMEs that put a word, its pinyin and an optional count on
/// each line (tab, space or comma separated; pinyin with spaces, apostrophes or none).
/// Returns (word, key, count).
pub fn parse_word_list(text: &str) -> Vec<(String, Vec<SylId>, u32)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---") || line.starts_with("...") {
            continue;
        }
        let fields: Vec<&str> = if line.contains('\t') {
            line.split('\t').map(str::trim).collect()
        } else if line.contains(',') {
            line.split(',').map(str::trim).collect()
        } else {
            line.split(' ').filter(|s| !s.is_empty()).collect()
        };
        let mut word: Option<&str> = None;
        let mut pinyin: Vec<&str> = Vec::new();
        let mut count: Option<u32> = None;
        for f in &fields {
            if f.chars().any(is_cjk) {
                if word.is_none() {
                    word = Some(f);
                }
            } else if f.chars().all(|c| c.is_ascii_digit()) && !f.is_empty() {
                if count.is_none() && word.is_some() {
                    count = Some(f.parse().unwrap_or(1));
                }
            } else if f.chars().all(|c| c.is_ascii_alphabetic() || c == '\'' || c == ' ' || c == 'ü' || c.is_ascii_digit())
            {
                pinyin.push(f);
            }
        }
        let Some(word) = word else { continue };
        let py = pinyin.join(" ");
        let key = parse_key(&py)
            .or_else(|| crate::syllable::split_compact(&py.replace([' ', '\''], "").to_ascii_lowercase()));
        if let Some(key) = key {
            if key.len() == word.chars().count() {
                out.push((word.to_string(), key, count.unwrap_or(1).max(1)));
            }
        }
    }
    out
}

pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F | 0x3007)
}

/// Reads lines of a file lazily (helper for tools).
pub fn lines_of(path: &Path) -> io::Result<impl Iterator<Item = String>> {
    let f = File::open(path)?;
    Ok(BufReader::new(f).lines().map_while(Result::ok))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: &str) -> Vec<SylId> {
        parse_key(s).unwrap()
    }

    #[test]
    fn tsv_roundtrip_and_merge() {
        let mut a = UserData::default();
        a.apply(Op::Learn, "你好", &k("ni hao"), 10);
        a.apply(Op::Add, "张三", &k("zhang san"), 11);
        let parsed = UserData::from_tsv(&a.to_tsv());
        assert_eq!(parsed, a);

        let mut b = UserData::default();
        b.apply(Op::Learn, "你好", &k("ni hao"), 5);
        b.apply(Op::Learn, "你好", &k("ni hao"), 6);
        b.apply(Op::Delete, "张三", &k("zhang san"), 20);
        let m = a.merge(&b);
        assert_eq!(m.get(&k("ni hao"), "你好").unwrap().count, 2);
        assert!(m.get(&k("zhang san"), "张三").unwrap().deleted);
    }

    #[test]
    fn journal_shared_between_stores() {
        let dir = std::env::temp_dir().join(format!("pyime-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut s1 = UserStore::open(&dir);
        let mut s2 = UserStore::open(&dir);
        s1.record(Op::Learn, "世界", &k("shi jie"));
        s2.refresh();
        assert_eq!(s2.get(&k("shi jie"), "世界").unwrap().count, 1);
        s2.record(Op::Learn, "世界", &k("shi jie"));
        s1.refresh();
        assert_eq!(s1.get(&k("shi jie"), "世界").unwrap().count, 2);
        s1.compact().unwrap();
        s2.refresh();
        assert_eq!(s2.get(&k("shi jie"), "世界").unwrap().count, 2);
        let s3 = UserStore::open(&dir);
        assert_eq!(s3.get(&k("shi jie"), "世界").unwrap().count, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_many_formats() {
        let text = "\u{feff}# comment\n你好\tni hao\t12\n北京 bei'jing 3\n上海,shanghai,7\n错误\tcuo\n测试 ce shi\n";
        let words = parse_word_list(&decode_text(text.as_bytes()));
        let got: Vec<_> = words.iter().map(|(w, k, c)| (w.as_str(), format_key(k), *c)).collect();
        assert_eq!(
            got,
            [
                ("你好", "ni hao".to_string(), 12),
                ("北京", "bei jing".to_string(), 3),
                ("上海", "shang hai".to_string(), 7),
                ("测试", "ce shi".to_string(), 1)
            ]
        );
    }
}
