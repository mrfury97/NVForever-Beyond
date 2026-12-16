use super::*;
use crate::{
    script::{run_scripts, ScriptState},
    sim::SimState,
};
use bevy::ecs::system::RunSystemOnce;
use std::fs;

pub(crate) fn installed(
    home: &EngineHome,
    id: &str,
    permissions: &[&str],
    bytes: &[u8],
) -> PathBuf {
    let folder = home.root.join("codemods").join(id);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("mod.wasm"), bytes).unwrap();
    fs::write(
        folder.join("codemod.toml"),
        format!(
            r#"
id = "{id}"
name = "{id}"
version = "0.1.0"
api = "0.1"
component = "mod.wasm"
authors = ["Fixture Author"]
license = "MIT"
description = "Live gameplay test."
permissions = {permissions:?}
function-prefix = "Fixture_"
"#
        ),
    )
    .unwrap();
    folder
}

pub(crate) fn discover(home: &EngineHome) -> Launch {
    Launch::discover(
        Some(home),
        Arc::new(Vfs::open(&home.root, &[]).unwrap()),
        &[],
        None,
    )
    .unwrap()
}

pub(crate) fn load_hooks(script: &mut ScriptState) {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    installed(
        &home,
        "hook-test",
        &["hooks"],
        &wat::parse_str(include_str!("hooks.wat")).unwrap(),
    );
    let mut launch = discover(&home);
    launch.set_enabled("hook-test", Some("hooks")).unwrap();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    assert!(
        tests::console(rt, "codemods").contains(" loaded"),
        "{}",
        tests::console(rt, "codemods")
    );
}

pub(crate) fn sim() -> SimState {
    let lo = fnv_esm::LoadOrder::new(&[]).unwrap();
    SimState::new_with_mod_roots(
        &lo,
        &fnv_esm::Schema::default(),
        &fnv_world::WorldIndex::default(),
        &[],
    )
}

pub(crate) fn ui_wasm(opens_box: bool) -> Vec<u8> {
    wat::parse_str(
        include_str!("settings_ui.wat").replace("__OPEN__", if opens_box { "1" } else { "0" }),
    )
    .unwrap()
}

pub(crate) fn script_app(launch: Launch, script: ScriptState) -> App {
    use crate::{phys::PhysState, script_hud::ScriptHud};
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap()));
    let schema = Box::leak(Box::<fnv_esm::Schema>::default());
    let index = Box::leak(Box::<fnv_world::WorldIndex>::default());
    let mut app = App::new();
    app.insert_resource(crate::PlayWorld(crate::PlayData {
        lo,
        schema,
        index,
        world: 0,
        interior: None,
        eye: [0.0; 3],
        heading_deg: 0.0,
        pitch_deg: 0.0,
        start_at_cell_spot: false,
        auto_walk: 0.0,
        packages: false,
    }))
    .insert_resource(SimState::new_with_mod_roots(lo, schema, index, &[]))
    .insert_resource(script)
    .insert_resource(launch)
    .insert_resource(crate::Location {
        world: 0,
        interior: None,
    })
    .init_resource::<Time>()
    .init_resource::<PhysState>()
    .init_resource::<crate::pause::PlayClock>()
    .init_resource::<crate::pause::Paused>()
    .init_resource::<crate::pause::Page>()
    .init_resource::<crate::loading::Loading>()
    .init_resource::<crate::tiles::mods::ModsPage>()
    .init_resource::<ScriptHud>()
    .init_resource::<crate::corner_messages::CornerMessages>()
    .init_resource::<crate::quest_messages::QuestMessages>()
    .add_message::<crate::RefChanged>()
    .add_message::<crate::loading::TravelRequest>()
    .add_message::<crate::fade::RefFade>()
    .add_message::<crate::RefRepose>()
    .add_message::<crate::OpenContainer>()
    .add_message::<crate::ItemUsed>()
    .add_message::<crate::furniture::UseFurniture>()
    .add_message::<crate::terminal::OpenTerminal>()
    .add_message::<crate::lockpick::OpenLockpick>()
    .add_message::<crate::save::LoadRefused>();

    let mut phys = app.world_mut().resource_mut::<PhysState>();
    phys.player = Some(
        phys.world
            .add_character(0, fnv_phys::CharacterParams::default(), [0.0; 3]),
    );
    app
}

#[test]
fn codemod_settings_write_and_notify_the_running_guest_and_live_box_owner() {
    use crate::{corner_messages::CornerMessages, script_hud::ScriptHud};
    let tmp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(tmp.path());
    let permissions = &["ui", "events", "config"];
    let schema = "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n";
    for (id, opens_box) in [("a-owner", true), ("b-observer", false)] {
        let folder = installed(&home, id, permissions, &ui_wasm(opens_box));
        fs::write(folder.join("config.toml"), schema).unwrap();
    }
    let mut launch = discover(&home);
    assert!(launch.plan.order.is_empty());
    for id in ["a-owner", "b-observer"] {
        launch.set_enabled(id, Some("config, events, ui")).unwrap();
    }
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    let globals = rt.game.ui_tree.globals();
    rt.game
        .ui_tree
        .set_trait(globals, "x", fnv_ui::Value::Num(1.0));
    rt.game.ui_tree.set_trait_str(globals, "string", "original");
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    assert_eq!(rt.game.ui_tree.get_float("globals()/x"), Some(3.0));
    assert_eq!(
        rt.game.ui_tree.get_string("globals()/string").as_deref(),
        Some("changed")
    );

    let mut app = script_app(launch, script);
    let world = app.world_mut();
    assert!(change_config(world, "a-owner", "count", "11").is_err());
    change_config(world, "a-owner", "count", "7").unwrap();
    assert!(fs::read_to_string(home.root.join("codemods.ini"))
        .unwrap()
        .contains("[a-owner]\ncount=7"));
    let script = world.resource::<ScriptState>();
    assert_eq!(
        script
            .rt
            .as_ref()
            .unwrap()
            .game
            .ui_tree
            .get_float("globals()/x"),
        Some(7.0)
    );
    assert!(discover(&home).enabled("a-owner"));

    world.run_system_once(run_scripts).unwrap();
    {
        let mut corner = world.resource_mut::<CornerMessages>();
        assert_eq!(corner.total(), 1);
        corner.step(0.0);
        assert_eq!(corner.showing().unwrap().text, "Live corner");
    }
    let hud = world.resource::<ScriptHud>();
    let script = world.resource::<ScriptState>();
    let msg = hud.box_view(FormId(0), script);
    assert_eq!(msg.text, "Live box");
    assert_eq!(msg.buttons, ["No", "Yes"]);
    assert!(world
        .resource_mut::<ScriptState>()
        .answer(Some(1), "test button"));
    world.run_system_once(run_scripts).unwrap();
    let mut script = world.resource_mut::<ScriptState>();
    let rt = script.rt.as_mut().unwrap();
    assert!(rt.game.boxes.is_empty());
    let mods = rt.codemods.as_ref().unwrap();
    assert!(mods.loaded_version("a-owner").is_some());
    assert!(mods.loaded_version("b-observer").is_some());
    let mut corner = world.resource_mut::<CornerMessages>();
    assert_eq!(corner.total(), 2);
    corner.step(60.0);
    assert_eq!(corner.showing().unwrap().text, "Owner answered");
}

#[test]
fn live_toggle_retires_guest_box_and_keeps_shutdown_write() {
    let tmp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(tmp.path());
    let guest = wat::parse_str(include_str!("live_shutdown.wat").replace("__OPEN__", "1")).unwrap();
    let folder = installed(&home, "live-owner", &["ui", "events", "config", "save"], &guest);
    fs::write(folder.join("config.toml"), "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n").unwrap();
    let launch = discover(&home);
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    let globals = rt.game.ui_tree.globals();
    rt.game.ui_tree.set_trait(globals, "x", fnv_ui::Value::Num(1.0));
    rt.game.ui_tree.set_trait_str(globals, "string", "original");
    let mut app = script_app(launch, script);
    let world = app.world_mut();
    world.resource_mut::<Launch>().set_enabled("live-owner", Some("config, events, save, ui")).unwrap();
    assert!(sync_live_session(world));
    assert!(!world.resource::<ScriptState>().rt.as_ref().unwrap().game.boxes.is_empty());
    world.resource_mut::<Launch>().set_enabled("live-owner", None).unwrap();
    assert!(sync_live_session(world));
    {
        let script = world.resource::<ScriptState>();
        let rt = script.rt.as_ref().unwrap();
        assert!(rt.game.boxes.is_empty());
        let saved = rt.codemods.as_ref().unwrap().snapshot();
        assert_eq!(saved["live-owner"].storage["shutdown-count"], [1]);
    }
    world.resource_mut::<Launch>().set_enabled("live-owner", Some("config, events, save, ui")).unwrap();
    assert!(sync_live_session(world));
    let script = world.resource::<ScriptState>();
    let rt = script.rt.as_ref().unwrap();
    let saved = rt.codemods.as_ref().unwrap().snapshot();
    assert_eq!(saved["live-owner"].storage["shutdown-count"], [1]);
    assert!(rt.codemods.as_ref().unwrap().loaded_version("live-owner").is_some());
}

#[test]
fn codemod_live_toggle_syncs_session_without_save_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(tmp.path());
    let permissions = &["ui", "events", "config"];
    let schema = "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n";
    let folder = installed(&home, "live-toggle", permissions, &ui_wasm(true));
    fs::write(folder.join("config.toml"), schema).unwrap();
    let launch = discover(&home);
    assert!(launch.plan.order.is_empty());

    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    let globals = rt.game.ui_tree.globals();
    rt.game
        .ui_tree
        .set_trait(globals, "x", fnv_ui::Value::Num(1.0));
    rt.game.ui_tree.set_trait_str(globals, "string", "original");

    let mut app = script_app(launch, script);
    let world = app.world_mut();

    // Enable the mod in-game and sync live: should start immediately without reloading a save.
    world
        .resource_mut::<Launch>()
        .set_enabled("live-toggle", Some("config, events, ui"))
        .unwrap();
    assert!(
        sync_live_session(world),
        "sync_live_session should apply live when a game is running"
    );
    {
        let script = world.resource::<ScriptState>();
        let rt = script.rt.as_ref().unwrap();
        assert!(
            rt.codemods
                .as_ref()
                .and_then(|s| s.loaded_version("live-toggle"))
                .is_some(),
            "enabled mod must be active immediately after live sync"
        );
        assert_eq!(rt.game.ui_tree.get_float("globals()/x"), Some(3.0));
    }

    // Disable the mod in-game and sync live: old session must shut down cleanly.
    world
        .resource_mut::<Launch>()
        .set_enabled("live-toggle", None)
        .unwrap();
    assert!(sync_live_session(world));
    {
        let script = world.resource::<ScriptState>();
        let rt = script.rt.as_ref().unwrap();
        assert!(
            rt.codemods
                .as_ref()
                .and_then(|s| s.loaded_version("live-toggle"))
                .is_none(),
            "disabled mod must be stopped immediately after live sync"
        );
    }
}

#[test]
fn codemod_ui_xml_uses_the_menu_loader_only_when_enabled() {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    let folder = installed(&home, "hud-test", &["ui"], &[]);
    fs::create_dir(folder.join("ui")).unwrap();
    fs::write(
        folder.join("ui/HUDMainMenu.xml"),
        "<rect name='CodeModMeter'><x>19</x></rect>",
    )
    .unwrap();
    let mut launch = discover(&home);
    let files = || {
        fnv_ui::MemSource::default().with(
            "menus/hud.xml",
            "<menu name='HUDMainMenu'><rect name='Original'/></menu>",
        )
    };
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    let path = "menus/hud.xml";
    fnv_game::ui_loading::load(game, Box::new(files()), [path.into()]);
    let menu = game.ui_tree.menu("HUDMainMenu").unwrap();
    let children = game.ui_tree.tile(menu).children.len();
    assert!(launch.xml().is_empty());
    assert!(game.ui_tree.find_tile("HUDMainMenu/CodeModMeter").is_none());

    launch.set_enabled("hud-test", Some("ui")).unwrap();
    let source = MenuSource::new(files(), launch.xml());
    fnv_game::ui_loading::load(game, Box::new(source), [path.into()]);
    let menu = game.ui_tree.menu("HUDMainMenu").unwrap();
    assert_eq!(game.ui_tree.tile(menu).children.len(), children + 1);
    assert_eq!(
        game.ui_tree.get_float("HUDMainMenu/CodeModMeter/x"),
        Some(19.0)
    );
    assert!(game.ui_tree.has_mod_added_tiles(menu));
}

#[test]
fn codemod_ini_rejects_a_hard_link_without_changing_its_target() {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path().join("home"));
    installed(&home, "link-test", &["ui"], &[]);
    let mut launch = discover(&home);
    let outside = temp.path().join("outside.ini");
    fs::write(&outside, "outside").unwrap();
    fs::hard_link(&outside, home.root.join("codemods.ini")).unwrap();
    assert!(launch.set_enabled("link-test", Some("ui")).is_err());
    assert!(launch.plan.order.is_empty());
    assert_eq!(fs::read_to_string(outside).unwrap(), "outside");
}

#[test]
fn codemod_legacy_opt_in_requires_approval_of_the_current_permissions() {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    installed(&home, "legacy-mod", &["ui"], &[]);
    fs::write(
        home.root.join("NVForever.ini"),
        "[CodeMods]\nlegacy-mod=1\n",
    )
    .unwrap();

    let mut launch = discover(&home);
    assert!(launch.plan.order.is_empty());
    launch.set_enabled("legacy-mod", Some("ui")).unwrap();
    assert_eq!(discover(&home).plan.order, ["legacy-mod"]);

    installed(&home, "legacy-mod", &["config", "ui"], &[]);
    let expanded = discover(&home);
    assert!(expanded.plan.order.is_empty());
    assert!(!expanded.enabled("legacy-mod"));

    // A legacy opt-in must also fail when only the stale approval record remains.
    fs::write(
        home.root.join("codemods.ini"),
        "[CodeModPermissions]\nlegacy-mod=ui\n",
    )
    .unwrap();
    let mut expanded = discover(&home);
    assert!(expanded.plan.order.is_empty());
    expanded
        .set_enabled("legacy-mod", Some("config, ui"))
        .unwrap();
    assert_eq!(discover(&home).plan.order, ["legacy-mod"]);
}

#[test]
fn codemod_unreadable_ini_cannot_restore_a_legacy_opt_in() {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    installed(&home, "legacy-mod", &["ui"], &[]);
    fs::write(
        home.root.join("NVForever.ini"),
        "[CodeMods]\nlegacy-mod=1\n",
    )
    .unwrap();

    let mut launch = discover(&home);
    launch.set_enabled("legacy-mod", Some("ui")).unwrap();
    assert_eq!(discover(&home).plan.order, ["legacy-mod"]);
    let preferences = home.root.join("codemods.ini");
    fs::write(&preferences, [0xff]).unwrap();
    let unreadable = discover(&home);
    assert!(unreadable.home.as_ref().unwrap().read().is_err());
    assert!(unreadable.plan.order.is_empty());
    assert!(!unreadable.enabled("legacy-mod"));

    fs::remove_file(preferences).unwrap();
    assert!(discover(&home).plan.order.is_empty());
}

#[cfg(any(unix, windows))]
#[test]
fn codemod_ui_xml_nested_includes_use_only_anchored_package_members() {
    assert_package_xml_isolated(false);
}

#[cfg(any(unix, windows))]
#[test]
fn codemod_ui_xml_blocks_uio_prefab_rules_at_the_live_loader() {
    assert_package_xml_isolated(true);
}

#[cfg(any(unix, windows))]
fn assert_package_xml_isolated(with_uio: bool) {
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path().join("home"));
    let folder = installed(&home, "hud-test", &["ui"], &[]);
    let ui = folder.join("ui");
    fs::create_dir(&ui).unwrap();
    fs::write(
        ui.join("HUDMainMenu.xml"),
        r"<include src='nvforever-code-mods\hud-test\parts.xml'/>",
    )
    .unwrap();
    fs::write(
        ui.join("parts.xml"),
        r"<include src='leaf.xml'/>
          <include src='linked\meter.xml'/>
          <include src='..\escaped.xml'/>
          <include src='nvforever-code-mods\hud-test\unadmitted.xml'/>",
    )
    .unwrap();
    fs::write(ui.join("leaf.xml"), "<rect name='AnchoredMeter'/>").unwrap();

    let data = temp.path().join("data");
    let prefabs = data.join("menus/prefabs");
    let outside = temp.path().join("outside");
    fs::create_dir_all(prefabs.join("nvforever-code-mods/hud-test")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("meter.xml"), "<rect name='LinkedMeter'/>").unwrap();
    fs::write(
        data.join("menus/escaped.xml"),
        "<rect name='EscapedMeter'/>",
    )
    .unwrap();
    fs::write(
        prefabs.join("nvforever-code-mods/hud-test/unadmitted.xml"),
        "<rect name='UnadmittedMeter'/>",
    )
    .unwrap();
    fs::write(prefabs.join("ordinary.xml"), "<rect name='OrdinaryMeter'/>").unwrap();
    fs::write(
        data.join("menus/hud.xml"),
        "<menu name='HUDMainMenu'><include src='ordinary.xml'/></menu>",
    )
    .unwrap();

    if with_uio {
        fs::create_dir_all(data.join("uio/public")).unwrap();
        fs::write(
            data.join("uio/public/patches.txt"),
            "linked/meter.xml::@prefabs/nvforever-code-mods/hud-test/parts.xml\ntrue\nordinary-patch.xml::@prefabs/ordinary.xml\ntrue\n",
        ).unwrap();
        fs::write(
            prefabs.join("ordinary-patch.xml"),
            "<rect name='OrdinaryPatch'/>",
        )
        .unwrap();
    }

    let linked = prefabs.join("linked");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &linked).unwrap();
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(linked.to_string_lossy().replace('/', r"\"))
            .arg(outside.to_string_lossy().replace('/', r"\"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "mklink: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let vfs = Arc::new(Vfs::open(&data, &[]).unwrap());
    assert!(vfs.read("menus/prefabs/linked/meter.xml").unwrap().is_ok());
    let mut launch = discover(&home);
    launch.set_enabled("hud-test", Some("ui")).unwrap();
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    let source = MenuSource::new(
        fnv_game::ui_loading::UiFiles::new(vfs, &game.world),
        launch.xml(),
    );
    fnv_game::ui_loading::load(game, Box::new(source), ["menus/hud.xml".into()]);
    let tree = &game.ui_tree;
    for name in ["LinkedMeter", "EscapedMeter", "UnadmittedMeter"] {
        assert!(
            tree.find_tile(&format!("HUDMainMenu/{name}")).is_none(),
            "{name} bypassed package admission"
        );
    }
    assert!(tree.find_tile("HUDMainMenu/AnchoredMeter").is_some());
    assert!(tree.find_tile("HUDMainMenu/OrdinaryMeter").is_some());
    if with_uio {
        assert!(tree.find_tile("HUDMainMenu/OrdinaryPatch").is_some());
        let blocked = tree
            .uio
            .decisions
            .iter()
            .find(|d| d.entry.include == r"linked\meter.xml")
            .unwrap();
        assert!(!blocked.enabled);
        assert_eq!(blocked.applied, 0);
        assert_eq!(blocked.reason, "target does not accept prefab injections");
    }
}
