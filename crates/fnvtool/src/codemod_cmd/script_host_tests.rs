use super::*;

#[test]
fn script_host_check_list_and_package() {
    const EXAMPLE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/codemods/hello-script"
    );
    let folder = Path::new(EXAMPLE);
    let checked = run(Cmd::Check {
        folder: folder.into(),
        game_files: false,
        data: None,
        home: None,
    })
    .unwrap();
    assert_eq!(checked["runtime"], "script-host");
    assert_eq!(checked["scripts"], json!(["main.lua"]));
    assert_eq!(
        checked["script_permissions"],
        json!(["events", "save", "script.functions"])
    );
    assert!(checked["exports"]
        .as_array()
        .unwrap()
        .contains(&json!("on-event")));

    let temp = tempfile::tempdir().unwrap();
    let game = super::game_files::tests::made_up_game(temp.path());
    let listed = run(Cmd::List {
        home: HomeArg {
            home: Some(temp.path().into()),
        },
        data_dir: None,
        codemod: Some(folder.into()),
        no_codemods: false,
    })
    .unwrap();
    assert_eq!(listed["runtimes"]["hello-script"], "script-host");
    assert_eq!(listed["load_order"], json!(["hello-script"]));

    let zip = temp.path().join("hello-script.zip");
    run(Cmd::Package {
        folder: folder.into(),
        out: Some(zip.clone()),
        data: Some(game.clone()),
        home: crate::HomeArg { home: None },
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/hello-script/codemod.toml",
            "NVForever/CodeMods/hello-script/main.lua",
        ]
    );
}

#[test]
fn v02_lua_and_wasm_check_list_and_package() {
    let temp = tempfile::tempdir().unwrap();
    let game = super::game_files::tests::made_up_game(temp.path());

    // 0.2 Lua package with a 0.2 capability token and mod_scope usage.
    let lua_dir = temp.path().join("lua-v02");
    std::fs::create_dir_all(&lua_dir).unwrap();
    std::fs::write(
        lua_dir.join("codemod.toml"),
        r#"id = "lua-v02"
name = "Lua 0.2"
version = "0.2.0"
api = "0.2"
runtime = "script-host"
scripts = ["main.lua"]
authors = ["Test"]
license = "MIT"
description = "API 0.2 Lua test package"
permissions = ["save"]
function-prefix = "LuaV02_"
"#,
    )
    .unwrap();
    std::fs::write(
        lua_dir.join("main.lua"),
        "function on_init() mod_scope.clear_layer('storm') end\n",
    )
    .unwrap();

    let checked = run(Cmd::Check {
        folder: lua_dir.clone(),
        game_files: false,
        data: None,
        home: None,
    })
    .unwrap();
    assert_eq!(checked["api"], "0.2");
    assert_eq!(checked["runtime"], "script-host");
    assert_eq!(checked["scripts"], json!(["main.lua"]));
    assert!(checked["imports"]
        .as_array()
        .unwrap()
        .contains(&json!("nvforever:api/mod-scope@0.2.0")));

    let lua_zip = temp.path().join("lua-v02.zip");
    run(Cmd::Package {
        folder: lua_dir.clone(),
        out: Some(lua_zip.clone()),
        data: Some(game.clone()),
        home: crate::HomeArg { home: None },
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(lua_zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/lua-v02/codemod.toml",
            "NVForever/CodeMods/lua-v02/main.lua",
        ]
    );

    // 0.2 Rust Wasm fixture package.
    const FIXTURE_WASM: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fnv-codemod/tests/fixtures/rust-sdk-v02/scope_fixture.wasm"
    );
    let wasm_dir = temp.path().join("wasm-v02");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::copy(FIXTURE_WASM, wasm_dir.join("mod.wasm")).unwrap();
    std::fs::write(
        wasm_dir.join("codemod.toml"),
        r#"id = "wasm-v02"
name = "Wasm 0.2"
version = "0.2.0"
api = "0.2"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "API 0.2 Wasm test package"
permissions = ["script.functions"]
function-prefix = "WasmV02_"
"#,
    )
    .unwrap();

    let checked = run(Cmd::Check {
        folder: wasm_dir.clone(),
        game_files: false,
        data: None,
        home: None,
    })
    .unwrap();
    assert_eq!(checked["api"], "0.2");
    assert_eq!(checked["runtime"], "wasm");
    assert!(checked["imports"]
        .as_array()
        .unwrap()
        .contains(&json!("nvforever:api/mod-scope@0.2.0")));

    let listed = run(Cmd::List {
        home: HomeArg {
            home: Some(temp.path().into()),
        },
        data_dir: None,
        codemod: Some(wasm_dir.clone()),
        no_codemods: false,
    })
    .unwrap();
    assert_eq!(listed["runtimes"]["wasm-v02"], "wasm");
    assert_eq!(listed["load_order"], json!(["wasm-v02"]));

    let wasm_zip = temp.path().join("wasm-v02.zip");
    run(Cmd::Package {
        folder: wasm_dir,
        out: Some(wasm_zip.clone()),
        data: Some(game.clone()),
        home: crate::HomeArg { home: None },
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(wasm_zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/wasm-v02/codemod.toml",
            "NVForever/CodeMods/wasm-v02/mod.wasm",
        ]
    );
}

#[test]
fn luau_runtime_checks_and_packages_cleanly() {
    let temp = tempfile::tempdir().unwrap();
    let game = super::game_files::tests::made_up_game(temp.path());

    for (id, runtime, file, source) in [
        (
            "luau-mod",
            "luau",
            "main.luau",
            "--!strict\nfunction on_init()\n  local _c, _e = mod_scope.clear_layer('storm')\nend\n",
        ),
        (
            "script-host-mod",
            "script-host",
            "main.lua",
            "--!strict\nfunction on_init()\n  local _c, _e = mod_scope.clear_layer('storm')\nend\n",
        ),
    ] {
        let dir = temp.path().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("codemod.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.2.0\"\napi = \"0.2\"\n\
                 runtime = \"{runtime}\"\nscripts = [\"{file}\"]\nauthors = [\"Test\"]\n\
                 license = \"MIT\"\ndescription = \"Script runtime test\"\n\
                 function-prefix = \"Test_\"\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join(file), source).unwrap();

        let checked = run(Cmd::Check {
            folder: dir.clone(),
            game_files: false,
            data: None,
            home: None,
        })
        .unwrap();
        assert_eq!(checked["runtime"], runtime);
        assert_eq!(checked["scripts"], json!([file]));

        let zip_path = temp.path().join(format!("{id}.zip"));
        run(Cmd::Package {
            folder: dir,
            out: Some(zip_path.clone()),
            data: Some(game.clone()),
            home: crate::HomeArg { home: None },
        })
        .unwrap();
        let archive = zip::ZipArchive::new(std::fs::File::open(zip_path).unwrap()).unwrap();
        assert_eq!(
            archive
                .file_names()
                .map(|s| s.unwrap().into_owned())
                .collect::<Vec<_>>(),
            [
                format!("NVForever/CodeMods/{id}/codemod.toml"),
                format!("NVForever/CodeMods/{id}/{file}"),
            ]
        );
    }

    // Scaffolded Luau project declares `script-permissions` and passes `check`.
    let scaffolded = scaffold_in(temp.path(), "scaffold-luau", ScaffoldRuntime::Luau, None).unwrap();
    assert_eq!(scaffolded["api"], "0.3.1");
    let scaffold_checked = run(Cmd::Check {
        folder: temp.path().join("scaffold-luau"),
        game_files: false,
        data: None,
        home: None,
    })
    .unwrap();
    assert_eq!(scaffold_checked["api"], "0.3.1");
    assert_eq!(scaffold_checked["runtime"], "luau");
    assert_eq!(
        scaffold_checked["script_permissions"],
        json!(["events", "script.functions"])
    );

    // Ungranted declared `script-permissions` fails `fnvtool codemod check`.
    let ungranted_dir = temp.path().join("ungranted-luau");
    std::fs::create_dir_all(&ungranted_dir).unwrap();
    std::fs::write(
        ungranted_dir.join("codemod.toml"),
        "id = \"ungranted-luau\"\nname = \"Ungranted\"\nversion = \"0.1.0\"\napi = \"0.1\"\n\
         runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"Test\"]\n\
         license = \"MIT\"\ndescription = \"d\"\npermissions = []\n\
         script-permissions = [\"save\"]\nfunction-prefix = \"Ungranted_\"\n",
    )
    .unwrap();
    std::fs::write(ungranted_dir.join("main.luau"), "function on_init() end\n").unwrap();
    let err = run(Cmd::Check {
        folder: ungranted_dir,
        game_files: false,
        data: None,
        home: None,
    })
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("script declaration requires permission save"),
        "{err:#}"
    );
}

#[test]
fn scaffold_defaults_to_latest_supported_api_and_honors_explicit_api() {
    use clap::Parser;

    let temp = tempfile::tempdir().unwrap();

    // Default --api (omitted) uses latest supported API (0.3.1) for both runtimes.
    let wasm_default =
        scaffold_in(temp.path(), "wasm-default", ScaffoldRuntime::Wasm, None).unwrap();
    assert_eq!(wasm_default["api"], "0.3.1");
    let wasm_manifest = Manifest::read(&temp.path().join("wasm-default")).unwrap();
    assert_eq!(wasm_manifest.api, "0.3.1");
    assert_eq!(wasm_manifest.runtime, fnv_codemod::Runtime::Wasm);
    let wasm_cargo = std::fs::read_to_string(temp.path().join("wasm-default/Cargo.toml")).unwrap();
    assert!(wasm_cargo.contains("features = [\"v03\"]"), "{wasm_cargo}");
    let wasm_lib = std::fs::read_to_string(temp.path().join("wasm-default/src/lib.rs")).unwrap();
    assert!(wasm_lib.contains("export_codemod_v03!(MyMod);"), "{wasm_lib}");
    assert!(temp.path().join("wasm-default/sdk/src/v03.rs").is_file());
    assert!(temp
        .path()
        .join("wasm-default/sdk/wit-v03/world.wit")
        .is_file());
    assert!(temp
        .path()
        .join("wasm-default/sdk/wit-v03/deps/api-0.2.0/world.wit")
        .is_file());

    let luau_default =
        scaffold_in(temp.path(), "luau-default", ScaffoldRuntime::Luau, None).unwrap();
    assert_eq!(luau_default["api"], "0.3.1");
    let luau_manifest = Manifest::read(&temp.path().join("luau-default")).unwrap();
    assert_eq!(luau_manifest.api, "0.3.1");
    assert_eq!(luau_manifest.runtime, fnv_codemod::Runtime::Luau);

    // Explicit --api across every version `codemod new` scaffolds, for both Wasm and Luau.
    assert_eq!(ScaffoldRuntime::Wasm.supported_apis(), ScaffoldRuntime::Luau.supported_apis());
    let apis: Vec<&str> = ScaffoldRuntime::Wasm.supported_apis().iter().map(|v| v.as_str()).collect();
    // API 0.4 (the motion tier) is in the manifest's versions but not scaffolded: refused.
    assert!(fnv_codemod::API_VERSIONS.contains(&"0.4") && !apis.contains(&"0.4"));
    assert!(scaffold_in(temp.path(), "wasm-0-4", ScaffoldRuntime::Wasm, Some("0.4")).is_err());
    for api in &apis {
        let wasm_id = format!("wasm-{}", api.replace('.', "-"));
        let wasm_out =
            scaffold_in(temp.path(), &wasm_id, ScaffoldRuntime::Wasm, Some(api)).unwrap();
        assert_eq!(wasm_out["api"], *api);
        let parsed = Manifest::read(&temp.path().join(&wasm_id)).unwrap();
        assert_eq!(parsed.api, *api);
        let cargo = std::fs::read_to_string(temp.path().join(&wasm_id).join("Cargo.toml")).unwrap();
        let lib = std::fs::read_to_string(temp.path().join(&wasm_id).join("src/lib.rs")).unwrap();
        match *api {
            "0.1" => {
                assert!(!cargo.contains("features = ["), "{cargo}");
                assert!(lib.contains("impl CodeMod for MyMod"), "{lib}");
                assert!(lib.contains("export_codemod!(MyMod);"), "{lib}");
            }
            "0.2" => {
                assert!(cargo.contains("features = [\"v02\"]"), "{cargo}");
                assert!(lib.contains("impl CodeModV02 for MyMod"), "{lib}");
                assert!(lib.contains("export_codemod_v02!(MyMod);"), "{lib}");
            }
            "0.3" | "0.3.1" => {
                assert!(cargo.contains("features = [\"v03\"]"), "{cargo}");
                assert!(lib.contains("impl CodeModV03 for MyMod"), "{lib}");
                assert!(lib.contains("export_codemod_v03!(MyMod);"), "{lib}");
            }
            other => panic!("unexpected API version {other}"),
        }

        let luau_id = format!("luau-{}", api.replace('.', "-"));
        let luau_out =
            scaffold_in(temp.path(), &luau_id, ScaffoldRuntime::Luau, Some(api)).unwrap();
        assert_eq!(luau_out["api"], *api);
        let luau_dir = temp.path().join(&luau_id);
        let parsed = Manifest::read(&luau_dir).unwrap();
        assert_eq!(parsed.api, *api);
        let checked = run(Cmd::Check {
            folder: luau_dir,
            game_files: false,
            data: None,
            home: None,
        })
        .unwrap();
        assert_eq!(checked["api"], *api);
        assert_eq!(checked["runtime"], "luau");
    }

    // CLI flag parsing wires --api into Cmd::New.
    let cli = crate::Cli::try_parse_from([
        "fnvtool",
        "codemod",
        "new",
        "cli-api-mod",
        "--runtime",
        "luau",
        "--api",
        "0.2",
    ])
    .unwrap();
    let crate::Cmd::Codemod(Cmd::New { id, runtime, api }) = cli.cmd else {
        panic!("expected codemod new command");
    };
    assert_eq!(id, "cli-api-mod");
    assert!(matches!(runtime, ScaffoldRuntime::Luau));
    assert_eq!(api.as_deref(), Some("0.2"));
}

#[test]
fn scaffold_rejects_invalid_api_without_creating_directory() {
    let temp = tempfile::tempdir().unwrap();

    for (runtime, bad_api, expected_hint) in [
        (ScaffoldRuntime::Wasm, "9.9", "0.1, 0.2, 0.3, 0.3.1"),
        (ScaffoldRuntime::Luau, "9.9", "0.1, 0.2, 0.3, 0.3.1"),
        (ScaffoldRuntime::Wasm, "2", "use 0.2"),
        (ScaffoldRuntime::Luau, "3", "use 0.3"),
        (ScaffoldRuntime::Wasm, "v0.2", "use 0.2"),
        (ScaffoldRuntime::Luau, "", "0.1, 0.2, 0.3, 0.3.1"),
    ] {
        let dir = temp.path().join("bad-mod");
        let err = scaffold_in(temp.path(), "bad-mod", runtime, Some(bad_api)).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(expected_hint),
            "bad_api={bad_api:?}: {msg}"
        );
        assert!(
            !dir.exists(),
            "failed scaffold for {bad_api:?} must not create {}",
            dir.display()
        );
    }
}
