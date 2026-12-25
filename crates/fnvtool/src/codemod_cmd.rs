//! Headless code-mod authoring and load plan.

use crate::{install_cmd::home_from, HomeArg};
use anyhow::{ensure, Context, Result};
use clap::{Subcommand, ValueEnum};
use fnv_codemod::{
    discover, resolve, validate_id, ApiVersion, DiscoveryOptions, Host, Manifest, Package, Plan,
    Settings,
};
use fnv_install::{guard_write, plugins::PluginList, Config, GameInstall};
use fnv_vfs::{
    anchored::{relative_names, AnchoredDir},
    Vfs,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

mod game_files;
mod package;
mod watch;

#[cfg(test)]
mod script_host_tests;

const TARGET: &str = "wasm32-wasip2";

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum ScaffoldRuntime {
    #[default]
    Wasm,
    Luau,
}

impl ScaffoldRuntime {
    const fn cli_name(self) -> &'static str {
        match self {
            Self::Wasm => "wasm",
            Self::Luau => "luau",
        }
    }

    const fn supported_apis(self) -> &'static [ApiVersion] {
        match self {
            Self::Wasm | Self::Luau => &[
                ApiVersion::V01,
                ApiVersion::V02,
                ApiVersion::V03,
                ApiVersion::V031,
            ],
        }
    }
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Validate a code-mod manifest, component imports, and lifecycle exports.
    Check {
        folder: PathBuf,
        /// Also refuse any file in the folder that is one of the game's own.
        #[arg(long)]
        game_files: bool,
        /// The game to compare with (default: NVFOREVER_DATA, then NVForever.ini).
        #[arg(long, requires = "game_files")]
        data: Option<PathBuf>,
        /// NVForever home directory whose NVForever.ini gives the game (default: NVFOREVER_HOME, else the platform data dir).
        #[arg(long, requires = "game_files")]
        home: Option<PathBuf>,
    },
    /// Validate a multi-mod dependency graph (semver requirements, topological order, cycles).
    CheckGraph {
        /// Directories containing code-mod packages (or a single root folder with mod subdirectories).
        folders: Vec<PathBuf>,
    },
    /// Show code mods in load order and the reason each disabled mod is off.
    List {
        #[command(flatten)]
        home: HomeArg,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long)]
        codemod: Option<PathBuf>,
        #[arg(long)]
        no_codemods: bool,
    },
    /// Check or install the Rust target for authoring code mods.
    Doctor {
        #[arg(long)]
        install: bool,
    },
    /// Create a standalone project from the starter code mod template.
    #[command(visible_alias = "init")]
    New {
        id: String,
        #[arg(long, value_enum, default_value_t = ScaffoldRuntime::Wasm)]
        runtime: ScaffoldRuntime,
        /// Code-mod API version (0.1, 0.2, 0.3, or 0.3.1; defaults to latest supported).
        #[arg(long, value_name = "VERSION")]
        api: Option<String>,
    },
    /// Build the guest in release mode and run codemod check on the result.
    Build {
        #[arg(default_value = ".")]
        folder: PathBuf,
    },
    /// Create a reproducible mod-manager ZIP. Refuses to pack the game's own files.
    Package {
        folder: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        /// The game to compare with (default: NVFOREVER_DATA, then NVForever.ini).
        #[arg(long)]
        data: Option<PathBuf>,
        #[command(flatten)]
        home: HomeArg,
    },
    /// Rebuild and check the guest when the project changes.
    Watch {
        folder: PathBuf,
        #[arg(long)]
        once: bool,
    },
    /// Feed a motion capture (recorded in the game, F9 profiler) to a code
    /// mod without a game and compare its results with the captured ones.
    MotionReplay {
        /// The code mod's folder.
        folder: PathBuf,
        /// The capture file (`.nvfmotion`).
        capture: PathBuf,
        /// Time allowed for each call, milliseconds.
        #[arg(long, default_value_t = 1000)]
        budget_ms: u64,
        /// The engine home whose `codemods.ini` settings the mod reads.
        #[command(flatten)]
        home: HomeArg,
    },
}

pub fn run(cmd: Cmd) -> Result<Value> {
    match cmd {
        Cmd::Check {
            folder,
            game_files,
            data,
            home,
        } => {
            let mut result = check(&folder)?;
            if game_files {
                let game = find_game(data.as_deref(), &HomeArg { home })?;
                result["game_files"] = game_files::folder_files(&folder, game.as_ref())?;
            }
            Ok(result)
        }
        Cmd::CheckGraph { folders } => check_graph(&folders),
        Cmd::List {
            home,
            data_dir,
            codemod,
            no_codemods,
        } => list(
            &home,
            data_dir,
            DiscoveryOptions {
                dev_override: codemod,
                no_codemods,
            },
        ),
        Cmd::Doctor { install } => doctor(install),
        Cmd::New { id, runtime, api } => scaffold(&id, runtime, api.as_deref()),
        Cmd::Build { folder } => build(&folder),
        Cmd::Package {
            folder,
            out,
            data,
            home,
        } => {
            let game = find_game(data.as_deref(), &home)?;
            package::package(&folder, out.as_deref(), game.as_ref())
        }
        Cmd::Watch { folder, once } => watch::watch(&folder, once),
        Cmd::MotionReplay { folder, capture, budget_ms, home } => {
            motion_replay(&folder, &capture, Duration::from_millis(budget_ms), &home)
        }
    }
}

fn find_game(data: Option<&Path>, home: &HomeArg) -> Result<Option<game_files::Game>> {
    game_files::find(
        data,
        std::env::var_os("NVFOREVER_DATA").as_deref(),
        home_from(home).ok().as_ref(),
    )
}

/// `codemod motion-replay`: load the mod with no game and a host that gives
/// it only its package files, then replay the capture.
fn motion_replay(folder: &Path, capture: &Path, budget: Duration, home: &HomeArg) -> Result<Value> {
    let bytes = std::fs::read(capture).with_context(|| format!("reading {}", capture.display()))?;
    let capture = fnv_codemod::motion_capture::Capture::from_bytes(&bytes)
        .with_context(|| format!("{} is not a motion capture", capture.display()))?;
    let package = Package::open(folder)?;
    let mut host = Host::new(None, 0, Duration::ZERO)?;
    let home = home_from(home)?;
    host.set_phase4a_host(std::sync::Arc::new(fnv_codemod::motion_capture::PackageFiles {
        root: package.folder().to_owned(),
        cache: Some(fnv_codemod::mod_cache::ModCache::new(home.cache_root.join("codemods").join("mods"))),
    }))?;
    host.load_package(&package, &home.root)?;
    let id = package.manifest.id.clone();
    ensure!(host.motion_mods().contains(&id), "{id} has no motion tier");
    let report = host.replay_motion(&capture, budget);
    Ok(json!({
        "mod": id,
        "reproduced": report.reproduced(),
        "report": report,
    }))
}

fn check(folder: &Path) -> Result<Value> {
    let package = Package::open(folder)?;
    let info = Host::new(None, 0, Duration::ZERO)?.check(&package)?;
    let dependencies: std::collections::BTreeMap<_, _> = package
        .manifest
        .dependencies
        .iter()
        .map(|(id, spec)| {
            (
                id.clone(),
                json!({
                    "version": spec.version().to_string(),
                    "optional": spec.is_optional(),
                }),
            )
        })
        .collect();
    Ok(json!({
        "id": package.manifest.id, "api": package.manifest.api,
        "version": package.manifest.version.to_string(),
        "runtime": package.manifest.runtime, "scripts": package.manifest.scripts,
        "function_prefix": package.manifest.function_prefix,
        "permissions": package.manifest.permissions,
        "script_permissions": package.manifest.script_permissions,
        "dependencies": dependencies,
        "imports": info.imports, "exports": info.exports,
    }))
}

fn check_graph(folders: &[PathBuf]) -> Result<Value> {
    ensure!(
        !folders.is_empty(),
        "provide at least one code-mod folder or parent directory"
    );
    let mut discovery = fnv_codemod::Discovery::default();
    let mut settings = Settings::default();
    for folder in folders {
        if folder.join("codemod.toml").is_file() {
            let pkg = Package::open(folder)
                .with_context(|| format!("open code mod {}", folder.display()))?;
            let id = pkg.manifest.id.clone();
            settings.mods.insert(id.clone(), true);
            discovery.packages.insert(id, pkg);
        } else {
            let mut entries = std::fs::read_dir(folder)
                .with_context(|| format!("read directory {}", folder.display()))?
                .collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() && path.join("codemod.toml").is_file() {
                    let pkg = Package::open(&path)
                        .with_context(|| format!("open code mod {}", path.display()))?;
                    let id = pkg.manifest.id.clone();
                    settings.mods.insert(id.clone(), true);
                    discovery.packages.insert(id, pkg);
                }
            }
        }
    }
    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let ok = plan.disabled.is_empty();
    Ok(json!({
        "ok": ok,
        "load_order": plan.order,
        "disabled": plan.disabled,
        "warnings": plan.warnings,
    }))
}

fn list(home: &HomeArg, data_dir: Option<PathBuf>, options: DiscoveryOptions) -> Result<Value> {
    let home = home_from(home)?;
    let data_dir = match data_dir {
        Some(path) => Some(path),
        None => Config::load(&home)?
            .game_dir
            .as_deref()
            .map(GameInstall::open)
            .transpose()?
            .map(|game| game.data),
    };
    let vfs = data_dir
        .as_deref()
        .map(|path| Vfs::open(path, &[]))
        .transpose()?;
    let settings = Settings::read(&home.root)?;
    let plugins = match std::fs::read_to_string(home.plugins_file()) {
        Ok(text) => PluginList::parse(&text)
            .entries
            .into_iter()
            .filter(|plugin| plugin.active)
            .map(|plugin| plugin.name)
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let found = discover(&home.root, vfs.as_ref(), &options)?;
    let plan = resolve(
        &found,
        &settings,
        &options,
        &Plan::read_order(&home.root)?,
        &plugins,
    );
    Ok(json!({
        "load_order": plan.order, "disabled": plan.disabled,
        "runtimes": found.packages.iter()
            .map(|(id, package)| (id, package.manifest.runtime))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "warnings": plan.warnings, "diagnostics": found.diagnostics,
    }))
}

fn doctor(install: bool) -> Result<Value> {
    let rustup = Command::new("rustup").arg("--version").output();
    let present = rustup.is_ok_and(|out| out.status.success());
    if install {
        ensure!(present, "install Rust first from https://rustup.rs/");
        let status = Command::new("rustup")
            .args(["target", "add", TARGET])
            .status()?;
        ensure!(status.success(), "rustup target add {TARGET} failed");
    }
    let target_installed = present
        && Command::new("rustup")
            .args(["target", "list", "--installed"])
            .output()
            .is_ok_and(|out| {
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .any(|line| line == TARGET)
            });
    Ok(json!({
        "rustup": present, "target": TARGET, "target_installed": target_installed,
        "install_rustup_windows": "winget install --id Rustlang.Rustup -e",
        "install_rustup_unix": "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
        "install_target": format!("rustup target add {TARGET}"),
    }))
}

fn api_hint(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    match trimmed {
        "1" | "0.1" | "0.1.0" => Some("0.1"),
        "2" | "0.2" | "0.2.0" => Some("0.2"),
        "3" | "0.3" | "0.3.0" => Some("0.3"),
        "0.3.1" => Some("0.3.1"),
        _ => None,
    }
}

fn resolve_api(runtime: ScaffoldRuntime, requested: Option<&str>) -> Result<ApiVersion> {
    let supported = runtime.supported_apis();
    let Some(raw) = requested else {
        return Ok(*supported
            .last()
            .expect("each scaffold runtime supports at least one API"));
    };
    let valid: Vec<_> = supported.iter().map(|v| v.as_str()).collect();
    let valid_list = valid.join(", ");
    match ApiVersion::parse(raw) {
        Ok(api) if supported.contains(&api) => Ok(api),
        Ok(api) => anyhow::bail!(
            "API version {} is not supported by runtime {}; valid values: {valid_list}",
            api.as_str(),
            runtime.cli_name()
        ),
        Err(_) => match api_hint(raw).filter(|hint| valid.contains(hint)) {
            Some(hint) => anyhow::bail!(
                "unsupported API version {raw:?} for runtime {}; valid values: {valid_list} (use {hint})",
                runtime.cli_name()
            ),
            None => anyhow::bail!(
                "unsupported API version {raw:?} for runtime {}; valid values: {valid_list}",
                runtime.cli_name()
            ),
        },
    }
}

fn scaffold_rust_guest(api: ApiVersion, prefix: &str) -> String {
    let base = include_str!("../../../templates/codemod-rust-template/src/lib.rs")
        .replace("MyMod_", prefix);
    match api {
        ApiVersion::V01 => base,
        ApiVersion::V02 => base
            .replace(
                "export_codemod, log, script, storage, CallCtx, CodeMod, Event, Value,",
                "export_codemod_v02, log, script, storage, v02::CodeModV02, CallCtx, Event, Value,",
            )
            .replace("impl CodeMod for MyMod", "impl CodeModV02 for MyMod")
            .replace("export_codemod!(MyMod);", "export_codemod_v02!(MyMod);"),
        ApiVersion::V03 | ApiVersion::V031 => base
            .replace(
                "export_codemod, log, script, storage, CallCtx, CodeMod, Event, Value,",
                "export_codemod_v03, log, script, storage, v03::CodeModV03, CallCtx, Event, Value,",
            )
            .replace("impl CodeMod for MyMod", "impl CodeModV03 for MyMod")
            .replace("export_codemod!(MyMod);", "export_codemod_v03!(MyMod);"),
        // Not offered by `codemod new` (`ScaffoldRuntime::supported_apis`); `resolve_api`
        // refuses it before a scaffold is written.
        ApiVersion::V04 => unreachable!("codemod new does not scaffold API 0.4"),
    }
}

fn scaffold(id: &str, runtime: ScaffoldRuntime, api: Option<&str>) -> Result<Value> {
    scaffold_in(&std::env::current_dir()?, id, runtime, api)
}

fn scaffold_in(
    parent: &Path,
    id: &str,
    runtime: ScaffoldRuntime,
    api: Option<&str>,
) -> Result<Value> {
    validate_id(id)?;
    let api = resolve_api(runtime, api)?;
    let api_str = api.as_str();
    let folder = parent.join(id);
    guard_write(&folder, None)?;
    // Prefix with an ASCII letter and encode hyphens for the script identifier.
    let prefix = format!("Mod_{}_", id.replace('-', "_"));
    match runtime {
        ScaffoldRuntime::Luau => {
            let manifest = format!(
                "id = \"{id}\"\n\
                 name = \"{id}\"\n\
                 version = \"0.1.0\"\n\
                 api = \"{api_str}\"\n\
                 runtime = \"luau\"\n\
                 scripts = [\"main.luau\"]\n\
                 authors = [\"Code mod author\"]\n\
                 license = \"MIT OR Apache-2.0\"\n\
                 description = \"Luau code mod\"\n\
                 permissions = [\"events\", \"script.functions\"]\n\
                 script-permissions = [\"events\", \"script.functions\"]\n\
                 function-prefix = \"{prefix}\"\n"
            );
            Manifest::parse(&manifest)?;
            let main_luau = format!(
                "--!strict\n\
                 local add_id: number = 0\n\n\
                 function on_init()\n\
                 \tevents.subscribe(\"game-loaded\")\n\
                 \tadd_id = script.register_function(\"{prefix}Add\", {{\n\
                 \t\t{{ name = \"a\", kind = \"int\" }},\n\
                 \t\t{{ name = \"b\", kind = \"int\" }},\n\
                 \t}}, \"int\")\n\
                 end\n\n\
                 function on_event(kind: string, _data: any)\n\
                 \tif kind == \"game-loaded\" then\n\
                 \t\tlog.info(\"Hello from Luau\")\n\
                 \tend\n\
                 end\n\n\
                 function on_call(id: number, args: any, _context: any)\n\
                 \tif id ~= add_id then\n\
                 \t\terror(\"unknown function ID\")\n\
                 \tend\n\
                 \treturn args[1] + args[2]\n\
                 end\n"
            );
            let d_luau = include_str!("../../fnv-codemod/assets/nvforever.d.luau");
            std::fs::create_dir(&folder).with_context(|| folder.display().to_string())?;
            std::fs::write(folder.join("codemod.toml"), manifest)?;
            std::fs::write(folder.join("main.luau"), main_luau)?;
            std::fs::write(folder.join("nvforever.d.luau"), d_luau)?;
            return Ok(json!({ "id": id, "api": api_str, "runtime": "luau", "folder": folder }));
        }
        ScaffoldRuntime::Wasm => {}
    }
    let template = include_str!("../../../templates/codemod-rust-template/codemod.toml");
    let manifest = template
        .replace("\"my-codemod\"", &format!("\"{id}\""))
        .replace("\"My Code Mod\"", &format!("\"{id}\""))
        .replace("api = \"0.1\"", &format!("api = \"{api_str}\""))
        .replace("MyMod_", &prefix);
    Manifest::parse(&manifest)?;
    // Ship the matching SDK with fnvtool so new projects do not depend on a Git
    // revision or on the SDK already being available in a registry.
    let sdk_dep = match api {
        ApiVersion::V01 => "path = \"sdk\", version = \"0.1.0\", default-features = false",
        ApiVersion::V02 => {
            "path = \"sdk\", version = \"0.1.0\", default-features = false, features = [\"v02\"]"
        }
        ApiVersion::V03 | ApiVersion::V031 => {
            "path = \"sdk\", version = \"0.1.0\", default-features = false, features = [\"v03\"]"
        }
        ApiVersion::V04 => unreachable!("codemod new does not scaffold API 0.4"),
    };
    let cargo = include_str!("../../../templates/codemod-rust-template/Cargo.toml").replace(
        "git = \"https://github.com/LootJunkieAzza/NVForever\", branch = \"main\", version = \"0.1.0\", default-features = false",
        sdk_dep,
    );
    let guest = scaffold_rust_guest(api, &prefix);
    let readme = format!(
        "# {id}\n\nTarget API: `{api_str}`.\n\nRun `fnvtool codemod doctor --install`, then `fnvtool codemod build .`.\n\n\
         Enable the mod and run `{prefix}Add 2 3` in the console. Use `fnvtool codemod package .` to create a Mod Organizer 2 ZIP.\n\n\
         See the [Rust SDK guide](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/codemods/rust-sdk.md).\n",
    );
    let files: &[(&str, &str)] = &[
        ("Cargo.toml", &cargo),
        ("codemod.toml", &manifest),
        ("src/lib.rs", &guest),
        (
            ".gitignore",
            include_str!("../../../templates/codemod-rust-template/.gitignore"),
        ),
        ("README.md", &readme),
        (
            "sdk/Cargo.toml",
            include_str!("../../nvforever-codemod/Cargo.toml"),
        ),
        (
            "sdk/README.md",
            include_str!("../../nvforever-codemod/README.md"),
        ),
        (
            "sdk/LICENSE-MIT",
            include_str!("../../nvforever-codemod/LICENSE-MIT"),
        ),
        (
            "sdk/LICENSE-APACHE",
            include_str!("../../nvforever-codemod/LICENSE-APACHE"),
        ),
        (
            "sdk/src/lib.rs",
            include_str!("../../nvforever-codemod/src/lib.rs"),
        ),
        (
            "sdk/src/hook.rs",
            include_str!("../../nvforever-codemod/src/hook.rs"),
        ),
        (
            "sdk/src/v02.rs",
            include_str!("../../nvforever-codemod/src/v02.rs"),
        ),
        (
            "sdk/src/v03.rs",
            include_str!("../../nvforever-codemod/src/v03.rs"),
        ),
        (
            "sdk/wit/world.wit",
            include_str!("../../nvforever-codemod/wit/world.wit"),
        ),
        (
            "sdk/wit/sdk.wit",
            include_str!("../../nvforever-codemod/wit/sdk.wit"),
        ),
        (
            "sdk/wit-v02/world.wit",
            include_str!("../../nvforever-codemod/wit-v02/world.wit"),
        ),
        (
            "sdk/wit-v02/sdk.wit",
            include_str!("../../nvforever-codemod/wit-v02/sdk.wit"),
        ),
        (
            "sdk/wit-v02/deps/api-0.1.0/world.wit",
            include_str!("../../nvforever-codemod/wit-v02/deps/api-0.1.0/world.wit"),
        ),
        (
            "sdk/wit-v03/world.wit",
            include_str!("../../nvforever-codemod/wit-v03/world.wit"),
        ),
        (
            "sdk/wit-v03/sdk.wit",
            include_str!("../../nvforever-codemod/wit-v03/sdk.wit"),
        ),
        (
            "sdk/wit-v03/deps/api-0.1.0/world.wit",
            include_str!("../../nvforever-codemod/wit-v03/deps/api-0.1.0/world.wit"),
        ),
        (
            "sdk/wit-v03/deps/api-0.2.0/world.wit",
            include_str!("../../nvforever-codemod/wit-v03/deps/api-0.2.0/world.wit"),
        ),
    ];
    std::fs::create_dir(&folder).with_context(|| folder.display().to_string())?;
    for &(path, contents) in files {
        let path = folder.join(path);
        std::fs::create_dir_all(path.parent().context("scaffold has no parent")?)?;
        std::fs::write(path, contents)?;
    }
    Ok(json!({ "id": id, "api": api_str, "folder": folder }))
}

fn build(folder: &Path) -> Result<Value> {
    let folder = folder.canonicalize()?;
    let manifest = Manifest::read(&folder)?;
    if manifest.runtime.is_script() {
        return check(&folder);
    }
    let relative = Path::new(&manifest.component);
    let anchor = AnchoredDir::open(&folder)?;
    validate_output(&anchor, relative)?;
    guard_write(&folder.join(relative), None)?;
    let Output { stdout, status, .. } = Command::new("cargo")
        .current_dir(&folder)
        .args([
            "build",
            "--target",
            TARGET,
            "--release",
            "--message-format=json-render-diagnostics",
        ])
        .stderr(std::process::Stdio::inherit())
        .output()
        .context("run Cargo for the guest component")?;
    ensure!(
        status.success(),
        "guest build failed; run fnvtool codemod doctor to check the target"
    );
    let root_manifest = folder.join("Cargo.toml").canonicalize()?;
    let mut wasm = Vec::new();
    for line in String::from_utf8_lossy(&stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if message["reason"] == "compiler-message" {
            if let Some(rendered) = message["message"]["rendered"].as_str() {
                eprint!("{rendered}");
            }
        }
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let Some(path) = message["manifest_path"].as_str() else {
            continue;
        };
        if Path::new(path).canonicalize().ok().as_ref() != Some(&root_manifest) {
            continue;
        }
        if let Some(files) = message["filenames"].as_array() {
            wasm.extend(
                files
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|path| path.ends_with(".wasm"))
                    .map(PathBuf::from),
            );
        }
    }
    let [artifact] = wasm.as_slice() else {
        anyhow::bail!("expected one .wasm artifact from the code-mod package")
    };
    let bytes = fnv_codemod::read_bounded_file(artifact, fnv_codemod::MAX_COMPONENT_BYTES)?;
    guard_write(&folder.join(relative), None)?;
    publish_output(&anchor, relative, &bytes)?;
    check(&folder)
}

fn validate_output(root: &AnchoredDir, relative: &Path) -> Result<()> {
    let names = relative_names(relative)?;
    let (leaf, parents) = names.split_last().unwrap();
    match root.walk(parents, false) {
        Ok(parent) => parent.check_destination(leaf)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn publish_output(root: &AnchoredDir, relative: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let names = relative_names(relative)?;
    let (leaf, parents) = names.split_last().unwrap();
    let parent = root.walk(parents, true)?;
    parent.publish(leaf, |file| file.write_all(bytes))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_does_not_create_dirs_through_links_or_touch_the_old_tmp_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("mod");
        let outside = temp.path().join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let junction = root.join("linked");
        let root = root.canonicalize().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &junction).unwrap();
        #[cfg(windows)]
        assert!(Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(junction.components().collect::<PathBuf>())
            .arg(&outside)
            .status()
            .unwrap()
            .success());
        let anchor = AnchoredDir::open(&root).unwrap();
        assert!(
            publish_output(&anchor, Path::new("linked/missing/mod.wasm"), b"unwanted").is_err()
        );
        assert!(!outside.join("missing").exists());
        assert!(publish_output(&anchor, Path::new("linked"), b"unwanted").is_err());
        assert!(
            publish_output(&anchor, Path::new("missing/../../escape.wasm"), b"unwanted").is_err()
        );
        assert!(!root.join("missing").exists());

        let sentinel = outside.join("sentinel");
        std::fs::write(&sentinel, b"preserve").unwrap();
        std::fs::hard_link(&sentinel, root.join("mod.wasm.tmp")).unwrap();
        publish_output(&anchor, Path::new("mod.wasm"), b"first").unwrap();
        publish_output(&anchor, Path::new("mod.wasm"), b"second").unwrap();
        assert_eq!(std::fs::read(root.join("mod.wasm")).unwrap(), b"second");
        assert_eq!(std::fs::read(sentinel).unwrap(), b"preserve");
    }

    #[test]
    fn output_publication_keeps_the_verified_parent() {
        let temp = tempfile::tempdir().unwrap();
        let root = AnchoredDir::open(&temp.path().canonicalize().unwrap()).unwrap();
        let parent = root.walk(&[std::ffi::OsStr::new("nested")], true).unwrap();
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let nested = temp.path().join("nested");
        let parked = temp.path().join("parked");
        #[cfg(windows)]
        let published = {
            assert!(
                std::fs::rename(&nested, &parked).is_err(),
                "Windows holds the verified directory open"
            );
            nested
        };
        #[cfg(unix)]
        let published = {
            std::fs::rename(&nested, &parked).unwrap();
            std::os::unix::fs::symlink(&outside, &nested).unwrap();
            parked
        };
        parent
            .publish(std::ffi::OsStr::new("mod.wasm"), |file| {
                use std::io::Write;
                file.write_all(b"inside")
            })
            .unwrap();
        assert_eq!(
            std::fs::read(published.join("mod.wasm")).unwrap(),
            b"inside"
        );
        assert!(!outside.join("mod.wasm").exists());
    }
}
