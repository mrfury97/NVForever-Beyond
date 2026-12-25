//! The program icon in the Windows executable (Explorer, shortcuts, the taskbar before the
//! window opens). The running window sets the same picture itself (window_icon.rs).
//! And the commit the game is built from, for its first log line and the smoke runner
//! (#7894): see [`commit_file`]. A commit on the checked-out branch does not rerun this
//! script, which would rebuild the whole game library; it rebuilds only the small
//! `nvforever` bin, which includes the branch's ref file (frame telemetry reads the commit at
//! run time: frame_telemetry/git_paths.rs, #1312).
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=assets/nvforever.ico");
    apple_cfgs();
    let commit = commit_file();
    println!("cargo:rustc-env=NVF_COMMIT_FILE={}", commit.display());
    // The benchmark report's build profile (#5089): Cargo's `PROFILE` (`release` or `debug`,
    // the profile the build's own inherits from) and `OPT_LEVEL` [documented: The Cargo
    // Book, "Environment variables Cargo sets for build scripts"]. Both change only with the
    // profile, which builds in another target folder anyway.
    for (var, name) in [("PROFILE", "NVF_BUILD_PROFILE"), ("OPT_LEVEL", "NVF_OPT_LEVEL")] {
        if let Ok(value) = std::env::var(var) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rerun-if-changed=src/apple/ios_input.m");
        println!("cargo:rerun-if-changed=src/apple/gamepad.m");
        build_ios_input();
    }
    // Official release builds may send player reports to the project's server (reports/mod.rs).
    // (Read in nvf-build, `nvf_build::OFFICIAL`, which Cargo rebuilds when it changes.)
    println!("cargo:rerun-if-env-changed=NVF_OFFICIAL_BUILD");
    optimus_exports();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/nvforever.ico");
        // Per-monitor DPI aware from the first instruction (`dpiAwareness` PerMonitorV2, the
        // awareness winit asks for once the event loop is made; `dpiAware` true/pm for Windows
        // before 10 1607) [documented: Microsoft Learn, "Application manifests", dpiAware and
        // dpiAwareness]: the handoff cover reads the old window's place and copies the screen
        // before winit runs, and a DPI-unaware process reads both scaled down (1707x960 for a
        // 2560x1440 window at 150 %), so the cover showed a shrunken picture (#6166).
        // Common Controls 6, so the system's dialogs before the window (rfd's Task Dialog: the
        // reports popup's own button words) are the current ones. `heapType` SegmentHeap: the
        // default heap gave memory back to the system in one go under its lock, a 17-21 ms
        // stall of every allocating thread at some cell crossings
        // (docs/design/streaming-hitches.md section 3.6). Nothing else changes.
        res.set_manifest(MANIFEST);
        res.compile().expect("embedding the program icon (needs the Windows SDK's rc.exe)");
    }
}

/// The GPU-switching drivers' requests (#9135): `src/bin/nvforever.rs` declares
/// `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance` as 1, and the drivers look
/// for them among the executable's exports, which a Rust executable has none of on its own:
/// MSVC's linker exports them on `/EXPORT`, as the launcher's build.rs does (#7986). Only the
/// `nvforever` bin; other Windows targets (GNU) are not built for players.
const GPU_SWITCH_EXPORTS: [&str; 2] = ["NvOptimusEnablement", "AmdPowerXpressRequestHighPerformance"];

fn optimus_exports() {
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if windows && msvc {
        for name in GPU_SWITCH_EXPORTS {
            println!("cargo:rustc-link-arg-bin=nvforever=/EXPORT:{name}");
        }
    }
}

/// The Apple platforms' shared names for `cfg` (docs/design/apple-platforms.md):
/// `apple_metal` on macOS and iOS (the Metal renderer's rules and MetalFX, `src/apple/`),
/// `uikit` on iOS but not Mac Catalyst (UIKit input, the app sandbox). Off Apple neither is set.
fn apple_cfgs() {
    println!("cargo::rustc-check-cfg=cfg(apple_metal)");
    println!("cargo::rustc-check-cfg=cfg(uikit)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let abi = std::env::var("CARGO_CFG_TARGET_ABI").unwrap_or_default();
    if os == "macos" || os == "ios" {
        println!("cargo::rustc-cfg=apple_metal");
    }
    if os == "ios" && abi != "macabi" {
        println!("cargo::rustc-cfg=uikit");
    }
}

/// The file whose first characters are the commit this build is made from; the `nvforever`
/// bin includes it (`nvf_build::stamp_of`), so Cargo rebuilds the bin, and only the bin, when
/// the file changes.
///
/// - `NVF_GIT_COMMIT` set (the nightly and release workflows): a file in OUT_DIR holding it.
/// - On a branch with a loose ref (every branch git has just committed to): that ref file, in
///   the repository's common folder, so a `git worktree` checkout works the same. A commit
///   rewrites it; `.git/HEAD` (which this script watches) changes only when the checkout
///   moves to another branch or commit, which reruns this script.
/// - Detached: `HEAD` itself (the worktree's own), which holds the commit.
/// - A packed ref (after `git gc`), or no git: the commit as `git rev-parse HEAD` says it now
///   (or `unknown`), in OUT_DIR, with `refs/heads` and `packed-refs` watched, so the next
///   commit (which writes a loose ref) reruns this script.
///
/// Uncommitted changes are not recorded: the script does not run on every build. The smoke
/// runner judges them against the executable's time instead (tools/smoke/smoke/runner.py).
fn commit_file() -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("nvf-commit.txt");
    let write = |text: &str| {
        // Rewritten only when it changes: its time is what Cargo compares.
        if std::fs::read_to_string(&out).ok().as_deref() != Some(text) {
            std::fs::write(&out, text).expect("writing the build's commit file");
        }
        out.clone()
    };
    println!("cargo:rerun-if-env-changed=NVF_GIT_COMMIT");
    if let Some(c) = std::env::var("NVF_GIT_COMMIT").ok().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()) {
        return write(&format!("{c}\n"));
    }
    let git = |args: &[&str]| -> Option<String> {
        let o = std::process::Command::new("git").args(args).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let path = |name: &str| git(&["rev-parse", "--path-format=absolute", "--git-path", name]).map(std::path::PathBuf::from);
    let Some(head) = path("HEAD").filter(|h| h.is_file()) else {
        return write("unknown\n");
    };
    println!("cargo:rerun-if-changed={}", head.display());
    match git(&["symbolic-ref", "-q", "HEAD"]) {
        None => head,
        Some(branch) => match path(&branch).filter(|r| r.is_file()) {
            Some(loose) => loose,
            None => {
                for watched in ["refs/heads", "packed-refs"] {
                    if let Some(p) = path(watched).filter(|p| p.exists()) {
                        println!("cargo:rerun-if-changed={}", p.display());
                    }
                }
                write(&format!("{}\n", git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into())))
            }
        },
    }
}

fn build_ios_input() {
    use std::process::Command;
    // Clang's triple from Rust's target: arm64 device, arm64 or x86_64 simulator
    // (`x86_64-apple-ios` is always the simulator). Mac Catalyst is not supported.
    let rust_target = std::env::var("TARGET").unwrap();
    assert!(!rust_target.ends_with("-macabi"), "{rust_target}: Mac Catalyst is not an iOS input target");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("{rust_target}: no iOS input build for the {other} architecture"),
    };
    let simulator = rust_target.ends_with("-sim") || arch == "x86_64";
    let sdk = if simulator { "iphonesimulator" } else { "iphoneos" };
    let target = format!("{arch}-apple-ios18.0{}", if simulator { "-simulator" } else { "" });
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let sdk_path = Command::new("xcrun").args(["--sdk", sdk, "--show-sdk-path"]).output().expect("finding the iOS SDK");
    assert!(sdk_path.status.success(), "finding the iOS SDK");
    let sdk_path = String::from_utf8(sdk_path.stdout).unwrap();
    // Keyboard and mouse (ios_input.m) and game controllers (gamepad.m), one static library.
    let mut objects = Vec::new();
    for source in ["ios_input", "gamepad"] {
        let input = format!("src/apple/{source}.m");
        let object = out.join(format!("{source}.o"));
        let flags = ["--sdk", sdk, "clang", "-target", target.as_str(), "-isysroot", sdk_path.trim(), "-fobjc-arc", "-fblocks", "-Wall", "-Werror", "-c", input.as_str(), "-o"];
        assert!(Command::new("xcrun").args(flags).arg(&object).status().expect("compiling iOS input").success(), "compiling {input}");
        objects.push(object);
    }
    assert!(Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(out.join("libnvf_ios_input.a"))
        .args(&objects)
        .status()
        .expect("archiving iOS physical input")
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=nvf_ios_input");
    for framework in ["GameController", "UIKit", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
