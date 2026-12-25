//! The text readers of paths under the game's folder (`ModFiles::read_root`) find a
//! `Data\...` file that only a Mod Organizer 2 mod folder holds, as GetFiles, FileExists
//! and the byte reader do (#9642): one test per kind of reader, the order of the layers,
//! and the paths that stay refused. Made-up files in temporary folders, no game data. A
//! test binary of its own: the roots are process-wide.

mod common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::mod_files::{set_roots, Roots};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

static ROOTS_LOCK: Mutex<()> = Mutex::new(());

/// The game's folder, NVForever's layer and one mod folder, side by side:
/// `game/Data`, `layer` (its `GameRoot` stands for the game's folder), `mods/TestMod`.
struct Files {
    _lock: MutexGuard<'static, ()>,
    dir: PathBuf,
}

impl Files {
    fn new(name: &str) -> Self {
        let lock = ROOTS_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("nvf-text-mo2-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["game/Data", "layer/GameRoot", "mods/TestMod"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        Self { _lock: lock, dir }
    }

    fn put(&self, path: &str, body: &str) -> &Self {
        let p = self.dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
        self
    }

    /// The roots as the engine sets them for `--mo2` (`nvf_play::script_input::
    /// init_mod_file_roots`): the mod folder is a read root the host's index answers for.
    fn mo2(&self) {
        let base = self.dir.join("mods/TestMod");
        let mut index = BTreeMap::new();
        collect(&base, &base, &mut index);
        let index = Arc::new(index);
        let (list, lookup, reader) = (index.clone(), index.clone(), index);
        set_roots(Roots {
            read: vec![self.dir.join("layer"), base, self.dir.join("game/Data")],
            write: Some(self.dir.join("layer")),
            hosted_from: Some(1),
            list: Some(Arc::new(move |pre: &str| list.keys().filter(|k| k.starts_with(&format!("{pre}\\"))).cloned().collect())),
            lookup: Some(Arc::new(move |p: &str| u8::from(lookup.contains_key(&p.to_ascii_lowercase())))),
            reader: Some(Arc::new(move |p: &str| std::fs::read(reader.get(&p.to_ascii_lowercase())?).ok())),
            ..Roots::default()
        });
    }

    /// Every file under `sub` with its text.
    fn snapshot(&self, sub: &str) -> BTreeMap<String, String> {
        let base = self.dir.join(sub);
        let mut index = BTreeMap::new();
        collect(&base, &base, &mut index);
        index.into_iter().map(|(k, p)| (k, std::fs::read_to_string(p).unwrap())).collect()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        set_roots(Roots::default());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The files under `dir` by their lower-case path from `base`, `\` between the parts.
fn collect(base: &Path, dir: &Path, out: &mut BTreeMap<String, PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(base, &p, out);
        } else {
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('/', "\\").to_ascii_lowercase();
            out.insert(rel, p);
        }
    }
}

fn with_game(f: impl FnOnce(&mut Game<'_>)) {
    let bytes = tes4();
    let plugins = [Plugin::parse(&bytes, "TextFiles.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schemas = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let p = schemas.join("script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
    let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    f(&mut fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default()));
}

fn ask(g: &mut Game, expr: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{expr}: {e:?}"))
}

/// `expr` of the array `call` gives, as `a`.
fn ask_array(g: &mut Game, call: &str, expr: &str) -> XVal {
    g.run_query(&format!("array_var a\nBegin Function {{ }}\nlet a := {call}\nSetFunctionValue ({expr})\nEnd\n"), Default::default())
        .unwrap_or_else(|e| panic!("{call}, {expr}: {e:?}"))
}

fn s(t: &str) -> XVal {
    XVal::Str(t.into())
}

#[test]
fn read_array_from_file_reads_a_mod_folders_file() {
    let f = Files::new("array");
    f.put("mods/TestMod/Config/t84/test.ini", "$alpha\t1\n$beta\t2\n").put("layer/GameRoot/Data/Config/t84/control.ini", "$alpha\t1\n$beta\t2\n").mo2();
    with_game(|g| {
        // The issue's four console lines.
        assert_eq!(ask_array(g, r#"GetFiles "Config\t84\""#, r#"a[0]"#), s("test.ini"));
        assert_eq!(ask(g, r#"FileExists "Config\t84\test.ini""#), XVal::Num(1.0));
        assert_eq!(ask_array(g, r#"ReadArrayFromFile "Data\Config\t84\control.ini""#, "Ar_Size a"), XVal::Num(2.0));
        assert_eq!(ask_array(g, r#"ReadArrayFromFile "Data\Config\t84\test.ini""#, "Ar_Size a"), XVal::Num(2.0));
        assert_eq!(ask_array(g, r#"ReadArrayFromFile "Data\Config\t84\test.ini""#, "a[0][1]"), s("beta"));
        assert_eq!(ask_array(g, r#"ReadArrayFromFile "data/CONFIG/T84/Test.INI""#, "a[1][1]"), XVal::Num(2.0));
    });
}

#[test]
fn p_read_file_reads_a_mod_folders_file() {
    let f = Files::new("lines");
    f.put("mods/TestMod/Config/lines.txt", "one\ntwo\nthree\n").mo2();
    with_game(|g| {
        assert_eq!(ask_array(g, r#"pReadFile "Data\Config\lines.txt""#, "Ar_Size a"), XVal::Num(3.0));
        assert_eq!(ask_array(g, r#"pReadFile "Data\Config\lines.txt""#, "a[2]"), s("three"));
    });
}

#[test]
fn read_string_from_file_reads_a_mod_folders_file() {
    let f = Files::new("string");
    f.put("mods/TestMod/Config/text.txt", "one\ntwo\n").mo2();
    with_game(|g| {
        assert_eq!(ask(g, r#"ReadStringFromFile "Data\Config\text.txt" 2 1"#), s("two"));
        // A missing file stays "".
        assert_eq!(ask(g, r#"ReadStringFromFile "Data\Config\none.txt""#), s(""));
    });
}

#[test]
fn run_batch_script_runs_a_mod_folders_file() {
    let f = Files::new("batch");
    f.put("mods/TestMod/Config/batch.txt", "PrintC \"from the mod folder\"\n").mo2();
    with_game(|g| {
        assert_eq!(ask(g, r#"RunBatchScript "Data\Config\batch.txt""#), XVal::Num(1.0));
        assert!(g.console_out.iter().any(|l| l.contains("from the mod folder")), "{:?}", g.console_out);
    });
}

#[test]
fn the_ini_from_file_readers_read_a_mod_folders_file() {
    let f = Files::new("ini");
    f.put("mods/TestMod/Config/mod.ini", "\u{feff}[Main]\nfValue=2.5\nsName=owned\n[Other]\niX=1\n").mo2();
    with_game(|g| {
        let p = r#""Data\Config\mod.ini""#;
        assert_eq!(ask(g, &format!(r#"ReadINIFloatFromFile {p} "Main" "fValue""#)), XVal::Num(2.5));
        assert_eq!(ask(g, &format!(r#"ReadINIFloatFromFileAlt {p} "Main" "fValue""#)), XVal::Num(2.5));
        assert_eq!(ask(g, &format!(r#"ReadINIStringFromFile {p} "Main" "sName""#)), s("owned"));
        assert_eq!(ask_array(g, &format!(r#"ReadINISectionKeysFromFile {p} "Main""#), "Ar_Size a"), XVal::Num(2.0));
        assert_eq!(ask_array(g, &format!("ReadINISectionsFromFile {p}"), "a[1]"), s("Other"));
    });
}

/// An append starts from the mod folder's text and goes to NVForever's layer: neither the
/// mod folder nor the game's folder is written.
#[test]
fn an_append_takes_the_mod_folders_text_and_writes_only_the_layer() {
    let f = Files::new("append");
    f.put("mods/TestMod/Config/log.txt", "first").put("mods/TestMod/Config/row.txt", "1\t2").put("mods/TestMod/Config/p.txt", "first").mo2();
    let (mods, game) = (f.snapshot("mods"), f.snapshot("game"));
    with_game(|g| {
        assert_eq!(ask(g, r#"WriteStringToFile "Data\Config\log.txt" 1 "second""#), XVal::Num(1.0));
        assert_eq!(ask(g, r#"ReadStringFromFile "Data\Config\log.txt""#), s("first\nsecond"));
        assert_eq!(ask_array(g, "Ar_List 3, 4", r#"WriteArrayToFile "Data\Config\row.txt" 1 a"#), XVal::Num(1.0));
        assert_eq!(ask_array(g, r#"ReadArrayFromFile "Data\Config\row.txt""#, "a[1][1]"), XVal::Num(4.0));
        assert_eq!(ask_array(g, r#"Ar_List "second""#, r#"pWriteFile "Data\Config\p.txt" a 1"#), XVal::Num(1.0));
        assert_eq!(ask_array(g, r#"pReadFile "Data\Config\p.txt""#, "a[0]"), s("first"));
    });
    assert_eq!(f.snapshot("mods"), mods);
    assert_eq!(f.snapshot("game"), game);
    assert_eq!(f.snapshot("layer").get(r"gameroot\data\config\log.txt").map(String::as_str), Some("first\nsecond"));
}

/// This session's write, then NVForever's `GameRoot` copy, then its layer over Data, then
/// the mod folder; and the byte reader (ReadFromJSON) says the same for every pair.
#[test]
fn the_layers_answer_in_the_byte_readers_order() {
    let f = Files::new("order");
    let all = ["layer/GameRoot/Data/Config", "layer/Config", "mods/TestMod/Config"];
    for (i, layer) in all.iter().enumerate() {
        // File `i` is in layer `i` and every later one, so layer `i` answers for it.
        for k in 0..=i {
            f.put(&format!("{layer}/f{k}.json"), &format!("{i}"));
        }
    }
    // In the mod folder and loose in the game's own Data: whichever the byte reader takes.
    f.put("mods/TestMod/Config/both.json", "2").put("game/Data/Config/both.json", "3");
    f.mo2();
    with_game(|g| {
        let text = |g: &mut Game, n: &str| ask(g, &format!(r#"ReadStringFromFile "Data\Config\{n}.json""#));
        let bytes = |g: &mut Game, n: &str| match ask(g, &format!(r#"ReadFromJSON "Data\Config\{n}.json""#)) {
            XVal::Num(x) => s(&format!("{x}")),
            v => panic!("{n}: {v:?}"),
        };
        for i in 0..all.len() {
            assert_eq!(text(g, &format!("f{i}")), s(&i.to_string()), "file {i}");
            assert_eq!(bytes(g, &format!("f{i}")), s(&i.to_string()), "file {i}, bytes");
        }
        let (t, b) = (text(g, "both"), bytes(g, "both"));
        assert_eq!(t, b);
        // A write of this session comes before every layer.
        assert_eq!(ask(g, r#"WriteStringToFile "Data\Config\f0.json" 0 "9""#), XVal::Num(1.0));
        assert_eq!((text(g, "f0"), bytes(g, "f0")), (s("9"), s("9")));
    });
}

/// A file beside Data is found in any case; a `Data\...` name is not looked for there.
#[test]
fn a_file_beside_data_is_read_in_any_case() {
    let f = Files::new("beside");
    f.put("game/Notes/Read.txt", "game").put("layer/GameRoot/Notes/Mine.txt", "mine").put("mods/TestMod/Notes/Mod.txt", "mod").mo2();
    with_game(|g| {
        assert_eq!(ask(g, r#"ReadStringFromFile "notes\READ.txt""#), s("game"));
        assert_eq!(ask(g, r#"ReadStringFromFile "notes\mine.TXT""#), s("mine"));
        // The mod folder stands for Data, not for the game's folder.
        assert_eq!(ask(g, r#"ReadStringFromFile "Notes\Mod.txt""#), s(""));
        assert_eq!(ask(g, r#"ReadStringFromFile "Data\Notes\Mod.txt""#), s("mod"));
    });
}

#[test]
fn a_path_out_of_the_folders_is_refused() {
    let f = Files::new("escape");
    f.put("outside.txt", "outside").put("game/beside.txt", "beside").put("mods/outside.txt", "outside").put("mods/TestMod/Config/in.txt", "in").mo2();
    let whole = f.dir.join("outside.txt").to_string_lossy().into_owned();
    with_game(|g| {
        for p in [r"Data\..\beside.txt", r"Data\..\..\outside.txt", r"Data\Config\..\..\outside.txt", r"Data\.\Config\in.txt", r"..\outside.txt", r"Data\\..\outside.txt", r"\Data\Config\in.txt", r"C:\Data\Config\in.txt", r"Data\C:\in.txt", whole.as_str()] {
            assert_eq!(ask(g, &format!(r#"ReadStringFromFile "{p}""#)), s(""), "{p}");
        }
        assert_eq!(ask(g, r#"ReadStringFromFile "Data\Config\in.txt""#), s("in"));
    });
}
