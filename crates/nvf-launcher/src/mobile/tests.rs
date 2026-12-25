use super::*;
use std::{fs, sync::atomic::{AtomicUsize, Ordering}};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("nvf-mobile-launcher-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn home(&self) -> PathBuf { self.0.join("home") }
    fn call(&self, request_json: Value) -> Value {
        serde_json::from_str(&request(&self.home(), &request_json.to_string(), |url| panic!("unexpected request to {url}"))).unwrap()
    }
    fn copy(&self) -> PathBuf {
        let root = self.0.join("imported copy");
        let data = root.join("Data");
        fs::create_dir_all(&data).unwrap();
        for name in fnv_install::REQUIRED_DATA_FILES {
            fs::write(data.join(name.to_lowercase()), [1]).unwrap();
        }
        root
    }
    fn ini(&self, text: &str) {
        fs::create_dir_all(self.home()).unwrap();
        fs::write(self.home().join(fnv_install::CONFIG_FILE), text).unwrap();
    }
    fn select(&self, root: &Path) { self.ini(&format!("[Game]\nPath={}\n", root.display())); }
}
impl Drop for Fixture {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); }
}

#[test]
fn play_and_continue_recheck_the_import_and_continue_selects_the_newest_save() {
    let fixture = Fixture::new();
    let start = |resume| fixture.call(json!({"action": "start", "resume": resume}));
    fixture.ini("[Settings]\nhardcore=1\n");
    assert_eq!(start(false)["error"], IMPORT_FIRST);
    assert_eq!(start(true)["error"], IMPORT_FIRST);
    assert!(fixture.call(json!({"action":"state"}))["data"]["folder"].is_null());

    let root = fixture.copy();
    fixture.select(&root);
    assert_eq!(start(false)["data"], json!(["--play", "--menu", "--no-mod-layers", "--android-player-start"]));
    assert_eq!(start(true)["error"], "No NVForever save is available to continue.");
    let saves = EngineHome::new(fixture.home()).saves();
    fs::create_dir_all(&saves).unwrap();
    for (name, time) in [("Earlier", 2), ("Latest", 8)] {
        let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Manual);
        header.player_name = name.into();
        header.saved_unix = time;
        fnv_save::write(&saves.join(format!("{name}.{}", fnv_save::EXTENSION)), &header, &[], b"{}", false).unwrap();
    }
    let latest = saves.join(format!("Latest.{}", fnv_save::EXTENSION));
    assert_eq!(start(true)["data"], json!(["--play", "--load", latest.to_str().unwrap(), "--no-mod-layers", "--android-player-start"]));
    assert_eq!(fixture.call(json!({"action":"state"}))["data"]["continue"], "Latest");
    fs::remove_file(root.join("Data/update.bsa")).unwrap();
    assert_eq!(start(false)["error"], IMPORT_FIRST);
    assert_eq!(start(true)["error"], IMPORT_FIRST);
}

#[test]
fn saf_copy_validation_requires_nonempty_archives_before_path_commit() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    let check = |path: &Path| fixture.call(json!({"action": "validate_import", "path": path}));
    fixture.ini("[Game]\nPath=/previous\n[Settings]\nhardcore=1\n");
    assert_eq!(check(&root)["data"], Value::Null);
    assert!(check(&root.join("Data"))["error"].as_str().unwrap().contains("own Data"));
    fs::write(root.join("Data/update.bsa"), []).unwrap();
    assert!(check(&root)["error"].as_str().unwrap().contains("Update.bsa"));
    let ini = fs::read_to_string(fixture.home().join(fnv_install::CONFIG_FILE)).unwrap();
    assert_eq!(ini_get(&ini, "Game", "Path").as_deref(), Some("/previous"));
    assert_eq!(ini_get(&ini, "Settings", "hardcore").as_deref(), Some("1"));
}

#[test]
fn settings_read_and_save_use_player_catalogue_without_overwriting_the_export_or_other_keys() {
    let fixture = Fixture::new();
    fixture.ini("[Game]\nPath=/keep\n[Settings]\nframe-cap=0.20\n");
    let row = |key: &str| menu::Row { key: key.into(), label: key.into(), note: "engine export".into(), kind: menu::Kind::Switch, default: "0".into(), shown_with: None, needs: vec![] };
    let menu = menu::Menu {
        version: env!("CARGO_PKG_VERSION").into(), layout: nvf_settings_layout::mobile_layout_stamp(),
        tabs: vec![
            menu::Tab { name: "Mobile".into(), label: "Mobile".into(), categories: vec![menu::Category { group: None, heading: Some("Movement".into()), rows: vec![row("touch-gyro-v1"), row("touch-layout-editor-v1")] }] },
            menu::Tab { name: "Display".into(), label: "Display".into(), categories: vec![menu::Category { group: None, heading: None, rows: vec![row("borderless"), row("resolution"), row("split-layout"), row("dlss-model")] }] },
        ],
    }.to_text();
    let export = fixture.home().join(menu::MENU_FILE);
    fs::write(&export, &menu).unwrap();
    let rows = fixture.call(json!({"action": "settings", "edits": {"touch-gyro-v1": "1"}}))["data"]["rows"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["tab"], "Mobile");
    assert_eq!(rows[0]["value"], "1");
    assert_eq!(rows[0]["control"]["type"], "switch");
    let config = fixture.home().join(fnv_install::CONFIG_FILE);
    assert!(ini_get(&fs::read_to_string(&config).unwrap(), "Settings", "touch-gyro-v1").is_none());
    fixture.ini("; Changed after viewing\n[Game]\nPath=/keep\n[Settings]\nframe-cap=0.60\n");
    let reply = fixture.call(json!({"action":"save_settings", "edits":{"touch-gyro-v1":"1"}}));
    assert_eq!(reply, json!({"data":null}));
    let ini = fs::read_to_string(&config).unwrap();
    assert!(ini.starts_with("; Changed after viewing\n"));
    assert_eq!(ini_get(&ini, "Game", "Path").as_deref(), Some("/keep"));
    assert_eq!(ini_get(&ini, "Settings", "frame-cap").as_deref(), Some("0.60"));
    assert_eq!(ini_get(&ini, "Settings", "touch-gyro-v1").as_deref(), Some("1"));
    assert_eq!(fs::read_to_string(&export).unwrap(), menu);
    assert!(fixture.call(json!({"action":"save_settings", "edits":{"borderless":"1"}}))["error"].is_string());
    // Split screen's layout is desktop only, like the other screen rows.
    assert!(fixture.call(json!({"action":"save_settings", "edits":{"split-layout":"Side by side"}}))["error"].is_string());
    assert_eq!(fs::read_to_string(&config).unwrap(), ini);
    let desktop_export = menu.replace(&nvf_settings_layout::mobile_layout_stamp(), &nvf_settings_layout::layout_stamp());
    fs::write(&export, desktop_export).unwrap();
    assert!(fixture.call(json!({"action":"settings", "edits":{}}))["data"]["rows"]
        .as_array().unwrap().iter().all(|row| row["key"] != "touch-gyro-v1"));
}

#[test]
fn mobile_catalog_disables_and_restores_the_same_saved_dialogue_choice() {
    let fixture = Fixture::new();
    fixture.ini("[Settings]\ntouch-dialogue=0\ndialogue-theme-v1=Classic\n");
    let row = |key: &str, kind| menu::Row {
        key: key.into(), label: key.into(), kind,
        note: String::new(), default: String::new(), shown_with: None, needs: vec![],
    };
    let menu = menu::Menu {
        version: env!("CARGO_PKG_VERSION").into(),
        layout: nvf_settings_layout::mobile_layout_stamp(),
        tabs: vec![menu::Tab {
            name: MOBILE_TAB.into(), label: MOBILE_TAB.into(),
            categories: vec![menu::Category {
                group: None, heading: Some("Dialogue".into()),
                rows: vec![row("touch-dialogue", menu::Kind::Switch), row("dialogue-theme-v1", menu::Kind::List {
                    choices: ["Normal", "Classic"].map(|name| menu::Choice {
                        name: name.into(), label: name.into(),
                    }).to_vec(),
                })],
            }],
        }],
    };
    fs::write(fixture.home().join(menu::MENU_FILE), menu.to_text()).unwrap();
    let theme = |enabled| fixture.call(json!({"action":"settings", "edits":{"touch-dialogue":enabled}}))
        ["data"]["rows"].as_array().unwrap().iter().find(|r| r["key"] == "dialogue-theme-v1").unwrap().clone();
    let disabled = theme("0");
    assert_eq!(disabled["value"], "Classic");
    assert_eq!(disabled["reason"], "Needs Touch dialogue.");
    let enabled = theme("1");
    assert_eq!(enabled["value"], "Classic");
    assert!(enabled["reason"].is_null());
}

#[test]
fn android_lists_omit_dlss_and_news_off_never_requests_a_url() {
    let fixture = Fixture::new();
    fixture.ini("[Launcher]\nNews=0\n");
    let model = fixture.call(json!({"action":"settings", "edits":{}}));
    let rows = model["data"]["rows"].as_array().unwrap();
    // Upscaler: Off, FSR 3.1, SGSR 2 and Bilinear (#2414); DLSS and MetalFX are desktop only.
    for (key, expected_len) in [("upscaler", 4), ("frame-generation", 2)] {
        let row = rows.iter().find(|r| r["key"] == key).unwrap();
        let choices = row["control"]["choices"].as_array().unwrap();
        assert_eq!(choices.len(), expected_len);
        assert!(choices.iter().all(|choice| !choice["name"].as_str().unwrap().to_ascii_lowercase().contains("dlss")));
        assert!(fixture.call(json!({"action":"save_settings", "edits": {(key): "DLSS"}}))["error"].is_string());
    }
    assert_eq!(fixture.call(json!({"action":"fetch_news"}))["data"]["posts"], json!([]));
}

#[test]
fn mods_edit_the_real_plugin_list_and_shared_new_game_fields() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);
    fs::write(root.join("Data/TaleOfTwoWastelands.esm"), [1]).unwrap();
    fs::write(root.join("Data/Mod.esp"), [1]).unwrap();
    let mods = || fixture.call(json!({"action":"mods"}))["data"].clone();
    let model = mods();
    assert_eq!(model["ttw"], false);
    assert_eq!(model["entries"][0]["name"], "falloutnv.esm");
    assert_eq!(fixture.call(json!({"action":"plugin", "name":"TaleOfTwoWastelands.esm", "change":"toggle"})), json!({"data":null}));
    assert_eq!(mods()["ttw"], true);
    assert_eq!(fixture.call(json!({"action":"save_start", "fields":model["ttwDefaults"]})), json!({"data":null}));
    let fields: start::Fields = serde_json::from_value(mods()["fields"].clone()).unwrap();
    assert_eq!(fields, start::Fields::ttw());
}

/// The release list names its files under the new owner once the repository has moved (#9647).
#[test]
fn check_update_takes_the_apk_from_the_organisation_and_from_no_other_owner() {
    let fixture = Fixture::new();
    let apk = "NVForever-v0.9.0-android-arm64.apk";
    for (owner, taken) in [("LootJunkieAzza", true), ("Forever-Engine", true), ("someone", false)] {
        let base = format!("https://github.com/{owner}/NVForever/releases/download/v0.9.0");
        let releases = json!([{
            "tag_name": "v0.9.0",
            "draft": false,
            "html_url": "https://github.com/Forever-Engine/NVForever/releases/tag/v0.9.0",
            "body": "",
            "assets": [
                {"name": apk, "browser_download_url": format!("{base}/{apk}"), "size": 1},
                {"name": "SHA256SUMS.txt", "browser_download_url": format!("{base}/SHA256SUMS.txt"), "size": 1}
            ]
        }]).to_string();
        let reply: Value = serde_json::from_str(&request(
            &fixture.home(),
            &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
            |url| if url == news::RELEASES { Ok(releases.clone()) } else { Ok(format!("{}  {apk}\n", "a".repeat(64))) },
        )).unwrap();
        assert_eq!(reply["data"]["available"], true, "{owner}");
        assert_eq!(!reply["data"]["asset"].is_null(), taken, "{owner}");
    }
}

#[test]
fn check_update_selects_signed_arm64_apk_verifies_url_and_extracts_checksum() {
    let fixture = Fixture::new();
    let expected_sha = "a".repeat(64);
    let releases = json!([
        {
            "tag_name": "v0.9.0",
            "draft": true,
            "html_url": "https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.9.0",
            "body": "Draft release should be ignored",
            "assets": []
        },
        {
            "tag_name": "v0.8.2",
            "draft": false,
            "html_url": "https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.8.2",
            "body": "## Highlights\n- Better Android launcher",
            "assets": [
                {
                    "name": "NVForever-v0.8.2-x86_64.apk",
                    "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.2/NVForever-v0.8.2-x86_64.apk",
                    "size": 100
                },
                {
                    "name": "NVForever-v0.8.2-android-arm64-unsigned.apk",
                    "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.2/NVForever-v0.8.2-android-arm64-unsigned.apk",
                    "size": 200
                },
                {
                    "name": "NVForever-v0.8.2-android-arm64.apk",
                    "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.2/NVForever-v0.8.2-android-arm64.apk",
                    "size": 45_000_000
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.2/SHA256SUMS.txt",
                    "size": 120
                }
            ]
        }
    ]).to_string();
    let sums = format!("{expected_sha}  NVForever-v0.8.2-android-arm64.apk\n");
    let reply: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |url| match url {
            u if u == news::RELEASES => Ok(releases.clone()),
            "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.2/SHA256SUMS.txt" => Ok(sums.clone()),
            other => Err(format!("unexpected url {other}")),
        },
    )).unwrap();
    let data = &reply["data"];
    assert_eq!(data["available"], true);
    assert_eq!(data["version"], "0.8.2");
    assert_eq!(data["tag"], "v0.8.2");
    assert_eq!(data["asset"]["name"], "NVForever-v0.8.2-android-arm64.apk");
    assert_eq!(data["asset"]["size"], 45_000_000);
    assert_eq!(data["asset"]["sha256"], expected_sha);

    // Same or newer current version reports available=false.
    let up_to_date: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.2"}).to_string(),
        |_| Ok(releases.clone()),
    )).unwrap();
    assert_eq!(up_to_date["data"]["available"], false);

    // Off-repository APK download URL is refused (asset is null, release page URL stays available).
    let off_repo = json!([{
        "tag_name": "v0.8.3",
        "draft": false,
        "html_url": "https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.8.3",
        "body": "Notes",
        "assets": [{
            "name": "NVForever-v0.8.3-android-arm64.apk",
            "browser_download_url": "https://evil.example/NVForever-v0.8.3-android-arm64.apk",
            "size": 100
        }]
    }]).to_string();
    let refused: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |_| Ok(off_repo.clone()),
    )).unwrap();
    assert_eq!(refused["data"]["available"], true);
    assert!(refused["data"]["asset"].is_null());

    // Fail closed when SHA256SUMS.txt is published on the release but fetching it fails.
    let sums_fetch_failed: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |url| match url {
            u if u == news::RELEASES => Ok(releases.clone()),
            _ => Err("simulated 302/network failure".into()),
        },
    )).unwrap();
    assert_eq!(sums_fetch_failed["data"]["available"], true);
    assert!(sums_fetch_failed["data"]["asset"].is_null());

    // Fail closed when SHA256SUMS.txt is fetched but omits a valid 64-hex hash for the APK.
    let sums_missing_entry: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |url| match url {
            u if u == news::RELEASES => Ok(releases.clone()),
            _ => Ok(format!("{}  NVForever-v0.8.2-x86_64-pc-windows-msvc.zip\n", "b".repeat(64))),
        },
    )).unwrap();
    assert_eq!(sums_missing_entry["data"]["available"], true);
    assert!(sums_missing_entry["data"]["asset"].is_null());

    // Fail closed when a release publishes no SHA256SUMS.txt asset at all.
    let no_sums_release = json!([{
        "tag_name": "v0.8.5",
        "draft": false,
        "html_url": "https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.8.5",
        "body": "Release missing checksums",
        "assets": [{
            "name": "NVForever-v0.8.5-android-arm64.apk",
            "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.5/NVForever-v0.8.5-android-arm64.apk",
            "size": 45_000_000
        }]
    }]).to_string();
    let refused_no_sums: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |_| Ok(no_sums_release.clone()),
    )).unwrap();
    assert_eq!(refused_no_sums["data"]["available"], true);
    assert!(refused_no_sums["data"]["asset"].is_null());

    // Unsigned-only ARM64 release is refused (Android package installer rejects unsigned APKs).
    let unsigned_only = json!([{
        "tag_name": "v0.8.4",
        "draft": false,
        "html_url": "https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.8.4",
        "body": "Unsigned build only",
        "assets": [{
            "name": "NVForever-v0.8.4-android-arm64-unsigned.apk",
            "browser_download_url": "https://github.com/LootJunkieAzza/NVForever/releases/download/v0.8.4/NVForever-v0.8.4-android-arm64-unsigned.apk",
            "size": 45_000_000
        }]
    }]).to_string();
    let refused_unsigned: Value = serde_json::from_str(&request(
        &fixture.home(),
        &json!({"action": "check_update", "current": "0.8.1"}).to_string(),
        |_| Ok(unsigned_only.clone()),
    )).unwrap();
    assert_eq!(refused_unsigned["data"]["available"], true);
    assert!(refused_unsigned["data"]["asset"].is_null());
}

#[test]
fn state_exposes_last_save_preview_with_metadata_and_png_thumbnail() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);
    // Without a save, savePreview is null.
    let empty: Value = serde_json::from_str(&request(&fixture.home(), r#"{"action":"state"}"#, |_| Err("offline".into()))).unwrap();
    assert!(empty["data"]["savePreview"].is_null());

    // Write a real NVForever save containing header metadata and a PNG thumbnail.
    let saves = EngineHome::new(fixture.home()).saves();
    std::fs::create_dir_all(&saves).unwrap();
    let png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x01, 0x02, 0x03];
    let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Manual);
    header.player_name = "Courier Six".into();
    header.level = 12;
    header.location = "Goodsprings".into();
    header.play_seconds = 8100.0; // 2h 15m
    header.saved_unix = 1_700_000_000;
    fnv_save::write(&saves.join(format!("0001_CourierSix.{}", fnv_save::EXTENSION)), &header, &png, b"{}", false).unwrap();

    let with_save: Value = serde_json::from_str(&request(&fixture.home(), r#"{"action":"state"}"#, |_| Err("offline".into()))).unwrap();
    let preview = &with_save["data"]["savePreview"];
    assert_eq!(preview["name"], "Courier Six");
    assert_eq!(preview["level"], 12);
    assert_eq!(preview["location"], "Goodsprings");
    assert_eq!(preview["playtime"], "2h 15m");
    assert_eq!(preview["detail"], "Level 12 · Goodsprings · 2h 15m");
    assert_eq!(preview["shotBase64"], base64_encode(&png));
    assert_eq!(with_save["data"]["continue"], "Courier Six");
}

#[test]
fn android_revision_version_ordering_and_update_check() {
    use std::cmp::Ordering;
    assert_eq!(cmp_versions("0.7.0-android-r10", "v0.7.0"), Ordering::Greater);
    assert_eq!(cmp_versions("v0.7.0", "0.7.0-android-r10"), Ordering::Less);
    assert_eq!(cmp_versions("0.7.0-android-r10", "0.7.0-android-r9"), Ordering::Greater);
    assert_eq!(cmp_versions("0.7.0-android-r10", "v0.7.0-android-r10"), Ordering::Equal);
    assert_eq!(cmp_versions("v0.7.1", "0.7.0-android-r10"), Ordering::Greater);
    assert_eq!(cmp_versions("v0.8.0", "0.7.0-android-r10"), Ordering::Greater);
    // Ordinary SemVer pre-releases keep their standard ordering below final releases.
    assert_eq!(cmp_versions("0.9.0-rc.1", "0.9.0"), Ordering::Less);
    assert_eq!(cmp_versions("0.9.0-rc.10", "0.9.0-rc.9"), Ordering::Greater);

    // Installed 0.7.0-android-r10 must NOT treat v0.7.0 as an available upgrade.
    let releases_json = r#"[{"tag_name":"v0.7.0","name":"v0.7.0","draft":false,"prerelease":false,"html_url":"https://github.com/LootJunkieAzza/NVForever/releases/tag/v0.7.0","body":"","assets":[]}]"#;
    let res = check_update("0.7.0-android-r10", &mut |_| Ok(releases_json.into())).unwrap();
    assert_eq!(res["available"], false);
}

#[test]
fn start_emits_mod_layers_in_mod_order_and_respects_active_profile() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);

    let home = EngineHome::new(fixture.home());
    let mods = home.mods();
    fs::create_dir_all(mods.join("Base")).unwrap();
    fs::create_dir_all(mods.join("Off")).unwrap();
    fs::create_dir_all(mods.join("Top/Data")).unwrap();
    fs::create_dir_all(mods.join("Config")).unwrap();

    // MO2 modlist.txt format written by desktop: highest priority first.
    fs::write(fixture.home().join("mod-order.txt"), "+Top\r\n-Group_separator\r\n-Off\r\n+Base\r\n").unwrap();
    let args = fixture.call(json!({"action": "start", "resume": false}))["data"].as_array().unwrap().clone();
    assert_eq!(
        args,
        vec![
            json!("--play"),
            json!("--menu"),
            json!("--mod-layer"),
            json!(mods.join("Base").to_str().unwrap()),
            json!("--mod-layer"),
            json!(mods.join("Top").join("Data").to_str().unwrap()),
            json!("--android-player-start"),
        ]
    );

    // When all mod folders are disabled, Start must emit --no-mod-layers so the engine
    // does not fall back to loading every folder in mods/.
    fs::write(fixture.home().join("mod-order.txt"), "-Top\r\n-Off\r\n-Base\r\n").unwrap();
    let disabled_args = fixture.call(json!({"action": "start", "resume": false}))["data"].as_array().unwrap().clone();
    assert_eq!(disabled_args, vec![json!("--play"), json!("--menu"), json!("--no-mod-layers"), json!("--android-player-start")]);

    // When mod-order.txt is absent, an active [Launcher] Profile in NVForever.ini is respected.
    fs::remove_file(fixture.home().join("mod-order.txt")).unwrap();
    let profile_dir = fixture.home().join("profiles/Courier");
    fs::create_dir_all(&profile_dir).unwrap();
    fs::write(profile_dir.join("modlist.txt"), "+Base\r\n-Top\r\n+Off\r\n").unwrap();
    fixture.ini(&format!("[Game]\nPath={}\n[Launcher]\nProfile=Courier\n", root.display()));
    let profile_args = fixture.call(json!({"action": "start", "resume": false}))["data"].as_array().unwrap().clone();
    assert_eq!(
        profile_args,
        vec![
            json!("--play"),
            json!("--menu"),
            json!("--mod-layer"),
            json!(mods.join("Off").to_str().unwrap()),
            json!("--mod-layer"),
            json!(mods.join("Base").to_str().unwrap()),
            json!("--android-player-start"),
        ]
    );
}

#[test]
fn mod_folders_toggle_reorder_round_trips_mod_order_and_updates_plugins() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);

    let home = EngineHome::new(fixture.home());
    let mods = home.mods();
    fs::create_dir_all(mods.join("LowMod")).unwrap();
    fs::write(mods.join("LowMod/Low.esp"), b"TES4").unwrap();
    fs::create_dir_all(mods.join("HighMod")).unwrap();
    fs::write(mods.join("HighMod/High.esp"), b"TES4").unwrap();
    fs::write(fixture.home().join("mod-order.txt"), "+HighMod\r\n-Visual_separator\r\n+LowMod\r\n").unwrap();
    fs::write(home.plugins_file(), "*FalloutNV.esm\n*Low.esp\n*High.esp\n").unwrap();

    let model = fixture.call(json!({"action": "mods"}))["data"].clone();
    assert_eq!(model["modFolders"], json!([
        {"name": "LowMod", "enabled": true, "pluginCount": 1, "kind": ""},
        {"name": "HighMod", "enabled": true, "pluginCount": 1, "kind": ""}
    ]));

    // Reorder HighMod up (lower priority, above LowMod), preserving the separator in mod-order.txt.
    assert_eq!(fixture.call(json!({"action": "mod_folder", "name": "HighMod", "change": "up"})), json!({"data": null}));
    let order_text = fs::read_to_string(fixture.home().join("mod-order.txt")).unwrap();
    assert!(order_text.contains("-Visual_separator"), "{order_text}");
    let rows = fnv_install::mod_order::read_mod_order(&order_text);
    let mod_names: Vec<_> = rows.iter().filter(|r| !r.separator).map(|r| (r.name.as_str(), r.on)).collect();
    assert_eq!(mod_names, vec![("HighMod", true), ("LowMod", true)]);

    // Toggle LowMod off: mod-order.txt records -LowMod, Low.esp is unticked in plugins.txt,
    // Start omits LowMod, and trying to tick Low.esp while LowMod is off is refused.
    assert_eq!(fixture.call(json!({"action": "mod_folder", "name": "LowMod", "change": "toggle"})), json!({"data": null}));
    let model = fixture.call(json!({"action": "mods"}))["data"].clone();
    assert_eq!(model["modFolders"], json!([
        {"name": "HighMod", "enabled": true, "pluginCount": 1, "kind": ""},
        {"name": "LowMod", "enabled": false, "pluginCount": 1, "kind": ""}
    ]));
    let low_entry = model["entries"].as_array().unwrap().iter().find(|e| e["name"] == "Low.esp").unwrap();
    assert_eq!(low_entry["active"], false);
    assert!(fixture.call(json!({"action": "plugin", "name": "Low.esp", "change": "toggle"}))["error"].is_string());

    let start_args = fixture.call(json!({"action": "start", "resume": false}))["data"].as_array().unwrap().clone();
    assert_eq!(
        start_args,
        vec![json!("--play"), json!("--menu"), json!("--mod-layer"), json!(mods.join("HighMod").to_str().unwrap()), json!("--android-player-start")]
    );

    // Toggle LowMod back on: Low.esp is active again and LowMod returns to --mod-layer.
    assert_eq!(fixture.call(json!({"action": "mod_folder", "name": "LowMod", "change": "toggle"})), json!({"data": null}));
    let model = fixture.call(json!({"action": "mods"}))["data"].clone();
    let low_entry = model["entries"].as_array().unwrap().iter().find(|e| e["name"] == "Low.esp").unwrap();
    assert_eq!(low_entry["active"], true);

    // Toggle both off: --no-mod-layers emitted and neither mod plugin is active.
    assert_eq!(fixture.call(json!({"action": "mod_folder", "name": "LowMod", "change": "toggle"})), json!({"data": null}));
    assert_eq!(fixture.call(json!({"action": "mod_folder", "name": "HighMod", "change": "toggle"})), json!({"data": null}));
    assert_eq!(
        fixture.call(json!({"action": "start", "resume": false}))["data"],
        json!(["--play", "--menu", "--no-mod-layers", "--android-player-start"])
    );
    let plugins_txt = fs::read_to_string(home.plugins_file()).unwrap();
    assert!(!plugins_txt.contains("*Low.esp") && !plugins_txt.contains("*High.esp"), "{plugins_txt}");
}

#[test]
fn import_mod_unpacks_zip_and_folder_updates_plugins_and_rejects_zip_slip() {
    use std::io::Write;
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);

    // 1. Zip archive with nested wrapper + Data/ folder + plugin + asset.
    let zip_path = fixture.0.join("CoolMod.zip");
    {
        let f = fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("CoolMod-1.0/Data/Cool.esp", opts).unwrap();
        zip.write_all(b"TES4").unwrap();
        zip.start_file("CoolMod-1.0/Data/textures/a.dds", opts).unwrap();
        zip.write_all(b"DDS ").unwrap();
        zip.finish().unwrap();
    }
    let reply = fixture.call(json!({"action": "import_mod", "path": zip_path}));
    assert_eq!(reply["data"]["name"], "CoolMod");
    assert_eq!(reply["data"]["plugins"], json!(["Cool.esp"]));
    let home = EngineHome::new(fixture.home());
    assert!(home.mods().join("CoolMod/Cool.esp").is_file());
    assert!(home.mods().join("CoolMod/textures/a.dds").is_file());

    // 2. Plain directory import with meshes + plugin.
    let folder_src = fixture.0.join("LoosePack");
    fs::create_dir_all(folder_src.join("meshes")).unwrap();
    fs::write(folder_src.join("meshes/item.nif"), b"Gamebryo").unwrap();
    fs::write(folder_src.join("Loose.esp"), b"TES4").unwrap();
    let reply2 = fixture.call(json!({"action": "import_mod", "path": folder_src}));
    assert_eq!(reply2["data"]["name"], "LoosePack");
    assert!(home.mods().join("LoosePack/meshes/item.nif").is_file());

    // Both plugins are added and enabled in plugins.txt, and Start layers CoolMod then LoosePack.
    let plugins_txt = fs::read_to_string(home.plugins_file()).unwrap();
    assert!(plugins_txt.contains("*Cool.esp"), "{plugins_txt}");
    assert!(plugins_txt.contains("*Loose.esp"), "{plugins_txt}");
    let start_args = fixture.call(json!({"action": "start", "resume": false}))["data"].as_array().unwrap().clone();
    assert_eq!(
        start_args,
        vec![
            json!("--play"),
            json!("--menu"),
            json!("--mod-layer"),
            json!(home.mods().join("CoolMod").to_str().unwrap()),
            json!("--mod-layer"),
            json!(home.mods().join("LoosePack").to_str().unwrap()),
            json!("--android-player-start"),
        ]
    );

    // 3. Duplicate name without replace fails; with replace succeeds.
    assert!(fixture.call(json!({"action": "import_mod", "path": zip_path}))["error"].is_string());
    assert_eq!(fixture.call(json!({"action": "import_mod", "path": zip_path, "replace": true}))["data"]["name"], "CoolMod");

    // 4. Zip-slip traversal entry is refused without writing outside or creating a mod folder.
    let evil_zip = fixture.0.join("EvilMod.zip");
    {
        let f = fs::File::create(&evil_zip).unwrap();
        let mut zip = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("../escape.esp", opts).unwrap();
        zip.write_all(b"BAD").unwrap();
        zip.finish().unwrap();
    }
    let err = fixture.call(json!({"action": "import_mod", "path": evil_zip}));
    assert!(err["error"].is_string(), "{err}");
    assert!(!home.mods().join("EvilMod").exists());
    assert!(!fixture.0.join("escape.esp").exists());

    // 5. Unsupported 7z magic header is refused cleanly.
    let sevenz = fixture.0.join("Packed.7z");
    fs::write(&sevenz, b"7z\xBC\xAF\x27\x1C\x00\x04").unwrap();
    assert!(fixture.call(json!({"action": "import_mod", "path": sevenz}))["error"].as_str().unwrap().contains("not supported on Android"));

    // 6. Folder with no game files is refused cleanly.
    let readme_only = fixture.0.join("JustDocs");
    fs::create_dir_all(&readme_only).unwrap();
    fs::write(readme_only.join("readme.txt"), b"hello").unwrap();
    assert!(fixture.call(json!({"action": "import_mod", "path": readme_only}))["error"].is_string());
}

#[test]
fn import_mod_case_variant_collision_rejects_and_replaces_cleanly() {
    let fixture = Fixture::new();
    let root = fixture.copy();
    fixture.select(&root);
    let home = EngineHome::new(fixture.home());

    let v1 = fixture.0.join("src_v1");
    fs::create_dir_all(v1.join("textures")).unwrap();
    fs::write(v1.join("Old.esp"), b"TES4v1").unwrap();
    fs::write(v1.join("textures/old.dds"), b"DDS1").unwrap();

    let res1 = fixture.call(json!({"action": "import_mod", "path": v1, "name": "CoolMod"}));
    assert_eq!(res1["data"]["name"], "CoolMod");
    assert!(home.mods().join("CoolMod/Old.esp").is_file());

    let v2 = fixture.0.join("src_v2");
    fs::create_dir_all(v2.join("textures")).unwrap();
    fs::write(v2.join("New.esp"), b"TES4v2").unwrap();
    fs::write(v2.join("textures/new.dds"), b"DDS2").unwrap();

    // Case-only duplicate with replace=false must reject and name the existing folder.
    let rejected = fixture.call(json!({
        "action": "import_mod",
        "path": v2,
        "name": "coolmod",
        "replace": false
    }));
    let err = rejected["error"].as_str().unwrap();
    assert!(err.contains("CoolMod"), "expected existing folder name in error: {err}");
    assert!(home.mods().join("CoolMod/Old.esp").is_file());

    // Case-only duplicate with replace=true must atomically replace with one directory.
    let replaced = fixture.call(json!({
        "action": "import_mod",
        "path": v2,
        "name": "coolmod",
        "replace": true
    }));
    assert_eq!(replaced["data"]["name"], "coolmod");
    assert_eq!(replaced["data"]["plugins"], json!(["New.esp"]));

    let mod_entries: Vec<String> = fs::read_dir(home.mods())
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.'))
        .collect();
    assert_eq!(mod_entries, vec!["coolmod".to_string()]);
    assert!(home.mods().join("coolmod/New.esp").is_file());
    assert!(home.mods().join("coolmod/textures/new.dds").is_file());
    assert!(!home.mods().join("coolmod/Old.esp").exists());

    let order = fs::read_to_string(fixture.home().join("mod-order.txt")).unwrap();
    assert_eq!(order.matches("coolmod").count(), 1, "{order}");
    assert!(!order.contains("CoolMod"), "{order}");
}

#[test]
fn import_mod_failed_replacement_restores_previous_mod_and_preserves_unrestorable_backup() {
    // A. Real-FS metadata failure (plugins.txt is a directory) rolls back both the replaced
    //    folder and mod-order.txt without deleting the previous mod.
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        fixture.select(&root);
        let home = EngineHome::new(fixture.home());

        let v1 = fixture.0.join("v1");
        fs::create_dir_all(v1.join("textures")).unwrap();
        fs::write(v1.join("Old.esp"), b"TES4_OLD").unwrap();
        fs::write(v1.join("textures/old.dds"), b"OLD_DDS").unwrap();
        assert_eq!(
            fixture.call(json!({"action": "import_mod", "path": v1, "name": "CoolMod"}))["data"]["name"],
            "CoolMod"
        );
        fs::write(fixture.home().join("mod-order.txt"), "-CoolMod\n").unwrap();

        // Force metadata update failure after moving/installing dest.
        fs::remove_file(home.plugins_file()).unwrap();
        fs::create_dir_all(home.plugins_file()).unwrap();

        let v2 = fixture.0.join("v2");
        fs::create_dir_all(v2.join("textures")).unwrap();
        fs::write(v2.join("New.esp"), b"TES4_NEW").unwrap();
        fs::write(v2.join("textures/new.dds"), b"NEW_DDS").unwrap();

        let failed = fixture.call(json!({
            "action": "import_mod",
            "path": v2,
            "name": "coolmod",
            "replace": true
        }));
        assert!(failed["error"].is_string(), "{failed}");
        assert_eq!(fs::read(home.mods().join("CoolMod/Old.esp")).unwrap(), b"TES4_OLD");
        assert_eq!(fs::read(home.mods().join("CoolMod/textures/old.dds")).unwrap(), b"OLD_DDS");
        assert!(!home.mods().join("CoolMod/New.esp").exists());
        assert_eq!(fs::read_to_string(fixture.home().join("mod-order.txt")).unwrap(), "-CoolMod\n");
        let staging_leftovers: Vec<_> = fs::read_dir(home.mods().join(".nvf-installing"))
            .unwrap()
            .flatten()
            .collect();
        assert!(staging_leftovers.is_empty(), "expected clean staging dir after successful rollback");
    }

    // B. When moving stage_out -> dest fails AND restoring backup -> original fails,
    //    the backup must remain on disk and its path must be reported in the error.
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        fixture.select(&root);
        let home = EngineHome::new(fixture.home());

        let v1 = fixture.0.join("v1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(v1.join("Old.esp"), b"TES4_BACKUP_KEEP").unwrap();
        assert_eq!(
            fixture.call(json!({"action": "import_mod", "path": v1, "name": "KeepMod"}))["data"]["name"],
            "KeepMod"
        );

        let v2 = fixture.0.join("v2");
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join("New.esp"), b"TES4_V2").unwrap();

        let mut step = 0usize;
        let mut recorded_backup: Option<PathBuf> = None;
        let err = mods::import_mod_with_rename(
            &home,
            None,
            "",
            &v2,
            Some("KeepMod"),
            true,
            &mut |from, to| {
                step += 1;
                match step {
                    1 => {
                        recorded_backup = Some(to.to_path_buf());
                        fs::rename(from, to)
                    }
                    2 => Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "simulated install failure")),
                    3 => Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "simulated restore failure")),
                    _ => unreachable!("unexpected rename step {step}"),
                }
            },
        )
        .unwrap_err();

        let backup_path = recorded_backup.expect("backup path should be captured");
        assert!(err.contains(&backup_path.display().to_string()), "error must name preserved backup: {err}");
        assert_eq!(fs::read(backup_path.join("Old.esp")).unwrap(), b"TES4_BACKUP_KEEP");
        let non_backup_staging: Vec<_> = fs::read_dir(home.mods().join(".nvf-installing"))
            .unwrap()
            .flatten()
            .filter(|e| e.path() != backup_path)
            .collect();
        assert!(non_backup_staging.is_empty(), "stage_dir must still be cleaned up");
    }

    // C. When metadata update fails after installing dest, and restoring backup -> original fails,
    //    the backup must likewise be preserved and named in the error.
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        fixture.select(&root);
        let home = EngineHome::new(fixture.home());

        let v1 = fixture.0.join("v1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(v1.join("Old.esp"), b"TES4_META_KEEP").unwrap();
        assert_eq!(
            fixture.call(json!({"action": "import_mod", "path": v1, "name": "MetaKeep"}))["data"]["name"],
            "MetaKeep"
        );
        fs::remove_file(home.plugins_file()).unwrap();
        fs::create_dir_all(home.plugins_file()).unwrap();

        let v2 = fixture.0.join("v2");
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join("New.esp"), b"TES4_V2").unwrap();

        let mut step = 0usize;
        let mut recorded_backup: Option<PathBuf> = None;
        let err = mods::import_mod_with_rename(
            &home,
            None,
            "",
            &v2,
            Some("MetaKeep"),
            true,
            &mut |from, to| {
                step += 1;
                match step {
                    1 => {
                        recorded_backup = Some(to.to_path_buf());
                        fs::rename(from, to)
                    }
                    2 | 3 => fs::rename(from, to),
                    4 => Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "simulated meta restore failure")),
                    _ => unreachable!("unexpected rename step {step}"),
                }
            },
        )
        .unwrap_err();

        let backup_path = recorded_backup.expect("backup path should be captured");
        assert!(err.contains(&backup_path.display().to_string()), "error must name preserved backup: {err}");
        assert_eq!(fs::read(backup_path.join("Old.esp")).unwrap(), b"TES4_META_KEEP");
    }
}

#[test]
fn import_mod_surfaces_metadata_rollback_errors_and_still_attempts_both_files() {
    // 1. Direct FileSnapshot::restore error propagation (write_whole failure & guard_write refusal).
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        let game = GameInstall::open(&root).unwrap();

        let target = fixture.0.join("mod-order.txt");
        fs::write(&target, b"-Original\n").unwrap();
        let snap = mods::FileSnapshot::capture(target.clone()).unwrap();
        fs::remove_file(&target).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("nonempty"), b"x").unwrap();
        let write_err = snap.restore(None).unwrap_err();
        assert!(
            write_err.contains("mod-order.txt"),
            "expected path in write_whole restore error: {write_err}"
        );

        let inside_game = root.join("Data/mod-order.txt");
        fs::write(&inside_game, b"-Original\n").unwrap();
        let guarded = mods::FileSnapshot::capture(inside_game).unwrap();
        let guard_err = guarded.restore(Some(&game)).unwrap_err();
        assert!(!guard_err.is_empty(), "guard_write refusal must propagate");
    }

    // 2. When mod-order.txt rollback fails, the error includes both original and rollback failures,
    //    and plugins.txt restoration is still attempted.
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        fixture.select(&root);
        let home = EngineHome::new(fixture.home());

        let v1 = fixture.0.join("v1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(v1.join("Old.esp"), b"TES4_V1").unwrap();
        assert_eq!(
            fixture.call(json!({"action": "import_mod", "path": v1, "name": "RollMod"}))["data"]["name"],
            "RollMod"
        );
        fs::write(fixture.home().join("mod-order.txt"), "-RollMod\n").unwrap();
        fs::remove_file(home.plugins_file()).unwrap();
        fs::create_dir_all(home.plugins_file()).unwrap();
        let expected_orig = fs::read_to_string(home.plugins_file()).unwrap_err().to_string();

        let v2 = fixture.0.join("v2");
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join("New.esp"), b"TES4_V2").unwrap();

        let mut restored_paths = Vec::new();
        let err = mods::import_mod_with_hooks(
            &home,
            None,
            "",
            &v2,
            Some("RollMod"),
            true,
            &mut |from, to| fs::rename(from, to),
            &mut |snap, g| {
                restored_paths.push(snap.path().file_name().unwrap().to_string_lossy().into_owned());
                if snap.path().file_name().and_then(|n| n.to_str()) == Some("mod-order.txt") {
                    Err("simulated mod-order write failure".into())
                } else {
                    snap.restore(g)
                }
            },
        )
        .unwrap_err();

        assert_eq!(restored_paths, vec!["mod-order.txt", "plugins.txt"]);
        assert!(err.contains("mod-order.txt rollback failed: simulated mod-order write failure"), "{err}");
        assert!(err.contains(&expected_orig), "original metadata failure must remain in error: {err}");
        assert_eq!(fs::read(home.mods().join("RollMod/Old.esp")).unwrap(), b"TES4_V1");
    }

    // 3. When plugins.txt rollback fails, mod-order.txt is still restored on disk and the error
    //    surfaces both the original failure and the plugins.txt rollback failure.
    {
        let fixture = Fixture::new();
        let root = fixture.copy();
        fixture.select(&root);
        let home = EngineHome::new(fixture.home());

        let v1 = fixture.0.join("v1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(v1.join("Old.esp"), b"TES4_V1").unwrap();
        assert_eq!(
            fixture.call(json!({"action": "import_mod", "path": v1, "name": "RollMod2"}))["data"]["name"],
            "RollMod2"
        );
        fs::write(fixture.home().join("mod-order.txt"), "-RollMod2\n").unwrap();
        fs::remove_file(home.plugins_file()).unwrap();
        fs::create_dir_all(home.plugins_file()).unwrap();
        let expected_orig = fs::read_to_string(home.plugins_file()).unwrap_err().to_string();

        let v2 = fixture.0.join("v2");
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join("New.esp"), b"TES4_V2").unwrap();

        let err = mods::import_mod_with_hooks(
            &home,
            None,
            "",
            &v2,
            Some("RollMod2"),
            true,
            &mut |from, to| fs::rename(from, to),
            &mut |snap, g| {
                if snap.path().file_name().and_then(|n| n.to_str()) == Some("plugins.txt") {
                    Err("simulated plugins.txt restore failure".into())
                } else {
                    snap.restore(g)
                }
            },
        )
        .unwrap_err();

        assert!(err.contains("plugins.txt rollback failed: simulated plugins.txt restore failure"), "{err}");
        assert!(err.contains(&expected_orig), "original metadata failure must remain in error: {err}");
        assert_eq!(fs::read_to_string(fixture.home().join("mod-order.txt")).unwrap(), "-RollMod2\n");
        assert_eq!(fs::read(home.mods().join("RollMod2/Old.esp")).unwrap(), b"TES4_V1");
    }
}
