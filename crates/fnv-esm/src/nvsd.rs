//! NVSD string files (`Strings/<plugin>.<TYPE>.json`): text that replaces the shown
//! strings of records, the way a translation installed for String Distributor (NVSD)
//! does, applied natively to the plugins as they are opened, without NVSD itself
//! (docs/spec-notes/nvsd-strings.md).
//!
//! The files are read into a [`Translations`] table ([`Translations::add_file`]), then
//! [`apply`] rewrites the matching records of the opened plugins in memory, before the
//! load order is built, so every reader of a record's text (names, dialogue, terminals,
//! quest objectives, game settings) sees the replaced text with no change of its own.
//! The plugin files on disk are never written.

use crate::plugin::Plugin;
use crate::raw::{group_type, parse_subrecords, record_flags, write_subrecords, Group, GroupHeader, Node, Record, RecordHeader, Subrecord};
use bytes::Bytes;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// One replaced field of a record.
#[derive(Debug, Clone, PartialEq)]
enum Field {
    /// The record's first subrecord `sig`.
    Sub([u8; 4], String),
    /// The record's non-empty subrecords `sig`, in record order: the `n`th text replaces
    /// the `n`th non-empty one (the files leave the empty ones out [observed: TERM
    /// 0EDB31, 1645E2 against FalloutNV.esm]).
    Nth([u8; 4], Vec<String>),
    /// A placed map marker's name: the FULL after XMRK (REFR).
    MarkerName(String),
    /// A quest objective's text: the NNAM after the QOBJ holding this index (QUST).
    Objective(i32, String),
}

#[derive(Debug, Clone, Default)]
struct Entry {
    /// The record type the file lists it under (`WEAP`, `INFO`, …).
    sig: [u8; 4],
    /// The entry's editor ID (`EDID`), for a game setting the plugin does not hold.
    edid: Option<String>,
    fields: Vec<Field>,
}

/// The replaced text of a load order, by the record each belongs to.
#[derive(Debug, Default)]
pub struct Translations {
    /// Key: the lowercase name of the plugin that defines the record, and the record's
    /// object ID (the FormID's low 24 bits).
    by_form: HashMap<(String, u32), Entry>,
    /// Entries in the files that could not be read (no FormID, an unknown field).
    pub skipped_entries: usize,
}

/// What [`apply`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Records whose text was replaced (counting every plugin's copy of an overridden one).
    pub records: usize,
    /// Fields replaced.
    pub fields: usize,
    /// Fields whose record has no such subrecord (left as they were).
    pub missing: usize,
    /// Texts with a letter the code page cannot write ('?' in its place).
    pub unencodable: usize,
    /// String game settings the files give that no plugin holds as a record (built-in ones),
    /// added to the plugin the file names, as a localized master holds them.
    pub added_settings: usize,
    /// Entries of a loaded plugin whose record no plugin holds (left out).
    pub no_record: usize,
}

/// Whether `path` (a normalised VFS path: lowercase, `\`) is an NVSD string file, and
/// then the plugin it names: `strings\falloutnv.esm.weap.json` → `falloutnv.esm`.
pub fn plugin_of_path(path: &str) -> Option<&str> {
    let name = path.strip_prefix("strings\\")?;
    if name.contains('\\') {
        return None;
    }
    let stem = name.strip_suffix(".json")?;
    let (plugin, sig) = stem.rsplit_once('.')?;
    let ext = plugin.rsplit_once('.')?.1;
    (sig.len() == 4 && matches!(ext, "esm" | "esp" | "esl")).then_some(plugin)
}

fn sig4(s: &str) -> Option<[u8; 4]> {
    s.as_bytes().try_into().ok()
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?.iter().map(|s| s.as_str().map(str::to_owned)).collect()
}

/// `@FalloutNV.esm:00421C` → (`falloutnv.esm`, 0x00421C).
fn parse_form(s: &str) -> Option<(String, u32)> {
    let (plugin, id) = s.strip_prefix('@')?.rsplit_once(':')?;
    Some((plugin.to_ascii_lowercase(), u32::from_str_radix(id, 16).ok()? & 0x00FF_FFFF))
}

impl Translations {
    pub fn is_empty(&self) -> bool {
        self.by_form.is_empty()
    }

    /// Records with replaced text.
    pub fn len(&self) -> usize {
        self.by_form.len()
    }

    /// Read one file's entries; `plugin` is the one its name gives, for entries without
    /// a `FORM` (GMST). A later file's text for the same field replaces an earlier one's.
    /// Returns the entries read, or why the file is not an NVSD file.
    pub fn add_file(&mut self, plugin: &str, text: &str) -> Result<usize, String> {
        let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        let root = root.as_object().ok_or("not a JSON object")?;
        let mut read = 0;
        for (ty, list) in root {
            let Some(sig) = sig4(ty) else { continue };
            let Some(list) = list.as_array() else { continue };
            for e in list {
                match self.add_entry(sig, plugin, e) {
                    Some(()) => read += 1,
                    None => self.skipped_entries += 1,
                }
            }
        }
        Ok(read)
    }

    fn add_entry(&mut self, sig: [u8; 4], plugin: &str, e: &Value) -> Option<()> {
        let e = e.as_object()?;
        let key = match e.get("FORM").and_then(Value::as_str) {
            Some(f) => parse_form(f)?,
            None => {
                let id = u32::from_str_radix(e.get("FORMID")?.as_str()?, 16).ok()?;
                (plugin.to_ascii_lowercase(), id & 0x00FF_FFFF)
            }
        };
        let mut fields = Vec::new();
        for (k, v) in e {
            match (k.as_str(), v) {
                ("FORM" | "FORMID" | "EDID", _) => {}
                ("XMRK", Value::String(s)) => fields.push(Field::MarkerName(s.clone())),
                // A placed reference's activation text: XATO on the reference.
                ("RXATO", Value::String(s)) => fields.push(Field::Sub(*b"XATO", s.clone())),
                ("NNAM", Value::Object(m)) => {
                    for (i, s) in m {
                        fields.push(Field::Objective(i.parse().ok()?, s.as_str()?.to_owned()));
                    }
                }
                ("MENU", Value::Object(m)) => {
                    for (k, v) in m {
                        fields.push(Field::Nth(sig4(k)?, strings(v)?));
                    }
                }
                ("RESP", v) => fields.push(Field::Nth(*b"NAM1", strings(v)?)),
                (k, Value::String(s)) => fields.push(Field::Sub(sig4(k)?, s.clone())),
                (k, v @ Value::Array(_)) => fields.push(Field::Nth(sig4(k)?, strings(v)?)),
                _ => return None,
            }
        }
        let entry = self.by_form.entry(key).or_default();
        entry.sig = sig;
        if let Some(e) = e.get("EDID").and_then(Value::as_str) {
            entry.edid = Some(e.to_owned());
        }
        for f in fields {
            // A later file's text for the same field wins.
            entry.fields.retain(|old| !same_field(old, &f));
            entry.fields.push(f);
        }
        Some(())
    }
}

fn same_field(a: &Field, b: &Field) -> bool {
    match (a, b) {
        (Field::Sub(x, _), Field::Sub(y, _)) | (Field::Nth(x, _), Field::Nth(y, _)) => x == y,
        (Field::MarkerName(_), Field::MarkerName(_)) => true,
        (Field::Objective(x, _), Field::Objective(y, _)) => x == y,
        _ => false,
    }
}

/// `s` in the code page, zero-terminated; a letter the code page has no code for is '?'.
fn encode_z(s: &str, report: &mut Report) -> Vec<u8> {
    let mut out = match fnv_util::text::encode(s) {
        Some(b) => b,
        None => {
            report.unencodable += 1;
            let mut b = Vec::with_capacity(s.len());
            let mut buf = [0u8; 4];
            for c in s.chars() {
                b.extend(fnv_util::text::encode(c.encode_utf8(&mut buf)).unwrap_or_else(|| vec![b'?']));
            }
            b
        }
    };
    out.push(0);
    out
}

fn is_empty_text(d: &[u8]) -> bool {
    d.iter().all(|&b| b == 0)
}

/// Replace `entry`'s fields in `subs`; returns whether anything changed.
fn patch(subs: &mut [Subrecord], entry: &Entry, report: &mut Report) -> bool {
    let mut changed = false;
    let mut set = |s: &mut Subrecord, text: &str, report: &mut Report| {
        s.data = encode_z(text, report);
        report.fields += 1;
        changed = true;
    };
    // A NOTE's TNAM is its text only for a text note; others hold a topic there.
    let note_text = subs.iter().find(|s| &s.sig == b"DATA").is_some_and(|s| s.data.first() == Some(&1));
    for f in &entry.fields {
        match f {
            Field::Sub(sig, text) => {
                if &entry.sig == b"NOTE" && sig == b"TNAM" && !note_text {
                    report.missing += 1;
                    continue;
                }
                match subs.iter_mut().find(|s| &s.sig == sig) {
                    Some(s) => set(s, text, report),
                    None => report.missing += 1,
                }
            }
            Field::Nth(sig, texts) => {
                let mut texts = texts.iter();
                for s in subs.iter_mut().filter(|s| &s.sig == sig && !is_empty_text(&s.data)) {
                    match texts.next() {
                        Some(t) => set(s, t, report),
                        None => break,
                    }
                }
                report.missing += texts.count();
            }
            Field::MarkerName(text) => {
                match subs.iter().position(|s| &s.sig == b"XMRK").and_then(|i| {
                    subs[i + 1..].iter().position(|s| &s.sig == b"FULL").map(|j| i + 1 + j)
                }) {
                    Some(i) => set(&mut subs[i], text, report),
                    None => report.missing += 1,
                }
            }
            Field::Objective(index, text) => {
                let at = subs.iter().position(|s| {
                    &s.sig == b"QOBJ" && s.data.get(..4).is_some_and(|d| i32::from_le_bytes(d.try_into().unwrap()) == *index)
                });
                // The objective's NNAM: the next one before another QOBJ.
                let nnam = at.and_then(|i| {
                    subs[i + 1..]
                        .iter()
                        .take_while(|s| &s.sig != b"QOBJ")
                        .position(|s| &s.sig == b"NNAM")
                        .map(|j| i + 1 + j)
                });
                match nnam {
                    Some(i) => set(&mut subs[i], text, report),
                    None => report.missing += 1,
                }
            }
        }
    }
    changed
}

fn patch_record(r: &mut Record, entry: &Entry, report: &mut Report) {
    let Ok(mut subs) = r.payload().map_err(drop).and_then(|p| parse_subrecords(&p).map_err(drop)) else {
        return;
    };
    if !patch(&mut subs, entry, report) {
        return;
    }
    let payload = write_subrecords(&subs);
    r.header.flags &= !record_flags::COMPRESSED;
    r.header.data_size = payload.len() as u32;
    r.raw = Bytes::from(payload);
    report.records += 1;
}

fn walk<'t>(
    nodes: &mut [Node],
    owner: &dyn Fn(u32) -> Option<(String, u32)>,
    tr: &'t Translations,
    found: &mut HashSet<&'t (String, u32)>,
    report: &mut Report,
) {
    for n in nodes {
        match n {
            Node::Group(g) => walk(&mut g.children, owner, tr, found, report),
            Node::Record(r) => {
                let Some(key) = owner(r.header.form_id) else { continue };
                if let Some((k, entry)) = tr.by_form.get_key_value(&key) {
                    if entry.sig == r.header.sig {
                        found.insert(k);
                        patch_record(r, entry, report);
                    }
                }
            }
        }
    }
}

/// A string game setting's record: EDID and DATA, the plugin's own FormID.
fn setting_record(form_id: u32, edid: &str, value: &str, report: &mut Report) -> Record {
    let mut e = edid.as_bytes().to_vec();
    e.push(0);
    let subs = [
        Subrecord { sig: *b"EDID", data: e, extended: false },
        Subrecord { sig: *b"DATA", data: encode_z(value, report), extended: false },
    ];
    let payload = write_subrecords(&subs);
    Record {
        header: RecordHeader {
            sig: *b"GMST",
            data_size: payload.len() as u32,
            flags: 0,
            form_id,
            vc_info: 0,
            form_version: 15,
            vc_info2: 0,
        },
        raw: Bytes::from(payload),
        offset: 0,
    }
}

/// The plugin's top group of game settings, made after the header when it has none.
fn settings_group(p: &mut Plugin) -> &mut Vec<Node> {
    let at = p.nodes.iter().position(|n| matches!(n, Node::Group(g) if g.header.group_type == group_type::TOP && &g.header.label == b"GMST"));
    let at = at.unwrap_or_else(|| {
        let header = GroupHeader { size: 24, label: *b"GMST", group_type: group_type::TOP, stamp: 0, unknown1: 0, version: 0, unknown2: 0 };
        p.nodes.insert(1, Node::Group(Group { header, children: Vec::new(), offset: 0 }));
        1
    });
    match &mut p.nodes[at] {
        Node::Group(g) => &mut g.children,
        Node::Record(_) => unreachable!("found or made as a group"),
    }
}

/// Replace the text of every record `tr` names, in every plugin holding a copy of it
/// (the defining plugin's and each override), so whichever copy wins shows it.
pub fn apply(plugins: &mut [Plugin], tr: &Translations) -> Report {
    let mut report = Report::default();
    if tr.is_empty() {
        return report;
    }
    let mut found = HashSet::new();
    for p in plugins.iter_mut() {
        let mut names: Vec<String> = p.header.masters.iter().map(|m| m.name.to_ascii_lowercase()).collect();
        names.push(p.name.to_ascii_lowercase());
        let owner = |fid: u32| {
            let idx = (fid >> 24) as usize;
            // An index past the masters is the plugin's own (as the engine reads it).
            let name = names.get(idx).unwrap_or(names.last()?);
            Some((name.clone(), fid & 0x00FF_FFFF))
        };
        walk(&mut p.nodes[1..], &owner, tr, &mut found, &mut report);
    }
    // Entries no plugin holds: a string game setting built into the game (its record is in a
    // localized master only) is added to the plugin the entry names; any other is left out.
    let loaded: HashMap<String, usize> = plugins.iter().enumerate().map(|(i, p)| (p.name.to_ascii_lowercase(), i)).collect();
    let mut missing: Vec<(&(String, u32), &Entry)> = tr.by_form.iter().filter(|(k, _)| !found.contains(k)).collect();
    missing.sort_by_key(|(k, _)| (*k).clone());
    for ((plugin, id), entry) in missing {
        let Some(&pi) = loaded.get(plugin) else { continue };
        let value = entry.fields.iter().find_map(|f| match f {
            Field::Sub(sig, text) => (sig == b"DATA").then_some(text),
            _ => None,
        });
        match (&entry.sig, entry.edid.as_deref(), value) {
            (b"GMST", Some(edid), Some(value)) if edid.starts_with('s') => {
                let p = &mut plugins[pi];
                let form_id = (u32::from(p.self_index()) << 24) | id;
                let r = setting_record(form_id, edid, value, &mut report);
                settings_group(p).push(Node::Record(r));
                report.added_settings += 1;
            }
            _ => report.no_record += 1,
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(sig: &[u8; 4], data: &[u8]) -> Subrecord {
        Subrecord { sig: *sig, data: data.to_vec(), extended: false }
    }

    fn z(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    fn entry(json: &str) -> Entry {
        let mut t = Translations::default();
        t.add_file("Test.esm", json).unwrap();
        assert_eq!(t.skipped_entries, 0);
        t.by_form.into_values().next().unwrap()
    }

    #[test]
    fn file_names() {
        assert_eq!(plugin_of_path("strings\\falloutnv.esm.weap.json"), Some("falloutnv.esm"));
        assert_eq!(plugin_of_path("strings\\my mod.esp.info.json"), Some("my mod.esp"));
        assert_eq!(plugin_of_path("strings\\falloutnv.esm.json"), None);
        assert_eq!(plugin_of_path("strings\\sub\\falloutnv.esm.weap.json"), None);
        assert_eq!(plugin_of_path("textures\\falloutnv.esm.weap.json"), None);
    }

    #[test]
    fn keys_from_form_or_file_name() {
        let mut t = Translations::default();
        t.add_file("FalloutNV.esm", r#"{"WEAP":[{"FORM":"@DeadMoney.esm:01000ABC","FULL":"x"}],
            "GMST":[{"FORMID":"000DA1","EDID":"sYes","DATA":"Sim"}]}"#)
            .unwrap();
        assert!(t.by_form.contains_key(&("deadmoney.esm".into(), 0xABC)));
        assert!(t.by_form.contains_key(&("falloutnv.esm".into(), 0xDA1)));
    }

    #[test]
    fn names_and_lists_skip_empty_originals() {
        let e = entry(
            r#"{"TERM":[{"FORM":"@Test.esm:000001","FULL":"Terminal","MENU":{"ITXT":["Um","Dois"],"RNAM":["Feito"]}}]}"#,
        );
        let mut subs = vec![
            sub(b"FULL", &z("Terminal EN")),
            sub(b"ITXT", &z("One")),
            sub(b"RNAM", &z("")),
            sub(b"ITXT", &z("Two")),
            sub(b"RNAM", &z("Done")),
        ];
        let mut r = Report::default();
        assert!(patch(&mut subs, &e, &mut r));
        let texts: Vec<_> = subs.iter().map(|s| String::from_utf8_lossy(&s.data).into_owned()).collect();
        assert_eq!(texts, ["Terminal\0", "Um\0", "\0", "Dois\0", "Feito\0"]);
        assert_eq!((r.fields, r.missing), (4, 0));
    }

    #[test]
    fn markers_objectives_and_notes() {
        let e = entry(r#"{"QUST":[{"FORM":"@Test.esm:000002","NNAM":{"20":"Vinte","10":"Dez"}}]}"#);
        let mut subs = vec![
            sub(b"QOBJ", &10i32.to_le_bytes()),
            sub(b"NNAM", &z("Ten")),
            sub(b"QOBJ", &20i32.to_le_bytes()),
            sub(b"NNAM", &z("Twenty")),
        ];
        patch(&mut subs, &e, &mut Report::default());
        assert_eq!(subs[1].data, z("Dez"));
        assert_eq!(subs[3].data, z("Vinte"));

        let e = entry(r#"{"REFR":[{"FORM":"@Test.esm:000003","XMRK":"Cofre 3"}]}"#);
        let mut subs = vec![sub(b"NAME", &[1, 0, 0, 0]), sub(b"XMRK", &[]), sub(b"FULL", &z("Vault 3"))];
        patch(&mut subs, &e, &mut Report::default());
        assert_eq!(subs[2].data, z("Cofre 3"));

        // A voice note's TNAM is a topic, not text: left alone.
        let e = entry(r#"{"NOTE":[{"FORM":"@Test.esm:000004","TNAM":"texto"}]}"#);
        let mut subs = vec![sub(b"DATA", &[3]), sub(b"TNAM", &[1, 2, 3, 4])];
        let mut r = Report::default();
        assert!(!patch(&mut subs, &e, &mut r));
        assert_eq!((subs[1].data.as_slice(), r.missing), (&[1u8, 2, 3, 4][..], 1));
    }

    fn header_only_plugin(name: &str) -> Plugin {
        let mut hedr = 1.34f32.to_le_bytes().to_vec();
        hedr.extend_from_slice(&0i32.to_le_bytes());
        hedr.extend_from_slice(&0x800u32.to_le_bytes());
        let payload = write_subrecords(&[sub(b"HEDR", &hedr)]);
        let mut v = b"TES4".to_vec();
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&[0; 12]);
        v.extend_from_slice(&payload);
        Plugin::parse(&v, name.into()).unwrap()
    }

    #[test]
    fn a_built_in_setting_is_added_to_the_plugin_named() {
        let mut t = Translations::default();
        t.add_file(
            "Test.esm",
            r#"{"GMST":[{"FORMID":"000990","EDID":"sMadeUpSetting","DATA":"Pronto já"},
                        {"FORMID":"000991","EDID":"iNumber","DATA":"5"}]}"#,
        )
        .unwrap();
        let mut plugins = [header_only_plugin("Test.esm")];
        let r = apply(&mut plugins, &t);
        assert_eq!((r.added_settings, r.no_record), (1, 1));
        let Node::Group(g) = &plugins[0].nodes[1] else { panic!("no GMST group") };
        assert_eq!(&g.header.label, b"GMST");
        let Node::Record(rec) = &g.children[0] else { panic!() };
        assert_eq!(rec.header.form_id, 0x000990);
        let subs = rec.subrecords().unwrap();
        assert_eq!((subs[0].data.as_slice(), subs[1].data.as_slice()), (&b"sMadeUpSetting\0"[..], &b"Pronto j\xe1\0"[..]));
        // The plugin still writes and reads back.
        let back = Plugin::parse(&plugins[0].to_bytes(), "Test.esm".into()).unwrap();
        assert_eq!(back.nodes.len(), 2);
    }

    #[test]
    fn accents_encode_in_the_code_page() {
        let mut r = Report::default();
        assert_eq!(encode_z("Ação", &mut r), [b'A', 0xE7, 0xE3, b'o', 0]);
        assert_eq!(encode_z("a→b", &mut r), b"a?b\0");
        assert_eq!(r.unencodable, 1);
    }
}
