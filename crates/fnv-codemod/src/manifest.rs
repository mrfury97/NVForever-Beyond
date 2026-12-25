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
    #[serde(default)]
    pub network: NetworkConfig,
}

pub const MAX_NETWORK_ALLOW_HOSTS: usize = 32;
pub const MAX_NETWORK_HOST_BYTES: usize = 255;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkConfig {
    #[serde(default, alias = "allow-hosts")]
    pub allow_hosts: Vec<String>,
}

/// Strictly validate and canonicalize a `host:port` entry for `[network].allow_hosts`.
/// Rejects wildcards (`*`), empty hosts, invalid ports (`0` or non-numeric),
/// schemes (`://`), paths/queries/fragments (`/`, `?`, `#`), credentials (`@`),
/// whitespace, and control characters.
pub fn validate_allow_host_entry(raw: &str) -> Result<String> {
    ensure!(
        !raw.is_empty() && raw.len() <= MAX_NETWORK_HOST_BYTES,
        "network allow_hosts entry {raw:?} must be 1..={MAX_NETWORK_HOST_BYTES} bytes"
    );
    ensure!(
        !raw.contains('*'),
        "network allow_hosts entry {raw:?} must not contain wildcards (*)"
    );
    ensure!(
        !raw.contains("://")
            && !raw
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@' | '\\')),
        "network allow_hosts entry {raw:?} must be bare host:port with no scheme, path, or whitespace"
    );
    let (host, port_str) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            bail!("network allow_hosts entry {raw:?} has unterminated IPv6 bracket");
        };
        let Some(port_str) = after.strip_prefix(':') else {
            bail!("network allow_hosts entry {raw:?} must specify :port");
        };
        let addr: std::net::Ipv6Addr = ipv6
            .parse()
            .with_context(|| format!("invalid IPv6 literal in allow_hosts entry {raw:?}"))?;
        (format!("[{addr}]"), port_str)
    } else {
        let Some((host, port_str)) = raw.rsplit_once(':') else {
            bail!("network allow_hosts entry {raw:?} must be host:port");
        };
        ensure!(
            !host.is_empty() && !host.contains(':') && !host.contains(['[', ']']),
            "invalid host in network allow_hosts entry {raw:?}"
        );
        let lower = host.to_ascii_lowercase();
        if let Ok(ipv4) = lower.parse::<std::net::Ipv4Addr>() {
            (ipv4.to_string(), port_str)
        } else {
            ensure!(
                !lower.starts_with('.') && !lower.ends_with('.') && !lower.contains(".."),
                "invalid hostname {host:?} in network allow_hosts"
            );
            for label in lower.split('.') {
                ensure!(
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                    "invalid hostname label {label:?} in network allow_hosts entry {raw:?}"
                );
            }
            (lower, port_str)
        }
    };
    let port: u16 = port_str
        .parse()
        .with_context(|| format!("invalid port in network allow_hosts entry {raw:?}"))?;
    ensure!(
        port > 0,
        "network allow_hosts entry {raw:?} port must be 1..=65535"
    );
    Ok(format!("{host}:{port}"))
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
    /// Whether this manifest requests any Pillar 5 external network capability.
    pub fn has_network_permissions(&self) -> bool {
        self.permissions.contains("net.localhost")
            || self.permissions.contains("net.http")
            || self.script_permissions.contains("net.localhost")
            || self.script_permissions.contains("net.http")
    }

    /// Canonical, deterministic signature of `[network].allow_hosts` (sorted,
    /// deduplicated, lowercase `host:port` joined by `,`). Used to automatically
    /// invalidate player network approval if a mod update changes its requested hosts.
    pub fn network_hosts_signature(&self) -> String {
        let canonical: BTreeSet<String> = self
            .network
            .allow_hosts
            .iter()
            .filter_map(|entry| validate_allow_host_entry(entry).ok())
            .collect();
        canonical.into_iter().collect::<Vec<_>>().join(",")
    }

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
                // The 0.4 motion tier requires a compiled Wasm component
                // (code-mods-0.4-animation.md §5); all non-motion 0.4 pillars
                // (radio, VATS/cinematics, destructibles, procedural, world)
                // are available to Luau script mods.
                for permission in manifest
                    .permissions
                    .iter()
                    .chain(&manifest.script_permissions)
                {
                    ensure!(
                        !crate::capabilities::is_motion_tier_token(permission),
                        "motion-tier permission {permission:?} requires runtime = \"wasm\" (compiled component)"
                    );
                }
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
        ensure!(
            manifest.network.allow_hosts.len() <= MAX_NETWORK_ALLOW_HOSTS,
            "network.allow_hosts may list at most {MAX_NETWORK_ALLOW_HOSTS} entries"
        );
        for entry in &manifest.network.allow_hosts {
            validate_allow_host_entry(entry)?;
        }
        Ok(manifest)
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    #[test]
    fn validates_network_allow_hosts_and_rejects_wildcards_or_junk() {
        assert_eq!(
            validate_allow_host_entry("127.0.0.1:8080").unwrap(),
            "127.0.0.1:8080"
        );
        assert_eq!(
            validate_allow_host_entry("[::1]:9000").unwrap(),
            "[::1]:9000"
        );
        assert_eq!(
            validate_allow_host_entry("API.Example.COM:443").unwrap(),
            "api.example.com:443"
        );
        for bad in [
            "",
            "*",
            "*.example.com:443",
            "http://127.0.0.1:8080",
            "127.0.0.1:8080/path",
            "127.0.0.1:0",
            "127.0.0.1",
            "user@127.0.0.1:8080",
            "127.0.0.1:abc",
        ] {
            assert!(
                validate_allow_host_entry(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
    }
}
