//! Dictionaries ("lexicons") keyed by syllable-id sequences.
//!
//! Every lexicon keeps its entries sorted by key (lexicographic over syllable ids,
//! shorter keys first) and, within one key, by score descending. A query is a list
//! of inclusive id ranges, one per syllable position, which lets the same search
//! answer full pinyin ("ni hao"), partial pinyin ("ni h") and abbreviations ("nh").
//!
//! [`SysDict`] is the large read-only system dictionary in a compact binary format
//! that is memory-mapped, so every process that loads the IME shares one copy in
//! the OS page cache (Google Pinyin used a separate service process and shared
//! memory for the same reason). [`MemDict`] holds smaller layers in memory: online
//! updates, extra word lists and the user's learned words.

use crate::syllable::SylId;
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// One match from a lexicon.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub word: String,
    pub key: Vec<SylId>,
    /// Natural log of the word's probability (always <= 0).
    pub logp: f32,
}

/// A source of words that can be searched by syllable ranges.
pub trait Lexicon {
    /// Appends every entry whose key has exactly `ranges.len()` syllables and whose
    /// syllable at each position lies in the corresponding range.
    fn lookup(&self, ranges: &[(SylId, SylId)], out: &mut Vec<Hit>);
    /// True when some entry's key starts with syllables matching `ranges`.
    fn has_prefix(&self, ranges: &[(SylId, SylId)]) -> bool;
}

/// Sorted key storage that the shared search algorithm runs on.
trait SortedKeys {
    fn count(&self) -> usize;
    fn key_at(&self, i: usize) -> KeyRef<'_>;
}

/// A key as stored: either a native slice or little-endian bytes from a mapped file.
#[derive(Clone, Copy)]
enum KeyRef<'a> {
    Native(&'a [SylId]),
    Le(&'a [u8]),
}

impl KeyRef<'_> {
    fn len(&self) -> usize {
        match self {
            KeyRef::Native(s) => s.len(),
            KeyRef::Le(b) => b.len() / 2,
        }
    }
    fn get(&self, i: usize) -> SylId {
        match self {
            KeyRef::Native(s) => s[i],
            KeyRef::Le(b) => u16::from_le_bytes([b[2 * i], b[2 * i + 1]]),
        }
    }
    fn to_vec(self) -> Vec<SylId> {
        (0..self.len()).map(|i| self.get(i)).collect()
    }
}

/// First index in `lo..hi` (all sharing their first `pos` ids) whose id at `pos` is
/// at least `id`. Keys of length `pos` sort before all longer ones.
fn lower_bound<S: SortedKeys + ?Sized>(s: &S, mut lo: usize, mut hi: usize, pos: usize, id: SylId) -> usize {
    while lo < hi {
        let mid = (lo + hi) / 2;
        let k = s.key_at(mid);
        let less = k.len() <= pos || k.get(pos) < id;
        if less {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Calls `f` with every index range whose keys match `ranges` as a prefix.
/// Stops early when `f` returns false. Returns false if stopped.
fn for_each_prefix_block<S: SortedKeys + ?Sized>(
    s: &S,
    lo: usize,
    hi: usize,
    pos: usize,
    ranges: &[(SylId, SylId)],
    f: &mut dyn FnMut(usize, usize) -> bool,
) -> bool {
    if lo >= hi {
        return true;
    }
    if pos == ranges.len() {
        return f(lo, hi);
    }
    let (rlo, rhi) = ranges[pos];
    let mut a = lower_bound(s, lo, hi, pos, rlo);
    let mut id = rlo;
    while a < hi && id <= rhi {
        let k = s.key_at(a);
        if k.len() <= pos {
            break;
        }
        let cur = k.get(pos);
        if cur > rhi {
            break;
        }
        // Jump straight to the next id that actually occurs.
        id = cur;
        let b = lower_bound(s, a, hi, pos, id + 1);
        if !for_each_prefix_block(s, a, b, pos + 1, ranges, f) {
            return false;
        }
        a = b;
        if id == SylId::MAX {
            break;
        }
        id += 1;
    }
    true
}

fn search_lookup<S: SortedKeys + ?Sized>(
    s: &S,
    ranges: &[(SylId, SylId)],
    emit: &mut dyn FnMut(usize),
) {
    let n = ranges.len();
    for_each_prefix_block(s, 0, s.count(), 0, ranges, &mut |lo, hi| {
        // Entries whose key is exactly `n` long come first in the block.
        let mut i = lo;
        while i < hi && s.key_at(i).len() == n {
            emit(i);
            i += 1;
        }
        true
    });
}

fn search_has_prefix<S: SortedKeys + ?Sized>(s: &S, ranges: &[(SylId, SylId)]) -> bool {
    let mut found = false;
    for_each_prefix_block(s, 0, s.count(), 0, ranges, &mut |_, _| {
        found = true;
        false
    });
    found
}

fn cmp_keys(a: &[SylId], b: &[SylId]) -> Ordering {
    a.cmp(b)
}

// ---------------------------------------------------------------------------
// In-memory lexicon
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct MemEntry {
    key: Vec<SylId>,
    word: String,
    logp: f32,
}

/// A small, mutable, in-memory lexicon.
#[derive(Debug, Default, Clone)]
pub struct MemDict {
    entries: Vec<MemEntry>,
}

impl SortedKeys for MemDict {
    fn count(&self) -> usize {
        self.entries.len()
    }
    fn key_at(&self, i: usize) -> KeyRef<'_> {
        KeyRef::Native(&self.entries[i].key)
    }
}

impl MemDict {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a lexicon from (word, key, logp) triples. Duplicates keep the best score.
    pub fn from_entries(items: impl IntoIterator<Item = (String, Vec<SylId>, f32)>) -> Self {
        let mut entries: Vec<MemEntry> = items
            .into_iter()
            .filter(|(w, k, _)| !w.is_empty() && !k.is_empty())
            .map(|(word, key, logp)| MemEntry { key, word, logp })
            .collect();
        entries.sort_by(|a, b| {
            cmp_keys(&a.key, &b.key)
                .then_with(|| a.word.cmp(&b.word))
                .then_with(|| b.logp.total_cmp(&a.logp))
        });
        entries.dedup_by(|b, a| a.key == b.key && a.word == b.word);
        entries.sort_by(|a, b| cmp_keys(&a.key, &b.key).then_with(|| b.logp.total_cmp(&a.logp)));
        MemDict { entries }
    }

    /// Inserts or updates one entry, keeping the order.
    pub fn upsert(&mut self, word: &str, key: &[SylId], logp: f32) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == key && e.word == word) {
            e.logp = logp;
        } else {
            let at = self.entries.partition_point(|e| cmp_keys(&e.key, key) != Ordering::Greater);
            self.entries.insert(at, MemEntry { key: key.to_vec(), word: word.to_string(), logp });
        }
        // Re-sort the block of this key by score.
        let lo = self.entries.partition_point(|e| cmp_keys(&e.key, key) == Ordering::Less);
        let hi = self.entries.partition_point(|e| cmp_keys(&e.key, key) != Ordering::Greater);
        self.entries[lo..hi].sort_by(|a, b| b.logp.total_cmp(&a.logp));
    }

    /// Removes one entry. Returns true if it existed.
    pub fn remove(&mut self, word: &str, key: &[SylId]) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !(e.key == key && e.word == word));
        before != self.entries.len()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates (word, key, logp).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[SylId], f32)> {
        self.entries.iter().map(|e| (e.word.as_str(), e.key.as_slice(), e.logp))
    }
}

impl Lexicon for MemDict {
    fn lookup(&self, ranges: &[(SylId, SylId)], out: &mut Vec<Hit>) {
        search_lookup(self, ranges, &mut |i| {
            let e = &self.entries[i];
            out.push(Hit { word: e.word.clone(), key: e.key.clone(), logp: e.logp });
        });
    }
    fn has_prefix(&self, ranges: &[(SylId, SylId)]) -> bool {
        search_has_prefix(self, ranges)
    }
}

// ---------------------------------------------------------------------------
// Binary system dictionary
// ---------------------------------------------------------------------------

const MAGIC: &[u8; 4] = b"PYD1";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 32;
const ENTRY_LEN: usize = 12;
/// logp is stored as a fixed-point i16 with this scale.
const LOGP_SCALE: f32 = 100.0;

enum Storage {
    Mapped(memmap2::Mmap),
    Owned(Vec<u8>),
}

impl Storage {
    fn bytes(&self) -> &[u8] {
        match self {
            Storage::Mapped(m) => m,
            Storage::Owned(v) => v,
        }
    }
}

/// The read-only system dictionary.
///
/// Layout (little endian):
/// ```text
/// header (32 bytes): "PYD1", version u32, entry_count u32, key_pool_len u32 (u16 units),
///                    str_pool_len u32, reserved [u8; 12]
/// entries: entry_count x 12 bytes: key_off u32, word_off u32, key_len u8, word_len u8, logp i16
/// key pool: u16 syllable ids
/// string pool: UTF-8 words
/// ```
pub struct SysDict {
    storage: Storage,
    count: usize,
    entries_at: usize,
    keys_at: usize,
    strs_at: usize,
}

impl SysDict {
    /// Memory-maps a dictionary file.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        // SAFETY: the file is opened read-only. The installer and updater replace
        // the dictionary by renaming a new file over it, never by writing in place.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Self::from_storage(Storage::Mapped(map))
    }

    /// Loads a dictionary from bytes (used by tests and tools).
    pub fn from_bytes(bytes: Vec<u8>) -> io::Result<Self> {
        Self::from_storage(Storage::Owned(bytes))
    }

    fn from_storage(storage: Storage) -> io::Result<Self> {
        let b = storage.bytes();
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        if b.len() < HEADER_LEN || &b[0..4] != MAGIC {
            return Err(bad("not a pinyin dictionary file"));
        }
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        if u32_at(4) != VERSION as usize {
            return Err(bad("unsupported dictionary version"));
        }
        let count = u32_at(8);
        let key_pool = u32_at(12);
        let str_pool = u32_at(16);
        let entries_at = HEADER_LEN;
        let keys_at = entries_at + count * ENTRY_LEN;
        let strs_at = keys_at + key_pool * 2;
        if strs_at + str_pool != b.len() {
            return Err(bad("dictionary file is truncated or corrupt"));
        }
        let d = SysDict { storage, count, entries_at, keys_at, strs_at };
        // Validate every entry once so lookups can index without checks failing.
        for i in 0..count {
            let (ko, kl, wo, wl, _) = d.raw_entry(i);
            if ko + kl > key_pool || wo + wl > str_pool || kl == 0 {
                return Err(bad("dictionary entry out of bounds"));
            }
            if std::str::from_utf8(&d.storage.bytes()[strs_at + wo..strs_at + wo + wl]).is_err() {
                return Err(bad("dictionary word is not UTF-8"));
            }
        }
        Ok(d)
    }

    fn raw_entry(&self, i: usize) -> (usize, usize, usize, usize, i16) {
        let b = self.storage.bytes();
        let o = self.entries_at + i * ENTRY_LEN;
        let ko = u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        let wo = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize;
        let kl = b[o + 8] as usize;
        let wl = b[o + 9] as usize;
        let lp = i16::from_le_bytes([b[o + 10], b[o + 11]]);
        (ko, kl, wo, wl, lp)
    }

    fn word_at(&self, i: usize) -> (&str, f32) {
        let (_, _, wo, wl, lp) = self.raw_entry(i);
        let b = self.storage.bytes();
        // Validated in from_storage.
        let w = std::str::from_utf8(&b[self.strs_at + wo..self.strs_at + wo + wl]).unwrap_or("");
        (w, lp as f32 / LOGP_SCALE)
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Iterates every entry as (word, key, logp). Used by tools.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Vec<SylId>, f32)> + '_ {
        (0..self.count).map(move |i| {
            let (w, lp) = self.word_at(i);
            (w, self.key_at(i).to_vec(), lp)
        })
    }
}

impl SortedKeys for SysDict {
    fn count(&self) -> usize {
        self.count
    }
    fn key_at(&self, i: usize) -> KeyRef<'_> {
        let (ko, kl, _, _, _) = self.raw_entry(i);
        let b = self.storage.bytes();
        KeyRef::Le(&b[self.keys_at + ko * 2..self.keys_at + (ko + kl) * 2])
    }
}

impl Lexicon for SysDict {
    fn lookup(&self, ranges: &[(SylId, SylId)], out: &mut Vec<Hit>) {
        search_lookup(self, ranges, &mut |i| {
            let (w, lp) = self.word_at(i);
            out.push(Hit { word: w.to_string(), key: self.key_at(i).to_vec(), logp: lp });
        });
    }
    fn has_prefix(&self, ranges: &[(SylId, SylId)]) -> bool {
        search_has_prefix(self, ranges)
    }
}

/// Builds a binary system dictionary from (word, key, frequency) items.
/// Frequencies are turned into log probabilities. Duplicate (word, key) pairs keep
/// the highest frequency. Words longer than 255 bytes or 255 syllables are skipped.
pub fn write_sys_dict<W: Write>(
    items: impl IntoIterator<Item = (String, Vec<SylId>, f64)>,
    out: &mut W,
) -> io::Result<usize> {
    let mut items: Vec<(Vec<SylId>, String, f64)> = items
        .into_iter()
        .filter(|(w, k, _)| !w.is_empty() && w.len() <= 255 && !k.is_empty() && k.len() <= 255)
        .map(|(w, k, f)| (k, w, f.max(0.0)))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| b.2.total_cmp(&a.2)));
    items.dedup_by(|b, a| a.0 == b.0 && a.1 == b.1);
    let total: f64 = items.iter().map(|i| i.2 + 1.0).sum::<f64>().max(1.0);
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.total_cmp(&a.2)));

    let mut entries = Vec::with_capacity(items.len() * ENTRY_LEN);
    let mut keys: Vec<u8> = Vec::new();
    let mut strs: Vec<u8> = Vec::new();
    let mut last_key: Option<(Vec<SylId>, u32)> = None;
    let mut word_offsets: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for (key, word, freq) in &items {
        let ko = match &last_key {
            Some((k, o)) if k == key => *o,
            _ => {
                let o = (keys.len() / 2) as u32;
                for id in key {
                    keys.extend_from_slice(&id.to_le_bytes());
                }
                last_key = Some((key.clone(), o));
                o
            }
        };
        let wo = *word_offsets.entry(word.clone()).or_insert_with(|| {
            let o = strs.len() as u32;
            strs.extend_from_slice(word.as_bytes());
            o
        });
        let logp = ((freq + 1.0).ln() - total.ln()) as f32;
        let lp = (logp * LOGP_SCALE).round().clamp(i16::MIN as f32, 0.0) as i16;
        entries.extend_from_slice(&ko.to_le_bytes());
        entries.extend_from_slice(&wo.to_le_bytes());
        entries.push(key.len() as u8);
        entries.push(word.len() as u8);
        entries.extend_from_slice(&lp.to_le_bytes());
    }
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&VERSION.to_le_bytes());
    header.extend_from_slice(&(items.len() as u32).to_le_bytes());
    header.extend_from_slice(&((keys.len() / 2) as u32).to_le_bytes());
    header.extend_from_slice(&(strs.len() as u32).to_le_bytes());
    header.resize(HEADER_LEN, 0);
    out.write_all(&header)?;
    out.write_all(&entries)?;
    out.write_all(&keys)?;
    out.write_all(&strs)?;
    Ok(items.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syllable::{parse_key, prefix_range};

    fn k(s: &str) -> Vec<SylId> {
        parse_key(s).unwrap()
    }
    fn exact(s: &str) -> Vec<(SylId, SylId)> {
        k(s).into_iter().map(|i| (i, i)).collect()
    }

    fn sample() -> Vec<(String, Vec<SylId>, f64)> {
        vec![
            ("你好".into(), k("ni hao"), 1000.0),
            ("你".into(), k("ni"), 5000.0),
            ("泥".into(), k("ni"), 300.0),
            ("北京".into(), k("bei jing"), 2000.0),
            ("背景".into(), k("bei jing"), 1500.0),
            ("北京市".into(), k("bei jing shi"), 500.0),
            ("便捷".into(), k("bian jie"), 400.0),
        ]
    }

    fn check<L: Lexicon>(d: &L) {
        let mut out = Vec::new();
        d.lookup(&exact("bei jing"), &mut out);
        assert_eq!(out.iter().map(|h| h.word.as_str()).collect::<Vec<_>>(), ["北京", "背景"]);
        out.clear();
        let b = prefix_range("b").unwrap();
        let j = prefix_range("j").unwrap();
        d.lookup(&[b, j], &mut out);
        let mut words: Vec<_> = out.iter().map(|h| h.word.as_str()).collect();
        words.sort();
        assert_eq!(words, ["便捷", "北京", "背景"]);
        assert!(d.has_prefix(&[b, j, prefix_range("s").unwrap()]));
        assert!(!d.has_prefix(&[b, j, prefix_range("x").unwrap()]));
        out.clear();
        d.lookup(&exact("ni"), &mut out);
        assert_eq!(out[0].word, "你");
        assert!(out[0].logp > out[1].logp);
    }

    #[test]
    fn sys_dict_roundtrip() {
        let mut buf = Vec::new();
        write_sys_dict(sample(), &mut buf).unwrap();
        let d = SysDict::from_bytes(buf).unwrap();
        assert_eq!(d.len(), 7);
        check(&d);
    }

    #[test]
    fn mem_dict_search() {
        let d = MemDict::from_entries(sample().into_iter().map(|(w, k, f)| (w, k, (f as f32).ln() - 20.0)));
        check(&d);
        let mut d = d;
        d.upsert("泥", &k("ni"), 0.0);
        let mut out = Vec::new();
        d.lookup(&exact("ni"), &mut out);
        assert_eq!(out[0].word, "泥");
        assert!(d.remove("泥", &k("ni")));
    }
}
