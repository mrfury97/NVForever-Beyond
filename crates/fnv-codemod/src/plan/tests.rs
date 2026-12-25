use super::*;

fn write_mod(root: &Path, id: &str, extra: &str) {
    let folder = root.join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("codemod.toml"),
        format!(
            r#"
id = "{id}"
name = "Hello"
version = "1.0.0"
api = "0.1"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Test"
function-prefix = "Hello_"
{extra}
"#
        ),
    )
    .unwrap();
}

#[test]
fn discovery_and_resolution() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let data = root.path().join("Data");
    write_mod(&data.join(DATA_MODS), "aaa", "");
    write_mod(&data.join(DATA_MODS), "data-only", "");
    std::fs::write(
        data.join(DATA_MODS).join("data-only/mod.wasm"),
        b"data wasm",
    )
    .unwrap();
    let mods = home.join("codemods");
    write_mod(
        &mods,
        "aaa",
        r#"[load]
after = ["bbb"]"#,
    );
    write_mod(&mods, "bbb", "");
    write_mod(&mods, "new-mod", "");
    write_mod(
        &mods,
        "cycle-a",
        r#"[load]
after = ["cycle-b"]"#,
    );
    write_mod(
        &mods,
        "cycle-b",
        r#"[load]
requires = [{id = "cycle-a", version = "1"}]"#,
    );
    write_mod(
        &mods,
        "soft",
        r#"[load]
after = ["cycle-a"]"#,
    );
    write_mod(
        &mods,
        "hard",
        r#"[load]
requires = [{id = "cycle-a", version = "1"}]"#,
    );
    write_mod(
        &mods,
        "missing",
        r#"[load]
requires = [{id = "ghost", version = "1"}]"#,
    );
    write_mod(
        &mods,
        "old",
        r#"[load]
requires = [{id = "aaa", version = "2"}]"#,
    );
    let vfs = Vfs::open(&data, &[]).unwrap();
    let opts = DiscoveryOptions::default();
    let found = discover(&home, Some(&vfs), &opts).unwrap();
    assert_eq!(found.packages["aaa"].manifest.load.after, ["bbb"]);
    assert_eq!(
        found.packages["data-only"].read_bytes(Some(&vfs)).unwrap(),
        b"data wasm"
    );
    assert!(found.diagnostics[0].contains("codemod[aaa]: home copy"));
    std::fs::write(home.join("NVForever.ini"), "[Other]\nKeep=blargh\n").unwrap();
    let mut settings = Settings::read(&home).unwrap();
    settings.mods.extend(
        [
            "aaa", "bbb", "cycle-a", "cycle-b", "soft", "hard", "missing", "old",
        ]
        .into_iter()
        .map(|id| (id.into(), true)),
    );
    settings.write(&home).unwrap();
    let settings = Settings::read(&home).unwrap();
    assert!(std::fs::read_to_string(home.join("NVForever.ini"))
        .unwrap()
        .contains("Keep=blargh"));
    let plan = resolve(&found, &settings, &opts, &[], &[]);
    assert_eq!(plan.order, ["bbb", "aaa", "soft"]);
    assert!(plan.disabled["cycle-a"].contains("cycle"));
    assert!(plan.disabled["cycle-b"].contains("cycle"));
    assert!(plan.disabled["hard"].contains("disabled"));
    assert!(plan.disabled["missing"].contains("missing requirement"));
    assert!(plan.disabled["old"].contains("incompatible requirement"));
    assert!(plan.disabled["new-mod"].contains("default to off"));
    plan.write_order(&home).unwrap();
    assert_eq!(&Plan::read_order(&home).unwrap()[..3], plan.order);
    assert_eq!(
        resolve(&found, &settings, &opts, &["soft".into()], &[]).order,
        ["bbb", "aaa", "soft"]
    );
    let opts = DiscoveryOptions {
        no_codemods: true,
        dev_override: Some(mods.join("bbb")),
    };
    assert!(discover(&home, Some(&vfs), &opts)
        .unwrap()
        .packages
        .is_empty());
    let opts = DiscoveryOptions {
        no_codemods: false,
        dev_override: Some(mods.join("new-mod")),
    };
    let dev = discover(&home, Some(&vfs), &opts).unwrap();
    let with_dev = resolve(&dev, &settings, &opts, &[], &[]);
    assert!(with_dev.order.iter().any(|id| id == "new-mod"));
    assert_eq!(
        with_dev
            .order
            .iter()
            .filter(|id| *id != "new-mod")
            .collect::<Vec<_>>(),
        plan.order.iter().collect::<Vec<_>>()
    );
}

#[test]
fn ini_reserved_keys_do_not_hide_valid_ids() {
    let settings =
        Settings::parse("[CodeMods]\nEnabled=0\nVisualBudgetMs=3.5\nenabled=1\nvisualbudgetms=1\n");
    assert!(!settings.enabled);
    assert_eq!(
        settings.visual_budget(),
        std::time::Duration::from_micros(3500)
    );
    assert!(settings.mods["enabled"]);
    assert!(settings.mods["visualbudgetms"]);
}

#[test]
fn vfs_component_must_stay_in_its_physical_package() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let data = root.path().join("Data");
    let layer = root.path().join("layer");
    std::fs::create_dir_all(&data).unwrap();
    let packages = layer.join(DATA_MODS);
    write_mod(&packages, "escape", "");
    write_mod(&packages, "normal", "");
    let outside = root.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("mod.wasm"), b"outside").unwrap();
    let escaped = packages.join("escape");
    crate::files::link_dir(&outside, &escaped.join("linked"));
    let manifest = escaped.join("codemod.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(manifest, text.replace("mod.wasm", "linked/mod.wasm")).unwrap();
    std::fs::write(packages.join("normal/mod.wasm"), b"inside").unwrap();
    let mut vfs = Vfs::open(&data, &[]).unwrap();
    vfs.add_loose_root(&layer);
    let found = discover(&home, Some(&vfs), &DiscoveryOptions::default()).unwrap();
    assert_eq!(
        found.packages["normal"].read_bytes(Some(&vfs)).unwrap(),
        b"inside"
    );
    let err = found.packages["escape"].read_bytes(Some(&vfs)).unwrap_err();
    assert!(
        err.to_string().contains("inside its code-mod folder"),
        "{err:#}"
    );
}

#[test]
fn oversized_components_are_refused_before_reading() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let data = root.path().join("Data");
    let home_mods = home.join("codemods");
    write_mod(&home_mods, "loose", "");
    write_mod(&data.join(DATA_MODS), "layer", "");
    for path in [
        home_mods.join("loose/mod.wasm"),
        data.join(DATA_MODS).join("layer/mod.wasm"),
    ] {
        std::fs::File::create(path)
            .unwrap()
            .set_len(MAX_COMPONENT_BYTES as u64 + 1)
            .unwrap();
    }
    let vfs = Vfs::open(&data, &[]).unwrap();
    let found = discover(&home, Some(&vfs), &DiscoveryOptions::default()).unwrap();
    for id in ["layer", "loose"] {
        let err = found.packages[id].read_bytes(Some(&vfs)).unwrap_err();
        assert_eq!(
            err.downcast_ref::<std::io::Error>().unwrap().kind(),
            ErrorKind::FileTooLarge
        );
    }
}

#[test]
fn saved_order_ranks_only_dependency_ready_mods_with_id_as_fallback() {
    let root = tempfile::tempdir().unwrap();
    let mods = root.path().join("codemods");
    write_mod(&mods, "aaa", "[load]\nafter = [\"bbb\"]");
    for id in ["bbb", "ccc", "ddd"] {
        write_mod(&mods, id, "");
    }
    let settings = Settings::parse("[CodeMods]\naaa=1\nbbb=1\nccc=1\nddd=1\n");
    let options = DiscoveryOptions::default();
    let found = discover(root.path(), None, &options).unwrap();
    assert_eq!(
        resolve(&found, &settings, &options, &[], &[]).order,
        ["bbb", "aaa", "ccc", "ddd"]
    );
    let saved = ["aaa".into(), "ddd".into()];
    assert_eq!(
        resolve(&found, &settings, &options, &saved, &[]).order,
        ["ddd", "bbb", "aaa", "ccc"]
    );
}

#[test]
fn vfs_rechecks_the_opened_member_after_discovery() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("Data");
    write_mod(&data.join(DATA_MODS), "swap", "");
    let package = data.join(DATA_MODS).join("swap");
    let manifest = package.join("codemod.toml");
    let text = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("mod.wasm", "nested/mod.wasm");
    std::fs::write(manifest, text).unwrap();
    std::fs::create_dir(package.join("nested")).unwrap();
    std::fs::write(package.join("nested/mod.wasm"), b"inside").unwrap();
    let redirect = package.join("redirect");
    std::fs::create_dir(&redirect).unwrap();
    std::fs::write(redirect.join("mod.wasm"), b"redirected").unwrap();

    let vfs = Vfs::open(&data, &[]).unwrap();
    let found = discover(root.path(), Some(&vfs), &DiscoveryOptions::default()).unwrap();
    let selected = &found.packages["swap"];
    assert_eq!(selected.read_bytes(Some(&vfs)).unwrap(), b"inside");
    std::fs::rename(package.join("nested"), package.join("parked")).unwrap();
    crate::files::link_dir(&redirect, &package.join("nested"));
    // Even a link pointing inside the package is refused by the opened walk.
    assert!(selected.read_bytes(Some(&vfs)).is_err());

    std::fs::rename(&package, package.with_file_name("replaced")).unwrap();
    std::fs::create_dir_all(package.join("nested")).unwrap();
    std::fs::write(package.join("nested/mod.wasm"), b"replacement package").unwrap();
    assert!(selected
        .read_bytes(Some(&vfs))
        .unwrap_err()
        .to_string()
        .contains("folder was replaced"));
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn discovery_releases_directory_handles_for_nested_packages() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("nested");
    let data = nested.join("a/b/c/d/e/Data");
    let packages = data.join(DATA_MODS);
    for i in 0..64 {
        write_mod(&packages, &format!("test-{i}"), "");
    }
    std::fs::write(packages.join("test-0/mod.wasm"), b"inside").unwrap();
    let vfs = Vfs::open(&data, &[]).unwrap();
    let options = DiscoveryOptions::default();
    let found = discover(root.path(), Some(&vfs), &options).unwrap();
    assert!(found.diagnostics.is_empty(), "{:?}", found.diagnostics);
    assert_eq!(found.packages.len(), 64);

    let settings = Settings::parse("[CodeMods]\ntest-0=1\n");
    let plan = resolve(&found, &settings, &options, &[], &[]);
    assert_eq!(plan.order, ["test-0"]);
    assert_eq!(plan.disabled.len(), 63);
    assert_eq!(
        found.packages["test-0"].read_bytes(Some(&vfs)).unwrap(),
        b"inside"
    );

    #[cfg(windows)]
    {
        // The ancestors would deny this move if any package retained its anchor.
        let parked = nested.with_file_name("parked");
        std::fs::rename(&nested, &parked).unwrap();
        assert!(found.packages["test-0"].read_bytes(Some(&vfs)).is_err());
        std::fs::rename(parked, nested).unwrap();
    }
    #[cfg(target_os = "linux")]
    {
        // Filter to this test's tree so unrelated parallel tests cannot affect the count.
        let nested = nested.canonicalize().unwrap();
        let retained = std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .filter(|path| path.starts_with(&nested))
            .count();
        assert_eq!(retained, 0);
    }
}

#[test]
fn vfs_discovered_packages_pin_and_reopen_for_wasm_and_luau() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let data = root.path().join("Data");
    let vfs_mods = data.join(DATA_MODS);

    write_mod(&vfs_mods, "vfs-wasm", "");
    std::fs::write(vfs_mods.join("vfs-wasm/mod.wasm"), b"wasm-v1").unwrap();

    let luau_dir = vfs_mods.join("vfs-luau");
    std::fs::create_dir_all(&luau_dir).unwrap();
    std::fs::write(
        luau_dir.join("codemod.toml"),
        r#"
id = "vfs-luau"
name = "Luau"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Test"
function-prefix = "Luau_"
"#,
    )
    .unwrap();
    std::fs::write(luau_dir.join("main.luau"), b"-- luau v1").unwrap();

    write_mod(&home.join("codemods"), "home-wasm", "");
    std::fs::write(home.join("codemods/home-wasm/mod.wasm"), b"home-v1").unwrap();

    let dev_dir = root.path().join("dev-override");
    write_mod(dev_dir.parent().unwrap(), "dev-override", "");
    std::fs::write(dev_dir.join("mod.wasm"), b"dev-v1").unwrap();

    let vfs = Vfs::open(&data, &[]).unwrap();
    let opts = DiscoveryOptions {
        no_codemods: false,
        dev_override: Some(dev_dir.clone()),
    };
    let found = discover(&home, Some(&vfs), &opts).unwrap();
    assert!(found.diagnostics.is_empty(), "{:?}", found.diagnostics);

    // VFS Wasm package: canonical folder(), read_bytes(Some(&vfs)), and pin/reopen
    // with both canonical pkg.folder() and non-canonical std::path::absolute(...).
    let wasm_pkg = &found.packages["vfs-wasm"];
    let wasm_non_canonical = std::path::absolute(vfs_mods.join("vfs-wasm")).unwrap();
    assert_eq!(wasm_pkg.folder(), wasm_non_canonical.canonicalize().unwrap());
    assert_eq!(wasm_pkg.read_bytes(Some(&vfs)).unwrap(), b"wasm-v1");

    let pinned_canonical = wasm_pkg.pin(wasm_pkg.folder().to_path_buf());
    let pinned_non_canonical = wasm_pkg.pin(wasm_non_canonical);
    std::fs::write(vfs_mods.join("vfs-wasm/mod.wasm"), b"wasm-v2").unwrap();
    assert_eq!(
        pinned_canonical.reopen().unwrap().read_bytes(None).unwrap(),
        b"wasm-v2"
    );
    assert_eq!(
        pinned_non_canonical.reopen().unwrap().read_bytes(None).unwrap(),
        b"wasm-v2"
    );

    // VFS Luau package: script reading works before and after pin/reopen.
    let luau_pkg = &found.packages["vfs-luau"];
    let luau_non_canonical = std::path::absolute(&luau_dir).unwrap();
    assert_eq!(luau_pkg.folder(), luau_non_canonical.canonicalize().unwrap());
    assert_eq!(
        luau_pkg.scripts().unwrap(),
        vec![("main.luau".to_owned(), b"-- luau v1".to_vec())]
    );
    let luau_pinned_canonical = luau_pkg.pin(luau_pkg.folder().to_path_buf());
    let luau_pinned_non_canonical = luau_pkg.pin(luau_non_canonical);
    std::fs::write(luau_dir.join("main.luau"), b"-- luau v2").unwrap();
    assert_eq!(
        luau_pinned_canonical.reopen().unwrap().scripts().unwrap(),
        vec![("main.luau".to_owned(), b"-- luau v2".to_vec())]
    );
    assert_eq!(
        luau_pinned_non_canonical.reopen().unwrap().scripts().unwrap(),
        vec![("main.luau".to_owned(), b"-- luau v2".to_vec())]
    );

    // Home and --codemod dev packages continue to pin/reopen cleanly.
    for (id, expected, non_canonical) in [
        (
            "home-wasm",
            b"home-v1".as_slice(),
            std::path::absolute(home.join("codemods/home-wasm")).unwrap(),
        ),
        (
            "dev-override",
            b"dev-v1".as_slice(),
            std::path::absolute(&dev_dir).unwrap(),
        ),
    ] {
        let pkg = &found.packages[id];
        assert_eq!(
            pkg.pin(pkg.folder().to_path_buf())
                .reopen()
                .unwrap()
                .read_bytes(None)
                .unwrap(),
            expected
        );
        assert_eq!(
            pkg.pin(non_canonical)
                .reopen()
                .unwrap()
                .read_bytes(None)
                .unwrap(),
            expected
        );
    }
}

#[test]
fn pinned_package_reopen_rejects_retargeted_or_replaced_folder() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let data = root.path().join("Data");
    let vfs_mods = data.join(DATA_MODS);

    write_mod(&vfs_mods, "retarget-test", "");
    let pkg_dir = vfs_mods.join("retarget-test");
    std::fs::write(pkg_dir.join("mod.wasm"), b"original").unwrap();

    let outside = root.path().join("outside");
    write_mod(&outside, "retarget-test", "");
    let outside_pkg = outside.join("retarget-test");
    std::fs::write(outside_pkg.join("mod.wasm"), b"retargeted").unwrap();

    let vfs = Vfs::open(&data, &[]).unwrap();
    let found = discover(&home, Some(&vfs), &DiscoveryOptions::default()).unwrap();
    let pkg = &found.packages["retarget-test"];
    let requested = std::path::absolute(&pkg_dir).unwrap();
    let pinned = pkg.pin(requested);

    // 1. Replacing the directory at the same path keeps canonical path equal but changes identity.
    let parked = vfs_mods.join("parked");
    std::fs::rename(&pkg_dir, &parked).unwrap();
    write_mod(&vfs_mods, "retarget-test", "");
    std::fs::write(pkg_dir.join("mod.wasm"), b"replaced").unwrap();
    let err = pinned.reopen().unwrap_err();
    assert!(
        err.to_string().contains("code-mod folder was replaced after discovery"),
        "{err:#}"
    );

    // 2. Retargeting via junction/symlink changes the canonical path and is rejected before opening.
    std::fs::remove_dir_all(&pkg_dir).unwrap();
    crate::files::link_dir(&outside_pkg, &pkg_dir);
    let err = pinned.reopen().unwrap_err();
    assert!(
        err.to_string().contains("code-mod folder was retargeted after discovery"),
        "{err:#}"
    );
}
