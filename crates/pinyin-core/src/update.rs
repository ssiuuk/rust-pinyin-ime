//! Online phrase updates: parsing downloaded word lists and building the shared
//! `online` dictionary layer. Downloading itself lives in `pinyinctl`, so the
//! in-process IME never touches the network.
//!
//! Each update writes a new `online-<unix time>.pyd` and then points
//! `online.current` at it. Running IME instances notice the pointer change and map
//! the new file; Windows does not allow replacing a file that other processes have
//! mapped, which is why files are versioned instead of overwritten.

use crate::lexicon::{write_sys_dict, Lexicon, SysDict};
use crate::syllable::{self, SylId};
use crate::userdict::{decode_text, parse_word_list};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Plain word lists dropped by the user, kept for compatibility.
pub const ONLINE_FILE: &str = "online.tsv";
pub const ONLINE_POINTER: &str = "online.current";
pub const SOURCES_FILE: &str = "sources.txt";

/// The sources written to `sources.txt` on first use. One per line:
/// `<format> <url>`; lines starting with `#` are off. Formats: `rime`
/// (Rime .dict.yaml), `text` (any word list `parse_word_list` reads) and
/// `scel` (Sogou cell dictionary).
pub const DEFAULT_SOURCES: &str = "\
# Online phrase sources, checked by `pinyinctl update` (weekly from the scheduled task).
# Format: <format> <url>. Formats: rime, text, scel. Start a line with # to turn it off.
#
# rime-ice: community-maintained dictionary that adds new everyday and internet words
# every few weeks (GPL-3.0). Words already in the built-in dictionary are skipped.
rime https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts/base.dict.yaml
rime https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts/ext.dict.yaml
#
# Sogou \"网络流行新词\" (popular new internet words), refreshed by Sogou weekly.
scel https://pinyin.sogou.com/d/dict/download_cell.php?id=4&name=%E7%BD%91%E7%BB%9C%E6%B5%81%E8%A1%8C%E6%96%B0%E8%AF%8D%E3%80%90%E5%AE%98%E6%96%B9%E6%8E%A8%E8%8D%90%E3%80%91
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Rime,
    Text,
    Scel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub format: SourceFormat,
    pub url: String,
}

/// Reads `sources.txt`, creating it with the defaults when missing.
pub fn load_sources(user_dir: &Path) -> Vec<Source> {
    let p = user_dir.join(SOURCES_FILE);
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            let _ = fs::create_dir_all(user_dir);
            let _ = fs::write(&p, DEFAULT_SOURCES);
            DEFAULT_SOURCES.to_string()
        }
    };
    parse_sources(&text)
}

pub fn parse_sources(text: &str) -> Vec<Source> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let (fmt, url) = l.split_once(char::is_whitespace)?;
            let format = match fmt {
                "rime" => SourceFormat::Rime,
                "text" | "tsv" | "txt" => SourceFormat::Text,
                "scel" => SourceFormat::Scel,
                _ => return None,
            };
            Some(Source { format, url: url.trim().to_string() })
        })
        .collect()
}

/// Parses a downloaded source into (word, key, count).
pub fn parse_source(format: SourceFormat, bytes: &[u8]) -> io::Result<Vec<(String, Vec<SylId>, u32)>> {
    match format {
        SourceFormat::Rime | SourceFormat::Text => Ok(parse_word_list(&decode_text(bytes))),
        SourceFormat::Scel => parse_scel(bytes),
    }
}

/// Parses a Sogou `.scel` cell dictionary.
///
/// Layout: magic at 0; pinyin table from 0x1540 (u32 count, then entries of
/// index u16, byte length u16, UTF-16LE pinyin); words from 0x2628 as groups of
/// (homophone count u16, pinyin-index byte length u16, pinyin indexes u16...,
/// then per word: byte length u16, UTF-16LE word, extra length u16, extra bytes
/// whose first u16 is a frequency).
pub fn parse_scel(b: &[u8]) -> io::Result<Vec<(String, Vec<SylId>, u32)>> {
    const PY_AT: usize = 0x1540;
    const WORDS_AT: usize = 0x2628;
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a Sogou .scel file");
    if b.len() < WORDS_AT || b[0..4] != [0x40, 0x15, 0x00, 0x00] {
        return Err(bad());
    }
    let u16_at = |o: usize| -> Option<u16> { b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])) };
    let utf16 = |s: &[u8]| -> String {
        let u: Vec<u16> = s.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    };
    // The table starts with an entry count. In older files the words begin at
    // 0x2628; newer files have a longer table and the words follow it directly.
    let count = u16_at(PY_AT).unwrap_or(0) as usize;
    let mut table: HashMap<u16, Option<SylId>> = HashMap::new();
    let mut pos = PY_AT + 4;
    for _ in 0..count {
        let (Some(idx), Some(len)) = (u16_at(pos), u16_at(pos + 2)) else { break };
        let len = len as usize;
        if len == 0 || pos + 4 + len > b.len() {
            break;
        }
        let py = utf16(&b[pos + 4..pos + 4 + len]);
        table.insert(idx, syllable::id_of(&py));
        pos += 4 + len;
    }
    let words_at = pos.max(WORDS_AT);
    let mut out = Vec::new();
    let mut pos = words_at;
    while pos + 4 <= b.len() {
        let (Some(same), Some(plen)) = (u16_at(pos), u16_at(pos + 2)) else { break };
        pos += 4;
        let plen = plen as usize;
        if pos + plen > b.len() {
            break;
        }
        let key: Option<Vec<SylId>> = (0..plen / 2)
            .map(|i| u16_at(pos + 2 * i).and_then(|ix| table.get(&ix).copied().flatten()))
            .collect();
        pos += plen;
        for _ in 0..same {
            let Some(wlen) = u16_at(pos) else { return Ok(out) };
            let wlen = wlen as usize;
            pos += 2;
            if pos + wlen > b.len() {
                return Ok(out);
            }
            let word = utf16(&b[pos..pos + wlen]);
            pos += wlen;
            let Some(elen) = u16_at(pos) else { return Ok(out) };
            let count = u16_at(pos + 2).unwrap_or(1) as u32;
            pos += 2 + elen as usize;
            if let Some(k) = &key {
                if k.len() == word.chars().count() {
                    out.push((word, k.clone(), count.max(1)));
                }
            }
        }
    }
    Ok(out)
}

/// Builds and activates a new online layer from downloaded words. Words the
/// system dictionary already has are dropped. Returns how many words it holds.
pub fn install_online_layer(
    user_dir: &Path,
    sys: Option<&SysDict>,
    words: Vec<(String, Vec<SylId>, u32)>,
) -> io::Result<usize> {
    let mut merged: HashMap<(String, Vec<SylId>), u32> = HashMap::new();
    for (w, k, c) in words {
        let slot = merged.entry((w, k)).or_insert(0);
        *slot = (*slot).max(c);
    }
    if let Some(sys) = sys {
        merged.retain(|(w, k), _| {
            let ranges: Vec<_> = k.iter().map(|&i| (i, i)).collect();
            let mut hits = Vec::new();
            sys.lookup(&ranges, &mut hits);
            !hits.iter().any(|h| &h.word == w)
        });
    }
    // Lists use unrelated frequency scales; squash them so a new word ranks like
    // an ordinary word, never above the most common ones.
    let items = merged.into_iter().map(|((w, k), c)| (w, k, 50.0 + (c as f64).sqrt().min(2000.0)));
    let name = format!("online-{}.pyd", crate::userdict::now_unix());
    let tmp = user_dir.join(format!("{name}.tmp"));
    let n = {
        let mut f = io::BufWriter::new(fs::File::create(&tmp)?);
        let n = write_sys_dict(items, &mut f)?;
        io::Write::flush(&mut f)?;
        n
    };
    fs::rename(&tmp, user_dir.join(&name))?;
    let ptr_tmp = user_dir.join(format!("{ONLINE_POINTER}.tmp"));
    fs::write(&ptr_tmp, &name)?;
    replace_file(&ptr_tmp, &user_dir.join(ONLINE_POINTER))?;
    cleanup_old_layers(user_dir, &name);
    Ok(n)
}

/// The online layer file currently in use, if any.
pub fn current_online_layer(user_dir: &Path) -> Option<PathBuf> {
    let name = fs::read_to_string(user_dir.join(ONLINE_POINTER)).ok()?;
    let name = name.trim();
    if name.is_empty() || name.contains(['/', '\\']) {
        return None;
    }
    Some(user_dir.join(name))
}

/// Deletes old layers; ones still mapped by running apps fail and are retried
/// next time.
fn cleanup_old_layers(user_dir: &Path, keep: &str) {
    if let Ok(rd) = fs::read_dir(user_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("online-") && n.ends_with(".pyd") && n != keep {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// Renames `from` over `to`, replacing it (small files that are never mapped).
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = fs::remove_file(to);
            fs::rename(from, to)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal .scel file with the documented layout.
    fn fake_scel(words: &[(&str, &[&str], u16)]) -> Vec<u8> {
        let mut b = vec![0u8; 0x2628];
        b[0..4].copy_from_slice(&[0x40, 0x15, 0x00, 0x00]);
        let mut syls: Vec<&str> = words.iter().flat_map(|w| w.1.iter().copied()).collect();
        syls.sort();
        syls.dedup();
        b[0x1540..0x1542].copy_from_slice(&(syls.len() as u16).to_le_bytes());
        let mut pos = 0x1540 + 4;
        for (i, s) in syls.iter().enumerate() {
            let u: Vec<u8> = s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
            b[pos..pos + 2].copy_from_slice(&(i as u16).to_le_bytes());
            b[pos + 2..pos + 4].copy_from_slice(&(u.len() as u16).to_le_bytes());
            b[pos + 4..pos + 4 + u.len()].copy_from_slice(&u);
            pos += 4 + u.len();
        }
        for (w, py, f) in words {
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&((py.len() * 2) as u16).to_le_bytes());
            for p in *py {
                let ix = syls.iter().position(|s| s == p).unwrap() as u16;
                b.extend_from_slice(&ix.to_le_bytes());
            }
            let u: Vec<u8> = w.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
            b.extend_from_slice(&(u.len() as u16).to_le_bytes());
            b.extend_from_slice(&u);
            b.extend_from_slice(&10u16.to_le_bytes());
            let mut ext = vec![0u8; 10];
            ext[0..2].copy_from_slice(&f.to_le_bytes());
            b.extend_from_slice(&ext);
        }
        b
    }

    #[test]
    fn scel_parsing() {
        let data = fake_scel(&[("绝绝子", &["jue", "jue", "zi"], 42), ("躺平", &["tang", "ping"], 7)]);
        let words = parse_scel(&data).unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].0, "绝绝子");
        assert_eq!(syllable::format_key(&words[0].1), "jue jue zi");
        assert_eq!(words[0].2, 42);
        assert!(parse_scel(b"nope").is_err());
    }

    /// A real "网络流行新词" file, when present (newer layout: longer pinyin table).
    #[test]
    fn real_sogou_file() {
        let Ok(data) = fs::read("/tmp/sogou/new.scel") else { return };
        let words = parse_scel(&data).unwrap();
        assert!(words.len() > 1000, "{}", words.len());
        assert!(words.iter().any(|w| w.0 == "阿斌" && syllable::format_key(&w.1) == "a bin"));
    }

    #[test]
    fn sources_parse() {
        let s = parse_sources(DEFAULT_SOURCES);
        assert_eq!(s.len(), 3);
        assert_eq!(s[2].format, SourceFormat::Scel);
    }

    #[test]
    fn online_layer_install() {
        let dir = std::env::temp_dir().join(format!("pyime-online-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let k = |s: &str| syllable::parse_key(s).unwrap();
        let n = install_online_layer(&dir, None, vec![("躺平".into(), k("tang ping"), 5)]).unwrap();
        assert_eq!(n, 1);
        let layer = SysDict::open(&current_online_layer(&dir).unwrap()).unwrap();
        assert_eq!(layer.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
