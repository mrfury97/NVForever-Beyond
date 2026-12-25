use super::*;
use serde_json::{json, Value};
use std::{cmp::Ordering, ffi::OsString};

fn repo() -> Repo {
    Repo::try_from("Community/CodeMods".to_string()).unwrap()
}

fn valid_index() -> Value {
    json!({
        "schema_version": 1,
        "source_id": "community",
        "name": "Community",
        "repo": "Community/CodeMods",
        "homepage": "https://github.com/Community/CodeMods",
        "generated_at": "2026-02-28T10:29:00Z",
        "mods": [{
            "id": "test-mod", "name": "A test mod", "version": "1.0.0", "api": "0.1",
            "component": "mod.wasm", "function-prefix": "Test_",
            "description": "A fixture", "authors": ["Author"], "license": "MIT",
            "permissions": ["config", "visual.nif-data"], "tier": "visual",
            "requires": [{"id": "another-mod", "version": ">=1.0, <2"}], "after": [],
            "plugins": ["Example.esp"], "limits": {"memory-mb": 32},
            "tag": "v1.0.0", "download_url": "https://github.com/Community/CodeMods/releases/download/v1.0.0/mod.zip",
            "sha256": "0".repeat(64), "size_bytes": 15, "changelog": "Initial release"
        }]
    })
}

#[test]
fn parse_repository_and_explicit_handoff_arguments() {
    for valid in [
        "Community/CodeMods",
        " nvforever://add-source?github=Community%2FCodeMods ",
        "https://mods.example.org/add-source?github=Community/CodeMods",
    ] {
        assert_eq!(add_source(valid).unwrap(), repo());
    }
    for invalid in [
        "Community/../CodeMods",
        "Community/.",
        "Community/..",
        "Community/Foo.git",
        "Community\\CodeMods",
        "Communíty/CodeMods",
        "Community/CodeMods?extra=1",
        "Community/CodeMods\n--other",
        "nvforever://add-source?github=Community/CodeMods&force=true",
        "nvforever://add-source?GITHUB=Community/CodeMods",
        "nvforever://add-source/?github=Community/CodeMods",
        "nvforever://add-source?github=Community%252fCodeMods",
        "nvforever://add-source?github=Community/CodeMods#fragment",
        "https://u@mods.example.org/add-source?github=Community/CodeMods",
        "https://mods.example.org/../add-source?github=Community/CodeMods",
        "https://mods.example.org/add-source?github=Community/CodeMods%00",
        "http://mods.example.org/add-source?github=Community/CodeMods",
        "file:///add-source?github=Community/CodeMods",
    ] {
        assert!(add_source(invalid).is_err(), "accepted {invalid:?}");
    }
    let cli = |args: &[&str]| cli_source(args.iter().map(OsString::from));
    assert_eq!(
        cli(&["--add-source", "Community/CodeMods"]),
        Some(Ok(repo().0))
    );
    assert!(cli(&["--add-source"]).unwrap().is_err());
    assert!(cli(&[
        "--add-source",
        "Community/CodeMods",
        "--add-source",
        "Other/Foo"
    ])
    .unwrap()
    .is_err());
    assert_eq!(cli(&["--updated"]), None);
}

#[test]
fn index_binding_and_tagged_asset_urls_reject_substitutions() {
    let source = repo();
    let parse = |value: &Value| Catalog::parse(&serde_json::to_vec(value).unwrap(), &source);
    parse(&valid_index()).unwrap();

    for (field, value) in [
        ("id", json!("bad_id")),
        ("tag", json!("../v1")),
        ("api", json!("nvforever:api@0.1.0")),
        ("version", json!("v1")),
        ("permissions", json!(["World Write"])),
        ("permissions", json!(["game..read"])),
        ("api", json!("0.3.1.2")),
        ("sha256", json!("0".repeat(63))),
        ("size_bytes", json!(MAX_DOWNLOAD + 1)),
        (
            "download_url",
            json!("http://github.com/Community/CodeMods/releases/download/v1.0.0/mod.zip"),
        ),
        (
            "download_url",
            json!(
                "https://github.com@evil.test/Community/CodeMods/releases/download/v1.0.0/mod.zip"
            ),
        ),
        (
            "download_url",
            json!("https://github.com/X/CodeMods/releases/download/v1.0.0/mod.zip"),
        ),
        (
            "download_url",
            json!("https://github.com/Community/CodeMods/releases/download/v1.0.0/%2e%2e.zip"),
        ),
        (
            "download_url",
            json!("https://github.com/Community/CodeMods/releases/download/v1.0.0/mod.zip?x=.zip"),
        ),
    ] {
        let mut index = valid_index();
        index["mods"][0][field] = value;
        assert!(
            parse(&index).is_err(),
            "accepted {field}: {}",
            index["mods"][0][field]
        );
    }

    let mut index = valid_index();
    index["generated_at"] = json!("2026-02-29T10:29:00Z");
    assert!(parse(&index).is_err());
    index["generated_at"] = json!("2028-02-29T10:29:00Z");
    index["repo"] = json!("other/source");
    assert!(parse(&index).is_err());
    index["repo"] = json!("community/codemods");
    index["mods"][0]["api"] = json!("0.99");
    let catalog = parse(&index).unwrap();
    assert!(!catalog.mods[0].current.compatible());
    let mut old = index["mods"][0].clone();
    old.as_object_mut().unwrap().remove("id");
    index["mods"][0]["previous_versions"] = json!([old]);
    assert!(parse(&index).is_err());
}

#[test]
fn an_entry_with_something_new_is_set_aside_and_the_rest_still_works() {
    let source = repo();
    let parse = |value: &Value| Catalog::parse(&serde_json::to_vec(value).unwrap(), &source);
    let base = valid_index()["mods"][0].clone();
    let release = |id: &str| {
        let mut entry = base.clone();
        entry["id"] = json!(id);
        entry["download_url"] = json!(source.asset("v1.0.0", &format!("{id}.zip")));
        entry
    };
    let mut index = valid_index();
    let mut new_field = release("new-field");
    new_field["novel"] = json!(true);
    let mut new_in_requires = release("new-requires");
    new_in_requires["requires"][0]["optional"] = json!(true);
    let mut new_in_limits = release("new-limits");
    new_in_limits["limits"]["gpu-mb"] = json!(8);
    let mut new_in_old = release("new-old");
    let mut old = release("new-old");
    old.as_object_mut().unwrap().remove("id");
    old["version"] = json!("0.9.0");
    old["tag"] = json!("v0.9.0");
    old["download_url"] = json!(source.asset("v0.9.0", "new-old.zip"));
    old["something"] = json!(1);
    new_in_old["previous_versions"] = json!([old]);
    // A script entry (no component, a runtime and scripts) is known now, so it reads fine.
    let mut script_entry = release("script-entry");
    script_entry.as_object_mut().unwrap().remove("component");
    script_entry["runtime"] = json!("luau");
    script_entry["scripts"] = json!(["main.luau"]);
    index["mods"] = json!([
        release("fine-mod"),
        new_field,
        new_in_requires,
        new_in_limits,
        new_in_old,
        script_entry
    ]);
    let catalog = parse(&index).unwrap();
    assert_eq!(
        catalog.mods.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["fine-mod", "new-old", "script-entry"]
    );
    assert_eq!(
        catalog.unreadable,
        ["new-field", "new-requires", "new-limits"]
    );
    // An older release with something new is just dropped from the rollback list (#8185).
    let kept = catalog.mods.iter().find(|e| e.id == "new-old");
    assert!(kept.is_some_and(|e| e.previous_versions.is_empty() && e.newer.is_empty()));

    // What is wrong rather than new still rejects the source, and so do IDs that can't be trusted.
    for (what, mutate) in [
        ("bad hash", (|e: &mut Value| e["sha256"] = json!("zz")) as fn(&mut Value)),
        ("missing field", |e| {
            e.as_object_mut().unwrap().remove("changelog");
        }),
        ("foreign url", |e| e["download_url"] = json!("https://evil.test/x.zip")),
        ("bad id", |e| e["id"] = json!("Bad_Id")),
        ("no id", |e| {
            e.as_object_mut().unwrap().remove("id");
        }),
    ] {
        let mut index = valid_index();
        mutate(&mut index["mods"][0]);
        assert!(parse(&index).is_err(), "{what}");
    }
    // The newer entry can't be hidden by sharing an ID with a readable one.
    let mut dup = valid_index();
    let mut twin = release("test-mod");
    twin["novel"] = json!(true);
    dup["mods"] = json!([release("test-mod"), twin]);
    assert!(parse(&dup).is_err());
    // A new field at the top of the index still rejects it: that is a new index version.
    let mut top = valid_index();
    top["novelty"] = json!(1);
    assert!(parse(&top).is_err());
}

#[test]
fn script_entries_parse_and_bad_kinds_reject_the_source() {
    let source = repo();
    let parse = |value: &Value| Catalog::parse(&serde_json::to_vec(value).unwrap(), &source);
    let script_entry = |id: &str| {
        let mut entry = valid_index()["mods"][0].clone();
        entry["id"] = json!(id);
        entry.as_object_mut().unwrap().remove("component");
        entry["runtime"] = json!("luau");
        entry["scripts"] = json!(["main.luau", "lib/util.lua"]);
        entry["script-permissions"] = json!(["config"]);
        entry["download_url"] = json!(source.asset("v1.0.0", &format!("{id}.zip")));
        entry
    };
    let mut index = valid_index();
    index["mods"] = json!([script_entry("script-mod")]);
    let catalog = parse(&index).unwrap();
    assert!(catalog.mods[0].current.compatible());
    assert_eq!(catalog.mods[0].current.info.scripts, ["main.luau", "lib/util.lua"]);
    assert_eq!(
        catalog.mods[0].current.info.script_permissions.iter().collect::<Vec<_>>(),
        ["config"]
    );

    // Wrong rather than new: each of these rejects the source, as a bad hash does.
    type Mutate = Box<dyn Fn(&mut Value)>;
    let bad: Vec<(&str, Mutate)> = vec![
        ("both kinds", Box::new(|e: &mut Value| {
            e["component"] = json!("mod.wasm");
        })),
        ("neither kind", Box::new(|e: &mut Value| {
            e.as_object_mut().unwrap().remove("runtime");
            e.as_object_mut().unwrap().remove("scripts");
        })),
        ("js runtime", Box::new(|e: &mut Value| e["runtime"] = json!("js"))),
        ("duplicate scripts", Box::new(|e: &mut Value| {
            e["scripts"] = json!(["Main.luau", "main.LUAU"]);
        })),
        ("escaping script", Box::new(|e: &mut Value| {
            e["scripts"] = json!(["../main.luau"]);
        })),
        ("target script", Box::new(|e: &mut Value| {
            e["scripts"] = json!(["target/main.luau"]);
        })),
        ("not luau", Box::new(|e: &mut Value| e["scripts"] = json!(["main.txt"]))),
        ("script-permissions not a subset", Box::new(|e: &mut Value| {
            e["script-permissions"] = json!(["events"]);
        })),
        ("no scripts", Box::new(|e: &mut Value| e["scripts"] = json!([]))),
        ("33 scripts", Box::new(|e: &mut Value| {
            e["scripts"] = json!((0..33).map(|i| format!("s{i}.lua")).collect::<Vec<_>>());
        })),
        ("compiled with scripts", Box::new(|e: &mut Value| {
            e.as_object_mut().unwrap().remove("runtime");
            e.as_object_mut().unwrap().remove("script-permissions");
            e["component"] = json!("mod.wasm");
        })),
        ("compiled with script-permissions", Box::new(|e: &mut Value| {
            e.as_object_mut().unwrap().remove("runtime");
            e.as_object_mut().unwrap().remove("scripts");
            e["component"] = json!("mod.wasm");
        })),
    ];
    for (what, mutate) in bad {
        let mut index = valid_index();
        let mut entry = script_entry("script-mod");
        mutate(&mut entry);
        index["mods"] = json!([entry]);
        assert!(parse(&index).is_err(), "{what}");
    }

    for path in [
        ".lua", "lib/.luau", "lib\\a.lua", "c:a.lua", ".git/a.lua", ".GIT/a.lua", "lib /a.lua",
        "lib./a.lua", "lib//a.lua", "./a.lua", "/a.lua", "a\u{1}.lua", "a<.lua", "a>.lua",
        "a\".lua", "a|.lua", "a?.lua", "a*.lua",
    ] {
        let mut index = valid_index();
        let mut entry = script_entry("script-mod");
        entry["scripts"] = json!([path]);
        index["mods"] = json!([entry]);
        assert!(parse(&index).is_err(), "{path:?}");
    }

    let mut index = valid_index();
    let mut entry = script_entry("script-mod");
    entry["runtime"] = json!("script-host");
    entry["scripts"] = json!((0..32).map(|i| format!("s{i}.lua")).collect::<Vec<_>>());
    index["mods"] = json!([entry]);
    assert!(parse(&index).unwrap().mods[0].current.compatible());

    // Each unknown permission is named once, in `permissions` and `script-permissions` alike.
    let mut index = valid_index();
    let mut entry = script_entry("script-mod");
    entry["permissions"] = json!(["config", "time.travel", "warp.drive"]);
    entry["script-permissions"] = json!(["time.travel", "warp.drive"]);
    index["mods"] = json!([entry]);
    assert_eq!(
        parse(&index).unwrap().mods[0]
            .current
            .unknown_permissions()
            .collect::<Vec<_>>(),
        ["time.travel", "warp.drive"]
    );

    // The game clamps the limits, so a catalog entry outside its range still reads.
    for (field, value) in [("memory-mb", 0), ("memory-mb", 4096), ("motion-workers", 9)] {
        let mut index = valid_index();
        index["mods"][0]["limits"][field] = json!(value);
        assert!(parse(&index).is_ok(), "{field} = {value}");
    }

    // An unsupported script release leaves the compiled release installable.
    for runtime in ["luau", "script-host"] {
        for (api, runs) in [("0.1", true), ("0.3.1", true), ("0.4", true), ("0.99", false)] {
            let mut index = valid_index();
            let mut entry = script_entry("script-mod");
            entry["runtime"] = json!(runtime);
            entry["api"] = json!(api);
            if api == "0.4" {
                let mut motion = index.clone();
                let mut script = entry.clone();
                script["permissions"] = json!(["config", "anim.pose"]);
                motion["mods"].as_array_mut().unwrap().push(script);
                assert!(!parse(&motion).unwrap().mods[1].current.compatible());
            }
            index["mods"][0]["api"] = json!("0.4");
            index["mods"].as_array_mut().unwrap().push(entry);
            let catalog = parse(&index).unwrap();
            assert!(catalog.mods[0].current.compatible(), "{runtime} {api}");
            let reason = catalog.mods[1].current.unsupported();
            assert_eq!(reason.is_none(), runs, "{runtime} {api}");
            assert!(reason.is_none_or(|r| r.contains(&format!("API {api}"))), "{runtime} {api}");
        }
    }
}

#[test]
fn newer_apis_and_permissions_stop_only_their_own_mod() {
    let mut index = valid_index();
    let base = index["mods"][0].clone();
    let mut mods = Vec::new();
    for (i, api) in APIS.iter().enumerate() {
        let mut entry = base.clone();
        entry["id"] = json!(format!("known-{i}"));
        entry["api"] = json!(api);
        entry["permissions"] = json!(["audio.play", "game.read"]);
        mods.push(entry);
    }
    for (id, field, value) in [
        ("newer-api", "api", json!("0.99")),
        ("newer-permission", "permissions", json!(["game.read", "time.travel"])),
    ] {
        let mut entry = base.clone();
        entry["id"] = json!(id);
        entry[field] = value;
        mods.push(entry);
    }
    for entry in &mut mods {
        let file = format!("{}.zip", entry["id"].as_str().unwrap());
        entry["download_url"] = json!(repo().asset("v1.0.0", &file));
    }
    index["mods"] = json!(mods);
    let catalog = Catalog::parse(&serde_json::to_vec(&index).unwrap(), &repo()).unwrap();
    for entry in &catalog.mods {
        let reason = entry.current.unsupported();
        match entry.id.as_str() {
            "newer-api" => assert!(reason.unwrap().contains("API 0.99")),
            "newer-permission" => {
                assert!(reason.unwrap().contains("time.travel"));
                assert_eq!(
                    entry.current.unknown_permissions().collect::<Vec<_>>(),
                    ["time.travel"]
                );
            }
            id => assert_eq!(reason, None, "{id}"),
        }
    }
}

/// What is "something new" in an entry is what the schema lacks, so the lists must be its fields.
#[test]
fn the_launcher_knows_every_field_of_the_schema() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../schemas/codemod/codemods-index.schema.json"
    ))
    .unwrap();
    let keys = |value: &Value| -> BTreeSet<String> {
        value["properties"].as_object().unwrap().keys().cloned().collect()
    };
    let known = |fields: &[&str]| -> BTreeSet<String> {
        fields.iter().map(|f| f.to_string()).collect()
    };
    let release = &schema["$defs"]["release"];
    assert_eq!(keys(release), known(RELEASE_FIELDS));
    assert_eq!(keys(&schema["$defs"]["entry"]), known(ENTRY_FIELDS));
    assert_eq!(keys(&release["properties"]["limits"]), known(LIMIT_FIELDS));
    assert_eq!(
        keys(&release["properties"]["requires"]["items"]),
        known(REQUIREMENT_FIELDS)
    );
}

/// fnv-codemod's `the_catalog_schema_lists_what_the_game_takes` holds the schema to the game.
#[test]
fn the_launcher_knows_every_api_and_permission_of_the_schema() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../schemas/codemod/codemods-index.schema.json"
    ))
    .unwrap();
    let fields = &schema["$defs"]["release"]["properties"];
    assert_eq!(fields["api"]["enum"], json!(APIS));
    let script_rule = schema["$defs"]["release"]["allOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["if"]["required"][0] == "scripts")
        .unwrap();
    assert_eq!(script_rule["then"]["properties"]["api"]["enum"], json!(SCRIPT_APIS));
    let listed: BTreeSet<_> = fields["permissions"]["items"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(listed, PERMISSIONS.iter().map(|(token, _)| *token).collect());
    assert_eq!(
        fields["script-permissions"]["items"]["enum"],
        fields["permissions"]["items"]["enum"]
    );
}

#[test]
fn redirects_only_follow_the_same_asset_to_githubs_terminal_cdn() {
    let repo = repo();
    let file = INDEX;
    let latest = format!("{}/releases/latest/download/{file}", repo.url());
    let tagged_path = format!("/community/codemods/releases/download/v1/{file}");
    let tagged = redirect(&repo, &latest, &tagged_path, file).unwrap();
    let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/123/456?signature=abc";
    assert_eq!(redirect(&repo, &tagged, cdn, file).unwrap(), cdn);
    for wrong in [
        "https://evil.test/download", "//evil.test/download",
        "https://github.com/Other/CodeMods/releases/download/v1/codemods-index.json",
        "https://github.com/Community/CodeMods/releases/download/v1/swap.zip",
        "https://github.com/Community/CodeMods/releases/download/%2e%2e/codemods-index.json",
        "http://release-assets.githubusercontent.com/github-production-release-asset/123/456?signature=abc",
        "https://release-assets.githubusercontent.com:443/github-production-release-asset/123/456?signature=abc",
        "https://release-assets.githubusercontent.com.evil.test/github-production-release-asset/123/456?signature=abc",
        "https://release-assets.githubusercontent.com@evil.test/github-production-release-asset/123/456?signature=abc",
    ] {
        assert!(redirect(&repo, &latest, wrong, file).is_err(), "accepted {wrong}");
    }
    assert!(redirect(&repo, cdn, cdn, file).is_err());
    assert!(redirect(
        &repo,
        &tagged,
        &format!("https://github.com{tagged_path}"),
        file
    )
    .is_err());
}

#[test]
fn checksum_lists_refuse_duplicates_unsafe_names_and_malformed_hashes() {
    let hash = "a".repeat(64);
    let valid = format!("{hash}  test.zip\r\n{hash} *other.zip\r\n");
    assert_eq!(
        parse_sums(valid.as_bytes()).unwrap().get("test.zip"),
        Some(&hash.as_str())
    );
    for invalid in [
        format!("{hash}  ../test.zip\n"),
        format!("{hash}  test.zip\n{hash} *test.zip\n"),
        format!("{hash} test.zip\n"),
        format!("{}  test.zip\n", "g".repeat(64)),
        format!("{hash}  test.zip?token=abc\n"),
    ] {
        assert!(parse_sums(invalid.as_bytes()).is_err());
    }
}

#[test]
fn semver_order_and_m1_dependency_syntax() {
    let permits = |requirement, candidate| {
        version::Requirement::parse(requirement)
            .unwrap()
            .matches(version::Version::parse(candidate).unwrap())
    };
    assert_eq!(
        version::compare("1.0.0-alpha.7", "1.0.0-alpha.11"),
        Some(Ordering::Less)
    );
    assert_eq!(
        version::compare("1.0.0-rc.1", "1.0.0+build.1"),
        Some(Ordering::Less)
    );
    assert_eq!(
        version::compare("1.0.0+abc", "1.0.0+def"),
        Some(Ordering::Equal)
    );
    assert!(permits(">=1.1, <2", "1.7.0"));
    assert!(permits("^0.2.0", "0.2.3"));
    assert!(permits("~1.2", "1.2.9"));
    assert!(permits("1.2.*", "1.2.9"));
    assert!(permits("1.*.*", "1.2.9"));
    assert!(permits(">=1.2.0-alpha.1, <2", "1.2.0-alpha.2"));
    assert!(!permits(">1.2", "1.2.3"));
    assert!(!permits("^0.2.0", "0.3.0"));
    assert!(!permits("^0.0", "0.1.0"));
    assert!(!permits("1.2.*", "1.2.9-alpha"));
    assert!(!permits("*", "1.2.9-alpha"));
    assert!(!permits(">=1.0, =1.0.0-alpha", "1.0.0-alpha"));
    assert!(!permits("~1.0, =1.0.0-alpha", "1.0.0-alpha"));
    assert!(version::Requirement::parse("1.*.3").is_none());
    assert!(version::Requirement::parse("1.0 || 2.0").is_none());
    assert!(version::Version::parse("1.00.9").is_none());
}

#[test]
fn official_source_uses_canonical_case_and_matches_case_insensitively() {
    assert_eq!(OFFICIAL, "LootJunkieAzza/NVForever-Codemods");
    let canonical = Repo::try_from("LootJunkieAzza/NVForever-Codemods".to_string()).unwrap();
    let lower = Repo::try_from("lootjunkieazza/nvforever-codemods".to_string()).unwrap();
    let other = Repo::try_from("Community/NVForever-Codemods".to_string()).unwrap();
    assert!(canonical.verified());
    assert!(lower.verified());
    assert!(!other.verified());
}

/// The words for a version rule (#8692), each checked against what the rule allows: as
/// fnv-codemod reads it (`semver::VersionReq`) and as this launcher's own matcher does.
#[test]
fn version_rules_in_plain_words() {
    const SAMPLES: &[&str] = &[
        "0.0.1", "0.0.3", "0.0.4", "0.1.0", "0.1.9", "0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9",
        "0.3.0", "0.9.0", "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9", "2.0.0",
        "3.1.4",
    ];
    // (rule, words, the samples it allows)
    let cases: &[(&str, Option<&str>, &[&str])] = &[
        // ^0.2 and 0.2: one 0.n line.
        ("^0.2", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("0.2", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("^0.2.0", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        // ^0.2.3 and 0.2.3: a release and the later ones in its line.
        ("^0.2.3", Some("0.2.3 or a later 0.2 release"), &["0.2.3", "0.2.9"]),
        ("0.2.3", Some("0.2.3 or a later 0.2 release"), &["0.2.3", "0.2.9"]),
        // ^0.0.3: one release.
        ("^0.0.3", Some("exactly 0.0.3"), &["0.0.3"]),
        ("0.0.3", Some("exactly 0.0.3"), &["0.0.3"]),
        ("^0.0", Some("any 0.0 release"), &["0.0.1", "0.0.3", "0.0.4"]),
        // ^0 and 0: every 0.x release.
        ("^0", Some("any 0.x release"), &[
            "0.0.1", "0.0.3", "0.0.4", "0.1.0", "0.1.9", "0.2.0", "0.2.1", "0.2.2", "0.2.3",
            "0.2.9", "0.3.0", "0.9.0",
        ]),
        ("0", Some("any 0.x release"), &[
            "0.0.1", "0.0.3", "0.0.4", "0.1.0", "0.1.9", "0.2.0", "0.2.1", "0.2.2", "0.2.3",
            "0.2.9", "0.3.0", "0.9.0",
        ]),
        // >=: a release and everything after it.
        (">=0.2", Some("0.2 or later"), &[
            "0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9", "0.3.0", "0.9.0", "1.0.0", "1.1.0",
            "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9", "2.0.0", "3.1.4",
        ]),
        (">=1.2.3", Some("1.2.3 or later"), &["1.2.3", "1.2.9", "1.3.0", "1.9.9", "2.0.0", "3.1.4"]),
        (">=1", Some("1.0 or later"), &[
            "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9", "2.0.0", "3.1.4",
        ]),
        // =: one release, or one line when the rule stops short of the third number.
        ("=0.2.1", Some("exactly 0.2.1"), &["0.2.1"]),
        ("=0.2", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        // Tilde: the line of the first two numbers.
        ("~0.2", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("~0.2.1", Some("0.2.1 or a later 0.2 release"), &["0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("~1.2.3", Some("1.2.3 or a later 1.2 release"), &["1.2.3", "1.2.9"]),
        ("~1", Some("any 1.x release"), &[
            "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9",
        ]),
        // Wildcards: a line, or anything (no version shown).
        ("0.2.*", Some("any 0.2 release"), &["0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("1.x", Some("any 1.x release"), &[
            "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9",
        ]),
        ("*", None, SAMPLES),
        // Versions above 0 (the exception, §11): words for the whole major the rule allows.
        ("^1.2", Some("1.2 or a later 1.x release"), &[
            "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9",
        ]),
        ("^1.2.3", Some("1.2.3 or a later 1.x release"), &["1.2.3", "1.2.9", "1.3.0", "1.9.9"]),
        ("^1", Some("any 1.x release"), &[
            "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9",
        ]),
        ("^1.0.0", Some("any 1.x release"), &[
            "1.0.0", "1.1.0", "1.2.0", "1.2.3", "1.2.9", "1.3.0", "1.9.9",
        ]),
        // No plain form: the rule as written.
        (">=0.2.1, <0.3", Some(">=0.2.1, <0.3"), &["0.2.1", "0.2.2", "0.2.3", "0.2.9"]),
        ("<0.3", Some("<0.3"), &[
            "0.0.1", "0.0.3", "0.0.4", "0.1.0", "0.1.9", "0.2.0", "0.2.1", "0.2.2", "0.2.3",
            "0.2.9",
        ]),
        (">0.2.1", Some(">0.2.1"), &[
            "0.2.2", "0.2.3", "0.2.9", "0.3.0", "0.9.0", "1.0.0", "1.1.0", "1.2.0", "1.2.3",
            "1.2.9", "1.3.0", "1.9.9", "2.0.0", "3.1.4",
        ]),
        ("^0.2.3-beta.1", Some("^0.2.3-beta.1"), &["0.2.3", "0.2.9"]),
    ];
    for (rule, words, allowed) in cases {
        assert_eq!(version::in_words(rule).as_deref(), *words, "{rule}");
        let ours = version::Requirement::parse(rule).unwrap();
        let semver = semver::VersionReq::parse(rule).unwrap();
        for sample in SAMPLES {
            let expected = allowed.contains(sample);
            let parsed = version::Version::parse(sample).unwrap();
            assert_eq!(ours.matches(parsed), expected, "{rule} on {sample}");
            let parsed = semver::Version::parse(sample).unwrap();
            assert_eq!(semver.matches(&parsed), expected, "{rule} on {sample} (semver)");
        }
    }
    // No rule shows no version; a rule this launcher cannot read is shown as written.
    assert_eq!(version::in_words(""), None);
    assert_eq!(version::in_words("  "), None);
    assert_eq!(version::in_words("1.0 || 2.0").as_deref(), Some("1.0 || 2.0"));
    assert_eq!(version::needed_mod("base-mod", "^0.2"), "base-mod (any 0.2 release)");
    assert_eq!(version::needed_mod("base-mod", ">=1.0"), "base-mod (1.0 or later)");
    assert_eq!(version::needed_mod("base-mod", "*"), "base-mod");
}

/// Without the `dev-source` feature the variable does nothing: every release and CI build.
#[cfg(not(feature = "dev-source"))]
#[test]
fn a_normal_build_ignores_the_local_source_folder() {
    let folder = dev_folder("ignored");
    std::env::set_var("NVF_LAUNCHER_CODEMODS_DIR", &folder.0);
    assert!(local_source(&repo(), INDEX, MAX_METADATA).is_none());
    std::env::remove_var("NVF_LAUNCHER_CODEMODS_DIR");
}

#[cfg(feature = "dev-source")]
#[test]
fn the_developer_build_reads_a_local_source_within_the_size_limit() {
    let _env = DEV_SOURCE_ENV.lock().unwrap_or_else(|e| e.into_inner());
    let folder = dev_folder("read");
    std::env::set_var("NVF_LAUNCHER_CODEMODS_DIR", &folder.0);
    let catalog = fetch_index(&repo()).unwrap().0;
    assert_eq!(catalog.mods[0].id, "test-mod");
    let url = repo().asset("v1.0.0", INDEX);
    assert!(fetch(&repo(), url.clone(), INDEX, 4).unwrap_err().contains("size limit"));
    assert!(fetch(&repo(), url, "missing.zip", 4).is_err());
    std::env::remove_var("NVF_LAUNCHER_CODEMODS_DIR");
}

/// A temporary local source holding `repo()`'s index, removed when dropped.
struct DevFolder(std::path::PathBuf);

impl Drop for DevFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dev_folder(name: &str) -> DevFolder {
    let root = std::env::temp_dir().join(format!("nvf-codemod-{name}-{}", uuid::Uuid::new_v4()));
    let folder = root.join("Community").join("CodeMods");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(INDEX), serde_json::to_vec(&valid_index()).unwrap()).unwrap();
    DevFolder(root)
}

// ---- The newest release this build can use is offered (#8185) ----

/// An index with one entry, `test-mod`, whose releases are `top` (the declared current, 3.0.0)
/// and an older readable 2.0.0; `edit` changes the top release.
fn two_releases(edit: impl FnOnce(&mut Value)) -> Value {
    let mut index = valid_index();
    let mut old = index["mods"][0].clone();
    old.as_object_mut().unwrap().remove("id");
    old["version"] = json!("2.0.0");
    old["tag"] = json!("v2.0.0");
    old["download_url"] = json!(repo().asset("v2.0.0", "mod.zip"));
    let top = &mut index["mods"][0];
    top["version"] = json!("3.0.0");
    top["tag"] = json!("v3.0.0");
    top["download_url"] = json!(repo().asset("v3.0.0", "mod.zip"));
    top["previous_versions"] = json!([old]);
    edit(top);
    index
}

fn parse_index(index: &Value) -> Result<Catalog, String> {
    Catalog::parse(&serde_json::to_vec(index).unwrap(), &repo())
}

const NOT_UNDERSTOOD: &str = "Version 3.0.0 uses something this NVForever doesn't understand.";

#[test]
fn the_newest_release_this_build_can_use_is_offered() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit, &str); 5] = [
        ("unknown field", |t| t["novel"] = json!(1), NOT_UNDERSTOOD),
        ("unknown runtime", |t| t["runtime"] = json!("wasm2"), NOT_UNDERSTOOD),
        ("unknown tier", |t| t["tier"] = json!("cosmic"), NOT_UNDERSTOOD),
        ("newer API", |t| t["api"] = json!("0.99"), "Version 3.0.0: Needs an NVForever with code-mod API 0.99."),
        (
            "unknown permission",
            |t| t["permissions"] = json!(["game.read", "time.travel"]),
            "Version 3.0.0: Needs a newer NVForever. This one doesn't know the permission time.travel.",
        ),
    ];
    for (what, edit, reason) in cases {
        let catalog = parse_index(&two_releases(edit)).unwrap();
        assert!(catalog.unreadable.is_empty(), "{what}");
        let entry = &catalog.mods[0];
        assert_eq!(entry.current.info.version, "2.0.0", "{what}");
        assert!(entry.current.compatible(), "{what}");
        assert!(entry.previous_versions.is_empty(), "{what}");
        assert_eq!(entry.newer.len(), 1, "{what}");
        assert_eq!(entry.newer[0].version, "3.0.0", "{what}");
        let line = entry.newer[0].line();
        assert!(line.starts_with("Version 3.0.0"), "{what}: {line}");
        assert!(line.contains(reason), "{what}: {line}");
        assert!(!line.contains("needs a newer NVForever:"), "{what}: {line}");
    }
    // Nothing too new: the declared current is offered and nothing is listed.
    let catalog = parse_index(&two_releases(|_| {})).unwrap();
    assert_eq!(catalog.mods[0].current.info.version, "3.0.0");
    assert_eq!(catalog.mods[0].previous_versions.len(), 1);
    assert!(catalog.mods[0].newer.is_empty());
}

#[test]
fn a_release_that_is_too_new_never_hides_a_bad_source_or_a_refused_runtime() {
    // `js` is refused, not "too new".
    assert!(parse_index(&two_releases(|t| t["runtime"] = json!("js"))).is_err());
    // A bad value of a known field in a too-new release still rejects the source.
    for (what, edit) in [
        ("hash", (|t: &mut Value| t["sha256"] = json!("zz")) as fn(&mut Value)),
        ("size", |t| t["size_bytes"] = json!(0)),
        ("foreign url", |t| t["download_url"] = json!("https://evil.test/x.zip")),
    ] {
        assert!(
            parse_index(&two_releases(|t| {
                t["novel"] = json!(1);
                edit(t);
            }))
            .is_err(),
            "{what}"
        );
    }
    // And a bad hash in the older, readable release.
    let mut index = two_releases(|t| t["novel"] = json!(1));
    index["mods"][0]["previous_versions"][0]["sha256"] = json!("zz");
    assert!(parse_index(&index).is_err());
    // A bad hash in a readable release above the offered one also rejects it.
    assert!(parse_index(&two_releases(|t| {
        t["api"] = json!("0.99");
        t["sha256"] = json!("zz");
    }))
    .is_err());
    // A too-new release whose version can't be parsed rejects the source.
    assert!(parse_index(&two_releases(|t| {
        t["novel"] = json!(1);
        t["version"] = json!("not-a-version");
    }))
    .is_err());
    assert!(parse_index(&two_releases(|t| {
        t["novel"] = json!(1);
        t.as_object_mut().unwrap().remove("version");
    }))
    .is_err());
    // The same version twice still rejects it, too-new or not.
    assert!(parse_index(&two_releases(|t| {
        t["novel"] = json!(1);
        t["version"] = json!("2.0.0");
    }))
    .is_err());
}

#[test]
fn an_older_release_with_something_new_is_dropped_and_all_unreadable_sets_the_entry_aside() {
    let mut index = two_releases(|_| {});
    index["mods"][0]["previous_versions"][0]["novel"] = json!(1);
    let catalog = parse_index(&index).unwrap();
    assert!(catalog.unreadable.is_empty());
    assert_eq!(catalog.mods[0].current.info.version, "3.0.0");
    assert!(catalog.mods[0].previous_versions.is_empty());
    assert!(catalog.mods[0].newer.is_empty());

    let mut index = two_releases(|t| t["novel"] = json!(1));
    index["mods"][0]["previous_versions"][0]["runtime"] = json!("wasm2");
    let catalog = parse_index(&index).unwrap();
    assert!(catalog.mods.is_empty());
    assert_eq!(catalog.unreadable, ["test-mod"]);
}

#[test]
fn only_readable_releases_below_the_offered_one_stay_for_rollback() {
    let mut index = two_releases(|t| t["tier"] = json!("cosmic"));
    let mut older = index["mods"][0]["previous_versions"][0].clone();
    older["version"] = json!("1.0.0");
    older["tag"] = json!("v1.0.0");
    older["download_url"] = json!(repo().asset("v1.0.0", "mod.zip"));
    index["mods"][0]["previous_versions"].as_array_mut().unwrap().push(older);
    let catalog = parse_index(&index).unwrap();
    let entry = &catalog.mods[0];
    assert_eq!(entry.current.info.version, "2.0.0");
    assert_eq!(
        entry.previous_versions.iter().map(|r| r.info.version.as_str()).collect::<Vec<_>>(),
        ["1.0.0"]
    );
}

#[test]
fn a_historical_release_newer_than_the_declared_current_still_rejects_the_source() {
    let mut index = two_releases(|_| {});
    index["mods"][0]["previous_versions"][0]["novel"] = json!(1);
    index["mods"][0]["previous_versions"][0]["version"] = json!("4.0.0");
    assert!(parse_index(&index).is_err());
}

#[test]
fn a_release_too_new_to_read_still_needs_its_known_fields_and_its_own_asset() {
    for key in ["version", "sha256", "size_bytes", "tag", "download_url"] {
        assert!(
            parse_index(&two_releases(|t| {
                t["novel"] = json!(1);
                t.as_object_mut().unwrap().remove(key);
            }))
            .is_err(),
            "missing {key}"
        );
    }
    // The same tag and file as an older, readable release is a duplicate, too-new or not.
    let mut index = two_releases(|t| t["novel"] = json!(1));
    let old = index["mods"][0]["previous_versions"][0].clone();
    index["mods"][0]["tag"] = old["tag"].clone();
    index["mods"][0]["download_url"] = old["download_url"].clone();
    assert!(parse_index(&index).is_err());
}

#[test]
fn the_offered_release_is_the_highest_however_the_list_is_ordered() {
    let mut index = two_releases(|t| t["novel"] = json!(1));
    let base = index["mods"][0]["previous_versions"][0].clone();
    let release = |version: &str| {
        let mut r = base.clone();
        r["version"] = json!(version);
        r["tag"] = json!(format!("v{version}"));
        r["download_url"] = json!(repo().asset(&format!("v{version}"), "mod.zip"));
        r
    };
    index["mods"][0]["previous_versions"] =
        json!([release("1.0.0"), release("2.0.0-rc.1"), release("2.0.0")]);
    let catalog = parse_index(&index).unwrap();
    let entry = &catalog.mods[0];
    assert_eq!(entry.current.info.version, "2.0.0");
    assert_eq!(
        entry.previous_versions.iter().map(|r| r.info.version.as_str()).collect::<Vec<_>>(),
        ["2.0.0-rc.1", "1.0.0"]
    );
}
