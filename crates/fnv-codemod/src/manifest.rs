use crate::files::{read_bounded_file, MAX_MANIFEST_BYTES};
use anyhow::{bail, ensure, Context, Result};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

/// The original code-mod API spelling. Kept for 0.1 source compatibility;
/// [`ApiVersion`] names every supported version.
pub const API_VERSION: &str = "0.1";
/// Every manifest `api` spelling this host accepts, oldest first.
pub const API_VERSIONS: &[&str] = &["0.1", "0.2", "0.3", "0.3.1", "0.4"];
pub const MAX_SCRIPT_FILES: usize = 32;
pub const MAX_SCRIPT_BYTES: usize = 128 * 1024;
pub const MAX_TOTAL_SCRIPT_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runtime {
    #[default]
    Wasm,
    ScriptHost,
    Luau,
}

impl Runtime {
    /// Whether this runtime executes script files on a bundled script host.
    pub const fn is_script(self) -> bool {
        !matches!(self, Self::Wasm)
    }
}

/// The script extension a script-host package may list, if any. Only Luau
/// scripts (`.lua`/`.luau`) are admitted; other extensions are rejected.
pub(crate) fn is_luau_script_path(path: &str) -> bool {
    match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some(ext) => ext.eq_ignore_ascii_case("lua") || ext.eq_ignore_ascii_case("luau"),
        None => false,
    }
}

fn safe_relative_script_path(name: &str) -> bool {
    let path = Path::new(name);
    !name.contains([':', '\\'])
        && path.components().all(|p| matches!(p, Component::Normal(_)))
        && name.split('/').all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && !part.eq_ignore_ascii_case("target")
                && !part.eq_ignore_ascii_case(".git")
                && !part.ends_with([' ', '.'])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "<>\"|?*".contains(c))
        })
}

/// The code-mod API a manifest selects with `api = "0.1"`, `"0.2"`, `"0.3"`, `"0.3.1"`,
/// or `"0.4"`.
/// Package `version` is independent of this contract version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApiVersion {
    V01,
    V02,
    V03,
    V031,
    /// Proposal: the character motion tier (docs/design/code-mods-0.4-animation.md).
    V04,
}

impl ApiVersion {
    /// Parse an exact manifest spelling.
    pub fn parse(api: &str) -> Result<Self> {
        match api {
            "0.1" => Ok(Self::V01),
            "0.2" => Ok(Self::V02),
            "0.3" => Ok(Self::V03),
            "0.3.1" => Ok(Self::V031),
            "0.4" => Ok(Self::V04),
            _ => bail!("unsupported code-mod API {api}"),
        }
    }

    /// The manifest spelling, also returned by `codemod.api-version()`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V01 => "0.1",
            Self::V02 => "0.2",
            Self::V03 => "0.3",
            Self::V031 => "0.3.1",
            Self::V04 => "0.4",
        }
    }
}

impl std::fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

const DEFAULT_MEMORY_MB: u32 = 32;
const MAX_MEMORY_MB: u32 = 256;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: Version,
    pub api: String,
    #[serde(default)]
    pub runtime: Runtime,
    #[serde(default)]
    pub component: String,
    #[serde(default)]
    pub scripts: Vec<String>,
    pub authors: Vec<String>,
    pub license: String,
    pub description: String,
    #[serde(default)]
    pub permissions: BTreeSet<String>,
    #[serde(default)]
    pub script_permissions: BTreeSet<String>,
    pub function_prefix: String,
    #[serde(default)]
    pub load: Load,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub limits: Limits,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DependencySpec {
    Simple(VersionReq),
    Detailed(DetailedDependency),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailedDependency {
    pub version: VersionReq,
    #[serde(default)]
    pub optional: bool,
}

impl DependencySpec {
    pub fn version(&self) -> &VersionReq {
        match self {
            Self::Simple(req) => req,
            Self::Detailed(d) => &d.version,
        }
    }

    pub fn is_optional(&self) -> bool {
        match self {
            Self::Simple(_) => false,
            Self::Detailed(d) => d.optional,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Load {
    pub after: Vec<String>,
    pub requires: Vec<Requirement>,
    pub plugins: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub id: String,
    pub version: VersionReq,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Limits {
    memory_mb: u32,
    /// Motion instances the mod may run at once (its instances keep no
    /// per-actor state); 1 by default (code-mods-0.4-animation.md §19).
    motion_workers: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_mb: DEFAULT_MEMORY_MB,
            motion_workers: 1,
        }
    }
}

impl Limits {
    /// Motion instances the mod allows, 1 to `MAX_MOTION_WORKERS`.
    pub fn motion_workers(&self) -> usize {
        usize::from(self.motion_workers).clamp(1, crate::runtime::MAX_MOTION_WORKERS)
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory_mb.clamp(1, MAX_MEMORY_MB) as usize * 1024 * 1024
    }
}

pub fn validate_id(id: &str) -> Result<()> {
    ensure!(
        (3..=40).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "code-mod ID {id:?} must match [a-z0-9-]{{3,40}}"
    );
    Ok(())
}

fn relative_file(name: &str, extension: &str) -> bool {
    let path = Path::new(name);
    !name.contains([':', '\\'])
        && path.components().all(|p| matches!(p, Component::Normal(_)))
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

impl Manifest {
    /// Required dependencies from both `[dependencies]` (non-optional) and `[load.requires]`.
    pub fn required_dependencies(&self) -> impl Iterator<Item = (&str, &VersionReq)> {
        self.load
            .requires
            .iter()
            .map(|r| (r.id.as_str(), &r.version))
            .chain(
                self.dependencies
                    .iter()
                    .filter(|(_, spec)| !spec.is_optional())
                    .map(|(id, spec)| (id.as_str(), spec.version())),
            )
    }

    /// Optional dependencies from `[dependencies]` (`optional = true`).
    pub fn optional_dependencies(&self) -> impl Iterator<Item = (&str, &VersionReq)> {
        self.dependencies
            .iter()
            .filter(|(_, spec)| spec.is_optional())
            .map(|(id, spec)| (id.as_str(), spec.version()))
    }

    /// The selected code-mod API. Fails for spellings other than `0.1`/`0.2`/`0.3`/`0.3.1`,
    /// so callers holding a hand-built manifest see the same error as `parse`.
    pub fn api_version(&self) -> Result<ApiVersion> {
        ApiVersion::parse(&self.api)
    }

    pub fn read(folder: &Path) -> Result<Self> {
        let folder = folder.canonicalize()?;
        let path = folder.join("codemod.toml").canonicalize()?;
        ensure!(
            path.starts_with(&folder),
            "manifest resolves outside its code-mod folder"
        );
        let bytes = read_bounded_file(&path, MAX_MANIFEST_BYTES)
            .with_context(|| path.display().to_string())?;
        Self::parse(std::str::from_utf8(&bytes)?).with_context(|| path.display().to_string())
    }

    pub fn parse(toml: &str) -> Result<Self> {
        let value: toml::Value = toml::from_str(toml)?;
        ensure!(
            value.get("runtime").and_then(toml::Value::as_str) != Some("js"),
            "script runtime is Luau-only; runtime = \"js\" is unsupported"
        );
        let manifest: Self = value.try_into()?;
        validate_id(&manifest.id)?;
        let api = manifest.api_version()?;
        for (key, value) in [
            ("name", &manifest.name),
            ("license", &manifest.license),
            ("description", &manifest.description),
        ] {
            ensure!(!value.trim().is_empty(), "{key} must be nonempty");
        }
        ensure!(
            !manifest.authors.is_empty() && manifest.authors.iter().all(|a| !a.trim().is_empty()),
            "authors must contain at least one nonempty name"
        );
        let mut prefix = manifest.function_prefix.bytes();
        ensure!(
            prefix
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && prefix.all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "function-prefix must be a script identifier"
        );
        match manifest.runtime {
            Runtime::Wasm => {
                ensure!(
                    relative_file(&manifest.component, "wasm"),
                    "component must be a relative .wasm path inside the mod folder"
                );
                ensure!(
                    manifest.scripts.is_empty(),
                    "scripts require runtime = \"script-host\" or \"luau\""
                );
                ensure!(
                    manifest.script_permissions.is_empty(),
                    "script-permissions require runtime = \"script-host\" or \"luau\""
                );
            }
            Runtime::ScriptHost | Runtime::Luau => {
                // The bundled script hosts link the 0.3 worlds; the 0.4 motion
                // tier is for compiled components (code-mods-0.4-animation.md §5).
                ensure!(
                    api < ApiVersion::V04,
                    "api = \"0.4\" requires a compiled component; script runtimes support up to \"0.3.1\""
                );
                ensure!(
                    manifest.component.is_empty(),
                    "script runtimes use a bundled script host component"
                );
                ensure!(
                    (1..=MAX_SCRIPT_FILES).contains(&manifest.scripts.len()),
                    "scripts must list 1 to {MAX_SCRIPT_FILES} script files"
                );
                let allowed = if manifest.runtime == Runtime::Luau {
                    ".lua or .luau"
                } else {
                    ".lua, .luau"
                };
                let mut seen = BTreeSet::new();
                for script in &manifest.scripts {
                    ensure!(
                        is_luau_script_path(script),
                        "script {script:?} must be a relative {allowed} path inside the mod folder (Luau-only; JavaScript is unsupported)"
                    );
                    ensure!(
                        safe_relative_script_path(script),
                        "script {script:?} must be a relative {allowed} path inside the mod folder"
                    );
                    ensure!(
                        seen.insert(script.to_ascii_lowercase()),
                        "duplicate script {script:?}"
                    );
                }
            }
        }
        for permission in manifest
            .permissions
            .iter()
            .chain(&manifest.script_permissions)
        {
            crate::capabilities::validate_permission(api, permission)?;
        }
        for id in manifest
            .load
            .after
            .iter()
            .chain(manifest.load.requires.iter().map(|r| &r.id))
        {
            validate_id(id)?;
        }
        for dep_id in manifest.dependencies.keys() {
            validate_id(dep_id)?;
            ensure!(
                dep_id != &manifest.id,
                "code mod {:?} cannot depend on itself",
                manifest.id
            );
        }
        Ok(manifest)
    }
}
