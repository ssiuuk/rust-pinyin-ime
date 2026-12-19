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

/// The user's own Traditional spellings (`simplified<TAB>traditional`), so a
/// word added as 張三豐 shows as 張三豐 rather than a generic conversion.
pub const USER_S2T_FILE: &str = "user-s2t.txt";

/// Records the user's Traditional spelling of `simp` in `user_dir`.
pub fn save_user_spelling(user_dir: &Path, simp: &str, trad: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(user_dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(user_dir.join(USER_S2T_FILE))?;
    writeln!(f, "{simp}\t{trad}")
}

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
    /// Traditional -> Simplified, built on first use (only tools need it).
    rev: std::sync::OnceLock<Reverse>,
}

#[derive(Debug, Default)]
struct Reverse {
    phrases: HashMap<String, String>,
    max_phrase: usize,
    chars: HashMap<char, char>,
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

    /// Adds (or replaces) a phrase conversion, e.g. the user's own Traditional
    /// spelling of a word they added.
    pub fn add_phrase(&mut self, simp: &str, trad: &str) {
        let n = simp.chars().count();
        if n == 0 || n != trad.chars().count() {
            return;
        }
        self.max_phrase = self.max_phrase.max(n);
        self.phrases.insert(simp.to_string(), trad.to_string());
        self.rev.take();
    }

    /// Adds the user's spellings from a `simplified<TAB>traditional` file.
    pub fn add_user_phrases(&mut self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else { return };
        for line in text.lines() {
            if let Some((s, t)) = line.split_once('\t') {
                self.add_phrase(s.trim(), t.trim());
            }
        }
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

    /// Converts Traditional (or mixed) text to Simplified, e.g. a word the user
    /// typed into "Add word" or an imported word list. Simplified text is
    /// returned unchanged.
    pub fn to_simplified(&self, text: &str) -> String {
        let rev = self.rev.get_or_init(|| self.build_reverse());
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        let mut key = String::new();
        while i < n {
            let mut matched = false;
            for len in (2..=rev.max_phrase.min(n - i)).rev() {
                key.clear();
                key.extend(&chars[i..i + len]);
                if let Some(v) = rev.phrases.get(&key) {
                    out.push_str(v);
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                out.push(rev.chars.get(&chars[i]).copied().unwrap_or(chars[i]));
                i += 1;
            }
        }
        out
    }

    fn build_reverse(&self) -> Reverse {
        let mut r = Reverse::default();
        // Phrases that stay the same (乾隆) matter too: they keep 乾 from
        // turning into 干.
        for (simp, trad) in &self.phrases {
            r.max_phrase = r.max_phrase.max(trad.chars().count());
            let slot = r.phrases.entry(trad.clone()).or_insert_with(|| simp.clone());
            if simp == trad {
                slot.clone_from(simp);
            }
        }
        // A Traditional character goes back to the Simplified one that lists it
        // earliest (its main form). Characters that are themselves Simplified
        // keys (后, 干, 里) stay as they are.
        let mut best: HashMap<char, (usize, char)> = HashMap::new();
        for (&simp, forms) in &self.chars {
            for (rank, f) in forms.iter().enumerate() {
                let mut it = f.chars();
                let (Some(t), None) = (it.next(), it.next()) else { continue };
                if t == simp || self.chars.contains_key(&t) {
                    continue;
                }
                let slot = best.entry(t).or_insert((rank, simp));
                if rank < slot.0 || (rank == slot.0 && simp < slot.1) {
                    *slot = (rank, simp);
                }
            }
        }
        r.chars = best.into_iter().map(|(t, (_, s))| (t, s)).collect();
        // Taiwan/Hong Kong forms (裡, 綫) go back through the standard form.
        for table in [&self.tw, &self.hk] {
            for (&std, v) in table {
                let mut it = v.chars();
                if let (Some(var), None) = (it.next(), it.next()) {
                    if var != std && !self.chars.contains_key(&var) {
                        let simp = r.chars.get(&std).copied().unwrap_or(std);
                        r.chars.entry(var).or_insert(simp);
                    }
                }
            }
        }
        r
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
mod reverse_tests {
    use super::*;

    #[test]
    fn traditional_to_simplified() {
        let t = S2T::parse("P\t头发\t頭髮\nP\t干净\t乾淨\nP\t乾隆\t乾隆\nC\t发\t發 髮\nC\t头\t頭\nC\t干\t幹 乾 干\nC\t张\t張\nC\t里\t裏 里\nC\t丰\t豐 丰\nT\t裏\t裡\n");
        assert_eq!(t.to_simplified("頭髮"), "头发");
        assert_eq!(t.to_simplified("乾淨"), "干净");
        assert_eq!(t.to_simplified("乾隆"), "乾隆");
        assert_eq!(t.to_simplified("張三豐"), "张三丰");
        assert_eq!(t.to_simplified("裡面"), "里面");
        assert_eq!(t.to_simplified("发展"), "发展");
    }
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
