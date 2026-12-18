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
