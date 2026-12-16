//! The program icon in the Windows executable (Explorer, shortcuts, the taskbar before the
//! window opens). The running window sets the same picture itself (window_icon.rs).
//! Nothing here depends on the checkout's commit, so a commit does not rerun it
//! (frame telemetry reads the commit at run time: frame_telemetry/git_paths.rs, #1312).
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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rerun-if-changed=src/ios_input.m");
        build_ios_input();
    }
    // Official release builds may send player reports to the project's server (reports/mod.rs).
    // (Read in nvf-build, `nvf_build::OFFICIAL`, which Cargo rebuilds when it changes.)
    println!("cargo:rerun-if-env-changed=NVF_OFFICIAL_BUILD");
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
    let object = out.join("ios_input.o");
    assert!(Command::new("xcrun")
        .args([
            "--sdk",
            sdk,
            "clang",
            "-target",
            target.as_str(),
            "-isysroot",
            sdk_path.trim(),
            "-fobjc-arc",
            "-fblocks",
            "-Wall",
            "-Werror",
            "-c",
            "src/ios_input.m",
            "-o"
        ])
        .arg(&object)
        .status()
        .expect("compiling iOS physical input")
        .success());
    assert!(Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(out.join("libnvf_ios_input.a"))
        .arg(object)
        .status()
        .expect("archiving iOS physical input")
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=nvf_ios_input");
    for framework in ["GameController", "UIKit", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
