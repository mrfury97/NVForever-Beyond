use super::{codemod_devtools::CodemodDevToolsConfig, install_code_mods, restart_args, Args, GameData};
use bevy::prelude::App;
use clap::Parser;
use std::sync::Arc;

#[test]
fn no_codemods_wins_over_a_dev_folder_before_discovery() {
    let args = Args::try_parse_from([
        "nvforever",
        "--play",
        "--codemod",
        "missing-test-folder",
        "--no-codemods",
    ])
    .unwrap();
    let mut app = App::new();
    // The early opt-out must not read the dev folder or touch a VFS resource.
    install_code_mods(&mut app, &args, &CodemodDevToolsConfig::default(), || {
        panic!("the opt-out must not open the home")
    });
    assert!(!app
        .world()
        .contains_resource::<nvf_play::codemods::Launch>());
}

#[test]
fn a_dev_package_is_discovered_and_the_arguments_survive_load_handoff() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("codemod.toml"),
        include_str!("../../../examples/codemods/hello/codemod.toml"),
    )
    .unwrap();
    let argv = [
        "--play",
        "--codemod",
        folder.path().to_str().unwrap(),
        "--cell",
        "Goodsprings",
    ];
    let args = Args::try_parse_from(std::iter::once("nvforever").chain(argv)).unwrap();
    let mut app = App::new();
    app.insert_resource(GameData::new(
        Arc::new(fnv_vfs::Vfs::open(folder.path(), &[]).unwrap()),
        Arc::default(),
    ));
    install_code_mods(&mut app, &args, &CodemodDevToolsConfig::default(), || {
        Some(fnv_install::EngineHome::new(folder.path()))
    });
    assert!(app
        .world()
        .contains_resource::<nvf_play::codemods::Launch>());
    let forwarded = restart_args(&argv.map(String::from));
    assert_eq!(forwarded, argv[..3]);
}

/// #8186: developer mode is decided from the arguments before the code mods are installed,
/// so a start with no mod leaves a `Launch` (and the visual adapter) that a refresh fills.
#[test]
fn developer_mode_with_no_mod_at_start_gives_a_launch_a_refresh_fills() {
    for developer in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(temp.path());
        std::fs::create_dir_all(temp.path()).unwrap();
        let args = Args::try_parse_from(["nvforever", "--play"]).unwrap();
        let config = CodemodDevToolsConfig { dev_mode: developer, ..Default::default() };
        let mut app = App::new();
        app.insert_resource(GameData::new(
            Arc::new(fnv_vfs::Vfs::open(temp.path(), &[]).unwrap()),
            Arc::default(),
        ));
        // The order of `run_with_args`: the code mods, then the dev tools.
        install_code_mods(&mut app, &args, &config, || Some(home.clone()));
        super::register_codemod_devtools(&mut app, config);
        assert_eq!(app.world().contains_resource::<nvf_play::codemods::Launch>(), developer);
        assert_eq!(app.world().contains_resource::<super::codemod_visual::VisualRuntime>(), developer);
        if !developer {
            continue;
        }
        let folder = temp.path().join("codemods/alpha");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("codemod.toml"),
            "id='alpha'\nname='alpha'\nversion='0.1.0'\napi='0.1'\ncomponent='mod.wasm'\nauthors=['a']\nlicense='MIT'\ndescription='d'\npermissions=[]\nfunction-prefix='A_'\n",
        )
        .unwrap();
        std::fs::write(folder.join("mod.wasm"), wat::parse_str("(component)").unwrap()).unwrap();
        std::fs::write(
            temp.path().join("codemods.ini"),
            "[CodeMods]\nalpha=1\n[CodeModPermissions]\nalpha=\n",
        )
        .unwrap();
        let mut launch = app.world_mut().resource_mut::<nvf_play::codemods::Launch>();
        nvf_play::codemods::refresh_mods(&mut launch, None, None)
            .expect("developer mode")
            .unwrap();
        assert_eq!(launch.load_order(), ["alpha"]);
    }
}
