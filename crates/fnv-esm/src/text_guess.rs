//! A guess at the code page of a load order's text, for a start where none is set
//! (#1443; docs/spec-notes/fonts.md §2.1, "How it is chosen").
//!
//! The plugins carry no code page [observed: docs/spec-notes/esm.md, "Text"], and a
//! Russian install's INI says `sLanguage=ENGLISH` [observed: fonts.md §2.1], so the text
//! itself is read. In Windows-1251 the Cyrillic letters are the codes 0xC0 to 0xFF (and
//! 0xA8, 0xB8) [documented: WHATWG windows-1251 index]; a Russian name is nearly all such
//! bytes. Western European text in Windows-1252 has letters there too (accented ones), but
//! only a few among plain ASCII letters. So a plugin whose letters are mostly 0xC0 to 0xFF
//! is taken for Cyrillic [design; hypothesis: one Russian install looked at, where its
//! language plugins' names and lines are].
//! Windows-1250 (#8450): most of the high bytes a Polish text uses read as letters in
//! 1252 too (ę 0xEA is ê there, ń 0xF1 is ñ). But ł 0xB3, ą 0xB9, ż 0xBF, Ł 0xA3, Ą 0xA5
//! and Ż 0xAF read as symbols there (³ ¹ ¿ £ ¥ ¯), and ć 0xE6, ź 0x9F and Ć 0xC6 as
//! æ Ÿ Æ [documented: WHATWG windows-1250 and windows-1252 indexes], letters that English,
//! French, German, Italian and Spanish words use seldom or never [hypothesis]. (ś 0x9C is
//! left out: it is œ, which French uses.) Such a byte right after a letter is the mark
//! counted. Western text in 1252 has its symbols before a word (¿ ¡), after a digit (1º)
//! or alone (£ 5), so a plugin where marks are at least a quarter of its
//! non-ASCII bytes, and number [`MIN_CENTRAL`] or more, is taken for 1250 [design;
//! hypothesis: the Polish strings of player report R-8GVKVS2U, no Polish plugin looked
//! at]. Czech and Hungarian text has few such bytes (ť 0x9D; their other letters are
//! letters in 1252 as well), so for them the page still comes from Steam's language or
//! the setting.
//! For 936, valid GBK pairs need independent evidence: ordinary Russian bytes can
//! also decode to Han. See the simplified Chinese heuristic in fonts.md §2.1.
//! UTF-8 needs repeated three/four-byte characters in several complete, strictly
//! valid fields; ASCII and ambiguous two-byte-only samples are not enough [design].

use crate::raw::{record_flags, visit_records};
use crate::Plugin;
use fnv_util::text::CodePage;

/// Text bytes read from a plugin at most: enough to tell its script, little time.
const SAMPLE_BYTES: usize = 64 * 1024;
/// High letters a plugin needs before it counts at all.
const MIN_HIGH: usize = 100;
/// Windows-1250 marks (module notes) a plugin needs before it counts for 1250.
const MIN_CENTRAL: usize = 30;

/// What [`guess`] saw in one plugin.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PluginText {
    pub plugin: String,
    /// Letter bytes read: ASCII letters and the codes 0xC0 to 0xFF.
    pub letters: usize,
    /// Of them, the codes 0xC0 to 0xFF.
    pub high: usize,
    /// Windows-1250 marks (module notes): bytes after a letter that 1250 reads as letters
    /// and 1252 as symbols or as æ Ÿ Æ.
    pub central: usize,
    gbk: GbkSample,
    utf8: Utf8Sample,
}

impl PluginText {
    /// Mostly high letters: Cyrillic in Windows-1251 (module notes).
    pub fn looks_cyrillic(&self) -> bool {
        self.high >= MIN_HIGH && self.high * 2 >= self.letters
    }

    /// Enough Windows-1250 marks among its non-ASCII bytes: Polish text (module notes).
    pub fn looks_central_european(&self) -> bool {
        self.central >= MIN_CENTRAL && self.central * 4 >= self.gbk.non_ascii
    }

    fn candidate(&self) -> Option<CodePage> {
        if self.utf8.looks_utf8() {
            Some(CodePage::Utf8)
        } else if self.gbk.looks_gbk() {
            Some(CodePage::Windows936)
        } else if self.looks_cyrillic() {
            Some(CodePage::Windows1251)
        } else {
            self.looks_central_european().then_some(CodePage::Windows1250)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Utf8Sample {
    non_ascii: usize,
    valid_non_ascii: usize,
    wide: usize,
    fields: usize,
}

impl Utf8Sample {
    fn read(&mut self, text: &[u8]) {
        let text = text.split(|&b| b == 0).next().unwrap_or_default();
        let high = text.iter().filter(|b| !b.is_ascii()).count();
        self.non_ascii += high;
        let Ok(decoded) = std::str::from_utf8(text) else {
            return;
        };
        self.valid_non_ascii += high;
        let wide = decoded.chars().filter(|ch| ch.len_utf8() >= 3).count();
        self.wide += wide;
        self.fields += usize::from(wide > 0);
    }

    fn looks_utf8(&self) -> bool {
        self.wide >= 50
            && self.fields >= 3
            && self.valid_non_ascii * 10 >= self.non_ascii * 9
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
struct GbkSample {
    non_ascii: usize,
    valid_non_ascii: usize,
    pairs: usize,
    han_pairs: usize,
    distinctive_pairs: usize,
}

impl GbkSample {
    fn read(&mut self, text: &[u8]) {
        let text = text.split(|&b| b == 0).next().unwrap_or_default();
        let high = text.iter().filter(|b| !b.is_ascii()).count();
        self.non_ascii += high;
        if high == 0 {
            return;
        }
        let Some(decoded) = CodePage::Windows936.decode_strict(text) else {
            return;
        };
        self.valid_non_ascii += high;
        let mut bytes = text.iter().copied();
        for ch in decoded.chars() {
            let lead = bytes.next().expect("validated GB18030 code point");
            // The WHATWG GB18030 decoder accepts 0x80 as a one-byte euro sign.
            if lead <= 0x80 {
                continue;
            }
            let trail = bytes.next().expect("validated GB18030 lead byte");
            if trail.is_ascii_digit() {
                bytes.nth(1); // skip the last two bytes of a validated four-byte sequence
                continue;
            }
            self.pairs += 1;
            if matches!(
                ch,
                '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
            ) {
                self.han_pairs += 1;
            }
            if outside_russian_alphabet(lead) || outside_russian_alphabet(trail) {
                self.distinctive_pairs += 1;
            }
        }
    }

    fn looks_gbk(&self) -> bool {
        self.pairs >= 50
            && self.valid_non_ascii * 10 >= self.non_ascii * 9
            && self.han_pairs * 2 >= self.pairs
            && self.distinctive_pairs * 5 >= self.pairs
    }
}

/// A byte that Windows-1251 uses for a Cyrillic letter outside the Russian alphabet.
fn outside_russian_alphabet(byte: u8) -> bool {
    matches!(CodePage::Windows1251.char_of(byte), 'Ђ'..='Џ' | 'ђ'..='џ' | 'Ґ' | 'ґ')
}

/// The guess and what it was made from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Guess {
    /// A page supported by enough sampled plugin text, if any.
    pub code_page: Option<CodePage>,
    pub plugins: Vec<PluginText>,
}

impl Guess {
    /// The plugins that met the Windows-1251 letter-byte heuristic, by name.
    pub fn cyrillic(&self) -> Vec<&str> {
        self.plugins.iter().filter(|p| p.looks_cyrillic()).map(|p| p.plugin.as_str()).collect()
    }

    /// The plugins that support the selected page, by name.
    pub fn supporting_plugins(&self) -> Vec<&str> {
        let Some(page) = self.code_page else {
            return Vec::new();
        };
        self.plugins
            .iter()
            .filter(|p| p.candidate() == Some(page))
            .map(|p| p.plugin.as_str())
            .collect()
    }
}

/// Count the letter bytes of a text: (letters, high letters).
fn count(text: &[u8]) -> (usize, usize) {
    text.iter().fold((0, 0), |(l, h), &b| match b {
        0xC0..=0xFF => (l + 1, h + 1),
        b if b.is_ascii_alphabetic() => (l + 1, h),
        _ => (l, h),
    })
}

/// A letter when the text is read in Windows-1250.
fn letter_1250(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || (!byte.is_ascii() && CodePage::Windows1250.char_of(byte).is_alphabetic())
}

/// The Windows-1250 marks of a text (module notes); a NUL ends it.
fn central_marks(text: &[u8]) -> usize {
    let text = text.split(|&b| b == 0).next().unwrap_or_default();
    text.windows(2)
        .filter(|w| {
            let b = w[1];
            let western = CodePage::Windows1252.char_of(b);
            !b.is_ascii()
                && letter_1250(w[0])
                && CodePage::Windows1250.char_of(b).is_alphabetic()
                && (!western.is_alphabetic() || matches!(western, 'æ' | 'Ÿ' | 'Æ'))
        })
        .count()
}

/// The names (FULL) and dialogue lines (NAM1) of one plugin, up to [`SAMPLE_BYTES`];
/// compressed records are passed over (reading them costs more than they tell).
pub fn plugin_text(plugin: &Plugin) -> PluginText {
    let mut out = PluginText { plugin: plugin.name.clone(), ..Default::default() };
    let mut read = 0usize;
    visit_records(plugin.nodes.get(1..).unwrap_or_default(), &mut |r, _| {
        if read >= SAMPLE_BYTES || r.header.flags & record_flags::COMPRESSED != 0 {
            return;
        }
        let _ = r.visit_subrecords(|sig, data| {
            if sig == b"FULL" || sig == b"NAM1" {
                let (l, h) = count(data);
                out.letters += l;
                out.high += h;
                out.central += central_marks(data);
                let gbk_len = data.len().min(SAMPLE_BYTES.saturating_sub(read));
                out.gbk.read(&data[..gbk_len]);
                // Do not turn a sample cut through a code point into malformed UTF-8.
                if data.len() <= SAMPLE_BYTES.saturating_sub(read) {
                    out.utf8.read(data);
                }
                read += data.len();
            }
        });
    });
    out
}

/// Guess the code page of a load order's text (module notes).
pub fn guess(plugins: &[Plugin]) -> Guess {
    let plugins: Vec<PluginText> = plugins.iter().map(plugin_text).collect();
    Guess { code_page: decide(&plugins), plugins }
}

fn decide(plugins: &[PluginText]) -> Option<CodePage> {
    let (utf8, other) = plugins.iter().fold((0, 0), |(u, o), p| {
        let valid = if p.utf8.looks_utf8() { p.utf8.valid_non_ascii } else { 0 };
        (u + valid, o + p.gbk.non_ascii.saturating_sub(valid))
    });
    if utf8 > other {
        return Some(CodePage::Utf8);
    }
    let (gbk, other) = plugins.iter().fold((0, 0), |(g, o), p| {
        if p.candidate() == Some(CodePage::Windows936) {
            (g + p.gbk.non_ascii, o)
        } else {
            (g, o + p.gbk.non_ascii)
        }
    });
    if gbk > other {
        return Some(CodePage::Windows936);
    }
    let (cyrillic, other) = plugins.iter().fold((0, 0), |(c, o), p| {
        if p.candidate() == Some(CodePage::Windows1251) {
            (c + p.high, o)
        } else {
            (c, o + p.high)
        }
    });
    if cyrillic > other {
        return Some(CodePage::Windows1251);
    }
    // Weighed by all non-ASCII bytes: most of a Polish text's are letters in 1252 too.
    let (central, other) = plugins.iter().fold((0, 0), |(c, o), p| {
        if p.candidate() == Some(CodePage::Windows1250) {
            (c + p.gbk.non_ascii, o)
        } else {
            (c, o + p.gbk.non_ascii)
        }
    });
    (central > other).then_some(CodePage::Windows1250)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, s: &str, page: CodePage) -> PluginText {
        let bytes = page.encode(&s.repeat(40)).unwrap();
        let (letters, high) = count(&bytes);
        let mut gbk = GbkSample::default();
        gbk.read(&bytes);
        let mut utf8 = Utf8Sample::default();
        for _ in 0..40 {
            utf8.read(&page.encode(s).unwrap());
        }
        let central = (0..40).map(|_| central_marks(&page.encode(s).unwrap())).sum();
        PluginText { plugin: name.into(), letters, high, central, gbk, utf8 }
    }

    #[test]
    fn cyrillic_text_is_told_from_western() {
        use CodePage::*;
        assert!(text("ru", "Стимулятор Докторский саквояж", Windows1251).looks_cyrillic());
        assert!(!text("fr", "Stimulant Sacoche de médecin, très utile", Windows1252).looks_cyrillic());
        assert!(!text("de", "Größe Ärztetasche für Überlebende", Windows1252).looks_cyrillic());
        assert!(!text("pl", "Torba lekarska, żółć i źdźbło", Windows1250).looks_cyrillic());
        assert!(!text("en", "Stimpak Doctor's Bag", Windows1252).looks_cyrillic());
        let russian = text(
            "park",
            "«Утром я видел ёжика, а вечером — лису».",
            Windows1251,
        );
        assert_eq!(decide(&[russian]), Some(Windows1251));
        // A few high letters are not enough to count.
        assert!(!text("short", "Ж", Windows1251).looks_cyrillic());
    }

    #[test]
    fn the_larger_text_decides() {
        use CodePage::*;
        let en = text("FalloutNV.esm", "Stimpak Doctor's Bag Café", Windows1252);
        let ru = text("FalloutNV_lang.esp", "Стимулятор Докторский саквояж", Windows1251);
        let fr = text("Mod.esp", "Sacoche de médecin, très utile, déjà vu, à côté, où", Windows1252);
        assert_eq!(decide(std::slice::from_ref(&en)), None);
        assert_eq!(decide(&[en.clone(), ru.clone()]), Some(Windows1251));
        assert_eq!(decide(&[en, fr.clone()]), None);
        // A Western mod with more high letters than the Russian one outweighs it.
        let small_ru = PluginText { plugin: "ru".into(), letters: 150, high: 140, ..Default::default() };
        let big_fr = PluginText { plugin: "fr".into(), letters: 10_000, high: 900, ..Default::default() };
        assert_eq!(decide(&[small_ru, big_fr]), None);
        assert_eq!(decide(&[]), None);
    }

    #[test]
    fn letters_are_counted() {
        assert_eq!(count(b"Ab c1!"), (3, 0));
        assert_eq!(count(&[0xC0, 0xFF, b'a', 0xA8, 0x20]), (3, 2));
    }

    #[test]
    fn gbk_evidence_counts_two_byte_pairs_in_whole_fields() {
        let mut sample = GbkSample::default();
        sample.read(b"\x80\xd6\xd0\x95\x32\x82\x36\x81\x40\0\xff");
        assert_eq!(sample.non_ascii, 6);
        assert_eq!(sample.valid_non_ascii, 6);
        assert_eq!(sample.pairs, 2);
        assert_eq!(sample.han_pairs, 2);
        assert_eq!(sample.distinctive_pairs, 1);

        sample.read(b"\x81");
        sample.read(b"@");
        assert_eq!(sample.non_ascii, 7);
        assert_eq!(sample.valid_non_ascii, 6);
        assert_eq!(sample.pairs, 2);
        assert!(!sample.looks_gbk());
    }

    #[test]
    fn utf8_needs_wide_characters_in_several_valid_fields() {
        let mut sample = Utf8Sample::default();
        let field = "한글".repeat(10);
        sample.read(field.as_bytes());
        sample.read(field.as_bytes());
        assert!(!sample.looks_utf8());
        sample.read(field.as_bytes());
        assert!(sample.looks_utf8());
        assert_eq!((sample.wide, sample.fields, sample.valid_non_ascii), (60, 3, 180));
        sample.read(&[0xe9; 20]);
        assert!(sample.looks_utf8(), "90% valid non-ASCII bytes is sufficient");
        sample.read(&[0xe9]);
        assert!(!sample.looks_utf8());

        let mut one_field = Utf8Sample::default();
        one_field.read("한글".repeat(100).as_bytes());
        assert!(!one_field.looks_utf8());
    }

    #[test]
    fn utf8_does_not_stitch_fields_or_accept_malformed_sequences() {
        let mut sample = Utf8Sample::default();
        for _ in 0..100 {
            for malformed in [b"\xed\x95".as_slice(), b"\x9c", b"\xc0\x80", b"\xed\xa0\x80", b"\xf4\x90\x80\x80"] {
                sample.read(malformed);
            }
        }
        assert_eq!((sample.wide, sample.fields, sample.valid_non_ascii), (0, 0, 0));
        assert!(!sample.looks_utf8());
        sample.read(b"ASCII only\0\xed\x95\x9c");
        assert_eq!(sample.wide, 0, "bytes after NUL are not text");
    }

    #[test]
    fn utf8_is_chosen_before_legacy_interpretations_of_its_bytes() {
        use CodePage::*;
        for line in ["한글 이름과 대사 123", "漢字と日本語", "가 😀", "नमस्ते"] {
            let sample = text("Unicode.esp", line, Utf8);
            assert_eq!(sample.candidate(), Some(Utf8));
            assert_eq!(decide(&[sample]), Some(Utf8), "{line}");
        }
        assert_eq!(decide(&[text("ASCII.esp", "An ordinary name", Utf8)]), None);
        assert_eq!(decide(&[text("Latin.esp", "A café", Utf8)]), None);

        let ambiguous = Windows936.encode("小小").unwrap();
        assert!(Utf8.decode_strict(&ambiguous).is_some());
        assert_eq!(decide(&[text("Gbk.esp", "小小", Windows936)]), Some(Windows936));
    }

    #[test]
    fn utf8_needs_a_majority_of_load_order_non_ascii_evidence() {
        use CodePage::*;
        let utf8 = text("Korean.esp", "한글", Utf8);
        let western = text("Western.esm", "Le café reste fermé.", Windows1252);
        assert_eq!(decide(&[western, utf8.clone()]), Some(Utf8));
        let gbk = text("Chinese.esp", "河岸边", Windows936);
        assert_eq!(gbk.candidate(), Some(Windows936));
        assert_eq!(gbk.gbk.non_ascii, utf8.utf8.valid_non_ascii);
        assert_eq!(decide(&[utf8.clone(), gbk.clone()]), None, "a tie is not evidence");
        assert_eq!(decide(&[utf8, gbk.clone(), gbk]), Some(Windows936));
        assert_ne!(decide(&[text("Short.esp", "한", Utf8)]), Some(Utf8));
    }

    #[test]
    fn polish_text_is_told_from_western() {
        use CodePage::*;
        // Made-up Polish lines; the first, like the report of #8450, has no ł ą ż.
        let polish = [
            "Gość chce pić i jeść. Znajdź mu coś, mówię ci, bo ciekawość to cnota.",
            "Mały żółw szedł wolno przez głęboką łąkę, a żaba skakała obok.",
            "Łódź płynie po jeziorze; Ąść i Żaneta też tam są.",
        ];
        for line in polish {
            let sample = text("FalloutNV.esm", line, Windows1250);
            assert!(sample.looks_central_european(), "{line}: {sample:?}");
            assert_eq!(sample.candidate(), Some(Windows1250), "{line}");
            assert_eq!(decide(&[sample]), Some(Windows1250), "{line}");
        }
        // Western text in 1252, symbols included, is never taken for 1250.
        let western = [
            "Stimulant Sacoche de médecin, très utile, cœur et sœur, déjà vu",
            "Größe Ärztetasche für Überlebende, Maß und Fuß",
            "¿Dónde está el médico? ¡Señor! El 1º y la 2ª vez, cuesta £5 o ¥300.",
            "Più così, città e perché: è già là.",
            "Não há pão; ação, coração e Avó à mão.",
            "Stimpak Doctor's Bag",
        ];
        for line in western {
            let sample = text("Western.esp", line, Windows1252);
            assert!(!sample.looks_central_european(), "{line}: {sample:?}");
            assert_eq!(decide(&[sample]), None, "{line}");
        }
        // Cyrillic text stays 1251, and a Polish plugin is not taken for Cyrillic.
        let ru = text("ru", "Стимулятор Докторский саквояж, ёжик и лиса", Windows1251);
        assert_eq!(ru.candidate(), Some(Windows1251));
        assert!(!text("pl", polish[1], Windows1250).looks_cyrillic());
    }

    #[test]
    fn polish_text_needs_the_larger_share() {
        use CodePage::*;
        let pl = text("FalloutNV.esm", "Mały żółw szedł wolno przez głęboką łąkę.", Windows1250);
        let en = text("Mod.esp", "Stimpak Doctor's Bag", Windows1252);
        let fr = text("Mod.esp", "Sacoche de médecin, très utile, déjà vu, à côté, où", Windows1252);
        assert_eq!(decide(&[en, pl.clone()]), Some(Windows1250));
        let big_fr = PluginText { gbk: GbkSample { non_ascii: pl.gbk.non_ascii + 1, ..Default::default() }, ..fr };
        assert_eq!(decide(&[pl.clone(), big_fr]), None, "a larger Western text outweighs it");
        // A few marks are not enough to count.
        assert!(!text("short", "ł", Windows1250).looks_central_european());
        let ru = text("ru", "Стимулятор Докторский саквояж", Windows1251);
        assert_eq!(decide(&[ru.clone(), ru, pl]), Some(Windows1251), "1251 is weighed first");
    }

    #[test]
    fn central_marks_follow_a_letter() {
        assert_eq!(central_marks(b"a\xb3a"), 1, "ł after a letter");
        assert_eq!(central_marks(b" \xbfQu\xe9?"), 0, "¿ before a word");
        assert_eq!(central_marks(b"1\xba \xa35"), 0, "º after a digit, £ alone");
        assert_eq!(central_marks(b"\xea\xb9"), 1, "ą after ę");
        assert_eq!(central_marks(b"a\xe6\x9f"), 2, "ć ź, read as æ Ÿ in 1252");
        assert_eq!(central_marks(b"a\x9c"), 0, "ś is œ, a French letter in 1252");
        assert_eq!(central_marks(b"a\xea\xf1"), 0, "ę ń, read as ê ñ in 1252");
        assert_eq!(central_marks(b"a\0\xb3"), 0, "bytes after NUL are not text");
    }
}
