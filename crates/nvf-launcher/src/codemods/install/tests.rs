use super::*;
use crate::codemods::needs::switched_on;
use zip::write::SimpleFileOptions;

struct Home(EngineHome);

impl Home {
    fn new() -> Self {
        let home = EngineHome::new(
            std::env::temp_dir().join(format!("nvf-codemods-test-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir(&home.root).unwrap();
        Self(home)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.root);
    }
}

impl Home {
    fn switches(&self) -> PathBuf {
        self.0.root.join(SWITCHES)
    }

    fn switch(&self, id: &str) -> Option<String> {
        ini_get(&fs::read_to_string(self.switches()).unwrap(), "CodeMods", id)
    }
}

fn fixture_toml(version: &str) -> String {
    format!(
        r#"id = "test-mod"
name = "Test Mod"
api = "0.1"
version = "{version}"
component = "mod.wasm"
function-prefix = "Test_"
description = "Fixture"
license = "MIT"
authors = ["Test Author"]
permissions = ["visual.bones"]
[load]
requires = [{{id = "missing-mod", version = ">=1.0"}}]
after = ["not-required"]
plugins = ["Required.esp"]
"#
    )
}

#[test]
fn settings_discovery_needs_a_package_manifest() {
    let home = Home::new();
    let root = home.0.root.join("codemods");
    assert!(!contains_package_manifest(&root));
    let package = root.join("test-mod");
    fs::create_dir_all(&package).unwrap();
    assert!(!contains_package_manifest(&root));
    fs::write(package.join("codemod.toml"), fixture_toml("1.0")).unwrap();
    assert!(contains_package_manifest(&root));
}

const WASM: &[u8] = b"\0asm\x0d\0\x01\0";

fn zip(write: impl FnOnce(&mut zip::ZipWriter<Cursor<Vec<u8>>>)) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write(&mut archive);
    archive.finish().unwrap().into_inner()
}

fn fixture_zip(toml: &str) -> Vec<u8> {
    zip_with_component(toml, "mod.wasm", SimpleFileOptions::default(), |archive| {
        archive.write_all(WASM).unwrap();
    })
}

fn zip_with_component(
    toml: &str,
    name: &str,
    options: SimpleFileOptions,
    write_component: impl FnOnce(&mut zip::ZipWriter<Cursor<Vec<u8>>>),
) -> Vec<u8> {
    zip(|archive| {
        archive
            .start_file("codemod.toml", SimpleFileOptions::default())
            .unwrap();
        archive.write_all(toml.as_bytes()).unwrap();
        archive.start_file(name, options).unwrap();
        write_component(archive);
    })
}

fn fixture_release(repo: &Repo, toml: &str, bytes: &[u8]) -> (Release, String) {
    let manifest: Manifest = fnv_util::parse_toml(toml).unwrap();
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let tag = format!("v{}", manifest.info.version);
    let asset = "test-mod.zip";
    let download_url = repo.asset(&tag, asset);
    let sums = format!("{sha256}  {asset}\n");
    let requires = manifest.requires();
    (
        Release {
            info: manifest.info,
            requires,
            after: manifest.load.after,
            plugins: manifest.load.plugins,
            tier: Tier::Visual,
            tag,
            download_url,
            sha256,
            size_bytes: bytes.len() as u64,
            changelog: "Fixture release".into(),
        },
        sums,
    )
}

#[test]
fn registry_persists_repositories_and_trust_is_bound_to_the_stock_name() {
    let home = Home::new();
    let stock = sources(&home.0).unwrap().pop().unwrap();
    assert_eq!(stock.0, OFFICIAL);
    assert_eq!(stock.trust(), SourceTrust::OfficialVerified);
    assert!(stock.verified());
    assert!(remove_repo(&home.0, &stock).is_err());
    assert!(add_repo(&home.0, Repo(OFFICIAL.to_ascii_lowercase())).is_err());

    let third_party = Repo::try_from("Other/Catalog".to_string()).unwrap();
    assert_eq!(third_party.trust(), SourceTrust::ThirdParty);
    assert!(!third_party.verified());
    add_repo(&home.0, third_party.clone()).unwrap();
    assert_eq!(sources(&home.0).unwrap(), [stock, third_party.clone()]);
    assert!(add_repo(&home.0, Repo("other/catalog".into())).is_err());
    remove_repo(&home.0, &third_party).unwrap();
    assert_eq!(sources(&home.0).unwrap().len(), 1);
}

#[test]
fn install_update_pin_rollback_uninstall_only_touches_home_packages() {
    let home = Home::new();
    let game = home.0.root.join("fake-original").join("Data");
    let manual = game.join("NVForever/CodeMods/test-mod");
    fs::create_dir_all(&manual).unwrap();
    fs::write(manual.join("codemod.toml"), fixture_toml("0.9.0")).unwrap();
    fs::create_dir(home.0.saves()).unwrap();
    let save = home.0.saves().join("fixture.nvsave");
    fs::write(&save, b"code-mod storage").unwrap();
    fs::write(
        home.0.config_file(),
        "[Other]\r\nKeep=1\r\n[CodeMods]\r\nEnabled=1\r\n",
    )
    .unwrap();
    let settings = fs::read(home.0.config_file()).unwrap();
    let on = "[other-mod]\nspeed=2\n[CodeMods]\nother-mod=1\ntest-mod=1\n[CodeModPermissions]\ntest-mod=visual.bones\n";
    fs::write(home.switches(), on).unwrap();

    let repo = Repo("Community/CodeMods".into());
    let id = "test-mod";
    let target = home.0.root.join("codemods").join(id);
    let make = |version| {
        let toml = fixture_toml(version);
        let bytes = fixture_zip(&toml);
        let (release, sums) = fixture_release(&repo, &toml, &bytes);
        (release, sums, bytes)
    };
    let (old, old_sums, old_bytes) = make("1.0.0");
    let (new, new_sums, new_bytes) = make("2.0.0");
    let apply = |release, previous, pin, sums: &str, bytes: &[u8]| {
        install_bytes(
            &home.0,
            &repo,
            id,
            release,
            previous,
            pin,
            &[],
            sums.as_bytes(),
            bytes,
        )
    };

    apply(&old, None, false, &old_sums, &old_bytes).unwrap();
    assert_eq!(home.switch(id).as_deref(), Some("0"));
    assert_eq!(home.switch("other-mod").as_deref(), Some("1"));
    let ini = fs::read_to_string(home.switches()).unwrap();
    assert_eq!(ini_get(&ini, "other-mod", "speed").as_deref(), Some("2"));
    let one = receipt(&target).unwrap().unwrap();
    assert_eq!(one.version, "1.0.0");
    fs::write(home.switches(), on).unwrap();
    // What needs it goes off in the same write.
    install_bytes(
        &home.0,
        &repo,
        id,
        &new,
        Some(&one),
        false,
        &["other-mod".to_string()],
        new_sums.as_bytes(),
        &new_bytes,
    )
    .unwrap();
    assert_eq!(home.switch(id).as_deref(), Some("0"));
    assert_eq!(home.switch("other-mod").as_deref(), Some("0"));
    let two = receipt(&target).unwrap().unwrap();
    assert_eq!(two.version, "2.0.0");
    assert!(apply(&old, Some(&one), true, &old_sums, &old_bytes).is_err());

    set_pin(&home.0, id, &two, true).unwrap();
    let two_pinned = receipt(&target).unwrap().unwrap();
    assert!(two_pinned.pinned);
    assert!(apply(&new, Some(&two_pinned), false, &new_sums, &new_bytes).is_err());
    apply(&old, Some(&two_pinned), true, &old_sums, &old_bytes).unwrap();
    let old_pinned = receipt(&target).unwrap().unwrap();
    assert_eq!(old_pinned.version, "1.0.0");
    assert!(old_pinned.pinned);
    set_pin(&home.0, id, &old_pinned, false).unwrap();

    fs::write(home.switches(), on).unwrap();
    uninstall(&home.0, id, &one).unwrap();
    assert!(!target.exists());
    assert_eq!(home.switch(id).as_deref(), Some("0"));
    assert_eq!(fs::read(home.0.config_file()).unwrap(), settings);
    assert_eq!(fs::read(&save).unwrap(), b"code-mod storage");
    assert_eq!(
        fs::read_to_string(manual.join("codemod.toml")).unwrap(),
        fixture_toml("0.9.0")
    );
}

#[test]
fn refuses_checksum_size_manifest_and_api_mismatches_before_installing() {
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0");
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    let apply = |release: &Release, sums: &str, bytes: &[u8]| {
        install_bytes(
            &home.0,
            &repo,
            "test-mod",
            release,
            None,
            false,
            &[],
            sums.as_bytes(),
            bytes,
        )
    };
    let mut tampered_bytes = bytes.clone();
    tampered_bytes[0] ^= 1;
    assert!(apply(&release, &sums, &tampered_bytes)
        .unwrap_err()
        .contains("SHA-256"));
    assert!(apply(&release, &sums, b"wrong length")
        .unwrap_err()
        .contains("size"));
    let wrong_sums = format!("{}  test-mod.zip\n", "a".repeat(64));
    assert!(apply(&release, &wrong_sums, &bytes)
        .unwrap_err()
        .contains("does not agree"));
    let mut wrong = release.clone();
    wrong.info.api = "0.99".into();
    assert!(apply(&wrong, &sums, &bytes)
        .unwrap_err()
        .contains("code-mod API 0.99"));
    wrong.info.api = release.info.api.clone();
    wrong.info.permissions.insert("time.travel".into());
    assert!(apply(&wrong, &sums, &bytes)
        .unwrap_err()
        .contains("time.travel"));
    wrong.info.permissions.clear();
    assert!(apply(&wrong, &sums, &bytes)
        .unwrap_err()
        .contains("manifest does not match"));
    assert!(!home.switches().exists());
    assert!(!home.0.root.join("codemods/test-mod").exists());

    let unknown = toml.replace("[load]", "unexpected = true\n[load]");
    assert!(fnv_util::parse_toml::<Manifest>(&unknown).is_err());
}

#[test]
fn refuses_ambiguous_ini_cross_source_and_unmanaged_directory() {
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0");
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    let id = "test-mod";
    let install = || {
        install_bytes(
            &home.0,
            &repo,
            id,
            &release,
            None,
            false,
            &[],
            sums.as_bytes(),
            &bytes,
        )
    };
    fs::write(
        home.switches(),
        "[CodeMods]\nTest-Mod=1\n[CODEMODS]\ntest-mod=1\n",
    )
    .unwrap();
    assert!(install().unwrap_err().contains("duplicate"));
    fs::write(home.switches(), "").unwrap();

    let target = home.0.root.join("codemods").join(id);
    fs::create_dir_all(&target).unwrap();
    assert!(install().unwrap_err().contains("outside the browser"));
    store_receipt(
        &target,
        &Receipt {
            repo: Repo("Other/Repo".into()),
            version: "1.0.0".into(),
            pinned: false,
            sha256: None,
        },
    )
    .unwrap();
    assert!(install().unwrap_err().contains("different source"));
    assert!(fs::read_to_string(home.switches()).unwrap().is_empty());
}

#[test]
fn detects_missing_inactive_or_wrong_version_requirements_and_plugins() {
    let home = Home::new();
    let toml = fixture_toml("1.0.0");
    let repo = Repo("Community/CodeMods".into());
    let (release, _) = fixture_release(&repo, &toml, &fixture_zip(&toml));
    fs::write(home.0.plugins_file(), "Required.esp\n*Other.esp\n").unwrap();
    let read = || Local::read(&home.0, active_plugins(&home.0, None).unwrap(), None).unwrap();
    let warnings = read().warnings(&release);
    // The rule `>=1.0` in words (#8692).
    assert!(warnings
        .iter()
        .any(|w| w == "Required code mod missing or incompatible: missing-mod (1.0 or later)"));
    assert!(warnings.iter().any(|w| w.contains("Required.esp")));
    let dependency = home.0.root.join("codemods/missing-mod");
    fs::create_dir_all(&dependency).unwrap();
    let write = |version| {
        fs::write(
            dependency.join("codemod.toml"),
            fixture_toml(version).replace("test-mod", "missing-mod"),
        )
        .unwrap()
    };
    write("0.5.0");
    assert!(read().warnings(&release)[0].contains("incompatible"));
    write("1.5.0");
    assert!(read().warnings(&release)[0].contains("disabled"));
    fs::write(home.0.plugins_file(), "*required.ESP\n").unwrap();
    // NVForever.ini does not turn a mod on, nor does a switch without its permissions accepted.
    fs::write(home.0.config_file(), "[CodeMods]\nmissing-mod=1\n").unwrap();
    assert!(read().warnings(&release)[0].contains("disabled"));
    for accepted in ["", "[CodeModPermissions]\nmissing-mod=ui\n"] {
        fs::write(home.switches(), format!("[CodeMods]\nmissing-mod=1\n{accepted}")).unwrap();
        assert!(read().warnings(&release)[0].contains("disabled"));
    }
    let accepted = "[CodeModPermissions]\nmissing-mod=visual.bones\n";
    fs::write(home.switches(), format!("\u{feff}[CodeMods]\nmissing-mod=0\nmissing-mod=1\n{accepted}")).unwrap();
    assert!(read().warnings(&release).is_empty());
}

#[test]
fn a_mod_put_there_by_hand_counts_even_when_the_launcher_cannot_install_it() {
    let home = Home::new();
    let toml = fixture_toml("1.0.0");
    let repo = Repo("Community/CodeMods".into());
    let (release, _) = fixture_release(&repo, &toml, &fixture_zip(&toml));
    let folder = home.0.root.join("codemods/missing-mod");
    fs::create_dir_all(&folder).unwrap();
    // A script mod (no component, a runtime and scripts), with a field this build doesn't know.
    fs::write(
        folder.join("codemod.toml"),
        "id = \"missing-mod\"\nname = \"Scripts\"\nversion = \"1.5.0\"\napi = \"0.3.1\"\n\
         runtime = \"luau\"\nscripts = [\"main.luau\"]\npermissions = [\"visual.bones\"]\n\
         script-permissions = [\"visual.bones\"]\nfuture-field = 1\n",
    )
    .unwrap();
    assert!(read_manifest(&folder).is_err());
    let read = || Local::read(&home.0, active_plugins(&home.0, None).unwrap(), None).unwrap();
    assert!(read().warnings(&release)[0].contains("disabled"));
    fs::write(
        home.switches(),
        "[CodeMods]\nmissing-mod=1\n[CodeModPermissions]\nmissing-mod=visual.bones\n",
    )
    .unwrap();
    assert!(read().warnings(&release).iter().all(|w| !w.contains("missing-mod")));
    // An API this build doesn't know isn't one the game of this build runs, so it doesn't count.
    fs::write(folder.join("codemod.toml"), fs::read_to_string(folder.join("codemod.toml")).unwrap().replace("0.3.1", "9.9")).unwrap();
    assert!(read().warnings(&release)[0].contains("missing"));
}

#[test]
fn a_mod_is_on_only_with_its_present_permissions_accepted() {
    let set = |list: &[&str]| list.iter().map(|p| p.to_string()).collect::<BTreeSet<_>>();
    // As the game writes them (nvf-play's codemods/preferences.rs), nothing to accept included.
    let ini = "[CodeMods]\nplain=1\nasks=1\noff=0\n[CodeModPermissions]\nplain=\nasks=events, game.read\noff=\n";
    assert!(switched_on(ini, "plain", &set(&[])));
    assert!(switched_on(ini, "asks", &set(&["game.read", "events"])));
    assert!(!switched_on(ini, "asks", &set(&["events"])));
    assert!(!switched_on(ini, "asks", &set(&["events", "game.read", "ui"])));
    assert!(!switched_on(ini, "off", &set(&[])));
    assert!(!switched_on(ini, "absent", &set(&[])));
    assert!(!switched_on("[CodeMods]\nplain=1\n", "plain", &set(&[])));
}

#[test]
fn installs_a_compiled_mod_with_the_games_other_manifest_fields() {
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0")
        .replace("component = ", "runtime = \"wasm\"\ncomponent = ")
        .replace(
            "[load]",
            "[limits]\nmotion-workers = 4\n[dependencies]\nhard-dep = \"^1.0\"\nsoft-dep = {version = \"1\", optional = true}\n[load]",
        );
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    let ids: Vec<_> = release.requires.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["missing-mod", "hard-dep"]);
    let home = Home::new();
    let apply = |release: &Release| {
        install_bytes(
            &home.0,
            &repo,
            "test-mod",
            release,
            None,
            false,
            &[],
            sums.as_bytes(),
            &bytes,
        )
    };
    // A catalog that leaves a dependency out does not match the package.
    let mut short = release.clone();
    short.requires.pop();
    assert!(apply(&short).unwrap_err().contains("manifest does not match"));
    apply(&release).unwrap();

    let script = toml.replace("runtime = \"wasm\"", "runtime = \"luau\"");
    fs::write(home.0.root.join("codemods/test-mod/codemod.toml"), script).unwrap();
    assert!(read_manifest(&home.0.root.join("codemods/test-mod")).is_ok(), "a script manifest reads");
}

#[test]
fn installs_a_script_mod_from_a_source() {
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0")
        .replace("component = \"mod.wasm\"\n", "")
        .replace(
            "[load]",
            "runtime = \"luau\"\nscripts = [\"main.luau\"]\nscript-permissions = [\"visual.bones\"]\n[load]",
        );
    let bytes = zip_with_component(&toml, "main.luau", SimpleFileOptions::default(), |archive| {
        archive.write_all(b"print('hello')\n").unwrap();
    });
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    let home = Home::new();
    install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap();
    let installed = home.0.root.join("codemods/test-mod");
    assert_eq!(
        fs::read_to_string(installed.join("main.luau")).unwrap(),
        "print('hello')\n"
    );
    assert!(receipt(&installed).unwrap().is_some(), "the receipt is stored");

    // A declared script missing from the archive is refused.
    let missing = zip(|archive| {
        archive
            .start_file("codemod.toml", SimpleFileOptions::default())
            .unwrap();
        archive.write_all(toml.as_bytes()).unwrap();
    });
    let (release, sums) = fixture_release(&repo, &toml, &missing);
    let home = Home::new();
    assert!(install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &missing,
    )
    .is_err());
}

/// The template leaves `runtime` out of compiled entries, and a package may spell it out.
#[test]
fn an_absent_runtime_and_wasm_are_the_same() {
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0").replace("component = ", "runtime = \"wasm\"\ncomponent = ");
    let bytes = fixture_zip(&toml);
    let (mut release, sums) = fixture_release(&repo, &toml, &bytes);
    release.info.runtime = None;
    let home = Home::new();
    install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap();
}

#[test]
fn script_files_are_held_to_the_games_sizes_and_encoding() {
    let repo = Repo("Community/CodeMods".into());
    let install = |files: &[(String, Vec<u8>)]| {
        let names = files
            .iter()
            .map(|(name, _)| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let toml = fixture_toml("1.0.0")
            .replace("component = \"mod.wasm\"\n", "")
            .replace("[load]", &format!("runtime = \"luau\"\nscripts = [{names}]\n[load]"));
        let bytes = zip(|archive| {
            archive
                .start_file("codemod.toml", SimpleFileOptions::default())
                .unwrap();
            archive.write_all(toml.as_bytes()).unwrap();
            for (name, data) in files {
                archive
                    .start_file(name.as_str(), SimpleFileOptions::default())
                    .unwrap();
                archive.write_all(data).unwrap();
            }
        });
        let (release, sums) = fixture_release(&repo, &toml, &bytes);
        let home = Home::new();
        install_bytes(
            &home.0,
            &repo,
            "test-mod",
            &release,
            None,
            false,
            &[],
            sums.as_bytes(),
            &bytes,
        )
    };
    let script = |i: usize, size: usize| (format!("s{i}.lua"), vec![b' '; size]);
    let full: Vec<_> = (0..4).map(|i| script(i, 128 * 1024)).collect();
    install(&full).unwrap();

    let error = install(&[script(0, 128 * 1024 + 1)]).unwrap_err();
    assert!(error.contains("s0.lua exceeds 131072 bytes"), "{error}");

    let mut over = full.clone();
    over.push(script(4, 1));
    let error = install(&over).unwrap_err();
    assert!(error.contains("together exceed 524288 bytes"), "{error}");

    let error = install(&[("bad.lua".to_string(), vec![0xff, 0xfe])]).unwrap_err();
    assert!(error.contains("bad.lua is not valid UTF-8"), "{error}");
}

#[test]
fn zip_rejects_unsafe_paths_links_case_aliases_and_special_files() {
    for name in [
        "../escaped",
        "/absolute",
        "C:/absolute",
        "ui/../../escaped",
        "ui\\escape",
        "CON.txt",
        "bad. ",
        ".nvforever-source.json",
        ".nvforever-source.sha256",
    ] {
        let home = Home::new();
        let bytes = zip(|archive| {
            archive
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(b"refuse").unwrap();
        });
        assert!(
            unpack(&bytes, &home.0.root).unwrap_err().contains("Unsafe"),
            "accepted {name:?}"
        );
        assert_eq!(fs::read_dir(&home.0.root).unwrap().count(), 0);
    }
    let home = Home::new();
    let symlink = zip(|archive| {
        archive
            .add_symlink("manifest-link", "../outside", SimpleFileOptions::default())
            .unwrap()
    });
    assert!(unpack(&symlink, &home.0.root)
        .unwrap_err()
        .contains("Unsafe"));
    let aliases = zip(|archive| {
        archive
            .start_file("Ui/a.xml", SimpleFileOptions::default())
            .unwrap();
        archive
            .start_file("ui/b.xml", SimpleFileOptions::default())
            .unwrap();
    });
    assert!(unpack(&aliases, &home.0.root)
        .unwrap_err()
        .contains("conflicting paths"));
}

#[test]
fn zip_rejects_excess_file_count_and_extracted_size() {
    let home = Home::new();
    let many = zip(|archive| {
        for i in 0..=MAX_FILES {
            archive
                .start_file(format!("file-{i}"), SimpleFileOptions::default())
                .unwrap();
        }
    });
    assert!(unpack(&many, &home.0.root)
        .unwrap_err()
        .contains("file count"));

    let mut oversized = zip(|archive| {
        archive
            .start_file("bomb", SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"small").unwrap();
    });
    // The central directory declares the expanded size. Reject it before writing the file.
    let offset = oversized
        .windows(4)
        .position(|b| b == b"PK\x01\x02")
        .unwrap()
        + 24;
    oversized[offset..offset + 4].copy_from_slice(&((MAX_EXPANDED + 1) as u32).to_le_bytes());
    assert!(unpack(&oversized, &home.0.root)
        .unwrap_err()
        .contains("size limit"));
    assert_eq!(fs::read_dir(&home.0.root).unwrap().count(), 0);
}

#[test]
fn interrupted_directory_swap_restores_the_previous_install_on_open() {
    let home = Home::new();
    let root = home.0.root.join("codemods");
    let state = home.0.root.join(BROWSER);
    let stage = state.join("staging");
    let previous = state.join("previous-test-mod");
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(&stage).unwrap();
    fs::create_dir_all(&previous).unwrap();
    fs::write(previous.join("codemod.toml"), fixture_toml("1.0.0")).unwrap();
    fs::write(stage.join("codemod.toml"), fixture_toml("2.0.0")).unwrap();
    recover_pending(&home.0).unwrap();
    assert_eq!(
        read_manifest(&root.join("test-mod")).unwrap().info.version,
        "1.0.0"
    );
    assert!(!previous.exists());
    assert!(!stage.exists());
}

#[test]
fn settings_save_racing_an_update_or_rollback_keeps_the_new_version_disabled() {
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let id = "test-mod";
    let target = home.0.root.join("codemods").join(id);
    let package = |version| {
        let toml = fixture_toml(version);
        let bytes = fixture_zip(&toml);
        let (release, sums) = fixture_release(&repo, &toml, &bytes);
        (release, sums, bytes)
    };
    let v1 = package("1.0.0");
    let v2 = package("2.0.0");
    let apply =
        |(release, sums, bytes): &(Release, String, Vec<u8>), previous: Option<&Receipt>, pin| {
            install_bytes(
                &home.0,
                &repo,
                id,
                release,
                previous,
                pin,
                &[],
                sums.as_bytes(),
                bytes,
            )
        };
    apply(&v1, None, false).unwrap();
    for (next, pin) in [(&v2, false), (&v1, true)] {
        let ini = fs::read_to_string(home.switches()).unwrap();
        fs::write(home.switches(), ini_set(&ini, "CodeMods", id, "1")).unwrap();
        let old = receipt(&target).unwrap().unwrap();
        let attempt = || apply(next, Some(&old), pin);

        crate::launch::write_ini(&home.0, true, |current| {
            // Settings and installs take the same lock, so neither writes over the other.
            let concurrent = std::thread::scope(|scope| scope.spawn(attempt).join().unwrap());
            assert!(concurrent.unwrap_err().contains("busy"));
            ini_set(&current, "Launcher", "News", "0")
        })
        .unwrap();
        attempt().unwrap();
        let new = receipt(&target).unwrap().unwrap();
        assert_eq!(new.version, next.0.info.version);
        assert_eq!(home.switch(id).as_deref(), Some("0"));
    }
}

#[test]
fn install_refuses_a_data_package_and_preserves_the_enabled_entry() {
    let home = Home::new();
    let game = home.0.root.join("original-install");
    let manual = game.join("Data/NVForever/CodeMods/test-mod");
    fs::create_dir_all(&manual).unwrap();
    fs::write(game.join("Data/FalloutNV.esm"), [1]).unwrap();
    let old_manifest = fixture_toml("1.0.0");
    fs::write(manual.join("codemod.toml"), &old_manifest).unwrap();
    fs::write(manual.join("mod.wasm"), WASM).unwrap();
    let ini = format!(
        "[Game]\r\nPath={}\r\n[CodeMods]\r\ntest-mod=1\r\n",
        game.display()
    );
    fs::write(home.0.config_file(), &ini).unwrap();

    let local = Local::read(&home.0, BTreeSet::new(), Some(&game.join("Data"))).unwrap();
    assert_eq!(local.installed.get("test-mod"), Some(&None));

    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("2.0.0");
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    let error = install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap_err();
    assert!(error.contains("already exists under Data/NVForever/CodeMods"));
    assert_eq!(fs::read_to_string(home.0.config_file()).unwrap(), ini);
    assert_eq!(
        fs::read_to_string(manual.join("codemod.toml")).unwrap(),
        old_manifest
    );
    assert_eq!(fs::read(manual.join("mod.wasm")).unwrap(), WASM);
    assert!(!home.0.root.join("codemods").exists());
}

#[test]
fn installing_leaves_the_games_settings_file_alone() {
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0");
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    // With no NVForever.ini yet, the game's own first start still makes it.
    for initial in [None, Some("[Game]\nFirstStart=1\n")] {
        let home = Home::new();
        if let Some(ini) = initial {
            fs::write(home.0.config_file(), ini).unwrap();
        }
        install_bytes(
            &home.0,
            &repo,
            "test-mod",
            &release,
            None,
            false,
            &[],
            sums.as_bytes(),
            &bytes,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(home.0.config_file()).ok().as_deref(),
            initial
        );
        assert_eq!(home.switch("test-mod").as_deref(), Some("0"));
    }
}

#[test]
fn rejects_raw_duplicate_zip_names_before_extraction() {
    let home = Home::new();
    let mut bytes = zip(|writer| {
        for name in ["entry-a", "entry-b"] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(name.as_bytes()).unwrap();
        }
    });
    // The two name records are the local and central headers. Leave the contents alone.
    let mut renamed = 0;
    for offset in 0..bytes.len() - 7 {
        if &bytes[offset..offset + 7] == b"entry-b"
            && offset >= 30
            && (&bytes[offset - 30..offset - 26] == b"PK\x03\x04"
                || offset >= 46 && &bytes[offset - 46..offset - 42] == b"PK\x01\x02")
        {
            bytes[offset + 6] = b'a';
            renamed += 1;
        }
    }
    assert_eq!(renamed, 2);
    assert!(check_central_directory(&bytes)
        .unwrap_err()
        .contains("duplicate names"));
    assert!(unpack(&bytes, &home.0.root)
        .unwrap_err()
        .contains("duplicate names"));
    assert_eq!(fs::read_dir(&home.0.root).unwrap().count(), 0);
}

#[test]
fn rejects_a_zip_that_understates_its_raw_entry_count() {
    let home = Home::new();
    let mut bytes = zip(|writer| {
        for i in 0..=MAX_FILES {
            writer
                .start_file(format!("entry-{i}"), SimpleFileOptions::default())
                .unwrap();
        }
    });
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    let error = check_central_directory(&bytes).unwrap_err();
    assert!(error.contains("file count"), "{error}");
    bytes[end + 8..end + 12].copy_from_slice(&[1, 0, 1, 0]);
    let error = check_central_directory(&bytes).unwrap_err();
    assert!(error.contains("file count"), "{error}");
    let error = unpack(&bytes, &home.0.root).unwrap_err();
    assert!(error.contains("file count"), "{error}");
    assert_eq!(fs::read_dir(&home.0.root).unwrap().count(), 0);
}

#[test]
fn validates_a_zip64_footer_and_bounds_its_count_before_indexing() {
    let home = Home::new();
    let mut bytes = fixture_zip(&fixture_toml("1.0.0"));
    let record_offset = bytes.len() - 22;
    let mut classic_footer = bytes.split_off(record_offset);
    let directory_size = u32::from_le_bytes(zip_field(&classic_footer, 12));
    let directory_start = u32::from_le_bytes(zip_field(&classic_footer, 16));
    classic_footer[8..20].fill(0xff);

    bytes.extend(b"PK\x06\x06");
    bytes.extend(44u64.to_le_bytes()); // ZIP64 footer payload, excluding signature and size.
    bytes.extend([45, 0, 45, 0]); // Versions made by and needed to extract.
    bytes.extend([0; 8]); // Single-disk archive.
    bytes.extend(2u64.to_le_bytes()); // Entries on this disk.
    bytes.extend(2u64.to_le_bytes()); // Total entries.
    bytes.extend(u64::from(directory_size).to_le_bytes());
    bytes.extend(u64::from(directory_start).to_le_bytes());
    bytes.extend(b"PK\x06\x07");
    bytes.extend(0u32.to_le_bytes()); // Disk with the ZIP64 footer.
    bytes.extend((record_offset as u64).to_le_bytes());
    bytes.extend(1u32.to_le_bytes()); // Total disks.
    bytes.extend(classic_footer);

    assert_eq!(
        check_central_directory(&bytes).unwrap(),
        (directory_start as usize, 2)
    );
    unpack(&bytes, &home.0.root).unwrap();
    assert_eq!(fs::read(home.0.root.join("mod.wasm")).unwrap(), WASM);

    let excessive = (MAX_FILES as u64 + 1).to_le_bytes();
    for offset in [24, 32] {
        bytes[record_offset + offset..record_offset + offset + 8].copy_from_slice(&excessive);
    }
    assert!(check_central_directory(&bytes)
        .unwrap_err()
        .contains("file count"));
}

#[test]
fn replacing_a_package_requires_m1_component_syntax_and_portable_plugin_names() {
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let base = fixture_toml("1.0.0")
        .replace("mod.wasm", "wasm//./mod.WASM")
        .replace("Required.esp", "Required.ESM");
    let bytes = zip_with_component(
        &base,
        "wasm/mod.WASM",
        SimpleFileOptions::default(),
        |writer| {
            writer.write_all(WASM).unwrap();
        },
    );
    let (release, sums) = fixture_release(&repo, &base, &bytes);
    install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap();
    let target = home.0.root.join("codemods/test-mod");
    assert_eq!(fs::read(target.join("wasm/mod.WASM")).unwrap(), WASM);
    let old = receipt(&target).unwrap().unwrap();
    let ini = "[CodeMods]\ntest-mod=1\n";
    fs::write(home.switches(), ini).unwrap();

    for (name, value) in [
        ("component", "../mod.wasm"),
        ("component", "/mod.wasm"),
        ("component", "C:/mod.wasm"),
        ("component", "wasm/../mod.wasm"),
        ("component", "./mod.wasm"),
        ("component", ".wasm"),
        ("component", "wasm/mod.dll"),
        ("component", "wasm/CON.wasm"),
        ("plugins", "../Required.esp"),
        ("plugins", "Data/Required.esp"),
        ("plugins", "C:/Required.esp"),
        ("plugins", "Required.dll"),
    ] {
        let manifest = if name == "component" {
            base.replace("wasm//./mod.WASM", value)
        } else {
            base.replace("Required.ESM", value)
        };
        let bad_zip = fixture_zip(&manifest);
        let (bad, bad_sums) = fixture_release(&repo, &manifest, &bad_zip);
        let error = install_bytes(
            &home.0,
            &repo,
            "test-mod",
            &bad,
            Some(&old),
            false,
            &[],
            bad_sums.as_bytes(),
            &bad_zip,
        )
        .unwrap_err();
        assert!(
            error.contains("Invalid release metadata"),
            "{name} {value}: {error}"
        );
    }
    assert_eq!(receipt(&target).unwrap(), Some(old));
    assert_eq!(fs::read_to_string(home.switches()).unwrap(), ini);
}

#[test]
fn oversized_component_cannot_replace_the_installed_version() {
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let base = fixture_toml("1.0.0");
    let bytes = fixture_zip(&base);
    let (release, sums) = fixture_release(&repo, &base, &bytes);
    install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap();
    let target = home.0.root.join("codemods/test-mod");
    let old = receipt(&target).unwrap().unwrap();
    let ini = "[CodeMods]\ntest-mod=1\n";
    fs::write(home.switches(), ini).unwrap();

    let update = fixture_toml("2.0.0");
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let bytes = zip_with_component(&update, "mod.wasm", options, |archive| {
        for _ in 0..MAX_COMPONENT / 65536 {
            archive.write_all(&[0; 65536]).unwrap();
        }
        archive.write_all(&[0]).unwrap();
    });
    let (release, sums) = fixture_release(&repo, &update, &bytes);
    assert!(release.size_bytes < MAX_DOWNLOAD);
    let error = install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        Some(&old),
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap_err();
    assert!(error.contains("Wasm component exceeds 33554432 bytes"));
    assert_eq!(receipt(&target).unwrap(), Some(old));
    assert_eq!(fs::read(target.join("mod.wasm")).unwrap(), WASM);
    assert_eq!(fs::read_to_string(home.switches()).unwrap(), ini);
}

#[test]
fn dropping_home_lock_releases_it_even_with_a_duplicated_handle() {
    let home = Home::new();
    let guard = lock(&home.0).unwrap();
    let busy = lock(&home.0).err().expect("second lock must fail while held");
    assert!(busy.contains("busy"), "unexpected error: {busy}");

    // Model a concurrently spawned child process transiently inheriting a
    // duplicated descriptor before execve (O_CLOEXEC).
    let inherited = guard.0.try_clone().unwrap();
    drop(guard);

    let reacquired = lock(&home.0);
    assert!(
        reacquired.is_ok(),
        "lock should release on Drop even while a duplicated handle is alive: {:?}",
        reacquired.err()
    );
    drop(reacquired);
    drop(inherited);
}

#[test]
fn an_install_records_the_package_hash_and_refuses_other_files_under_the_same_version() {
    /// The receipt as the launcher read it before it recorded hashes.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldReceipt {
        #[allow(dead_code)]
        repo: Repo,
        version: String,
        #[allow(dead_code)]
        pinned: bool,
    }
    let home = Home::new();
    let repo = Repo("Community/CodeMods".into());
    let toml = fixture_toml("1.0.0");
    let bytes = fixture_zip(&toml);
    let (release, sums) = fixture_release(&repo, &toml, &bytes);
    install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &release,
        None,
        false,
        &[],
        sums.as_bytes(),
        &bytes,
    )
    .unwrap();
    let target = home.0.root.join("codemods/test-mod");
    let old: OldReceipt =
        serde_json::from_slice(&fs::read(target.join(".nvforever-source.json")).unwrap()).unwrap();
    assert_eq!(old.version, "1.0.0");
    let one = receipt(&target).unwrap().unwrap();
    assert_eq!(one.sha256.as_deref(), Some(release.sha256.as_str()));
    set_pin(&home.0, "test-mod", &one, true).unwrap();
    set_pin(
        &home.0,
        "test-mod",
        &receipt(&target).unwrap().unwrap(),
        false,
    )
    .unwrap();
    assert_eq!(receipt(&target).unwrap().unwrap(), one);

    let other = zip_with_component(&toml, "mod.wasm", SimpleFileOptions::default(), |a| {
        a.write_all(b"other bytes").unwrap()
    });
    let (changed, sums) = fixture_release(&repo, &toml, &other);
    let error = install_bytes(
        &home.0,
        &repo,
        "test-mod",
        &changed,
        Some(&one),
        false,
        &[],
        sums.as_bytes(),
        &other,
    )
    .unwrap_err();
    assert!(error.contains("without a new version"), "{error}");
    assert_eq!(receipt(&target).unwrap().unwrap(), one);
}

// ---- Managing sources (#8188) ----

fn third(repo: &str) -> Repo {
    Repo::try_from(repo.to_string()).unwrap()
}

#[test]
fn switching_a_source_off_keeps_the_registry_readable_by_an_older_launcher() {
    let home = Home::new();
    let other = third("Other/Catalog");
    add_repo(&home.0, other.clone()).unwrap();
    let registry = fs::read(home.0.root.join(REGISTRY)).unwrap();
    assert!(sources_off(&home.0).unwrap().is_empty());

    // The official source can be switched off; case does not matter.
    set_source_on(&home.0, &[], &third("other/catalog"), false).unwrap();
    set_source_on(&home.0, &[], &Repo(OFFICIAL.to_ascii_lowercase()), false).unwrap();
    let off = sources_off(&home.0).unwrap();
    assert!(off.iter().any(|r| r.matches(&other)) && off.iter().any(Repo::verified));
    // The file an older launcher reads is byte for byte what it was, and it still parses.
    assert_eq!(fs::read(home.0.root.join(REGISTRY)).unwrap(), registry);
    assert_eq!(sources(&home.0).unwrap().len(), 2);

    set_source_on(&home.0, &[], &other, true).unwrap();
    assert_eq!(sources_off(&home.0).unwrap().len(), 1);
    // Switching it on twice is no error and no duplicate.
    set_source_on(&home.0, &[], &other, true).unwrap();
    assert_eq!(sources_off(&home.0).unwrap().len(), 1);
}

#[test]
fn removing_a_source_forgets_its_switch_and_saved_catalog() {
    let home = Home::new();
    let other = third("Other/Catalog");
    add_repo(&home.0, other.clone()).unwrap();
    set_source_on(&home.0, &[], &other, false).unwrap();
    save_catalog(&home.0, &other, b"{}", "2026-12-01").unwrap();
    remove_repo(&home.0, &other).unwrap();
    assert!(sources_off(&home.0).unwrap().is_empty());
    assert!(read_saved(&home.0, &other).unwrap().is_none());
}

#[test]
fn an_old_format_registry_still_reads_and_no_key_is_added_to_it() {
    let home = Home::new();
    fs::write(home.0.root.join(REGISTRY), "github = [\"Old/Source\"]\n").unwrap();
    assert_eq!(sources(&home.0).unwrap().len(), 2);
    set_source_on(&home.0, &[], &third("Old/Source"), false).unwrap();
    add_repo(&home.0, third("New/Source")).unwrap();
    let text = fs::read_to_string(home.0.root.join(REGISTRY)).unwrap();
    assert_eq!(text.trim().lines().count(), 1);
    assert!(text.starts_with("github = "));
}

#[test]
fn a_failed_write_leaves_the_switches_as_they_were() {
    let home = Home::new();
    let other = third("Other/Catalog");
    add_repo(&home.0, other.clone()).unwrap();
    set_source_on(&home.0, &[], &other, false).unwrap();
    // A folder where the file belongs makes the write fail.
    let file = home.0.root.join(BROWSER).join(OFF);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(set_source_on(&home.0, &[], &other, true).is_err());
    assert!(sources_off(&home.0).is_err());
}

#[test]
fn a_saved_catalog_keeps_its_date_and_a_bad_copy_is_no_copy() {
    let home = Home::new();
    let other = third("Other/Catalog");
    assert!(read_saved(&home.0, &other).unwrap().is_none());
    save_catalog(&home.0, &other, b"{\"a\":1}", "2026-12-01").unwrap();
    let saved = read_saved(&home.0, &third("other/catalog")).unwrap().unwrap();
    assert_eq!((saved.date.as_str(), saved.index.as_slice()), ("2026-12-01", &b"{\"a\":1}"[..]));
    // Replaced whole by a later fetch.
    save_catalog(&home.0, &other, b"{}", "2026-12-02").unwrap();
    assert_eq!(read_saved(&home.0, &other).unwrap().unwrap().date, "2026-12-02");

    let path = saved_path(&home.0, &other);
    fs::write(&path, "not json").unwrap();
    assert!(read_saved(&home.0, &other).is_err());
    fs::write(&path, vec![b' '; MAX_SAVED as usize + 1]).unwrap();
    assert!(read_saved(&home.0, &other).is_err());
}

#[test]
fn the_date_is_a_utc_day() {
    assert_eq!(civil_date(0), "1970-01-01");
    assert_eq!(civil_date(1_797_465_600), "2026-12-17");
    assert_eq!(civil_date(1_709_164_800 + 86_399), "2024-02-29");
}

#[test]
fn a_press_rewrites_an_unreadable_off_list_from_what_the_page_knows() {
    let home = Home::new();
    let (a, b) = (third("Aa/One"), third("Bb/Two"));
    add_repo(&home.0, a.clone()).unwrap();
    add_repo(&home.0, b.clone()).unwrap();
    set_source_on(&home.0, &[], &a, false).unwrap();
    fs::write(home.0.root.join(BROWSER).join(OFF), "not json").unwrap();
    assert!(sources_off(&home.0).is_err());
    // The page knew `a` was off; switching `b` off keeps both and the file reads again.
    set_source_on(&home.0, std::slice::from_ref(&a), &b, false).unwrap();
    let off = sources_off(&home.0).unwrap();
    assert!(off.iter().any(|r| r.matches(&a)) && off.iter().any(|r| r.matches(&b)), "{off:?}");
}

#[test]
fn removing_a_source_takes_the_lock_once_and_a_busy_lock_changes_nothing() {
    let home = Home::new();
    let other = third("Other/Catalog");
    add_repo(&home.0, other.clone()).unwrap();
    set_source_on(&home.0, &[], &other, false).unwrap();
    let held = lock(&home.0).unwrap();
    assert!(remove_repo(&home.0, &other).is_err());
    drop(held);
    assert!(sources(&home.0).unwrap().iter().any(|r| r.matches(&other)), "still a source");
    assert!(sources_off(&home.0).unwrap().iter().any(|r| r.matches(&other)), "still off");
    let _ = take_lock_calls();
    remove_repo(&home.0, &other).unwrap();
    assert_eq!(take_lock_calls(), 1, "registry and off-list share one lock");
    assert!(!sources(&home.0).unwrap().iter().any(|r| r.matches(&other)));
    assert!(sources_off(&home.0).unwrap().is_empty());
}

#[test]
fn a_largest_index_fits_the_saved_catalog_cap_when_escaped() {
    let home = Home::new();
    let other = third("Other/Catalog");
    // Valid JSON of the largest size whose bytes all double when escaped.
    let mut index = vec![b'\n'; MAX_METADATA as usize];
    index[0] = b'[';
    *index.last_mut().unwrap() = b']';
    save_catalog(&home.0, &other, &index, "2026-12-01").unwrap();
    assert_eq!(read_saved(&home.0, &other).unwrap().unwrap().index, index);
    let mut quotes = format!("\"{}\"", "\\\"".repeat((MAX_METADATA as usize - 2) / 2)).into_bytes();
    quotes.truncate(MAX_METADATA as usize);
    save_catalog(&home.0, &other, &quotes, "2026-12-01").unwrap();
}
