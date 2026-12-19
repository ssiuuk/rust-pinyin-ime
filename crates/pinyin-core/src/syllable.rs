//! Pinyin syllable table and lookups.
//!
//! Syllables are sorted alphabetically, so every syllable that starts with a given
//! prefix (for example "zh") occupies one contiguous id range. The dictionary
//! search relies on this to match abbreviations such as "bj" -> 北京.

/// A syllable id: an index into [`SYLLABLES`].
pub type SylId = u16;

/// All standard Mandarin syllables, alphabetically sorted. `v` stands for `ü`.
pub const SYLLABLES: &[&str] = &[
    "a", "ai", "an", "ang", "ao", "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng", "bi",
    "bian", "biang", "biao", "bie", "bin", "bing", "bo", "bu", "ca", "cai", "can", "cang", "cao",
    "ce", "cei", "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen", "cheng",
    "chi", "chong", "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun", "chuo",
    "ci", "cong", "cou", "cu", "cuan", "cui", "cun", "cuo", "da", "dai", "dan", "dang", "dao",
    "de", "dei", "den", "deng", "di", "dia", "dian", "diao", "die", "ding", "diu", "dong", "dou",
    "du", "duan", "dui", "dun", "duo", "e", "ei", "en", "eng", "er", "fa", "fan", "fang", "fei",
    "fen", "feng", "fiao", "fo", "fou", "fu", "ga", "gai", "gan", "gang", "gao", "ge", "gei",
    "gen", "geng", "gong", "gou", "gu", "gua", "guai", "guan", "guang", "gui", "gun", "guo", "ha",
    "hai", "han", "hang", "hao", "he", "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai",
    "huan", "huang", "hui", "hun", "huo", "ji", "jia", "jian", "jiang", "jiao", "jie", "jin",
    "jing", "jiong", "jiu", "ju", "juan", "jue", "jun", "ka", "kai", "kan", "kang", "kao", "ke",
    "kei", "ken", "keng", "kong", "kou", "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo",
    "la", "lai", "lan", "lang", "lao", "le", "lei", "leng", "li", "lia", "lian", "liang", "liao",
    "lie", "lin", "ling", "liu", "lo", "long", "lou", "lu", "luan", "lun", "luo", "lv", "lve",
    "ma", "mai", "man", "mang", "mao", "me", "mei", "men", "meng", "mi", "mian", "miao", "mie",
    "min", "ming", "miu", "mo", "mou", "mu", "na", "nai", "nan", "nang", "nao", "ne", "nei", "nen",
    "neng", "ni", "nian", "niang", "niao", "nie", "nin", "ning", "niu", "nong", "nou", "nu",
    "nuan", "nuo", "nv", "nve", "o", "ou", "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng",
    "pi", "pian", "piao", "pie", "pin", "ping", "po", "pou", "pu", "qi", "qia", "qian", "qiang",
    "qiao", "qie", "qin", "qing", "qiong", "qiu", "qu", "quan", "que", "qun", "ran", "rang", "rao",
    "re", "ren", "reng", "ri", "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo", "sa",
    "sai", "san", "sang", "sao", "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao",
    "she", "shei", "shen", "sheng", "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang",
    "shui", "shun", "shuo", "si", "song", "sou", "su", "suan", "sui", "sun", "suo", "ta", "tai",
    "tan", "tang", "tao", "te", "tei", "teng", "ti", "tian", "tiao", "tie", "ting", "tong", "tou",
    "tu", "tuan", "tui", "tun", "tuo", "wa", "wai", "wan", "wang", "wei", "wen", "weng", "wo",
    "wu", "xi", "xia", "xian", "xiang", "xiao", "xie", "xin", "xing", "xiong", "xiu", "xu", "xuan",
    "xue", "xun", "ya", "yan", "yang", "yao", "ye", "yi", "yin", "ying", "yo", "yong", "you", "yu",
    "yuan", "yue", "yun", "za", "zai", "zan", "zang", "zao", "ze", "zei", "zen", "zeng", "zha",
    "zhai", "zhan", "zhang", "zhao", "zhe", "zhei", "zhen", "zheng", "zhi", "zhong", "zhou", "zhu",
    "zhua", "zhuai", "zhuan", "zhuang", "zhui", "zhun", "zhuo", "zi", "zong", "zou", "zu", "zuan",
    "zui", "zun", "zuo", "没启用",
];

/// Initials that are accepted on their own as an abbreviation of a syllable.
pub const INITIALS: &[&str] = &[
    "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "zh", "ch", "sh", "r",
    "z", "c", "s", "y", "w",
];

/// Returns the id of a full syllable. Accepts the common spellings `lue`/`nue` for `lve`/`nve`.
pub fn id_of(s: &str) -> Option<SylId> {
    let s = match s {
        "lue" => "lve",
        "nue" => "nve",
        other => other,
    };
    SYLLABLES.binary_search(&s).ok().map(|i| i as SylId)
}

/// The text of a syllable id.
pub fn text_of(id: SylId) -> &'static str {
    SYLLABLES[id as usize]
}

/// The inclusive id range of all syllables that start with `prefix`, if any.
pub fn prefix_range(prefix: &str) -> Option<(SylId, SylId)> {
    if prefix.is_empty() {
        return None;
    }
    let lo = SYLLABLES.partition_point(|s| *s < prefix);
    let hi = SYLLABLES.partition_point(|s| *s < prefix || s.starts_with(prefix));
    if lo < hi {
        Some((lo as SylId, (hi - 1) as SylId))
    } else {
        None
    }
}

/// True when `s` is an initial that can stand alone as an abbreviation.
pub fn is_initial(s: &str) -> bool {
    INITIALS.contains(&s)
}

/// Parses a space- or apostrophe-separated full pinyin string ("ni hao", "ni'hao")
/// into syllable ids. Tone digits are ignored and `ü` is accepted.
pub fn parse_key(pinyin: &str) -> Option<Vec<SylId>> {
    let mut out = Vec::new();
    for part in pinyin.split([' ', '\'', '-', '\t']) {
        if part.is_empty() {
            continue;
        }
        let norm: String = part
            .chars()
            .filter(|c| !c.is_ascii_digit())
            .map(|c| if c == 'ü' { 'v' } else { c.to_ascii_lowercase() })
            .collect();
        out.push(id_of(&norm)?);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Formats syllable ids as a space-separated pinyin string.
pub fn format_key(key: &[SylId]) -> String {
    key.iter().map(|&i| text_of(i)).collect::<Vec<_>>().join(" ")
}

/// Splits a run of pinyin letters without separators ("nihao") into full syllables,
/// preferring the fewest syllables. Used when importing word lists that omit spaces.
pub fn split_compact(s: &str) -> Option<Vec<SylId>> {
    let b = s.as_bytes();
    let n = b.len();
    let mut best: Vec<Option<(usize, SylId, usize)>> = vec![None; n + 1]; // (prev, id, count)
    best[0] = Some((0, 0, 0));
    for i in 0..n {
        let Some((_, _, cnt)) = best[i] else { continue };
        for len in 1..=6.min(n - i) {
            if let Some(id) = std::str::from_utf8(&b[i..i + len]).ok().and_then(id_of) {
                let c = cnt + 1;
                if best[i + len].is_none_or(|(_, _, old)| c < old) {
                    best[i + len] = Some((i, id, c));
                }
            }
        }
    }
    best[n]?;
    let mut out = Vec::new();
    let mut at = n;
    while at > 0 {
        let (prev, id, _) = best[at].unwrap();
        out.push(id);
        at = prev;
    }
    out.reverse();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        assert!(SYLLABLES.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn prefix_ranges() {
        let (lo, hi) = prefix_range("zh").unwrap();
        assert_eq!(text_of(lo), "zha");
        assert_eq!(text_of(hi), "zhuo");
        assert!(prefix_range("zhx").is_none());
        let (lo, hi) = prefix_range("zhang").unwrap();
        assert_eq!(lo, hi);
    }

    #[test]
    fn parse_and_split() {
        assert_eq!(format_key(&parse_key("ni3 hao3").unwrap()), "ni hao");
        assert_eq!(format_key(&parse_key("lüe").unwrap()), "lve");
        assert_eq!(format_key(&split_compact("xianzai").unwrap()), "xian zai");
        assert!(split_compact("xyz").is_none());
    }
}

/// Fuzzy pinyin: sounds treated as the same, for people (and accents) that
/// don't tell them apart. Off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fuzzy(pub u8);

impl Fuzzy {
    pub const Z_ZH: u8 = 1;
    pub const C_CH: u8 = 2;
    pub const S_SH: u8 = 4;
    pub const N_L: u8 = 8;
    pub const AN_ANG: u8 = 16;
    pub const EN_ENG: u8 = 32;
    pub const IN_ING: u8 = 64;
    /// Each option: bit, settings name, label.
    pub const OPTIONS: [(u8, &'static str, &'static str); 7] = [
        (Self::Z_ZH, "z-zh", "z = zh"),
        (Self::C_CH, "c-ch", "c = ch"),
        (Self::S_SH, "s-sh", "s = sh"),
        (Self::N_L, "n-l", "n = l"),
        (Self::AN_ANG, "an-ang", "an = ang"),
        (Self::EN_ENG, "en-eng", "en = eng"),
        (Self::IN_ING, "in-ing", "in = ing"),
    ];

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }

    pub fn is_off(self) -> bool {
        self.0 == 0
    }

    /// Parses "z-zh,n-l" (also "all" or "none").
    pub fn parse(s: &str) -> Fuzzy {
        let mut bits = 0;
        for part in s.split([',', ' ', ';']).map(|p| p.trim().to_ascii_lowercase()) {
            if part == "all" {
                bits = 0x7f;
            }
            for (bit, name, _) in Self::OPTIONS {
                if part == name || part == name.replace('-', "") {
                    bits |= bit;
                }
            }
        }
        Fuzzy(bits)
    }

    pub fn as_string(self) -> String {
        Self::OPTIONS.iter().filter(|(b, _, _)| self.has(*b)).map(|(_, n, _)| *n).collect::<Vec<_>>().join(",")
    }

    /// Other syllables that sound the same as `id` under these options.
    pub fn alternatives(self, id: SylId) -> Vec<SylId> {
        if self.is_off() {
            return Vec::new();
        }
        let mut forms = vec![text_of(id).to_string()];
        let swap_initial = |forms: &mut Vec<String>, long: &str, short: &str| {
            for f in forms.clone() {
                if let Some(rest) = f.strip_prefix(long) {
                    forms.push(format!("{short}{rest}"));
                } else if let Some(rest) = f.strip_prefix(short) {
                    forms.push(format!("{long}{rest}"));
                }
            }
        };
        let swap_final = |forms: &mut Vec<String>, long: &str, short: &str| {
            for f in forms.clone() {
                if let Some(stem) = f.strip_suffix(long) {
                    forms.push(format!("{stem}{short}"));
                } else if let Some(stem) = f.strip_suffix(short) {
                    forms.push(format!("{stem}{long}"));
                }
            }
        };
        if self.has(Self::Z_ZH) {
            swap_initial(&mut forms, "zh", "z");
        }
        if self.has(Self::C_CH) {
            swap_initial(&mut forms, "ch", "c");
        }
        if self.has(Self::S_SH) {
            swap_initial(&mut forms, "sh", "s");
        }
        if self.has(Self::N_L) {
            swap_initial(&mut forms, "n", "l");
        }
        if self.has(Self::AN_ANG) {
            swap_final(&mut forms, "ang", "an");
        }
        if self.has(Self::EN_ENG) {
            swap_final(&mut forms, "eng", "en");
        }
        if self.has(Self::IN_ING) {
            swap_final(&mut forms, "ing", "in");
        }
        let mut out: Vec<SylId> = forms.iter().filter_map(|f| id_of(f)).filter(|&a| a != id).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// For an abbreviation typed as an initial ("z", "zh", "n"): the syllable
    /// ranges of the initials that sound the same.
    pub fn initial_alternatives(self, initial: &str) -> Vec<(SylId, SylId)> {
        let pairs = [(Self::Z_ZH, "zh", "z"), (Self::C_CH, "ch", "c"), (Self::S_SH, "sh", "s"), (Self::N_L, "n", "l")];
        let mut out = Vec::new();
        for (bit, long, short) in pairs {
            if !self.has(bit) {
                continue;
            }
            // "z" already covers "zh..." (it is a prefix), so only zh -> z adds,
            // and only the plain "z..." syllables are new for it.
            let other = if initial == long {
                short
            } else if initial == short && bit == Self::N_L {
                long
            } else {
                continue;
            };
            if let Some(r) = prefix_range(other) {
                out.push(r);
            }
        }
        out
    }
}

#[cfg(test)]
mod fuzzy_tests {
    use super::*;

    fn names(f: Fuzzy, s: &str) -> Vec<&'static str> {
        f.alternatives(id_of(s).unwrap()).into_iter().map(text_of).collect()
    }

    #[test]
    fn alternatives() {
        let f = Fuzzy::parse("z-zh,in-ing,n-l");
        assert_eq!(names(f, "zi"), vec!["zhi"]);
        assert_eq!(names(f, "zhong"), vec!["zong"]);
        let mut x = names(f, "nin");
        x.sort();
        assert_eq!(x, vec!["lin", "ling", "ning"]);
        assert!(names(Fuzzy::default(), "zi").is_empty());
        assert_eq!(Fuzzy::parse("all").0, 0x7f);
        assert_eq!(Fuzzy::parse(&f.as_string()), f);
    }
}
