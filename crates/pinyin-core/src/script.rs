//! Simplified -> Traditional output, using OpenCC's conversion tables (Apache-2.0).
//!
//! The dictionary is in Simplified Chinese; candidates are converted just before
//! they are shown. Phrases are converted as a whole first (头发 -> 頭髮, not 頭發),
//! then single characters. A single-character candidate with several Traditional
//! forms (发 -> 發 / 髮) is offered once per form.
//!
//! Data file `s2t.txt` (built by `pinyinctl build-s2t`): one entry per line,
//! `<kind>\t<simplified>\t<traditional> [<alternative>...]`, kind P (phrase),
//! C (character), T (Taiwan variant), H (Hong Kong variant).

use std::collections::HashMap;
use std::path::Path;

pub const S2T_FILE: &str = "s2t.txt";

/// The script candidates are shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Script {
    /// Traditional characters, OpenCC standard forms.
    #[default]
    Traditional,
    /// Traditional with Taiwan variants (台, 着 -> 著 ...).
    TraditionalTw,
    /// Traditional with Hong Kong variants (裡 -> 裏 ...).
    TraditionalHk,
    Simplified,
}

impl Script {
    pub fn parse(s: &str) -> Option<Script> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "traditional" | "trad" | "t" | "zh-hant" => Script::Traditional,
            "traditional-tw" | "tw" | "zh-tw" => Script::TraditionalTw,
            "traditional-hk" | "hk" | "zh-hk" => Script::TraditionalHk,
            "simplified" | "simp" | "s" | "zh-hans" | "zh-cn" => Script::Simplified,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Script::Traditional => "traditional",
            Script::TraditionalTw => "traditional-tw",
            Script::TraditionalHk => "traditional-hk",
            Script::Simplified => "simplified",
        }
    }

    pub fn is_traditional(self) -> bool {
        self != Script::Simplified
    }
}

#[derive(Debug, Default)]
pub struct S2T {
    phrases: HashMap<String, String>,
    max_phrase: usize,
    chars: HashMap<char, Vec<String>>,
    tw: HashMap<char, String>,
    hk: HashMap<char, String>,
}

impl S2T {
    pub fn load(path: &Path) -> Option<S2T> {
        Some(Self::parse(&std::fs::read_to_string(path).ok()?))
    }

    pub fn parse(text: &str) -> S2T {
        let mut s = S2T::default();
        for line in text.lines() {
            let mut f = line.splitn(3, '\t');
            let (Some(kind), Some(key), Some(vals)) = (f.next(), f.next(), f.next()) else { continue };
            let vals: Vec<String> = vals.split(' ').filter(|v| !v.is_empty()).map(str::to_string).collect();
            let Some(first) = vals.first().cloned() else { continue };
            let single = {
                let mut it = key.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) => Some(c),
                    _ => None,
                }
            };
            match (kind, single) {
                ("P", _) => {
                    s.max_phrase = s.max_phrase.max(key.chars().count());
                    s.phrases.insert(key.to_string(), first);
                }
                ("C", Some(c)) => {
                    s.chars.insert(c, vals);
                }
                ("T", Some(c)) => {
                    s.tw.insert(c, first);
                }
                ("H", Some(c)) => {
                    s.hk.insert(c, first);
                }
                _ => {}
            }
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    fn variant(&self, script: Script, out: &str) -> String {
        let table = match script {
            Script::TraditionalTw => &self.tw,
            Script::TraditionalHk => &self.hk,
            _ => return out.to_string(),
        };
        out.chars().map(|c| table.get(&c).cloned().unwrap_or_else(|| c.to_string())).collect()
    }

    /// Converts Simplified text to the given script.
    pub fn convert(&self, text: &str, script: Script) -> String {
        if script == Script::Simplified {
            return text.to_string();
        }
        // Byte offsets of each character, so phrase keys are slices, not copies.
        let offs: Vec<usize> = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).collect();
        let n = offs.len() - 1;
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < n {
            let mut matched = false;
            let max = self.max_phrase.min(n - i);
            for len in (2..=max).rev() {
                if let Some(v) = self.phrases.get(&text[offs[i]..offs[i + len]]) {
                    out.push_str(v);
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                let c = text[offs[i]..].chars().next().unwrap_or(' ');
                match self.chars.get(&c) {
                    Some(v) => out.push_str(&v[0]),
                    None => out.push(c),
                }
                i += 1;
            }
        }
        self.variant(script, &out)
    }

    /// All forms of `text` to offer as candidates: several for an ambiguous
    /// single character, otherwise the one conversion.
    pub fn forms(&self, text: &str, script: Script) -> Vec<String> {
        if script == Script::Simplified {
            return vec![text.to_string()];
        }
        let mut it = text.chars();
        if let (Some(c), None) = (it.next(), it.next()) {
            if let Some(v) = self.chars.get(&c) {
                let mut out: Vec<String> = Vec::new();
                for f in v {
                    let f = self.variant(script, f);
                    if !out.contains(&f) {
                        out.push(f);
                    }
                }
                return out;
            }
        }
        vec![self.convert(text, script)]
    }
}

/// Builds `s2t.txt` from OpenCC's STPhrases, STCharacters, TWVariants and
/// HKVariants files.
pub fn build_s2t(phrases: &str, chars: &str, tw: &str, hk: &str) -> String {
    let mut out = String::from("# Simplified -> Traditional, from OpenCC (Apache-2.0)\n");
    for (kind, text) in [("P", phrases), ("C", chars), ("T", tw), ("H", hk)] {
        for line in text.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            if let Some((k, v)) = line.split_once('\t') {
                out.push_str(&format!("{kind}\t{k}\t{}\n", v.trim()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> S2T {
        S2T::parse(&build_s2t(
            "头发\t頭髮\n",
            "发\t發 髮\n头\t頭\n台\t臺 檯 颱\n这\t這\n里\t裏 裡\n",
            "臺\t台\n",
            "裏\t裏\n",
        ))
    }

    #[test]
    fn converts_phrases_then_chars() {
        let s = sample();
        assert_eq!(s.convert("头发", Script::Traditional), "頭髮");
        assert_eq!(s.convert("发这", Script::Traditional), "發這");
        assert_eq!(s.convert("台", Script::Traditional), "臺");
        assert_eq!(s.convert("台", Script::TraditionalTw), "台");
        assert_eq!(s.convert("头发", Script::Simplified), "头发");
        assert_eq!(s.forms("发", Script::Traditional), ["發", "髮"]);
        assert_eq!(s.forms("台", Script::TraditionalTw), ["台", "檯", "颱"]);
    }
}
