//! Developer mode's refresh: changes made to code mods outside the running game (#8186).

use super::{
    m3b_tests::{installed, sim},
    tests::fixture,
    *,
};
use crate::script::ScriptState;
use std::fs;

/// A home, the game session over it, and developer mode on or off.
struct Running {
    _temp: tempfile::TempDir,
    home: EngineHome,
    launch: Launch,
    script: ScriptState,
    sim: crate::sim::SimState,
}

fn switch(home: &EngineHome, rows: &[(&str, bool)]) {
    let mut text = String::from("[CodeMods]\n");
    for (id, on) in rows {
        text.push_str(&format!("{id}={}\n", u8::from(*on)));
    }
    text.push_str("[CodeModPermissions]\n");
    for (id, _) in rows {
        text.push_str(&format!("{id}=\n"));
    }
    fs::write(home.root.join("codemods.ini"), text).unwrap();
}

fn mod_folder(home: &EngineHome, id: &str) -> PathBuf {
    installed(home, id, &[], &fixture("", "", ""))
}

fn start(developer: bool, mods: &[(&str, bool)]) -> Running {
    start_over(developer, mods, |_| {})
}

/// [`start`], with `install` run before the file index is made.
fn start_over(developer: bool, mods: &[(&str, bool)], install: impl FnOnce(&EngineHome)) -> Running {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    for (id, _) in mods {
        mod_folder(&home, id);
    }
    switch(&home, mods);
    install(&home);
    let vfs = Arc::new(Vfs::open(&home.root, &[]).unwrap());
    let mut launch = if developer {
        Launch::discover_for_development(Some(&home), vfs, &[], None)
    } else {
        Launch::discover(Some(&home), vfs, &[], None)
    }
    .unwrap();
    let bridge = crate::codemod_p3g::Phase3gBridge::default();
    bridge.set_dev_mode(developer);
    launch.set_phase3g_bridge(bridge);
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    Running {
        _temp: temp,
        home,
        launch,
        script,
        sim: sim(),
    }
}

impl Running {
    fn refresh(&mut self) -> Option<Result<Refreshed, String>> {
        refresh_mods(&mut self.launch, Some(&mut self.script), Some(&mut self.sim))
    }

    fn refreshed(&mut self) -> Refreshed {
        self.refresh().expect("developer mode").expect("refresh")
    }

    fn version(&self, id: &str) -> Option<String> {
        let rt = self.script.rt.as_ref().unwrap();
        rt.codemods
            .as_ref()?
            .loaded_version(id)
            .map(ToString::to_string)
    }
}

fn set_manifest_line(folder: &Path, from: &str, to: &str) {
    let path = folder.join("codemod.toml");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{text}");
    fs::write(path, text.replace(from, to)).unwrap();
}

#[test]
fn refresh_turns_mods_on_and_off_and_off_stays_off() {
    let mut run = start(true, &[("alpha", false), ("bravo", true), ("charlie", false)]);
    assert_eq!(run.version("alpha"), None);
    assert!(run.version("bravo").is_some());

    switch(
        &run.home,
        &[("alpha", true), ("bravo", false), ("charlie", false)],
    );
    let done = run.refreshed();
    assert_eq!(done.loaded, ["alpha"]);
    // Switched off is not a failure.
    assert!(done.failed.is_empty() && done.live, "{:?}", done.failed);
    assert!(run.version("alpha").is_some());
    assert_eq!(run.version("bravo"), None);
    assert_eq!(run.version("charlie"), None);
}

#[test]
fn refresh_takes_a_replaced_folder_that_reload_refuses() {
    let mut run = start(true, &[("alpha", true)]);
    let folder = run.home.root.join("codemods/alpha");
    let moved = run.home.root.join("old-alpha");
    fs::rename(&folder, &moved).unwrap();
    set_manifest_line(&mod_folder(&run.home, "alpha"), "0.1.0", "0.2.0");

    let rt = run.script.rt.as_mut().unwrap();
    let refused = super::tests::console(rt, "codemod reload alpha");
    assert!(refused.contains("replaced after discovery"), "{refused}");

    run.refreshed();
    assert_eq!(run.version("alpha").as_deref(), Some("0.2.0"));
    // Later reloads follow the new folder.
    let rt = run.script.rt.as_mut().unwrap();
    assert!(super::tests::console(rt, "codemod reload alpha").contains("reloaded 0.2.0"));
}

#[test]
fn refresh_loads_a_new_mod_and_drops_a_removed_one() {
    // "alpha" sorts before the running "bravo": the plan's order changes.
    let mut run = start(true, &[("bravo", true)]);
    mod_folder(&run.home, "alpha");
    switch(&run.home, &[("alpha", true), ("bravo", true)]);
    assert_eq!(run.refreshed().loaded, ["alpha", "bravo"]);

    fs::remove_dir_all(run.home.root.join("codemods/bravo")).unwrap();
    let done = run.refreshed();
    assert_eq!(done.loaded, ["alpha"]);
    // Removed, row and all, is not a failure.
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(run.version("bravo"), None);
    assert!(run.version("alpha").is_some());
}

#[test]
fn refresh_picks_up_the_first_mod_of_a_session_that_had_none() {
    let mut run = start(true, &[]);
    mod_folder(&run.home, "alpha");
    switch(&run.home, &[("alpha", true)]);
    assert_eq!(run.refreshed().loaded, ["alpha"]);
    assert!(run.version("alpha").is_some());
}

#[test]
fn refresh_keeps_the_other_mods_when_one_fails() {
    let mut run = start(true, &[("alpha", true), ("bravo", true)]);
    fs::write(run.home.root.join("codemods/alpha/mod.wasm"), b"not wasm").unwrap();
    let done = run.refreshed();
    assert_eq!(done.loaded, ["bravo"]);
    assert_eq!(done.failed.len(), 1);
    assert_eq!(done.failed[0].0, "alpha");
    // Named once: the discovery note would log it a second time.
    assert!(!done.notes.iter().any(|note| note.starts_with("codemod[alpha]")), "{:?}", done.notes);
    assert!(run.version("bravo").is_some());
}

#[test]
fn refresh_has_the_engine_drop_the_assets_of_every_mod_it_touched() {
    let mut run = start(true, &[("alpha", true), ("bravo", true), ("charlie", false)]);
    let bridge = run.launch.phase3g_bridge().unwrap().clone();
    bridge.take_reloaded();
    fs::remove_dir_all(run.home.root.join("codemods/alpha")).unwrap();
    mod_folder(&run.home, "delta");
    switch(&run.home, &[("bravo", true), ("delta", true)]);
    assert_eq!(run.refreshed().loaded, ["bravo", "delta"]);
    // Removed, restarted and new; never one that was off all along.
    assert_eq!(bridge.take_reloaded(), ["alpha", "bravo", "delta"].map(String::from).into());
}

#[test]
fn refresh_tells_the_radio_and_music_host_where_a_new_mod_is() {
    let mut run = start(true, &[("alpha", true)]);
    let bridge = crate::codemod_p4b::Phase4bBridge::new();
    run.launch.set_phase4b_bridge(bridge.clone());
    let folder = mod_folder(&run.home, "delta");
    fs::create_dir_all(folder.join("audio")).unwrap();
    fs::write(folder.join("audio/hello.wav"), b"RIFF").unwrap();
    switch(&run.home, &[("alpha", true), ("delta", true)]);
    assert!(bridge.read_package_asset("delta", "audio/hello.wav").is_err());
    assert_eq!(run.refreshed().loaded, ["alpha", "delta"]);
    assert_eq!(bridge.read_package_asset("delta", "audio/hello.wav").unwrap(), b"RIFF");
}

#[test]
fn refresh_does_not_name_a_package_removed_from_data() {
    let data_folder = |home: &EngineHome| home.root.join("NVForever/CodeMods/delta");
    let mut run = start_over(true, &[("bravo", true)], |home| {
        let folder = mod_folder(home, "delta");
        fs::create_dir_all(data_folder(home).parent().unwrap()).unwrap();
        fs::rename(folder, data_folder(home)).unwrap();
        switch(home, &[("bravo", true), ("delta", true)]);
    });
    assert_eq!(run.refreshed().loaded, ["bravo", "delta"]);
    fs::remove_dir_all(data_folder(&run.home)).unwrap();
    for _ in 0..2 {
        let done = run.refreshed();
        assert_eq!(done.loaded, ["bravo"]);
        assert!(done.failed.is_empty() && done.notes.is_empty(), "{done:?}");
    }
}

#[test]
fn refresh_keeps_saved_mod_storage() {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    let guest = wat::parse_str(include_str!("live_shutdown.wat").replace("__OPEN__", "0")).unwrap();
    installed(&home, "keeper", &["ui", "events", "config", "save"], &guest);
    fs::write(
        home.root.join("codemods/keeper/config.toml"),
        "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n",
    )
    .unwrap();
    fs::write(
        home.root.join("codemods.ini"),
        "[CodeMods]\nkeeper=1\n[CodeModPermissions]\nkeeper=config, events, save, ui\n",
    )
    .unwrap();
    let vfs = Arc::new(Vfs::open(&home.root, &[]).unwrap());
    let mut launch = Launch::discover_for_development(Some(&home), vfs, &[], None).unwrap();
    let bridge = crate::codemod_p3g::Phase3gBridge::default();
    bridge.set_dev_mode(true);
    launch.set_phase3g_bridge(bridge);
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    let mut sim = sim();

    refresh_mods(&mut launch, Some(&mut script), Some(&mut sim))
        .unwrap()
        .unwrap();
    let records = script.rt.as_ref().unwrap().codemods.as_ref().unwrap().snapshot();
    assert_eq!(records["keeper"].storage["shutdown-count"], [1]);
}

#[test]
fn refresh_does_not_ask_again_when_a_replaced_mod_asks_for_more() {
    let mut run = start(true, &[("alpha", true)]);
    set_manifest_line(
        &run.home.root.join("codemods/alpha"),
        "permissions = []",
        "permissions = [\"events\"]",
    );
    run.refreshed();
    assert!(run.version("alpha").is_some());
    assert!(run.launch.enabled("alpha"));
    // The approval on disk is not rewritten: a start without a refresh asks again.
    let vfs = Arc::new(Vfs::open(&run.home.root, &[]).unwrap());
    let fresh = Launch::discover(Some(&run.home), vfs, &[], None).unwrap();
    assert!(!fresh.enabled("alpha"));
}

#[test]
fn refresh_needs_a_past_approval_to_switch_a_mod_on() {
    let mut run = start(true, &[("alpha", false)]);
    fs::write(run.home.root.join("codemods.ini"), "[CodeMods]\nalpha=1\n").unwrap();
    assert!(run.refreshed().loaded.is_empty());
}

#[test]
fn refresh_does_nothing_without_developer_mode() {
    let mut run = start(false, &[("alpha", true), ("bravo", false)]);
    switch(&run.home, &[("alpha", false), ("bravo", true)]);
    assert!(run.refresh().is_none());
    assert!(run.version("alpha").is_some());
    assert_eq!(run.version("bravo"), None);
    assert!(run.launch.enabled("alpha"));
}

#[test]
fn refresh_without_a_running_game_reads_the_changes_for_the_next_load() {
    let mut run = start(true, &[("alpha", false)]);
    switch(&run.home, &[("alpha", true)]);
    let done = refresh_mods(&mut run.launch, None, None).unwrap().unwrap();
    assert!(!done.live);
    assert!(run.launch.enabled("alpha"));
}

#[test]
fn the_refresh_key_and_file_reload_are_read_from_codemods_ini() {
    let mut run = start(true, &[("alpha", true)]);
    assert_eq!(run.launch.refresh_key(), None);
    assert!(run.launch.file_reload());

    let ini = run.home.root.join("codemods.ini");
    let write = |lines: &str| fs::write(&ini, format!("[CodeMods]\nalpha=1\n{lines}")).unwrap();
    write("Refresh_Key=F6\nFile_Reload=0\n");
    run.refreshed();
    assert_eq!(run.launch.refresh_key(), Some(KeyCode::F6));
    assert!(!run.launch.file_reload());

    // F8 is the panel's own key.
    for bad in ["nonsense", "Left Mouse", "Escape", "F8", ""] {
        write(&format!("Refresh_Key={bad}\n"));
        run.refreshed();
        assert_eq!(run.launch.refresh_key(), None, "{bad}");
    }
}

/// Mod IDs that the developer rows' first names would have taken.
const LOOKALIKES: [&str; 4] = ["developermode", "developernoticeseen", "refreshkey", "filereload"];

#[test]
fn a_mods_own_row_and_the_developer_rows_stay_apart() {
    use nvf_settings_layout::codemod_dev as rows;
    let keys = [rows::DEVELOPER_MODE, rows::NOTICE_SEEN, rows::REFRESH_KEY, rows::FILE_RELOAD];
    for key in keys {
        assert!(fnv_codemod::validate_id(key).is_err(), "{key}");
        assert!(fnv_codemod::validate_id(&key.to_ascii_lowercase()).is_err(), "{key}");
    }
    let mods: Vec<_> = LOOKALIKES.iter().map(|id| (*id, false)).collect();
    let mut run = start(true, &mods);
    let ini = run.home.root.join("codemods.ini");
    let developer = format!(
        "{}=1\n{}=1\n{}=F6\n{}=0\n",
        keys[0], keys[1], keys[2], keys[3]
    );
    let text = fs::read_to_string(&ini).unwrap();
    fs::write(&ini, text.replace("[CodeMods]\n", &format!("[CodeMods]\n{developer}"))).unwrap();
    for id in LOOKALIKES {
        run.launch.set_enabled(id, Some("")).unwrap();
    }
    let text = fs::read_to_string(&ini).unwrap();
    for line in developer.lines().map(str::to_owned).chain(LOOKALIKES.map(|id| format!("{id}=1"))) {
        assert!(text.lines().any(|kept| kept == line), "{line} in {text}");
    }
}

#[test]
fn refresh_names_a_running_mod_with_a_broken_manifest() {
    let mut run = start(true, &[("alpha", true), ("bravo", true)]);
    fs::write(run.home.root.join("codemods/alpha/codemod.toml"), "not = [a manifest").unwrap();
    let done = run.refreshed();
    assert_eq!(done.loaded, ["bravo"]);
    assert_eq!(done.failed.len(), 1, "{:?}", done.failed);
    assert_eq!(done.failed[0].0, "alpha");
    // Named once: the discovery note would log it a second time.
    assert!(!done.notes.iter().any(|note| note.starts_with("codemod[alpha]")), "{:?}", done.notes);
    assert!(run.version("bravo").is_some());
}

#[test]
fn refresh_names_a_switched_on_folder_without_a_manifest() {
    let mut run = start(true, &[("bravo", true)]);
    fs::create_dir_all(run.home.root.join("codemods/charlie")).unwrap();
    switch(&run.home, &[("bravo", true), ("charlie", true)]);
    let done = run.refreshed();
    assert_eq!(done.loaded, ["bravo"]);
    assert_eq!(done.failed.len(), 1, "{:?}", done.failed);
    assert_eq!(done.failed[0].0, "charlie");
}

#[test]
fn refresh_names_a_switched_on_mod_the_plan_leaves_out_with_its_reason() {
    let mut run = start(true, &[("alpha", true), ("bravo", true)]);
    let manifest = run.home.root.join("codemods/bravo/codemod.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{text}[dependencies]\nalpha = \"^0.1\"\n")).unwrap();
    switch(&run.home, &[("alpha", false), ("bravo", true)]);
    let done = run.refreshed();
    assert!(done.loaded.is_empty());
    assert_eq!(done.failed.len(), 1, "{:?}", done.failed);
    assert_eq!(done.failed[0].0, "bravo");
    assert!(done.failed[0].1.contains("disabled dependency alpha"), "{:?}", done.failed);
}
