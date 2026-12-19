//! Works out the pinyin of a word typed without it (张三丰 -> zhang san feng),
//! so words can be added and word lists imported without writing pinyin.
//!
//! Each character's possible readings come from the `pinyin` crate
//! (mozillazg/rust-pinyin, built on pinyin-data). For characters with several
//! readings (长 chang/zhang, 行 xing/hang) the IME's own dictionaries decide:
//! the word is split into the fewest known words, using the reading each known
//! word has.

use pinyin::ToPinyinMulti;
use pinyin_core::syllable::{format_key, id_of, SylId};
use pinyin_core::Engine;

const MAX_PART: usize = 6;
const MAX_COMBOS: usize = 64;

/// Possible syllables of one character, most common first.
fn readings(c: char) -> Vec<SylId> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4];
    for multi in (&*c.encode_utf8(&mut buf)).to_pinyin_multi().flatten() {
        for p in multi {
            let plain = p.plain().replace('ü', "v");
            if let Some(id) = id_of(&plain) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

/// Every reading of a run of characters, up to MAX_COMBOS.
fn combos(options: &[Vec<SylId>]) -> Vec<Vec<SylId>> {
    let mut out: Vec<Vec<SylId>> = vec![Vec::new()];
    for opts in options {
        let mut next = Vec::new();
        for prefix in &out {
            for &o in opts {
                if next.len() >= MAX_COMBOS {
                    break;
                }
                let mut k = prefix.clone();
                k.push(o);
                next.push(k);
            }
        }
        out = next;
    }
    out
}

/// The pinyin of `word` (Simplified or Traditional), space separated, or None
/// if some character has no known reading.
pub fn guess(engine: &Engine, word: &str) -> Option<String> {
    let simp = engine.to_simplified(word);
    let chars: Vec<char> = simp.chars().collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }
    let options: Vec<Vec<SylId>> = chars.iter().map(|&c| readings(c)).collect();
    if options.iter().any(|o| o.is_empty()) {
        return None;
    }
    // best[i]: (parts, score, key) for the first i characters.
    let mut best: Vec<Option<(usize, f32, Vec<SylId>)>> = vec![None; n + 1];
    best[0] = Some((0, 0.0, Vec::new()));
    for i in 0..n {
        let Some((parts, score, key)) = best[i].clone() else { continue };
        for len in 1..=MAX_PART.min(n - i) {
            let text: String = chars[i..i + len].iter().collect();
            let mut found: Option<(f32, Vec<SylId>)> = None;
            for k in combos(&options[i..i + len]) {
                if let Some(s) = engine.word_score(&text, &k) {
                    if found.as_ref().is_none_or(|(fs, _)| s > *fs) {
                        found = Some((s, k));
                    }
                }
            }
            // A single character nobody knows: its most common reading.
            let (s, k) = match found {
                Some(f) => f,
                None if len == 1 => (-30.0, vec![options[i][0]]),
                None => continue,
            };
            let cand = (parts + 1, score + s, [key.as_slice(), &k].concat());
            let slot = &mut best[i + len];
            let better = match slot {
                None => true,
                Some((p, sc, _)) => cand.0 < *p || (cand.0 == *p && cand.1 > *sc),
            };
            if better {
                *slot = Some(cand);
            }
        }
    }
    best[n].as_ref().map(|(_, _, k)| format_key(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinyin_core::lexicon::{write_sys_dict, SysDict};
    use pinyin_core::syllable::parse_key;
    use pinyin_core::userdict::UserStore;

    #[test]
    fn readings_from_context() {
        let words = [("长城", "chang cheng", 900.0), ("长", "zhang", 500.0), ("长", "chang", 400.0), ("银行", "yin hang", 800.0)];
        let mut buf = Vec::new();
        write_sys_dict(words.iter().map(|(w, p, f)| (w.to_string(), parse_key(p).unwrap(), *f)), &mut buf).unwrap();
        let e = Engine::new(Some(SysDict::from_bytes(buf).unwrap()), vec![], UserStore::in_memory());
        assert_eq!(guess(&e, "长城").as_deref(), Some("chang cheng"));
        assert_eq!(guess(&e, "银行").as_deref(), Some("yin hang"));
        assert_eq!(guess(&e, "张三丰").as_deref(), Some("zhang san feng"));
        assert_eq!(guess(&e, "绿").as_deref(), Some("lv"));
    }
}
