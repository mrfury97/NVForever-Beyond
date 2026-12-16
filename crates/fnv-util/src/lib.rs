//! Shared helpers:
//! - The game's encoded text: [`text`] in the install's code page (Windows-1252 unless set
//!   otherwise, e.g. 1251 for a Russian install), [`cp1252`] always in Windows-1252, via
//!   `encoding_rs`
//! - SHA-256 for corpus fingerprints, via `sha2`
//! - `Cursor`, a bounds-checked little-endian byte reader
//! - [`words`]: translations of NVForever's own words (#1443)

pub mod words;

/// Deserialize NVForever metadata with the same TOML parser as the language files.
pub fn parse_toml<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    toml::from_str(text).map_err(|error| error.to_string())
}

pub mod cp1252 {
    use encoding_rs::WINDOWS_1252;

    /// Decode. Undefined slots (0x81, 0x8D, 0x8F, 0x90, 0x9D) map to the C1 control
    /// of the same value (WHATWG "windows-1252"), so decoding is lossless.
    pub fn decode(bytes: &[u8]) -> String {
        WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()
    }

    /// Encode; returns None if a character has no Windows-1252 representation.
    pub fn encode(s: &str) -> Option<Vec<u8>> {
        let (out, _, unmappable) = WINDOWS_1252.encode(s);
        (!unmappable).then(|| out.into_owned())
    }

    /// Decode a zero-terminated string: stops at the first NUL.
    pub fn decode_z(bytes: &[u8]) -> String {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        decode(&bytes[..end])
    }
}

/// The game's text in the install's code page.
///
/// An English install's text is Windows-1252 [observed: docs/spec-notes/esm.md,
/// "Text"]. Localized text can use a different code page, such as Windows-1251
/// for Russian. NVForever's code page 936 uses GB18030 for string encoding and
/// decoding, including GBK and four-byte sequences (docs/spec-notes/fonts.md §2.1).
///
/// The code page is one setting for the whole process ([`set_code_page`], read by
/// [`code_page`]), chosen once at the start before any text is read: NVForever's own
/// `NVForever.ini` (`[Text] CodePage=`) or `NVF_CODE_PAGE`. Windows-1252 is the default,
/// so an English install reads exactly as it did. The Windows-125x pages round-trip
/// all 256 single bytes. The single-byte glyph and input slots of 936 cover ASCII.
/// UTF-8 uses Windows-1252 slots for the legacy bitmap fonts.
pub mod text {
    use encoding_rs::{Encoding, GB18030, UTF_8, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252};
    use std::borrow::Cow;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::OnceLock;

    /// A code page of the game's text.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum CodePage {
        /// Western European; English installs [observed].
        #[default]
        Windows1252,
        /// Cyrillic; Russian installs [hypothesis].
        Windows1251,
        /// Central European (Polish, Czech); [hypothesis].
        Windows1250,
        /// Simplified Chinese; uses the GB18030 codec including GBK.
        Windows936,
        /// Unicode text in UTF-8.
        Utf8,
    }

    impl CodePage {
        pub const ALL: [CodePage; 5] = [
            CodePage::Windows1252,
            CodePage::Windows1251,
            CodePage::Windows1250,
            CodePage::Windows936,
            CodePage::Utf8,
        ];

        /// The code page's number.
        pub fn number(self) -> u16 {
            match self {
                CodePage::Windows1252 => 1252,
                CodePage::Windows1251 => 1251,
                CodePage::Windows1250 => 1250,
                CodePage::Windows936 => 936,
                CodePage::Utf8 => 65001,
            }
        }

        /// The code page a setting names: its number, with or without `cp`, `windows-`
        /// or `windows` before it, or one of the named encodings below (case ignored).
        pub fn from_name(name: &str) -> Option<CodePage> {
            let n = name.trim().to_ascii_lowercase();
            match n.as_str() {
                "gbk" | "gb18030" => return Some(CodePage::Windows936),
                "utf8" | "utf-8" => return Some(CodePage::Utf8),
                _ => {}
            }
            let digits = ["windows-", "windows", "cp"].iter().find_map(|p| n.strip_prefix(p)).unwrap_or(&n);
            CodePage::ALL.into_iter().find(|c| digits == c.number().to_string())
        }

        fn encoding(self) -> &'static Encoding {
            match self {
                CodePage::Windows1252 => WINDOWS_1252,
                CodePage::Windows1251 => WINDOWS_1251,
                CodePage::Windows1250 => WINDOWS_1250,
                CodePage::Windows936 => GB18030,
                CodePage::Utf8 => UTF_8,
            }
        }

        /// The high glyph slots of the single-byte code pages.
        fn high(self) -> Option<&'static [char; 128]> {
            if self == CodePage::Utf8 {
                return CodePage::Windows1252.high();
            }
            static TABLES: [OnceLock<[char; 128]>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
            Some(TABLES.get(self as usize)?.get_or_init(|| {
                let bytes: Vec<u8> = (0x80..=0xFF).collect();
                let s = self.decode(&bytes);
                let mut out = ['?'; 128];
                for (o, c) in out.iter_mut().zip(s.chars()) {
                    *o = c;
                }
                out
            }))
        }

        /// Decode. In UTF-8 mode, read invalid runs as Windows-1252 so legacy
        /// text can coexist with UTF-8 (fonts.md §2.1).
        pub fn decode(self, bytes: &[u8]) -> String {
            if self == CodePage::Utf8 {
                let mut chunks = bytes.utf8_chunks();
                let Some(first) = chunks.next() else {
                    return String::new();
                };
                if first.invalid().is_empty() {
                    return first.valid().to_owned();
                }
                let mut out = String::with_capacity(bytes.len());
                for chunk in std::iter::once(first).chain(chunks) {
                    out.push_str(chunk.valid());
                    out.push_str(&WINDOWS_1252.decode_without_bom_handling(chunk.invalid()).0);
                }
                return out;
            }
            self.encoding().decode_without_bom_handling(bytes).0.into_owned()
        }

        /// Decode without replacement or fallback. None if any sequence is malformed.
        pub fn decode_strict(self, bytes: &[u8]) -> Option<Cow<'_, str>> {
            self.encoding()
                .decode_without_bom_handling_and_without_replacement(bytes)
        }

        /// Decode a zero-terminated string: stops at the first NUL.
        pub fn decode_z(self, bytes: &[u8]) -> String {
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            self.decode(&bytes[..end])
        }

        /// Encode; None if a character has no code in this code page.
        pub fn encode(self, s: &str) -> Option<Vec<u8>> {
            let (out, _, unmappable) = self.encoding().encode(s);
            (!unmappable).then(|| out.into_owned())
        }

        /// The character of one glyph slot, or U+FFFD for an unassigned slot.
        pub fn char_of(self, code: u8) -> char {
            if code < 0x80 {
                code as char
            } else {
                let slot = usize::from(code - 0x80);
                self.high()
                    .map_or(char::REPLACEMENT_CHARACTER, |high| high[slot])
            }
        }

        /// The single-byte glyph code of a character, if it has one.
        pub fn code_of(self, c: char) -> Option<u8> {
            if (c as u32) < 0x80 {
                return Some(c as u8);
            }
            self.high()?.iter().position(|&h| h == c).map(|i| (i + 0x80) as u8)
        }

        /// Whether every character of `s` has a single-byte glyph code.
        pub fn encodable(self, s: &str) -> bool {
            s.chars().all(|c| self.code_of(c).is_some())
        }
    }

    impl std::fmt::Display for CodePage {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                CodePage::Windows936 => f.write_str("windows-936 (GB18030/GBK)"),
                CodePage::Utf8 => f.write_str("UTF-8 (65001)"),
                _ => write!(f, "windows-{}", self.number()),
            }
        }
    }

    static CURRENT: AtomicU8 = AtomicU8::new(0);

    /// The environment variable that names the code page (over the INI).
    pub const ENV: &str = "NVF_CODE_PAGE";

    /// The code page a run is to use: `NVF_CODE_PAGE` if set, else `ini` (the
    /// `[Text] CodePage` of NVForever.ini) if set, else Windows-1252; Err names a value
    /// that is no code page of [`CodePage::ALL`].
    pub fn chosen(ini: Option<&str>) -> Result<CodePage, String> {
        configured(ini).map(Option::unwrap_or_default)
    }

    /// The explicitly configured page, with the environment taking priority over the INI.
    pub fn configured(ini: Option<&str>) -> Result<Option<CodePage>, String> {
        let env = std::env::var(ENV).ok();
        configured_from(env.as_deref(), ini)
    }

    pub(super) fn configured_from(
        env: Option<&str>,
        ini: Option<&str>,
    ) -> Result<Option<CodePage>, String> {
        let env = env.filter(|v| !v.trim().is_empty());
        let ini = ini.filter(|v| !v.trim().is_empty());
        let (name, from) = match (env, ini) {
            (Some(v), _) => (v, ENV),
            (None, Some(v)) => (v, "[Text] CodePage"),
            (None, None) => return Ok(None),
        };
        CodePage::from_name(name).map(Some).ok_or_else(|| {
            format!("{from}={name} is not a code page NVForever reads (1252, 1251, 1250, 936/GB18030/GBK or 65001/UTF-8)")
        })
    }

    /// The code page of this run's game text.
    pub fn code_page() -> CodePage {
        CodePage::ALL[CURRENT.load(Ordering::Relaxed) as usize % CodePage::ALL.len()]
    }

    /// Set the code page of this run's game text; done once at the start, before any
    /// text is read (module notes).
    pub fn set_code_page(c: CodePage) {
        CURRENT.store(c as u8, Ordering::Relaxed);
    }

    /// Decode in this run's code page.
    pub fn decode(bytes: &[u8]) -> String {
        code_page().decode(bytes)
    }

    /// Decode a zero-terminated string in this run's code page.
    pub fn decode_z(bytes: &[u8]) -> String {
        code_page().decode_z(bytes)
    }

    /// Encode in this run's code page; None if a character has no code in it.
    pub fn encode(s: &str) -> Option<Vec<u8>> {
        code_page().encode(s)
    }

    /// Whether every character of `s` can be typed into the single-byte UI.
    pub fn encodable(s: &str) -> bool {
        code_page().encodable(s)
    }
}

pub mod sha256 {
    use sha2::{Digest, Sha256};

    pub fn digest(data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }

    pub fn hex(data: &[u8]) -> String {
        to_hex(&digest(data))
    }

    pub fn to_hex(b: &[u8]) -> String {
        hex::encode(b)
    }

    /// SHA-256 over data given in pieces (a file read or a download streamed through it): the
    /// same digest as [`digest`] of the pieces joined.
    #[derive(Clone, Default)]
    pub struct Stream(Sha256);

    impl Stream {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn update(&mut self, data: &[u8]) {
            self.0.update(data);
        }

        pub fn finish(self) -> [u8; 32] {
            self.0.finalize().into()
        }
    }
}

/// Bounds-checked little-endian reader over a byte slice.
#[derive(Clone)]
pub struct Cursor<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("read of {wanted} bytes at offset {pos} exceeds length {len}")]
pub struct OutOfBounds {
    pub pos: usize,
    pub wanted: usize,
    pub len: usize,
}

macro_rules! rd {
    ($name:ident, $t:ty, $n:expr) => {
        pub fn $name(&mut self) -> Result<$t, OutOfBounds> {
            let b = self.bytes($n)?;
            Ok(<$t>::from_le_bytes(b.try_into().unwrap()))
        }
    };
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Cursor { data, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }
    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], OutOfBounds> {
        if self.pos.checked_add(n).is_none_or(|e| e > self.data.len()) {
            return Err(OutOfBounds { pos: self.pos, wanted: n, len: self.data.len() });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn tag(&mut self) -> Result<[u8; 4], OutOfBounds> {
        Ok(self.bytes(4)?.try_into().unwrap())
    }
    rd!(u8, u8, 1);
    rd!(i8, i8, 1);
    rd!(u16, u16, 2);
    rd!(i16, i16, 2);
    rd!(u32, u32, 4);
    rd!(i32, i32, 4);
    rd!(u64, u64, 8);
    rd!(i64, i64, 8);
    rd!(f32, f32, 4);
    rd!(f64, f64, 8);
}

/// Printable form of a 4-byte signature; non-printable bytes are hex-escaped.
pub fn tag_str(t: &[u8; 4]) -> String {
    let mut s = String::new();
    for &b in t {
        if (0x20..0x7F).contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("\\x{b:02x}"));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_vectors() {
        // FIPS 180-4 / NIST example vectors.
        assert_eq!(sha256::hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256::hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256::hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256::hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn sha256_stream_matches_the_one_shot_digest_whatever_the_pieces() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i * 7 + i / 255) as u8).collect();
        let whole = sha256::digest(&data);
        for piece in [1, 63, 64, 65, 4096, 65_536, data.len()] {
            let mut stream = sha256::Stream::new();
            for chunk in data.chunks(piece) {
                stream.update(chunk);
            }
            assert_eq!(stream.finish(), whole, "pieces of {piece} bytes");
        }
        let mut empty = sha256::Stream::new();
        empty.update(&[]);
        assert_eq!(sha256::to_hex(&empty.finish()), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let mut abc = sha256::Stream::default();
        abc.update(b"a");
        abc.update(b"bc");
        assert_eq!(sha256::to_hex(&abc.finish()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn cp1252_roundtrip() {
        let all: Vec<u8> = (0u8..=255).collect();
        let s = cp1252::decode(&all);
        assert_eq!(cp1252::encode(&s).unwrap(), all);
        assert_eq!(cp1252::decode(&[0x80, 0x92, 0xE9]), "\u{20AC}\u{2019}\u{E9}");
        assert_eq!(cp1252::decode_z(b"abc\0def"), "abc");
    }

    #[test]
    fn single_byte_pages_roundtrip_all_bytes() {
        use text::CodePage::*;
        let all: Vec<u8> = (0u8..=255).collect();
        for cp in [Windows1252, Windows1251, Windows1250] {
            let s = cp.decode(&all);
            assert_eq!(s.chars().count(), 256, "{cp}");
            assert_eq!(cp.encode(&s).unwrap(), all, "{cp}");
            for b in 0u8..=255 {
                let c = cp.char_of(b);
                assert_eq!(cp.code_of(c), Some(b), "{cp} {b:#04x}");
                assert_eq!(cp.decode(&[b]), c.to_string(), "{cp} {b:#04x}");
            }
        }
    }

    #[test]
    fn code_pages_place_their_letters() {
        use text::CodePage::*;
        // Windows-1251: А..я at 0xC0..0xFF, Ё 0xA8, ё 0xB8.
        assert_eq!(Windows1251.decode(&[0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]), "Привет");
        assert_eq!(Windows1251.encode("Ёё").unwrap(), [0xA8, 0xB8]);
        assert_eq!(Windows1251.code_of('Я'), Some(0xDF));
        // Windows-1250: Ł 0xA3, ą 0xB9, ř 0xF8, Š 0x8A.
        assert_eq!(Windows1250.decode(&[0xA3, 0xB9, 0xF8, 0x8A]), "ŁąřŠ");
        assert_eq!(Windows1250.code_of('ł'), Some(0xB3));
        // Windows-1252 unchanged: the curly apostrophe and é.
        assert_eq!(Windows1252.decode(b"Ain\x92t caf\xe9"), "Ain\u{2019}t caf\u{e9}");
        // A letter of another code page has no code.
        assert_eq!(Windows1252.code_of('Я'), None);
        assert_eq!(Windows1251.code_of('é'), None);
        assert!(!Windows1252.encodable("Привет") && Windows1251.encodable("Привет, Doc!"));
        assert_eq!(Windows1250.code_of('\u{4E2D}'), None);
    }

    #[test]
    fn code_page_names() {
        use text::CodePage::*;
        for (name, cp) in [("1251", Windows1251), ("cp1250", Windows1250), ("Windows-1252", Windows1252), ("windows1251", Windows1251), (" CP1251 ", Windows1251)] {
            assert_eq!(text::CodePage::from_name(name), Some(cp), "{name}");
        }
        for name in ["65001", "CP65001", " Windows-65001 ", " UTF-8 ", "utf8"] {
            assert_eq!(text::CodePage::from_name(name), Some(Utf8), "{name}");
        }
        assert_eq!(text::CodePage::from_name("125"), None);
        assert_eq!(Windows1251.to_string(), "windows-1251");
        for name in ["936", "CP936", " Windows-936 ", "GBK", "gb18030"] {
            assert_eq!(text::CodePage::from_name(name), Some(Windows936), "{name}");
        }
        assert_eq!(Windows936.number(), 936);
    }

    #[test]
    fn explicit_code_page_uses_the_environment_before_the_ini() {
        use text::configured_from;
        use text::CodePage::*;

        assert_eq!(configured_from(None, Some("936")), Ok(Some(Windows936)));
        assert_eq!(
            configured_from(Some("1251"), Some("936")),
            Ok(Some(Windows1251))
        );
        assert_eq!(
            configured_from(Some("gbk"), Some("1250")),
            Ok(Some(Windows936))
        );
        assert_eq!(
            configured_from(Some(" "), Some("936")),
            Ok(Some(Windows936))
        );
        assert_eq!(configured_from(None, Some(" ")), Ok(None));
        assert_eq!(configured_from(Some("65001"), Some("936")), Ok(Some(Utf8)));
        assert_eq!(configured_from(None, Some("UTF-8")), Ok(Some(Utf8)));
        let env_error = configured_from(Some("65002"), Some("936")).unwrap_err();
        assert!(env_error.starts_with("NVF_CODE_PAGE=65002"));
        let ini_error = configured_from(None, Some("invalid")).unwrap_err();
        assert!(ini_error.contains("936/GB18030/GBK"));
    }

    #[test]
    fn gb18030_reads_and_writes_ascii_gbk_and_four_byte_text() {
        use text::CodePage::Windows936;

        let bytes = b"Map:\xd6\xd0\xb9\xfa\x95\x32\x82\x36";
        let unicode = "Map:中国𠀀";
        assert_eq!(Windows936.decode(bytes), unicode);
        assert_eq!(Windows936.decode_strict(bytes).as_deref(), Some(unicode));
        assert_eq!(
            Windows936.encode(unicode).as_deref(),
            Some(bytes.as_slice())
        );
        let terminated = [bytes.as_slice(), b"\0ignored"].concat();
        assert_eq!(Windows936.decode_z(&terminated), unicode);

        for malformed in [b"\x81".as_slice(), b"\x95\x32\x82", b"\xff"] {
            assert_eq!(Windows936.decode_strict(malformed), None);
            assert_eq!(Windows936.decode(malformed), "\u{FFFD}");
        }
        assert_eq!(Windows936.decode(b"\x81 A"), "\u{FFFD} A");
    }

    #[test]
    fn utf8_round_trips_and_rejects_malformed_sequences() {
        use text::CodePage::Utf8;

        for s in ["", "한글", "Map: 한글 123!", "한글 漢字 かな 𠀀", "\u{FEFF}한글"] {
            assert_eq!(Utf8.encode(s).as_deref(), Some(s.as_bytes()));
            assert_eq!(Utf8.decode(s.as_bytes()), s);
            assert_eq!(Utf8.decode_strict(s.as_bytes()), Some(std::borrow::Cow::Borrowed(s)));
        }
        assert_eq!(Utf8.decode_z("한글\0ignored".as_bytes()), "한글");
        for malformed in [b"\x80".as_slice(), b"\xec\x95", b"\xc0\x80", b"\xed\xa0\x80"] {
            assert_eq!(Utf8.decode_strict(malformed), None);
            assert_eq!(Utf8.decode(malformed), text::CodePage::Windows1252.decode(malformed));
        }
        assert_eq!(Utf8.code_of('é'), Some(0xE9));
        assert_eq!(Utf8.code_of('한'), None);
    }

    #[test]
    fn utf8_keeps_valid_runs_around_legacy_bytes() {
        use text::CodePage::{Utf8, Windows1252};

        let legacy = b"Caf\xe9 \x96 ";
        let mixed = [legacy, "한글".as_bytes()].concat();
        assert_eq!(Utf8.decode(legacy), Windows1252.decode(legacy));
        assert_eq!(Utf8.decode(&mixed), "Café – 한글");
        assert_eq!(Utf8.decode_strict(&mixed), None);
        let separated = ["앞".as_bytes(), b"\xff", "뒤".as_bytes(), b"\xec\x95"].concat();
        assert_eq!(Utf8.decode(&separated), "앞ÿ뒤ì•");
        assert_eq!(Windows1252.decode(b"\xc3\xa9"), "Ã©");
        assert_eq!(Utf8.decode(b"\xc3\xa9"), "é");
    }

    #[test]
    fn gb18030_keeps_glyph_slots_and_typed_text_single_byte() {
        use text::CodePage::Windows936;

        for b in 0..=127 {
            assert_eq!(Windows936.char_of(b), char::from(b));
            assert_eq!(Windows936.code_of(char::from(b)), Some(b));
        }
        for b in 128..=255 {
            assert_eq!(Windows936.char_of(b), char::REPLACEMENT_CHARACTER);
        }
        assert_eq!(Windows936.code_of('中'), None);
        assert_eq!(Windows936.code_of(char::REPLACEMENT_CHARACTER), None);
        assert!(Windows936.encodable("Map"));
        assert!(!Windows936.encodable("Map:中国"));
    }

    #[test]
    fn the_run_code_page_defaults_to_1252_and_can_be_set() {
        // The only test that changes the process's code page; it puts it back.
        assert_eq!(text::code_page(), text::CodePage::Windows1252);
        text::set_code_page(text::CodePage::Windows1251);
        let s = text::decode_z(&[0xC4, 0xEE, 0xEA, 0]);
        let back = text::encode("Док");
        text::set_code_page(text::CodePage::Windows936);
        assert_eq!(text::code_page(), text::CodePage::Windows936);
        let chinese = text::decode_z(b"\xd6\xd0\0");
        let gbk = text::encode("中");
        let fits_in_slot = text::encodable("中");
        text::set_code_page(text::CodePage::Windows1252);
        assert_eq!(s, "Док");
        assert_eq!(back.unwrap(), [0xC4, 0xEE, 0xEA]);
        assert_eq!(chinese, "中");
        assert_eq!(gbk.unwrap(), [0xD6, 0xD0]);
        assert!(!fits_in_slot);
        assert_eq!(text::decode(&[0xC4]), "\u{C4}");
    }

    proptest::proptest! {
        #[test]
        fn cp1252_bytes_roundtrip(b in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..300)) {
            proptest::prop_assert_eq!(cp1252::encode(&cp1252::decode(&b)), Some(b));
        }

        #[test]
        fn cp1252_text_roundtrip(s in "\\PC{0,50}") {
            if let Some(b) = cp1252::encode(&s) {
                proptest::prop_assert_eq!(cp1252::decode(&b), s);
            }
        }
    }

    #[test]
    fn cursor_bounds() {
        let mut c = Cursor::new(&[1, 0, 0, 0, 2]);
        assert_eq!(c.u32().unwrap(), 1);
        assert!(c.u32().is_err());
        assert_eq!(c.u8().unwrap(), 2);
    }
}
