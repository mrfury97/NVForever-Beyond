use super::{Data, InstanceIdentity};
use crate::modifiers::{InstanceGeneration, TierKind};
use crate::{Manifest, Package, Runtime};
use anyhow::{ensure, Result};
use fnv_vfs::Vfs;
use std::sync::OnceLock;
use wasmtime::{
    component::{Component, Instance},
    Engine, Store,
};

// Built from crates/fnv-codemod/luau-host. The bytes never come from a mod package.
const LUAU_HOST: &[u8] = include_bytes!("../../assets/luau_host.wasm");
type ScriptFiles = [(String, Vec<u8>)];

pub(super) struct GuestStart<'a> {
    pub(super) identity: InstanceIdentity,
    pub scripts: Option<&'a ScriptFiles>,
    pub check_only: bool,
    pub generation: InstanceGeneration,
    /// Which store this is: gameplay, visual or motion.
    pub tier: TierKind,
    /// The motion worker it is (0: the main instance, and every other store).
    pub worker: u8,
}

pub(super) enum PackageSource {
    Wasm(Vec<u8>),
    ScriptHost(Vec<(String, Vec<u8>)>),
}

impl PackageSource {
    pub(super) fn read(package: &Package, vfs: Option<&Vfs>) -> Result<Self> {
        match package.manifest.runtime {
            Runtime::Wasm => Ok(Self::Wasm(package.read_bytes(vfs)?)),
            Runtime::ScriptHost | Runtime::Luau => {
                // Re-check the Luau extension allowlist here: `Manifest`
                // fields are public and mutable, so a hand-built manifest
                // could bypass `Manifest::parse` with a `.js`/`.mjs` path.
                let allowed = if package.manifest.runtime == Runtime::Luau {
                    ".lua or .luau"
                } else {
                    ".lua, .luau"
                };
                for script in &package.manifest.scripts {
                    ensure!(
                        crate::manifest::is_luau_script_path(script),
                        "script {script:?} must be a relative {allowed} path inside the mod folder (Luau-only; JavaScript is unsupported)"
                    );
                }
                let mut scripts = package.scripts()?;
                ensure!(
                    !scripts.is_empty(),
                    "script runtime requires at least one script file"
                );
                // [design] Use the existing byte transport without changing component imports.
                let m = &package.manifest;
                if matches!(m.api.as_str(), "0.3" | "0.3.1")
                    && m.permissions.contains("weather.write")
                    && m.permissions.contains("interop.call")
                {
                    scripts.insert(0, (
                        "@nvf/surface_weather.luau".into(),
                        include_bytes!("../../assets/surface_weather.luau").to_vec(),
                    ));
                }
                Ok(Self::ScriptHost(scripts))
            }
        }
    }

    pub(super) fn borrow(&self) -> Source<'_> {
        match self {
            Self::Wasm(bytes) => Source::Wasm(bytes),
            Self::ScriptHost(scripts) => Source::ScriptHost(scripts),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Wasm(&'a [u8]),
    ScriptHost(&'a ScriptFiles),
}

impl<'a> Source<'a> {
    pub(super) fn wasm(manifest: &Manifest, bytes: &'a [u8]) -> Result<Self> {
        ensure!(
            manifest.runtime == Runtime::Wasm,
            "load script-host via a package"
        );
        Ok(Self::Wasm(bytes))
    }

    pub(super) fn component(self) -> &'a [u8] {
        match self {
            Self::Wasm(bytes) => bytes,
            Self::ScriptHost(_) => bundled(),
        }
    }

    pub(super) fn scripts(self) -> Option<&'a ScriptFiles> {
        match self {
            Self::Wasm(_) => None,
            Self::ScriptHost(files) => Some(files),
        }
    }

}

/// The trusted bundled Luau interpreter bytes (serves both `0.1` and `0.2`).
pub(super) fn bundled() -> &'static [u8] {
    LUAU_HOST
}

type Cell = OnceLock<Result<Component, wasmtime::Error>>;

pub(super) fn component(engine: &Engine) -> Result<Component> {
    // The untrusted bytes path never uses this cell. All Hosts share one
    // script-host Engine; the bundled Luau script host has its own compiled component cell.
    static LUAU: Cell = OnceLock::new();
    let component = LUAU
        .get_or_init(|| Component::new(engine, bundled()))
        .as_ref()
        .cloned()
        .map_err(|e| anyhow::anyhow!("compile bundled script host: {e:#}"))?;
    ensure!(
        Engine::same(component.engine(), engine),
        "bundled script host engine mismatch"
    );
    Ok(component)
}

pub(super) async fn prepare(
    instance: &Instance,
    store: &mut Store<Data>,
    files: &ScriptFiles,
) -> wasmtime::Result<Result<(), String>> {
    let prepare = instance
        .get_typed_func::<(&ScriptFiles,), (Result<(), String>,)>(&mut *store, "prepare-scripts")?;
    let (result,) = prepare.call_async(store, (files,)).await?;
    Ok(result)
}

pub(super) async fn eval_repl(
    instance: &Instance,
    store: &mut Store<Data>,
    source: &str,
) -> wasmtime::Result<Result<String, String>> {
    let func = instance
        .get_typed_func::<(&str,), (Result<String, String>,)>(&mut *store, "eval-repl")?;
    let (result,) = func.call_async(store, (source,)).await?;
    Ok(result)
}
