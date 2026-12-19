//! Conversion: pinyin letters -> ranked Chinese candidates.
//!
//! 1. The input is cut into syllable edges: full syllables, and partial ones
//!    (an initial like "zh", or any prefix at the end of the input).
//! 2. Walking those edges from every position, the lexicons are searched for words,
//!    which gives a word lattice. Partial syllables cost a small penalty.
//! 3. A Viterbi pass over the lattice forms the best sentence ("phrase forming"),
//!    using unigram probabilities plus the user's learned boosts.
//! 4. Candidates are the formed sentence, then words that start at the beginning of
//!    the input, longest first.

use crate::lexicon::{Hit, Lexicon, MemDict, SysDict};
use crate::syllable::{self, SylId};
use crate::userdict::{user_boost, Op, UserStore, USER_FLOOR_LOGP};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_WORD_SYLLABLES: usize = 10;
const PARTIAL_PENALTY: f32 = 1.5;
/// Prefer fewer, longer words in a sentence.
const LONE_INITIAL_PENALTY: f32 = 3.0;
const WORD_PENALTY: f32 = 2.0;
/// Cost of each syllable matched only through fuzzy pinyin.
const FUZZY_PENALTY: f32 = 1.0;
const UNKNOWN_LOGP: f32 = -40.0;
const MAX_CANDIDATES: usize = 200;

/// One syllable cut of the input.
#[derive(Debug, Clone, Copy)]
struct SylEdge {
    end: usize,
    range: (SylId, SylId),
    partial: bool,
    /// Matched only through a fuzzy pinyin option.
    fuzzy: bool,
}

/// One word in the lattice.
#[derive(Debug, Clone)]
struct WordEdge {
    start: usize,
    end: usize,
    word: String,
    key: Vec<SylId>,
    score: f32,
    /// Byte offsets where the syllables of this word end, for display.
    cuts: Vec<usize>,
    user: bool,
    /// Ends in an abbreviated syllable before the end of the input.
    partial_mid: bool,
}

/// A piece of a candidate: a word and its exact pinyin.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub text: String,
    pub key: Vec<SylId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    /// A sentence formed from several words.
    Sentence,
    /// One dictionary or user word.
    Word,
    /// The raw input letters, when nothing else matches.
    Raw,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub text: String,
    /// How many bytes of the input this candidate consumes.
    pub consumed: usize,
    pub parts: Vec<Part>,
    pub kind: CandidateKind,
    /// True when the user's dictionary contributed (learned or custom word).
    pub user: bool,
    pub score: f32,
}

/// The result of converting one input string.
#[derive(Debug, Clone, Default)]
pub struct Conversion {
    pub candidates: Vec<Candidate>,
    /// The input with syllables separated by apostrophes, e.g. "ni'hao'shi'jie".
    pub display: String,
}

/// The conversion engine and its dictionaries.
pub struct Engine {
    sys: Option<SysDict>,
    online: Option<SysDict>,
    layers: Vec<MemDict>,
    pub user: UserStore,
    /// Script of the candidates shown (Traditional by default).
    pub script: crate::script::Script,
    /// Fuzzy pinyin options (off by default).
    pub fuzzy: syllable::Fuzzy,
    s2t: Option<crate::script::S2T>,
    user_dir: Option<PathBuf>,
    online_name: Option<PathBuf>,
    layers_stamp: Vec<(PathBuf, Option<SystemTime>)>,
    user_s2t_stamp: Option<SystemTime>,
}

impl Engine {
    pub fn new(sys: Option<SysDict>, layers: Vec<MemDict>, user: UserStore) -> Self {
        Engine {
            sys,
            online: None,
            layers,
            user,
            script: crate::script::Script::default(),
            fuzzy: syllable::Fuzzy::default(),
            s2t: None,
            user_dir: None,
            online_name: None,
            layers_stamp: Vec::new(),
            user_s2t_stamp: None,
        }
    }

    /// Loads everything from the data folders:
    /// `sys_dir/sys.pyd` is the system dictionary; in `user_dir` live the online
    /// layer (`online.current` -> `online-*.pyd`), extra word lists
    /// (`online.tsv`, `dicts/*`) and the user dictionary.
    pub fn load(sys_dir: &Path, user_dir: &Path) -> Self {
        let sys = SysDict::open(&sys_dir.join("sys.pyd")).ok();
        let mut e = Engine::new(sys, Vec::new(), UserStore::open(user_dir));
        e.s2t = crate::script::S2T::load(&sys_dir.join(crate::script::S2T_FILE));
        if let Some(t) = e.s2t.as_mut() {
            t.add_user_phrases(&user_dir.join(crate::script::USER_S2T_FILE));
        }
        e.user_s2t_stamp = std::fs::metadata(user_dir.join(crate::script::USER_S2T_FILE)).and_then(|m| m.modified()).ok();
        e.user_dir = Some(user_dir.to_path_buf());
        e.refresh();
        e
    }

    pub fn has_system_dictionary(&self) -> bool {
        self.sys.is_some()
    }

    pub fn system_dictionary(&self) -> Option<&SysDict> {
        self.sys.as_ref()
    }

    /// Picks up dictionary changes made by other processes: learned words, a new
    /// online layer, or edited word lists. Cheap when nothing changed.
    pub fn refresh(&mut self) {
        self.user.refresh();
        let Some(dir) = self.user_dir.clone() else { return };
        let cur = crate::update::current_online_layer(&dir);
        if cur != self.online_name {
            self.online = cur.as_deref().and_then(|p| SysDict::open(p).ok());
            self.online_name = cur;
        }
        let stamp = layer_files(&dir)
            .into_iter()
            .map(|p| {
                let t = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                (p, t)
            })
            .collect::<Vec<_>>();
        if stamp != self.layers_stamp {
            self.layers = load_layers(&dir);
            self.layers_stamp = stamp;
        }
        let spellings = dir.join(crate::script::USER_S2T_FILE);
        let t = std::fs::metadata(&spellings).and_then(|m| m.modified()).ok();
        if t != self.user_s2t_stamp {
            if let Some(s2t) = self.s2t.as_mut() {
                s2t.add_user_phrases(&spellings);
            }
            self.user_s2t_stamp = t;
        }
    }

    /// Sets the Simplified -> Traditional tables (tests and tools).
    pub fn set_s2t(&mut self, t: crate::script::S2T) {
        self.s2t = Some(t);
    }

    /// Converts the candidates' display text to the chosen script. Their `parts`
    /// stay in Simplified, which is what the dictionaries and learning use.
    fn apply_script(&self, conv: &mut Conversion) {
        let Some(t) = &self.s2t else { return };
        if !self.script.is_traditional() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(conv.candidates.len());
        for c in conv.candidates.drain(..) {
            if c.kind == CandidateKind::Raw {
                out.push(c);
                continue;
            }
            for f in t.forms(&c.text, self.script) {
                if seen.insert(f.clone()) {
                    let mut c2 = c.clone();
                    c2.text = f;
                    out.push(c2);
                }
            }
        }
        conv.candidates = out;
    }

    /// Replaces the extra layers.
    pub fn set_layers(&mut self, layers: Vec<MemDict>) {
        self.layers = layers;
    }

    fn lexicons(&self) -> impl Iterator<Item = &dyn Lexicon> {
        self.sys
            .iter()
            .chain(self.online.iter())
            .map(|s| s as &dyn Lexicon)
            .chain(self.layers.iter().map(|l| l as &dyn Lexicon))
            .chain(std::iter::once(self.user.lexicon() as &dyn Lexicon))
    }

    fn has_prefix(&self, ranges: &[(SylId, SylId)]) -> bool {
        self.lexicons().any(|l| l.has_prefix(ranges))
    }

    /// Words for one syllable path, merged across lexicons, with user boosts.
    fn words_for(&self, ranges: &[(SylId, SylId)]) -> Vec<(Hit, bool)> {
        let mut hits = Vec::new();
        for l in self.sys.iter().chain(self.online.iter()) {
            l.lookup(ranges, &mut hits);
        }
        for l in &self.layers {
            l.lookup(ranges, &mut hits);
        }
        let mut best: HashMap<(String, Vec<SylId>), f32> = HashMap::new();
        for h in hits {
            let slot = best.entry((h.word, h.key)).or_insert(f32::NEG_INFINITY);
            *slot = slot.max(h.logp);
        }
        // Words only the user knows start from a floor probability.
        let mut user_hits = Vec::new();
        self.user.lexicon().lookup(ranges, &mut user_hits);
        for h in user_hits {
            best.entry((h.word, h.key)).or_insert(USER_FLOOR_LOGP);
        }
        best.into_iter()
            .filter_map(|((word, key), logp)| {
                let mut score = logp;
                let mut user = false;
                if let Some(e) = self.user.get(&key, &word) {
                    if e.deleted {
                        return None;
                    }
                    if e.count > 0 || e.custom {
                        score = score.max(USER_FLOOR_LOGP) + user_boost(e);
                        user = true;
                    }
                }
                Some((Hit { word, key, logp: score }, user))
            })
            .collect()
    }

    /// Converts a run of pinyin letters (with optional apostrophes).
    pub fn convert(&self, input: &str) -> Conversion {
        let input: String = input.chars().filter(|c| c.is_ascii_alphabetic() || *c == '\'').collect();
        let input = input.to_ascii_lowercase();
        let n = input.len();
        if n == 0 {
            return Conversion::default();
        }
        let edges = syllable_edges(&input, self.fuzzy);
        let words = self.word_lattice(&input, &edges);

        // Viterbi over byte positions.
        let mut best: Vec<Option<(f32, usize)>> = vec![None; n + 1]; // (score, word index)
        let mut by_start: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        for (i, w) in words.iter().enumerate() {
            by_start[w.start].push(i);
        }
        let mut back: Vec<Option<usize>> = vec![None; n + 1]; // previous position for skips
        let mut reach: Vec<Option<f32>> = vec![None; n + 1];
        reach[0] = Some(0.0);
        let bytes = input.as_bytes();
        for pos in 0..n {
            let Some(base) = reach[pos] else { continue };
            if bytes[pos] == b'\'' {
                if reach[pos + 1].is_none_or(|s| base > s) {
                    reach[pos + 1] = Some(base);
                    best[pos + 1] = None;
                    back[pos + 1] = Some(pos);
                }
                continue;
            }
            for &wi in &by_start[pos] {
                let w = &words[wi];
                let s = base + w.score - WORD_PENALTY;
                if reach[w.end].is_none_or(|old| s > old) {
                    reach[w.end] = Some(s);
                    best[w.end] = Some((s, wi));
                    back[w.end] = Some(pos);
                }
            }
        }

        let mut conv = Conversion::default();
        let mut path: Vec<&WordEdge> = Vec::new();
        if reach[n].is_some() {
            let mut at = n;
            while at > 0 {
                let prev = back[at].unwrap_or(0);
                if let Some((_, wi)) = best[at] {
                    path.push(&words[wi]);
                }
                at = prev;
            }
            path.reverse();
        }
        conv.display = display_string(&input, &path);

        // The same text is offered once: the first (longest, best) occurrence.
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let push = |c: Candidate, list: &mut Vec<Candidate>, seen: &mut std::collections::HashSet<String>| {
            if seen.insert(c.text.clone()) {
                list.push(c);
            }
        };

        let sentence_text: String = path.iter().map(|w| w.word.as_str()).collect();
        let first = bytes.iter().position(|&b| b != b'\'').unwrap_or(n);
        // When the formed sentence is itself one dictionary word, offer the word.
        let sentence_is_word = by_start[first].iter().any(|&i| words[i].end == n && words[i].word == sentence_text);
        if path.len() > 1 && !sentence_is_word && path.iter().any(|w| !w.key.is_empty()) {
            let parts: Vec<Part> =
                path.iter().map(|w| Part { text: w.word.clone(), key: w.key.clone() }).collect();
            let text: String = path.iter().map(|w| w.word.as_str()).collect();
            let score = reach[n].unwrap_or(f32::NEG_INFINITY);
            push(
                Candidate {
                    text,
                    consumed: n,
                    parts,
                    kind: CandidateKind::Sentence,
                    user: path.iter().any(|w| w.user),
                    score,
                },
                &mut conv.candidates,
                &mut seen,
            );
        }

        // Words starting at the first letter (after leading apostrophes): the
        // sentence's word first if it is one, then words of whole syllables
        // (longest first), then guesses that stop at an abbreviated syllable
        // mid-input ("nih|ao" -> 你会).
        let mut starters: Vec<&WordEdge> = by_start[first].iter().map(|&i| &words[i]).collect();
        let group = |w: &WordEdge| -> u8 {
            if sentence_is_word && w.end == n && w.word == sentence_text {
                0
            } else if !w.partial_mid || w.end == n {
                1
            } else {
                2
            }
        };
        starters.sort_by(|a, b| {
            group(a).cmp(&group(b)).then_with(|| {
                if group(a) == 2 { std::cmp::Ordering::Equal } else { b.end.cmp(&a.end) }
            }).then_with(|| b.score.total_cmp(&a.score))
        });
        for w in starters {
            if conv.candidates.len() >= MAX_CANDIDATES {
                break;
            }
            if w.score <= UNKNOWN_LOGP {
                continue;
            }
            // Consume trailing apostrophes too, so they don't linger.
            let mut consumed = w.end;
            while consumed < n && bytes[consumed] == b'\'' {
                consumed += 1;
            }
            push(
                Candidate {
                    text: w.word.clone(),
                    consumed,
                    parts: vec![Part { text: w.word.clone(), key: w.key.clone() }],
                    kind: CandidateKind::Word,
                    user: w.user,
                    score: w.score,
                },
                &mut conv.candidates,
                &mut seen,
            );
        }

        self.apply_script(&mut conv);
        if conv.candidates.is_empty() {
            let raw: String = input.chars().filter(|c| *c != '\'').collect();
            conv.candidates.push(Candidate {
                text: raw,
                consumed: n,
                parts: Vec::new(),
                kind: CandidateKind::Raw,
                user: false,
                score: UNKNOWN_LOGP,
            });
        }
        conv
    }

    fn word_lattice(&self, input: &str, edges: &[Vec<SylEdge>]) -> Vec<WordEdge> {
        let n = input.len();
        let mut out = Vec::new();
        let mut ranges: Vec<(SylId, SylId)> = Vec::new();
        let mut cuts: Vec<usize> = Vec::new();
        for start in 0..n {
            if input.as_bytes()[start] == b'\'' {
                continue;
            }
            let before = out.len();
            self.walk(input, edges, start, start, &mut ranges, &mut cuts, 0, &mut out);
            if out.len() == before {
                // Nothing matches here: let the raw letter through so the lattice
                // stays connected. Its score keeps it out of the candidates.
                let end = start + 1;
                out.push(WordEdge {
                    start,
                    end,
                    word: input[start..end].to_string(),
                    key: Vec::new(),
                    score: UNKNOWN_LOGP,
                    cuts: vec![end],
                    user: false,
                    partial_mid: false,
                });
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        input: &str,
        edges: &[Vec<SylEdge>],
        start: usize,
        pos: usize,
        ranges: &mut Vec<(SylId, SylId)>,
        cuts: &mut Vec<usize>,
        partials: usize,
        out: &mut Vec<WordEdge>,
    ) {
        if ranges.len() >= MAX_WORD_SYLLABLES || pos >= input.len() {
            return;
        }
        for e in &edges[pos] {
            ranges.push(e.range);
            cuts.push(e.end);
            if self.has_prefix(ranges) {
                let p = partials + e.partial as usize;
                let fuzzy_cost = if e.fuzzy { FUZZY_PENALTY } else { 0.0 };
                // A lone initial standing for one character is a weak guess;
                // abbreviations should form words ("zs" -> 知识, not 张是).
                let lone = if ranges.len() == 1 && e.partial && e.range.0 != e.range.1 {
                    LONE_INITIAL_PENALTY
                } else {
                    0.0
                };
                for (hit, user) in self.words_for(ranges) {
                    out.push(WordEdge {
                        start,
                        end: e.end,
                        word: hit.word,
                        key: hit.key,
                        score: hit.logp - PARTIAL_PENALTY * p as f32 - lone - fuzzy_cost,
                        cuts: cuts.clone(),
                        user,
                        partial_mid: p > 0 && e.end < input.len(),
                    });
                }
                // An apostrophe ends a syllable but may sit inside a word ("xi'an").
                let mut next = e.end;
                if next < input.len() && input.as_bytes()[next] == b'\'' {
                    next += 1;
                }
                self.walk(input, edges, start, next, ranges, cuts, p, out);
            }
            ranges.pop();
            cuts.pop();
        }
    }

    // ---- Learning -------------------------------------------------------

    /// Records that the user committed these choices for one input. Each chosen
    /// word gets a boost. When the input was built from several separate choices,
    /// the combination is learned as a new phrase, so it is formed automatically
    /// next time (the same way Google Pinyin learned phrases).
    pub fn learn(&mut self, choices: &[Candidate]) {
        let mut all_parts: Vec<&Part> = Vec::new();
        for c in choices {
            if c.kind == CandidateKind::Raw {
                return; // Don't learn from text the dictionary could not convert.
            }
            for p in &c.parts {
                self.user.record(Op::Learn, &p.text, &p.key);
            }
            all_parts.extend(c.parts.iter());
        }
        if choices.len() > 1 {
            let text: String = all_parts.iter().map(|p| p.text.as_str()).collect();
            let key: Vec<SylId> = all_parts.iter().flat_map(|p| p.key.iter().copied()).collect();
            let chars = text.chars().count();
            if (2..=12).contains(&chars) && chars == key.len() {
                self.user.record(Op::Learn, &text, &key);
            }
        }
    }

    /// Adds a custom word, e.g. a name. `pinyin` is space or apostrophe separated.
    /// How likely `word` is with exactly this pinyin, if any dictionary
    /// (or the user) knows it: used to pick readings for words typed without pinyin.
    pub fn word_score(&self, word: &str, key: &[SylId]) -> Option<f32> {
        if key.is_empty() {
            return None;
        }
        let ranges: Vec<(SylId, SylId)> = key.iter().map(|&k| (k, k)).collect();
        self.words_for(&ranges).into_iter().filter(|(h, _)| h.word == word).map(|(h, _)| h.logp).reduce(f32::max)
    }

    /// Traditional text to Simplified (unchanged without the conversion table).
    /// Words are stored in Simplified and shown in the chosen script.
    pub fn to_simplified(&self, text: &str) -> String {
        match &self.s2t {
            Some(t) => t.to_simplified(text),
            None => text.to_string(),
        }
    }

    pub fn add_custom(&mut self, word: &str, pinyin: &str) -> Result<(), String> {
        let typed = word.trim();
        let simp = self.to_simplified(typed);
        let word = &simp;
        let key = syllable::parse_key(pinyin)
            .or_else(|| syllable::split_compact(pinyin))
            .ok_or_else(|| format!("'{pinyin}' is not valid pinyin"))?;
        if key.len() != word.chars().count() {
            return Err(format!("'{word}' has {} characters but '{pinyin}' has {} syllables", word.chars().count(), key.len()));
        }
        self.user.record(Op::Add, word, &key);
        if typed != simp {
            // Keep the user's own Traditional spelling for display.
            if let Some(t) = self.s2t.as_mut() {
                t.add_phrase(&simp, typed);
            }
            if let Some(dir) = &self.user_dir {
                let _ = crate::script::save_user_spelling(dir, &simp, typed);
            }
        }
        Ok(())
    }

    /// Removes a learned word, or hides a dictionary word, for one candidate.
    pub fn forget(&mut self, c: &Candidate) {
        if c.parts.len() == 1 {
            self.user.record(Op::Delete, &c.parts[0].text, &c.parts[0].key);
        }
    }
}

fn layer_files(user_dir: &Path) -> Vec<PathBuf> {
    let mut files = vec![user_dir.join(crate::update::ONLINE_FILE)];
    if let Ok(rd) = std::fs::read_dir(user_dir.join("dicts")) {
        let mut extra: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file()).collect();
        extra.sort();
        files.extend(extra);
    }
    files
}

/// Loads `online.tsv` and every word list in `user_dir/dicts/` as layers.
pub fn load_layers(user_dir: &Path) -> Vec<MemDict> {
    let mut layers = Vec::new();
    for f in layer_files(user_dir) {
        if let Ok(text) = crate::userdict::read_text_any(&f) {
            let words = crate::userdict::parse_word_list(&text);
            if !words.is_empty() {
                layers.push(layer_from_counts(words));
            }
        }
    }
    layers
}

/// Turns (word, key, count) lists into a lexicon. Word lists from the internet carry
/// counts on unrelated scales, so they are mapped into a band that ranks new words
/// alongside ordinary dictionary words without overriding very common ones.
pub fn layer_from_counts(words: Vec<(String, Vec<SylId>, u32)>) -> MemDict {
    let max = words.iter().map(|w| w.2).max().unwrap_or(1).max(1) as f32;
    MemDict::from_entries(words.into_iter().map(|(w, k, c)| {
        let rel = (1.0 + c as f32).ln() / (1.0 + max).ln(); // 0..1
        (w, k, -15.0 + 5.0 * rel)
    }))
}

/// All syllable edges starting at each byte position.
fn syllable_edges(input: &str, fuzzy: syllable::Fuzzy) -> Vec<Vec<SylEdge>> {
    let n = input.len();
    let mut edges = vec![Vec::new(); n + 1];
    for start in 0..n {
        if input.as_bytes()[start] == b'\'' {
            continue;
        }
        for len in 1..=6.min(n - start) {
            let s = &input[start..start + len];
            if s.contains('\'') {
                break;
            }
            let end = start + len;
            let at_end = end == n || input.as_bytes()[end] == b'\'';
            if let Some(id) = syllable::id_of(s) {
                edges[start].push(SylEdge { end, range: (id, id), partial: false, fuzzy: false });
                for alt in fuzzy.alternatives(id) {
                    edges[start].push(SylEdge { end, range: (alt, alt), partial: false, fuzzy: true });
                }
                // Still typing ("zhan" -> "zhang"): also offer longer syllables.
                if end == n {
                    if let Some(r) = syllable::prefix_range(s) {
                        if r.0 != r.1 {
                            edges[start].push(SylEdge { end, range: r, partial: true, fuzzy: false });
                        }
                    }
                }
            } else if let Some(r) = syllable::prefix_range(s) {
                if syllable::is_initial(s) || at_end {
                    edges[start].push(SylEdge { end, range: r, partial: true, fuzzy: false });
                    if syllable::is_initial(s) {
                        for alt in fuzzy.initial_alternatives(s) {
                            edges[start].push(SylEdge { end, range: alt, partial: true, fuzzy: true });
                        }
                    }
                }
            }
        }
    }
    edges
}

fn display_string(input: &str, path: &[&WordEdge]) -> String {
    if path.is_empty() {
        return input.to_string();
    }
    let mut out = String::new();
    let mut last = 0;
    for w in path {
        let mut from = w.start;
        if from > last {
            // Explicit apostrophes between words are kept as typed.
            out.push_str(&input[last..from]);
        }
        for &cut in &w.cuts {
            if !out.is_empty() && !out.ends_with('\'') {
                out.push('\'');
            }
            let seg = input[from..cut].trim_start_matches('\'');
            out.push_str(seg);
            from = cut;
            if from < input.len() && input.as_bytes()[from] == b'\'' {
                from += 1;
            }
        }
        last = w.end;
    }
    if last < input.len() {
        out.push_str(&input[last..]);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lexicon::write_sys_dict;
    use crate::syllable::parse_key;

    pub(crate) fn test_engine() -> Engine {
        let words: Vec<(&str, &str, f64)> = vec![
            ("你", "ni", 50000.0),
            ("好", "hao", 40000.0),
            ("你好", "ni hao", 20000.0),
            ("世", "shi", 10000.0),
            ("是", "shi", 90000.0),
            ("界", "jie", 5000.0),
            ("世界", "shi jie", 15000.0),
            ("北京", "bei jing", 12000.0),
            ("背景", "bei jing", 9000.0),
            ("北", "bei", 9000.0),
            ("京", "jing", 3000.0),
            ("西安", "xi an", 4000.0),
            ("先", "xian", 6000.0),
            ("中国", "zhong guo", 30000.0),
            ("中", "zhong", 20000.0),
            ("张", "zhang", 9000.0),
            ("站", "zhan", 8000.0),
            ("三", "san", 9000.0),
            ("人", "ren", 30000.0),
            ("民", "min", 9000.0),
            ("人民", "ren min", 9000.0),
        ];
        let mut buf = Vec::new();
        write_sys_dict(
            words.into_iter().map(|(w, p, f)| (w.to_string(), parse_key(p).unwrap(), f)),
            &mut buf,
        )
        .unwrap();
        Engine::new(Some(SysDict::from_bytes(buf).unwrap()), vec![], UserStore::in_memory())
    }

    fn texts(c: &Conversion) -> Vec<&str> {
        c.candidates.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn forms_sentences() {
        let e = test_engine();
        let c = e.convert("nihaoshijie");
        assert_eq!(c.candidates[0].text, "你好世界");
        assert_eq!(c.candidates[0].kind, CandidateKind::Sentence);
        assert_eq!(c.display, "ni'hao'shi'jie");
        assert_eq!(c.candidates[1].text, "你好");
    }

    #[test]
    fn abbreviations_and_partial() {
        let e = test_engine();
        assert_eq!(e.convert("bj").candidates[0].text, "北京");
        assert_eq!(e.convert("zhg").candidates[0].text, "中国");
        assert!(texts(&e.convert("zhan")).contains(&"张"));
        assert_eq!(e.convert("zhan").candidates[0].text, "站");
    }

    #[test]
    fn apostrophe_splits() {
        let e = test_engine();
        assert_eq!(e.convert("xi'an").candidates[0].text, "西安");
        assert_eq!(e.convert("xian").candidates[0].text, "先");
    }

    #[test]
    fn unknown_letters_fall_back() {
        let e = test_engine();
        let c = e.convert("vvv");
        assert_eq!(c.candidates[0].kind, CandidateKind::Raw);
    }

    #[test]
    fn learning_changes_ranking_and_forms_phrases() {
        let mut e = test_engine();
        assert_eq!(e.convert("beijing").candidates[0].text, "北京");
        let pick = e.convert("beijing").candidates.into_iter().find(|c| c.text == "背景").unwrap();
        e.learn(&[pick]);
        assert_eq!(e.convert("beijing").candidates[0].text, "背景");

        // "张" + "三" chosen separately -> "张三" learned as a phrase.
        let zhang = e.convert("zhangsan").candidates.into_iter().find(|c| c.text == "张").unwrap();
        let san = e.convert("san").candidates.into_iter().find(|c| c.text == "三").unwrap();
        e.learn(&[zhang, san]);
        let c = e.convert("zhangsan");
        assert_eq!(c.candidates[0].text, "张三");
        assert!(c.candidates[0].user);
        assert_eq!(e.convert("zs").candidates[0].text, "张三");

        // Forgetting hides it again.
        let learned = c.candidates.into_iter().find(|c| c.text == "张三" && c.kind == CandidateKind::Word).unwrap();
        e.forget(&learned);
        assert!(!e.convert("zhangsan").candidates.iter().any(|c| c.text == "张三" && c.kind == CandidateKind::Word));
    }

    #[test]
    fn traditional_output() {
        let mut e = test_engine();
        e.set_s2t(crate::script::S2T::parse(&crate::script::build_s2t(
            "", "你\t你\n好\t好\n世\t世\n界\t界\n张\t張\n这\t這\n是\t是\n", "", "",
        )));
        let c = e.convert("zhang");
        assert_eq!(c.candidates[0].text, "張");
        assert_eq!(c.candidates[0].parts[0].text, "张");
        e.script = crate::script::Script::Simplified;
        assert_eq!(e.convert("zhang").candidates[0].text, "张");
    }

    #[test]
    fn fuzzy_pinyin() {
        let mut e = test_engine();
        e.script = crate::script::Script::Simplified;
        let c = e.convert("zongguo");
        assert!(c.candidates.iter().all(|c| c.text != "中国"));
        e.fuzzy = syllable::Fuzzy::parse("z-zh");
        let c = e.convert("zongguo");
        assert_eq!(c.candidates[0].text, "中国");
        // Exact matches still win over fuzzy ones.
        let c = e.convert("zhongguo");
        assert_eq!(c.candidates[0].text, "中国");
    }

    #[test]
    fn custom_words() {
        let mut e = test_engine();
        e.add_custom("锟斤拷", "kun jin kao").unwrap();
        assert_eq!(e.convert("kunjinkao").candidates[0].text, "锟斤拷");
        assert!(e.add_custom("锟斤", "kun jin kao").is_err());
    }
}
