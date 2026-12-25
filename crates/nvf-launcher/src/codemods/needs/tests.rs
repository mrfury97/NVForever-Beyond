use super::*;
use crate::codemods::developer::{temp_home, TempHome};
use std::fs;
use std::path::PathBuf;

/// The file the launcher writes when `dep-mod` and `top-mod` are turned on over `BEFORE`.
/// nvf-play's `codemods/preferences.rs` reads this same text with the game's rule.
const BEFORE: &str = "; kept\n[CodeMods]\nRefresh_Key=F9\nother-mod=1\n[dep-mod]\nspeed=2\n";
const WRITTEN: &str = "; kept\n[CodeMods]\nRefresh_Key=F9\nother-mod=1\ndep-mod=1\ntop-mod=1\n[dep-mod]\nspeed=2\n[CodeModPermissions]\ndep-mod=\ntop-mod=events, game.read\n";

/// A mod's manifest; `extra` is added at its end.
fn toml(id: &str, version: &str, permissions: &[&str], extra: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Name of {id}\"\nversion = \"{version}\"\napi = \"0.1\"\n\
         permissions = {permissions:?}\n{extra}\n"
    )
}

fn needing(needs: &[(&str, &str)]) -> String {
    let list: Vec<_> = needs
        .iter()
        .map(|(id, version)| format!("{{id = \"{id}\", version = \"{version}\"}}"))
        .collect();
    format!("[load]\nrequires = [{}]", list.join(", "))
}

fn put(folder: PathBuf, text: &str) {
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("codemod.toml"), text).unwrap();
}

fn hand(home: &EngineHome, id: &str, permissions: &[&str], needs: &[(&str, &str)]) {
    put(
        home.root.join("codemods").join(id),
        &toml(id, "1.0.0", permissions, &needing(needs)),
    );
}

fn read(home: &EngineHome) -> Local {
    Local::read(home, BTreeSet::new(), None).unwrap()
}

fn ini(home: &EngineHome) -> String {
    fs::read_to_string(home.root.join("codemods.ini")).unwrap_or_default()
}

fn on(home: &EngineHome, id: &str) {
    let plan = read(home).plan_on(id).unwrap();
    turn_on(home, None, &plan).unwrap();
}

fn running_ids(home: &EngineHome) -> Vec<String> {
    let local = read(home);
    local.on_set().into_iter().collect()
}

fn home() -> (TempHome, EngineHome) {
    temp_home()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn every_installed_mod_is_found_where_the_game_finds_it() {
    let (temp, home) = home();
    let data = home.root.join("game-data");
    let _keep = temp;
    let data_mods = data.join("nvforever").join("CODEMODS");
    hand(&home, "by-hand", &[], &[]);
    put(data_mods.join("In-Data"), &toml("in-data", "1.0.0", &[], ""));
    put(data_mods.join("both"), &toml("both", "1.0.0", &[], ""));
    put(data_mods.join("shadowed"), &toml("shadowed", "1.0.0", &[], ""));
    put(home.root.join("codemods/both"), &toml("both", "2.0.0", &[], ""));
    put(home.root.join("codemods/shadowed"), "not toml at all [");
    let layer = home.mods().join("Cool Mod/Data/NVForever/CodeMods/from-mod");
    put(layer, &toml("from-mod", "1.0.0", &[], ""));
    put(home.mods().join("Cool Mod/Data/NVForever/CodeMods/in-data"), &toml("in-data", "3.0.0", &[], ""));
    put(home.root.join("codemods/broken"), &toml("other-id", "1.0.0", &[], ""));
    put(home.root.join("codemods/MyMod"), &toml("mymod", "1.0.0", &[], ""));
    put(home.root.join("codemods/odd-api"), &toml("odd-api", "1.0.0", &[], "").replace("0.1", "9.9"));
    put(home.root.join("codemods/odd-permission"), &toml("odd-permission", "1.0.0", &["new.thing"], ""));
    // Data with no manifest is no package to the game.
    fs::create_dir_all(data_mods.join("empty")).unwrap();

    let local = Local::read(&home, BTreeSet::new(), Some(&data)).unwrap();
    let origin = |id: &str| local.package(id).map(|p| (p.origin.clone(), p.version.clone()));
    assert_eq!(origin("by-hand"), Some((Origin::ByHand, "1.0.0".into())));
    assert_eq!(origin("in-data"), Some((Origin::Mod("Cool Mod".into()), "3.0.0".into())));
    assert_eq!(origin("from-mod"), Some((Origin::Mod("Cool Mod".into()), "1.0.0".into())));
    assert_eq!(origin("both"), Some((Origin::ByHand, "2.0.0".into())));
    // A home copy the game cannot take leaves Data's in use.
    assert_eq!(origin("shadowed"), Some((Origin::Data, "1.0.0".into())));
    assert_eq!(local.name("by-hand"), "Name of by-hand");
    for id in ["broken", "MyMod", "odd-api", "odd-permission"] {
        assert!(local.packages[id].broken.is_some(), "{id}");
        assert!(local.plan_on(id).is_err());
    }
    assert!(!local.packages.contains_key("empty"));
}

#[test]
fn turning_on_takes_what_is_needed_at_every_level_once() {
    let (_temp, home) = home();
    // top needs left and right, which both need base, which needs bottom.
    hand(&home, "top-mod", &["game.read"], &[("left-mod", "^1"), ("right-mod", "^1")]);
    hand(&home, "left-mod", &[], &[("base-mod", "^1")]);
    hand(&home, "right-mod", &["save"], &[("base-mod", ">=1.0, <2")]);
    hand(&home, "base-mod", &[], &[("bottom-mod", "^1")]);
    hand(&home, "bottom-mod", &[], &[]);
    let plan = read(&home).plan_on("top-mod").unwrap();
    assert_eq!(plan.needed, strings(&["bottom-mod", "base-mod", "left-mod", "right-mod"]));
    assert_eq!(plan.permissions.len(), 5);
    assert!(plan.needs_prompt() && !plan.all_off);
    turn_on(&home, None, &plan).unwrap();
    assert_eq!(running_ids(&home).len(), 5);
    let written = ini(&home);
    assert_eq!(get(&written, APPROVED, "top-mod"), Some("game.read"));
    assert_eq!(get(&written, APPROVED, "right-mod"), Some("save"));
}

#[test]
fn a_mod_needing_nothing_and_asking_nothing_needs_no_prompt() {
    let (_temp, home) = home();
    hand(&home, "plain-mod", &[], &[]);
    assert!(!read(&home).plan_on("plain-mod").unwrap().needs_prompt());
}

#[test]
fn a_missing_or_wrong_version_need_blocks_and_optional_ones_are_only_said() {
    let (_temp, home) = home();
    hand(&home, "top-mod", &[], &[("mid-mod", "^1")]);
    hand(&home, "mid-mod", &[], &[("gone-mod", "^2")]);
    assert_eq!(
        read(&home).plan_on("top-mod"),
        Err(Blocked::Missing { by: "mid-mod".into(), id: "gone-mod".into(), version: "^2".into() })
    );
    hand(&home, "gone-mod", &[], &[]);
    assert_eq!(
        read(&home).plan_on("top-mod"),
        Err(Blocked::Version {
            by: "mid-mod".into(),
            id: "gone-mod".into(),
            version: "^2".into(),
            installed: "1.0.0".into()
        })
    );
    put(
        home.root.join("codemods/asks"),
        &toml("asks", "1.0.0", &[], "[dependencies]\nfree = { version = \"^1\", optional = true }\nabsent = { version = \"^1\", optional = true }"),
    );
    hand(&home, "free", &[], &[]);
    let plan = read(&home).plan_on("asks").unwrap();
    assert_eq!(plan.optional, strings(&["absent", "free"]));
    assert!(plan.needed.is_empty());
}

#[test]
fn a_cycle_is_named_and_never_loops() {
    let (_temp, home) = home();
    hand(&home, "one-mod", &[], &[("two-mod", "^1")]);
    hand(&home, "two-mod", &[], &[("one-mod", "^1")]);
    let Err(Blocked::Cycle(ids)) = read(&home).plan_on("one-mod") else {
        panic!("not a cycle");
    };
    assert_eq!(ids, strings(&["one-mod", "two-mod"]));
    // A load order that cannot be met is a cycle to the game too.
    put(home.root.join("codemods/aaa"), &toml("aaa", "1.0.0", &[], "[load]\nafter = [\"bbb\"]"));
    put(home.root.join("codemods/bbb"), &toml("bbb", "1.0.0", &[], "[load]\nafter = [\"aaa\"]"));
    on(&home, "aaa");
    assert!(matches!(read(&home).plan_on("bbb"), Err(Blocked::Cycle(_))));
}

#[test]
fn turning_on_writes_what_the_game_reads_and_keeps_the_rest() {
    let (_temp, home) = home();
    hand(&home, "dep-mod", &[], &[]);
    hand(&home, "top-mod", &["game.read", "events"], &[("dep-mod", "^1")]);
    fs::write(home.root.join("codemods.ini"), BEFORE).unwrap();
    on(&home, "top-mod");
    assert_eq!(ini(&home), WRITTEN);
    let permissions = ["events", "game.read"].map(String::from).into();
    assert!(switched_on(&ini(&home), "top-mod", &permissions));
    assert!(!home.config_file().exists(), "the switch for all was on already");
}

#[test]
fn the_switch_for_all_is_turned_on_with_the_mod() {
    let (_temp, home) = home();
    hand(&home, "new-mod", &[], &[]);
    hand(&home, "old-mod", &[], &[]);
    on(&home, "old-mod");
    fs::write(home.config_file(), "[Video]\nx=1\n[CodeMods]\nEnabled=0\n").unwrap();
    assert!(!read(&home).all_on);
    let plan = read(&home).plan_on("new-mod").unwrap();
    assert!(plan.all_off && plan.needs_prompt());
    assert_eq!(plan.returning, strings(&["old-mod"]));
    turn_on(&home, None, &plan).unwrap();
    assert_eq!(
        fs::read_to_string(home.config_file()).unwrap(),
        "[Video]\nx=1\n[CodeMods]\nEnabled=1\n"
    );
    assert!(read(&home).all_on);
}

#[test]
fn the_switch_for_all_is_read_and_written_as_the_game_reads_it() {
    assert!(all_on(""));
    assert!(!all_on("[codemods]\nEnabled=0\n"));
    assert!(all_on("[CodeMods]\nEnabled=0\nEnabled=1\n"));
    assert!(all_on("[Other]\nEnabled=0\n"));
    assert!(all_on(&with_all_on("")));
    assert!(all_on(&with_all_on("[CodeMods]\nEnabled=0\n[x]\n[CodeMods]\nEnabled=0\n")));
}

#[test]
fn a_write_that_fails_changes_nothing() {
    let (_temp, home) = home();
    hand(&home, "new-mod", &[], &[]);
    let full = format!("[x]\n{}\n", "a".repeat(256 * 1024 - 8));
    fs::write(home.root.join("codemods.ini"), &full).unwrap();
    fs::write(home.config_file(), "[CodeMods]\nEnabled=0\n").unwrap();
    let plan = read(&home).plan_on("new-mod").unwrap();
    assert!(turn_on(&home, None, &plan).is_err());
    assert_eq!(ini(&home), full);
    assert_eq!(fs::read_to_string(home.config_file()).unwrap(), "[CodeMods]\nEnabled=0\n");

    // The second file failing puts the first back.
    let mut undone = false;
    let error = restoring(Err("disk full".into()), || {
        undone = true;
        Ok(())
    });
    assert!(undone && error.unwrap_err().starts_with("Nothing was changed"));
}

#[test]
fn a_plan_that_went_stale_is_not_applied() {
    let (_temp, home) = home();
    hand(&home, "top-mod", &["save"], &[]);
    let plan = read(&home).plan_on("top-mod").unwrap();
    hand(&home, "top-mod", &["save", "game.write"], &[]);
    assert!(turn_on(&home, None, &plan).is_err());
    assert_eq!(ini(&home), "");
}

#[test]
fn turning_off_a_need_takes_every_mod_that_needs_it() {
    let (_temp, home) = home();
    hand(&home, "base-mod", &[], &[]);
    hand(&home, "one-mod", &[], &[("base-mod", "^1")]);
    hand(&home, "two-mod", &[], &[("base-mod", "^1")]);
    hand(&home, "top-mod", &[], &[("one-mod", "^1")]);
    hand(&home, "apart-mod", &[], &[]);
    for id in ["top-mod", "two-mod", "apart-mod"] {
        on(&home, id);
    }
    let dependents = read(&home).dependents("base-mod");
    assert_eq!(dependents, strings(&["one-mod", "top-mod", "two-mod"]));
    // A list that is not the one shown changes nothing.
    assert!(turn_off(&home, None, "base-mod", &[]).is_err());
    assert_eq!(running_ids(&home).len(), 5);
    turn_off(&home, None, "base-mod", &dependents).unwrap();
    assert_eq!(running_ids(&home), strings(&["apart-mod"]));
}

/// The state around an update of `base-mod`, which `top-mod` needs: both on.
fn updated(permissions: &[&str], version: &str) -> (TempHome, EngineHome, TurnedOff) {
    let (temp, home) = home();
    hand(&home, "base-mod", &["save", "events"], &[]);
    hand(&home, "top-mod", &[], &[("base-mod", "^1")]);
    hand(&home, "apart-mod", &[], &[]);
    on(&home, "top-mod");
    on(&home, "apart-mod");
    let before = read(&home);
    // As an install leaves it: the new files, switched off.
    put(home.root.join("codemods/base-mod"), &toml("base-mod", version, permissions, ""));
    install::disable(&home, "base-mod").unwrap();
    let off = keep_on(&home, None, &before, "base-mod", true).unwrap();
    (temp, home, off)
}

#[test]
fn an_update_keeps_a_mod_on_with_the_permissions_approved() {
    for permissions in [&["save", "events"][..], &["save"], &[]] {
        let (_temp, home, off) = updated(permissions, "1.2.0");
        assert_eq!(off, TurnedOff::default(), "{permissions:?}");
        assert_eq!(running_ids(&home), strings(&["apart-mod", "base-mod", "top-mod"]));
        let approved = permissions.iter().map(|p| (*p).to_owned()).collect();
        assert_eq!(get(&ini(&home), APPROVED, "base-mod"), Some(approval(&approved).as_str()));
    }
}

#[test]
fn an_update_asking_more_turns_the_mod_and_those_needing_it_off() {
    let (_temp, home, off) = updated(&["save", "game.write"], "1.2.0");
    assert!(off.asks_more);
    assert_eq!(off.mods, strings(&["base-mod", "top-mod"]));
    assert_eq!(running_ids(&home), strings(&["apart-mod"]));
}

#[test]
fn an_update_out_of_a_needed_range_turns_the_needing_mod_off() {
    let (_temp, home, off) = updated(&["save", "events"], "2.0.0");
    assert!(!off.asks_more);
    assert_eq!(off.mods, strings(&["top-mod"]));
    assert_eq!(running_ids(&home), strings(&["apart-mod", "base-mod"]));
}

#[test]
fn an_update_of_a_mod_that_was_off_leaves_it_off() {
    let (_temp, home) = home();
    hand(&home, "base-mod", &[], &[]);
    let before = read(&home);
    install::disable(&home, "base-mod").unwrap();
    assert_eq!(keep_on(&home, None, &before, "base-mod", true).unwrap(), TurnedOff::default());
    assert!(running_ids(&home).is_empty());
}


#[test]
fn a_new_install_over_a_copy_that_was_on_is_left_off_with_those_needing_it() {
    let (_temp, home) = home();
    let layer = home.mods().join("Cool/NVForever/CodeMods/base-mod");
    put(layer, &toml("base-mod", "1.0.0", &[], ""));
    hand(&home, "top-mod", &[], &[("base-mod", "^1")]);
    on(&home, "top-mod");
    let before = read(&home);
    hand(&home, "base-mod", &[], &[]);
    install::disable(&home, "base-mod").unwrap();
    let off = keep_on(&home, None, &before, "base-mod", false).unwrap();
    assert_eq!(off.mods, strings(&["base-mod", "top-mod"]));
    assert!(running_ids(&home).is_empty());
}

#[test]
fn a_broken_later_layer_copy_wins_as_in_the_game_but_not_a_broken_home_copy() {
    let (_temp, home) = home();
    let data = home.root.join("game-data");
    let in_data = |id: &str| data.join("NVForever/CodeMods").join(id);
    let in_mod = |name: &str, id: &str| home.mods().join(name).join("NVForever/CodeMods").join(id);
    let good = |id: &str| toml(id, "1.0.0", &[], "");
    // Data, then a mod of the Mods page.
    put(in_data("data-mod"), &good("data-mod"));
    put(in_mod("A", "data-mod"), "not toml at all [");
    // A mod, then a later one.
    put(in_mod("A", "mod-mod"), &good("mod-mod"));
    put(in_mod("B", "mod-mod"), "not toml at all [");
    // A layer, then the home.
    put(in_mod("A", "home-mod"), &good("home-mod"));
    put(home.root.join("codemods/home-mod"), "not toml at all [");

    let local = Local::read(&home, BTreeSet::new(), Some(&data)).unwrap();
    for id in ["data-mod", "mod-mod"] {
        assert!(local.packages[id].broken.is_some(), "{id}");
        assert!(local.plan_on(id).is_err(), "{id}");
    }
    assert_eq!(local.package("home-mod").map(|p| p.origin.clone()), Some(Origin::Mod("A".into())));
}

fn loading(home: &EngineHome, id: &str, extra: &str) {
    put(home.root.join("codemods").join(id), &toml(id, "1.0.0", &[], extra));
}

#[test]
fn only_a_circle_among_the_mods_that_can_run_blocks() {
    let (_temp, home) = home();
    loading(&home, "a-mod", "[load]\nafter = [\"b-mod\"]\nrequires = [{id = \"gone\", version = \"^1\"}]");
    loading(&home, "b-mod", "[load]\nafter = [\"a-mod\"]");
    // A circle between other mods that are on is none of b-mod's business.
    loading(&home, "c-mod", "[load]\nafter = [\"d-mod\"]");
    loading(&home, "d-mod", "[load]\nafter = [\"c-mod\"]");
    fs::write(
        home.root.join("codemods.ini"),
        "[CodeMods]\na-mod=1\nc-mod=1\nd-mod=1\n[CodeModPermissions]\na-mod=\nc-mod=\nd-mod=\n",
    )
    .unwrap();
    assert!(read(&home).plan_on("b-mod").is_ok());

    hand(&home, "gone", &[], &[]);
    on(&home, "gone");
    assert_eq!(read(&home).plan_on("b-mod"), Err(Blocked::Cycle(strings(&["a-mod", "b-mod"]))));
}

#[test]
fn a_link_or_a_huge_settings_file_does_not_empty_the_list() {
    let (_temp, home) = home();
    hand(&home, "new-mod", &[], &[]);
    fs::write(home.config_file(), format!("[CodeMods]\nEnabled=0\n;{}\n", "a".repeat(2 << 20))).unwrap();
    let local = read(&home);
    assert!(!local.all_on && local.package("new-mod").is_some());
    #[cfg(unix)]
    {
        fs::rename(home.config_file(), home.root.join("real.ini")).unwrap();
        std::os::unix::fs::symlink(home.root.join("real.ini"), home.config_file()).unwrap();
        assert!(!read(&home).all_on);
    }
}

/// `top-mod` needs `base-mod`, which needs `gone`: the first two read On and cannot run.
fn on_without_its_need() -> (TempHome, EngineHome, Local) {
    let (temp, home) = home();
    hand(&home, "base-mod", &["save"], &[("gone", "^1")]);
    hand(&home, "top-mod", &[], &[("base-mod", "^1")]);
    fs::write(
        home.root.join("codemods.ini"),
        "[CodeMods]\nbase-mod=1\ntop-mod=1\n[CodeModPermissions]\nbase-mod=save\ntop-mod=\n",
    )
    .unwrap();
    let before = read(&home);
    install::disable(&home, "base-mod").unwrap();
    install::disable(&home, "top-mod").unwrap();
    (temp, home, before)
}

#[test]
fn an_update_remembers_the_switch_even_when_the_mod_could_not_run() {
    let (_temp, home, before) = on_without_its_need();
    // The new version drops the need.
    put(home.root.join("codemods/base-mod"), &toml("base-mod", "1.2.0", &["save"], ""));
    let off = keep_on(&home, None, &before, "base-mod", true).unwrap();
    assert_eq!(off, TurnedOff::default());
    assert_eq!(running_ids(&home), strings(&["base-mod", "top-mod"]));

    let (_temp, home, before) = on_without_its_need();
    // The new version still has it: off, and said.
    let off = keep_on(&home, None, &before, "base-mod", true).unwrap();
    assert_eq!(off.mods, strings(&["base-mod", "top-mod"]));
    assert!(running_ids(&home).is_empty());
}

#[test]
fn a_broken_need_is_said_with_its_own_reason() {
    let (_temp, home) = home();
    hand(&home, "top-mod", &[], &[("base-mod", "^1")]);
    put(home.root.join("codemods/base-mod"), &toml("base-mod", "1.0.0", &["new.thing"], ""));
    assert_eq!(
        read(&home).plan_on("top-mod"),
        Err(Blocked::Unusable {
            by: "top-mod".into(),
            id: "base-mod".into(),
            why: "Unknown permission: new.thing".into(),
        })
    );
}

/// nvf-play's `codemods/preferences.rs` holds the game's `permissions()` to this same text.
#[test]
fn the_approval_is_written_in_the_games_order() {
    let (_temp, home) = home();
    hand(&home, "twin-mod", &["save", "game.read", "events"], &[]);
    let local = read(&home);
    let permissions = &local.package("twin-mod").unwrap().permissions;
    assert_eq!(approval(permissions), "events, game.read, save");
}
