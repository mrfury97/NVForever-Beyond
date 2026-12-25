use crate::files::MAX_MANIFEST_BYTES;
use crate::{validate_id, Manifest, MAX_COMPONENT_BYTES};
use anyhow::{ensure, Context, Result};
use fnv_vfs::{
    anchored::{AnchoredDir, PackageIdentity},
    Vfs,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where code mods installed as game files lie under `Data`.
pub const DATA_MODS: &str = "NVForever/CodeMods";
pub const DEFAULT_VISUAL_BUDGET_MS: f64 = 2.0;

#[derive(Debug)]
pub struct Settings {
    pub enabled: bool,
    pub visual_budget_ms: f64,
    pub mods: BTreeMap<String, bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            visual_budget_ms: DEFAULT_VISUAL_BUDGET_MS,
            mods: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn visual_budget(&self) -> std::time::Duration {
        let millis = self.visual_budget_ms.max(0.0);
        std::time::Duration::try_from_secs_f64(millis / 1000.0).unwrap_or(std::time::Duration::MAX)
    }

    pub fn parse(ini: &str) -> Self {
        let mut settings = Self::default();
        for line in code_mod_sections(ini).filter_map(|(line, inside)| inside.then_some(line)) {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            // Reserved keys use their canonical spelling. Lowercase keys also
            // include valid code-mod IDs like "enabled".
            if key == "Enabled" {
                settings.enabled = value != "0";
            } else if key == "VisualBudgetMs" {
                if let Ok(ms) = value.parse::<f64>() {
                    if ms.is_finite() && ms >= 0.0 {
                        settings.visual_budget_ms = ms;
                    }
                }
            } else if validate_id(key).is_ok() && matches!(value, "0" | "1") {
                settings.mods.insert(key.to_owned(), value == "1");
            }
        }
        settings
    }

    pub fn read(home: &Path) -> Result<Self> {
        Ok(Self::parse(&read_optional(&home.join("NVForever.ini"))?))
    }

    pub fn write(&self, home: &Path) -> Result<()> {
        ensure!(
            self.visual_budget_ms.is_finite() && self.visual_budget_ms >= 0.0,
            "VisualBudgetMs must be finite and nonnegative"
        );
        let path = home.join("NVForever.ini");
        let old = read_optional(&path)?;
        let mut text = String::new();
        for (line, inside) in code_mod_sections(&old) {
            if !inside {
                text.push_str(line);
                text.push('\n');
            }
        }
        text.push_str(&format!(
            "\n[CodeMods]\nEnabled={}\nVisualBudgetMs={}\n",
            u8::from(self.enabled),
            self.visual_budget_ms,
        ));
        for (id, enabled) in &self.mods {
            validate_id(id)?;
            text.push_str(&format!("{id}={}\n", u8::from(*enabled)));
        }
        write_home_file(&path, &text)
    }
}

fn code_mod_sections(ini: &str) -> impl Iterator<Item = (&str, bool)> {
    ini.trim_start_matches('\u{feff}')
        .lines()
        .scan(false, |inside, line| {
            let trimmed = line.trim();
            if let Some(section) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                *inside = section.trim().eq_ignore_ascii_case("CodeMods");
            }
            Some((line, *inside))
        })
}

fn read_optional(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| path.display().to_string()),
    }
}

fn write_home_file(path: &Path, text: &str) -> Result<()> {
    fnv_install::guard_write(path, None)?;
    std::fs::create_dir_all(path.parent().context("settings path has no parent")?)?;
    fnv_install::write_whole(path, text.as_bytes())?;
    Ok(())
}

#[derive(Default)]
pub struct DiscoveryOptions {
    pub no_codemods: bool,
    pub dev_override: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Package {
    pub manifest: Manifest,
    folder: PathBuf,
    identity: Arc<PackageIdentity>,
    vfs_component: Option<VfsComponent>,
}

#[derive(Debug)]
struct VfsComponent {
    path: String,
    backing_root: PathBuf,
    root_identity: PackageIdentity,
}

/// The directory admitted by discovery, together with the original dev path.
pub struct PinnedPackage {
    requested: PathBuf,
    folder: PathBuf,
    identity: Arc<PackageIdentity>,
}

impl PinnedPackage {
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn reopen(&self) -> Result<Package> {
        let folder = self.requested.canonicalize()?;
        ensure!(folder == self.folder, "code-mod folder was retargeted after discovery");
        Package::open_folder(folder, Some(self.identity.as_ref()))
    }
}

impl Package {
    pub fn open(folder: &Path) -> Result<Self> {
        Self::open_folder(folder.canonicalize()?, None)
    }

    pub fn pin(&self, requested: PathBuf) -> PinnedPackage {
        PinnedPackage {
            requested,
            folder: self.folder.clone(),
            identity: Arc::clone(&self.identity),
        }
    }

    fn open_folder(folder: PathBuf, expected: Option<&PackageIdentity>) -> Result<Self> {
        let anchor = AnchoredDir::open(&folder)?;
        let identity = anchor.identity()?;
        ensure!(
            expected.is_none_or(|expected| *expected == identity),
            "code-mod folder was replaced after discovery"
        );
        let (file, meta) = anchor.open_file(std::ffi::OsStr::new("codemod.toml"), true)?;
        let bytes = crate::read_bounded_handle(file, meta, MAX_MANIFEST_BYTES)?;
        Ok(Self {
            manifest: Manifest::parse(std::str::from_utf8(&bytes)?)?,
            folder,
            identity: Arc::new(identity),
            vfs_component: None,
        })
    }

    fn anchor(&self) -> Result<AnchoredDir> {
        let anchor = AnchoredDir::open(&self.folder)?;
        ensure!(
            &anchor.identity()? == self.identity.as_ref(),
            "code-mod folder was replaced after discovery"
        );
        Ok(anchor)
    }

    pub fn config_schema(&self) -> Result<crate::ConfigSchema> {
        crate::ConfigSchema::read(&self.anchor()?)
    }

    pub fn ui_xml(&self) -> Result<Vec<crate::UiXml>> {
        if !self.manifest.permissions.contains("ui") {
            return Ok(Vec::new());
        }
        crate::ui_files::read(&self.anchor()?)
    }

    /// Read a package-confined asset under `assets/...` bounded to `max_bytes`.
    pub fn read_asset(&self, relative: &str, max_bytes: usize) -> Result<Vec<u8>> {
        ensure!(
            relative.starts_with("assets/") && !relative.contains([':', '\\']),
            "asset path {relative:?} must be a relative path under assets/"
        );
        let anchor = self.anchor()?;
        let (file, meta) = anchor.open_relative_file(Path::new(relative))?;
        Ok(crate::read_bounded_handle(file, meta, max_bytes)?)
    }

    /// Canonical root directory of this package (for confined sub-asset resolution).
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        ensure!(
            self.manifest.runtime == crate::Runtime::Wasm,
            "script-host packages use the bundled component"
        );
        if let Some(component) = &self.vfs_component {
            anyhow::bail!(
                "VFS component {} requires the discovery VFS",
                component.path
            );
        }
        let anchor = self.anchor()?;
        let (file, meta) = anchor.open_relative_file(Path::new(&self.manifest.component))?;
        Ok(crate::read_bounded_handle(file, meta, MAX_COMPONENT_BYTES)?)
    }

    pub(crate) fn scripts(&self) -> Result<Vec<(String, Vec<u8>)>> {
        read_script_files(&self.anchor()?, &self.manifest)
    }

    pub(crate) fn read_bytes(&self, vfs: Option<&Vfs>) -> Result<Vec<u8>> {
        ensure!(
            self.manifest.runtime == crate::Runtime::Wasm,
            "script-host packages use the bundled component"
        );
        if let Some(component) = &self.vfs_component {
            let vfs = vfs.context("missing discovery VFS")?;
            let anchor = AnchoredDir::open(&self.folder)?;
            // Reject a replaced package early. The VFS read below verifies the
            // opened member under this root independently of the saved identity.
            ensure!(
                anchor.identity()? == component.root_identity,
                "VFS code-mod folder was replaced after discovery"
            );
            return Ok(vfs.read_loose_within_at_most(
                &component.path,
                &component.backing_root,
                &anchor,
                MAX_COMPONENT_BYTES,
            )?);
        }
        self.bytes()
    }

    /// Compute a deterministic SHA-256 digest over `codemod.toml` and the
    /// sorted payload files (`.wasm` component or script sources) for co-op
    /// lobby manifest handshakes.
    pub fn package_digest(&self, vfs: Option<&Vfs>) -> Result<[u8; 32]> {
        use sha2::{Digest, Sha256};

        let mut hasher = Sha256::new();
        hasher.update(b"nvf-codemod-pkg-v1\0");
        let anchor = self.anchor()?;
        let (file, meta) = anchor.open_file(std::ffi::OsStr::new("codemod.toml"), true)?;
        let manifest_bytes = crate::read_bounded_handle(file, meta, MAX_MANIFEST_BYTES)?;
        hasher.update(b"codemod.toml\0");
        hasher.update((manifest_bytes.len() as u64).to_le_bytes());
        hasher.update(&manifest_bytes);

        match self.manifest.runtime {
            crate::Runtime::Wasm => {
                let wasm_bytes = self.read_bytes(vfs)?;
                hasher.update(self.manifest.component.as_bytes());
                hasher.update(b"\0");
                hasher.update((wasm_bytes.len() as u64).to_le_bytes());
                hasher.update(&wasm_bytes);
            }
            crate::Runtime::ScriptHost | crate::Runtime::Luau => {
                let mut scripts = self.scripts()?;
                scripts.sort_by(|a, b| a.0.cmp(&b.0));
                for (path, bytes) in scripts {
                    hasher.update(path.as_bytes());
                    hasher.update(b"\0");
                    hasher.update((bytes.len() as u64).to_le_bytes());
                    hasher.update(&bytes);
                }
            }
        }
        Ok(hasher.finalize().into())
    }

    /// Lowercase 64-character hex encoding of [`Self::package_digest`].
    pub fn package_digest_hex(&self, vfs: Option<&Vfs>) -> Result<String> {
        let digest = self.package_digest(vfs)?;
        let mut out = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut out, "{b:02x}");
        }
        Ok(out)
    }
}

/// Read only the declared script files, in manifest order, from the package anchor.
pub fn read_script_files(
    root: &AnchoredDir,
    manifest: &Manifest,
) -> Result<Vec<(String, Vec<u8>)>> {
    let mut remaining = crate::MAX_TOTAL_SCRIPT_BYTES;
    manifest
        .scripts
        .iter()
        .map(|path| {
            let (file, metadata) = root
                .open_relative_file(Path::new(path))
                .with_context(|| format!("open script {path:?}"))?;
            let bytes =
                crate::read_bounded_handle(file, metadata, remaining.min(crate::MAX_SCRIPT_BYTES))
                    .with_context(|| format!("read script {path:?}"))?;
            std::str::from_utf8(&bytes)
                .with_context(|| format!("script {path:?} must be UTF-8"))?;
            remaining -= bytes.len();
            Ok((path.clone(), bytes))
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct Discovery {
    dev_id: Option<String>,
    pub packages: BTreeMap<String, Package>,
    pub diagnostics: Vec<String>,
    pub(crate) home: Option<PathBuf>,
}

pub fn discover(home: &Path, vfs: Option<&Vfs>, options: &DiscoveryOptions) -> Result<Discovery> {
    discover_with_home(Some(home), vfs, options)
}

pub fn discover_with_home(
    home: Option<&Path>,
    vfs: Option<&Vfs>,
    options: &DiscoveryOptions,
) -> Result<Discovery> {
    let mut found = Discovery {
        home: home.map(Path::to_path_buf),
        ..Default::default()
    };
    if options.no_codemods {
        return Ok(found);
    }
    if let Some(vfs) = vfs {
        for path in vfs.loose_paths_under(DATA_MODS) {
            let parts: Vec<_> = path.split(['/', '\\']).collect();
            if let [_, _, id, "codemod.toml"] = parts.as_slice() {
                let result = (|| {
                    let physical = vfs
                        .loose_path(&path)
                        .context("missing loose VFS manifest")?;
                    let backing_root = std::path::absolute(
                        physical.parent().context("missing VFS package folder")?,
                    )?;
                    let folder = backing_root.canonicalize()?;
                    let anchor = AnchoredDir::open(&folder)?;
                    let data = vfs.read_loose_within_at_most(
                        &path,
                        &backing_root,
                        &anchor,
                        MAX_MANIFEST_BYTES,
                    )?;
                    let manifest = Manifest::parse(std::str::from_utf8(&data)?)?;
                    ensure!(manifest.id == *id, "manifest ID must match its folder");
                    Ok(Package {
                        vfs_component: Some(VfsComponent {
                            path: format!("{DATA_MODS}/{id}/{}", manifest.component),
                            backing_root,
                            root_identity: anchor.identity()?,
                        }),
                        folder,
                        identity: Arc::new(anchor.identity()?),
                        manifest,
                    })
                })();
                found.insert(id, result);
            }
        }
    }
    if let Some(dir) = home.map(|home| home.join("codemods")) {
        discover_home(&dir, &mut found)?;
    }
    if let Some(folder) = &options.dev_override {
        let package = Package::open(folder).context("development package")?;
        let id = package.manifest.id.clone();
        found.packages.insert(id.clone(), package);
        found.dev_id = Some(id);
    }
    Ok(found)
}

fn discover_home(dir: &Path, found: &mut Discovery) -> Result<()> {
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            let mut entries = entries.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let id = entry.file_name().to_string_lossy().into_owned();
                let result = Package::open(&entry.path()).and_then(|package| {
                    ensure!(
                        package.manifest.id == id,
                        "manifest ID must match its folder"
                    );
                    Ok(package)
                });
                found.insert(&id, result);
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| dir.display().to_string()),
    }
    Ok(())
}

impl Discovery {
    pub fn dev_id(&self) -> Option<&str> {
        self.dev_id.as_deref()
    }

    fn insert(&mut self, id: &str, result: Result<Package>) {
        let message = match result {
            Ok(package) => {
                if self.packages.insert(id.to_owned(), package).is_none() {
                    return;
                }
                format!("codemod[{id}]: home copy takes precedence over Data")
            }
            Err(e) => format!("codemod[{id}]: {e:#}"),
        };
        tracing::warn!("{message}");
        self.diagnostics.push(message);
    }
}

#[derive(Debug, Default)]
pub struct Plan {
    pub order: Vec<String>,
    pub disabled: BTreeMap<String, String>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn read_order(home: &Path) -> Result<Vec<String>> {
        let text = read_optional(&home.join("codemods.txt"))?;
        Ok(text
            .lines()
            .map(str::trim)
            .map(|line| line.trim_start_matches('*'))
            .filter(|line| validate_id(line).is_ok())
            .map(str::to_owned)
            .collect())
    }

    pub fn write_order(&self, home: &Path) -> Result<()> {
        for id in self.order.iter().chain(self.disabled.keys()) {
            validate_id(id)?;
        }
        let mut text =
            String::from("# NVForever code-mod load order. Enabled flags are in NVForever.ini.\n");
        for id in self.order.iter().chain(self.disabled.keys()) {
            text.push_str(id);
            text.push('\n');
        }
        write_home_file(&home.join("codemods.txt"), &text)
    }
}

pub fn resolve(
    discovery: &Discovery,
    settings: &Settings,
    options: &DiscoveryOptions,
    saved_order: &[String],
    plugins: &[String],
) -> Plan {
    let mut plan = Plan::default();
    let mut pending = BTreeSet::new();
    for id in discovery.packages.keys() {
        if options.no_codemods || !settings.enabled {
            plan.disabled
                .insert(id.clone(), "code mods are disabled".into());
        } else if discovery.dev_id() == Some(id) || settings.mods.get(id) == Some(&true) {
            let package = &discovery.packages[id];
            if package.manifest.runtime.is_script() {
                if let Err(error) = package.scripts() {
                    plan.disabled.insert(id.clone(), format!("{error:#}"));
                    continue;
                }
            }
            pending.insert(id.as_str());
        } else {
            plan.disabled.insert(
                id.clone(),
                "off in NVForever.ini (new code mods default to off)".into(),
            );
        }
    }

    let mut ranks = BTreeMap::new();
    for (rank, id) in saved_order.iter().enumerate() {
        ranks.entry(id.as_str()).or_insert(rank);
    }
    while !pending.is_empty() {
        let invalid = pending.iter().find_map(|&id| {
            let manifest = &discovery.packages[id].manifest;
            if let Some(hit) = manifest.load.requires.iter().find_map(|r| {
                let reason = match discovery.packages.get(&r.id) {
                    None => "missing",
                    Some(p) if !r.version.matches(&p.manifest.version) => "incompatible",
                    _ if plan.disabled.contains_key(&r.id) => "disabled",
                    _ => return None,
                };
                Some((id, format!("{reason} requirement {} {}", r.id, r.version)))
            }) {
                return Some(hit);
            }
            manifest
                .dependencies
                .iter()
                .filter(|(_, spec)| !spec.is_optional())
                .find_map(|(dep_id, spec)| {
                    let req = spec.version();
                    let reason = match discovery.packages.get(dep_id) {
                        None => "missing",
                        Some(p) if !req.matches(&p.manifest.version) => "incompatible",
                        _ if plan.disabled.contains_key(dep_id) => "disabled",
                        _ => return None,
                    };
                    Some((id, format!("{reason} dependency {dep_id} {req}")))
                })
        });
        if let Some((id, reason)) = invalid {
            pending.remove(id);
            plan.disabled.insert(id.to_owned(), reason);
            continue;
        }

        let dependencies = |id: &str| {
            let manifest = &discovery.packages[id].manifest;
            let load = &manifest.load;
            let required_and_after = load
                .requires
                .iter()
                .map(|r| r.id.as_str())
                .chain(load.after.iter().map(String::as_str))
                .chain(
                    manifest
                        .dependencies
                        .iter()
                        .filter(|(_, spec)| !spec.is_optional())
                        .map(|(dep_id, _)| dep_id.as_str()),
                );
            let satisfied_optional = manifest
                .dependencies
                .iter()
                .filter(|(dep_id, spec)| {
                    spec.is_optional()
                        && discovery
                            .packages
                            .get(dep_id.as_str())
                            .is_some_and(|p| spec.version().matches(&p.manifest.version))
                })
                .map(|(dep_id, _)| dep_id.as_str());
            required_and_after.chain(satisfied_optional)
        };
        let ready = pending
            .iter()
            .copied()
            .filter(|&id| dependencies(id).all(|dep| !pending.contains(dep)))
            .min_by_key(|id| (ranks.get(id).copied().unwrap_or(usize::MAX), *id));
        if let Some(id) = ready {
            pending.remove(id);
            plan.order.push(id.to_owned());
            for plugin in &discovery.packages[id].manifest.load.plugins {
                if !plugins.iter().any(|p| p.eq_ignore_ascii_case(plugin)) {
                    plan.warnings.push(format!(
                        "codemod[{id}]: expected plugin {plugin} is off or missing"
                    ));
                }
            }
            continue;
        }

        // Find cycle members only. Mods with just a soft ordering edge into a cycle
        // can still run once the cycle members have been removed.
        let cyclic: Vec<_> = pending
            .iter()
            .copied()
            .filter(|&id| {
                let mut stack: Vec<_> = dependencies(id).collect();
                let mut seen = BTreeSet::new();
                while let Some(dep) = stack.pop() {
                    if dep == id {
                        return true;
                    }
                    if pending.contains(dep) && seen.insert(dep) {
                        stack.extend(dependencies(dep));
                    }
                }
                false
            })
            .collect();
        for id in cyclic {
            pending.remove(id);
            plan.disabled
                .insert(id.to_owned(), "dependency or ordering cycle".into());
        }
    }
    plan
}

#[cfg(test)]
mod tests;
