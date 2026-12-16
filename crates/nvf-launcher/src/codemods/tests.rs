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
    new_field["scripts"] = json!(["main.luau"]);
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
    // A new field replacing a required one (a script entry has no component) is still only that entry's.
    let mut without_component = release("no-component");
    without_component.as_object_mut().unwrap().remove("component");
    without_component["scripts"] = json!(["main.luau"]);
    index["mods"] = json!([
        release("fine-mod"),
        new_field,
        new_in_requires,
        new_in_limits,
        new_in_old,
        without_component
    ]);
    let catalog = parse(&index).unwrap();
    assert_eq!(
        catalog.mods.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["fine-mod"]
    );
    assert_eq!(
        catalog.unreadable,
        ["new-field", "new-requires", "new-limits", "new-old", "no-component"]
    );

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
    twin["scripts"] = json!([]);
    dup["mods"] = json!([release("test-mod"), twin]);
    assert!(parse(&dup).is_err());
    // A new field at the top of the index still rejects it: that is a new index version.
    let mut top = valid_index();
    top["novelty"] = json!(1);
    assert!(parse(&top).is_err());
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
    let listed: BTreeSet<_> = fields["permissions"]["items"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(listed, PERMISSIONS.iter().map(|(token, _)| *token).collect());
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
