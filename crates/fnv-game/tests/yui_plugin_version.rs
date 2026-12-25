//! Focused regression tests for data-gated `"yUI"` plugin version reporting.
//!
//! Provenance: yUI v1.4d (`140`) observed via probe `w4c_b4_10_optional_dll_versions` in
//! `tools/capture/nvse/catalogs/wave4c_extenders.json` (`yUI=140`) and
//! `docs/spec-notes/ysi-filename.md`, plus public `Data\NVSE\Plugins\yUI.ini` /
//! `Data\menus\ySI\ySI.ini` (`docs/spec-notes/yui-ini.md`); no yUI/ySI DLL, PDB, or
//! third-party source consulted.
mod common;
use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    game::{Game, GameConfig, RunCtx},
    mod_files::{self, Roots},
    GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

static LOCK: Mutex<()> = Mutex::new(());

struct DataFiles {
    _lock: MutexGuard<'static, ()>,
    root: PathBuf,
    temp: PathBuf,
    previous: Option<Roots>,
}

impl DataFiles {
    fn new() -> Self {
        let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let root = temp.join(format!(
            "nvf-yui-ver-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let data_dir = root.join("Data");
        std::fs::create_dir(&data_dir).unwrap();
        let mut out = Self { _lock: lock, root, temp, previous: None };
        mod_files::update_roots(|r| {
            out.previous = Some(std::mem::replace(
                r,
                Roots { read: vec![data_dir], ..Default::default() },
            ));
        });
        out
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.root.join("Data").join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for DataFiles {
    fn drop(&mut self) {
        if let Some(old) = self.previous.take() {
            mod_files::set_roots(old);
        }
        if self.root.parent() == Some(self.temp.as_path())
            && self
                .root
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("nvf-yui-ver-"))
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let bytes = [tes4(), top(b"MISC", &[])].concat();
    let plugins = vec![Plugin::parse(&bytes, "YuiGateTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let schema =
        Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(
        &order,
        &schema,
        FunctionTable::load(&path).unwrap(),
        &catalogue,
        &refs,
    );
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig { strict: true, ..Default::default() },
    )
}

fn eval(g: &mut Game<'_>, expr: &str) -> XVal {
    g.run_query(
        &format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n"),
        RunCtx::default(),
    )
    .unwrap()
}

#[test]
fn vanilla_without_yui_or_ysi_files_leaves_yui_absent() {
    let _files = DataFiles::new();
    let f = fixture();
    let mut g = game(&f);

    assert!(!g.yui_installed());
    assert_eq!(eval(&mut g, "IsPluginInstalled \"yUI\""), XVal::Num(0.0));
    assert_eq!(eval(&mut g, "IsPluginInstalled \"yui\""), XVal::Num(0.0));
    assert_eq!(eval(&mut g, "GetPluginVersion \"yUI\""), XVal::Num(-1.0));
    assert_eq!(eval(&mut g, "GetPluginVersion \"yui\""), XVal::Num(-1.0));
    assert_eq!(eval(&mut g, "GetPluginVersion \"yUI\" < 140"), XVal::Num(1.0));
}

#[test]
fn installed_yui_or_ysi_files_report_yui_version_140_case_insensitively() {
    let f = fixture();
    for (rel, body) in [
        ("NVSE/Plugins/yUI.ini", "[General]\nbSortingIcons = 0\n"),
        ("menus/ySI/ySI.ini", "[General]\nbSortingIcons = 1\n"),
        ("menus/ySI/ySI.xml", "<ySI/>"),
    ] {
        let files = DataFiles::new();
        files.write(rel, body);
        let mut g = game(&f);

        assert!(g.yui_installed(), "{rel} should mark yUI installed");
        assert_eq!(eval(&mut g, "IsPluginInstalled \"yUI\""), XVal::Num(1.0), "{rel}");
        assert_eq!(eval(&mut g, "IsPluginInstalled \"yui\""), XVal::Num(1.0), "{rel}");
        assert_eq!(eval(&mut g, "GetPluginVersion \"yUI\""), XVal::Num(140.0), "{rel}");
        assert_eq!(eval(&mut g, "GetPluginVersion \"yui\""), XVal::Num(140.0), "{rel}");
        assert_eq!(eval(&mut g, "GetPluginVersion \"YUI\""), XVal::Num(140.0), "{rel}");
        assert_eq!(eval(&mut g, "GetPluginVersion \"yUI\" < 140"), XVal::Num(0.0), "{rel}");
        for absent in ["NVTF", "No Such Plugin"] {
            assert_eq!(eval(&mut g, &format!("IsPluginInstalled \"{absent}\"")), XVal::Num(0.0), "{rel} / {absent}");
            assert_eq!(eval(&mut g, &format!("GetPluginVersion \"{absent}\"")), XVal::Num(-1.0), "{rel} / {absent}");
        }
    }
}
