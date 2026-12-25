//! Repository catalogs and the launcher-owned code-mod install boundary.

mod developer;
mod install;
mod needs;
pub(crate) use developer::launch_args;
pub(crate) use install::{has_package_manifests, lock as lock_home, metadata as checked_metadata};
mod version;
pub(crate) mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use ureq::http::Uri;

const OFFICIAL: &str = "LootJunkieAzza/NVForever-Codemods";
const INDEX: &str = "codemods-index.json";
const SUMS: &str = "SHA256SUMS.txt";
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_DOWNLOAD: u64 = 32 * 1024 * 1024;
/// The code-mod APIs and permissions the game takes (`fnv_codemod::API_VERSIONS` and
/// `capabilities::tokens`). The index schema lists the same ones: a test here compares these
/// with it, and one in fnv-codemod compares it with the game.
const APIS: &[&str] = &["0.1", "0.2", "0.3", "0.3.1", "0.4"];
const SCRIPT_APIS: &[&str] = &["0.1", "0.2", "0.3", "0.3.1", "0.4"];

const PERMISSIONS: &[(&str, &str)] = &[
    ("game.read", "Reads the game world"),
    ("game.write", "Changes the game world"),
    ("events", "Reacts to game events"),
    ("script.functions", "Adds script functions"),
    ("hooks", "Changes game rules"),
    ("save", "Keeps data in your saves"),
    ("config", "Has settings"),
    ("ui", "Changes menus and the HUD"),
    ("visual.bones", "Moves character bones (looks only)"),
    ("visual.nif-data", "Reads model data"),
    ("visual.world", "Looks at the world around actors"),
    ("weather.write", "Changes the weather and sky"),
    ("vfx.draw", "Draws lights and effects"),
    ("audio.play", "Plays sounds and music"),
    ("physics.write", "Changes movement and physics"),
    ("input.bind", "Adds controls and camera changes"),
    ("anim.play", "Plays animations"),
    ("ui.overlay", "Draws over the HUD"),
    ("combat.write", "Changes damage and fires projectiles"),
    ("content.define", "Adds items, characters and places"),
    ("ai.control", "Directs characters and companions"),
    ("dialogue.write", "Adds dialogue"),
    ("vehicles.control", "Adds vehicles"),
    ("net.sync", "Syncs code-mod messages and state in co-op"),
    ("world.build", "Builds interiors, doors and terrain"),
    ("render.rtt", "Adds cameras that draw onto surfaces"),
    ("render.material", "Changes how surfaces look"),
    ("interop.export", "Shares functions with other code mods"),
    ("interop.call", "Uses functions of other code mods"),
    ("anim.rig", "Adds its own animated models and ragdolls"),
    ("ui.menus", "Opens its own menus"),
    ("world.sim", "Runs characters and sound zones out of sight"),
    ("render.shader", "Applies effects to the whole screen"),
    ("assets.preload", "Preloads models and audio assets"),
    ("audio.control", "Controls sound mixing, filters and reverb"),
    ("anim.pose", "Animates characters in place of the game"),
    ("anim.movement", "Moves characters in place of the game"),
    ("physics.rig", "Drives characters' bodies with physics"),
    ("debug.draw", "Draws debug shapes (development only)"),
    ("anim.assets", "Reads its own animation files"),
    ("audio.radio", "Adds Pip-Boy radio stations and adaptive music"),
    ("combat.vats", "Adds custom VATS weakpoints"),
    ("camera.cinematic", "Plays scripted camera cutscenes"),
    ("world.destruct", "Makes props destructible with physics debris"),
    ("vfx.procedural", "Creates dynamic canvas textures and procedural meshes"),
    ("net.localhost", "Talks to local services on this computer (off by default)"),
    ("net.http", "Makes web requests to approved hosts (off by default)"),
    ("dialogue.scene", "Opens authored modal dialogue scenes with choices"),
];

/// The heading a permission is listed under in a mod's details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Game,
    LooksAndSound,
    MenusAndControls,
    SavesAndSettings,
    OtherMods,
}

impl Group {
    const ALL: [(Self, &str); 5] = [
        (Self::Game, "The game"),
        (Self::LooksAndSound, "Looks and sound"),
        (Self::MenusAndControls, "Menus and controls"),
        (Self::SavesAndSettings, "Saves and settings"),
        (Self::OtherMods, "Other mods and co-op"),
    ];
}

/// Each permission's heading, and whether it is strong (it changes the game or the saves).
const PERMISSION_KINDS: &[(&str, Group, bool)] = {
    use Group::{
        Game, LooksAndSound as Looks, MenusAndControls as Menus, OtherMods as Others,
        SavesAndSettings as Saves,
    };
    &[
        ("game.read", Game, false),
        ("game.write", Game, true),
        ("events", Game, false),
        ("script.functions", Game, false),
        ("hooks", Game, true),
        ("save", Saves, true),
        ("visual.bones", Looks, false),
        ("visual.nif-data", Looks, false),
        ("visual.world", Looks, false),
        ("config", Saves, false),
        ("net.sync", Others, false),
        ("world.build", Game, true),
        ("render.rtt", Looks, false),
        ("render.material", Looks, false),
        ("interop.export", Others, false),
        ("interop.call", Others, false),
        ("anim.rig", Looks, false),
        ("ui.menus", Menus, false),
        ("world.sim", Game, true),
        ("render.shader", Looks, false),
        ("assets.preload", Looks, false),
        ("audio.control", Looks, false),
        ("ui", Menus, false),
        ("weather.write", Looks, true),
        ("vfx.draw", Looks, false),
        ("audio.play", Looks, false),
        ("physics.write", Game, true),
        ("input.bind", Menus, false),
        ("anim.play", Looks, false),
        ("ui.overlay", Menus, false),
        ("combat.write", Game, true),
        ("content.define", Game, true),
        ("ai.control", Game, true),
        ("dialogue.write", Game, true),
        ("vehicles.control", Game, true),
        ("anim.pose", Looks, false),
        ("anim.movement", Game, true),
        ("physics.rig", Game, true),
        ("debug.draw", Looks, false),
        ("anim.assets", Looks, false),
        ("audio.radio", Looks, false),
        ("combat.vats", Game, true),
        ("camera.cinematic", Looks, false),
        ("world.destruct", Game, true),
        ("vfx.procedural", Looks, false),
        ("net.localhost", Others, false),
        ("net.http", Others, false),
        ("dialogue.scene", Game, true),
    ]
};

fn permission_kind(permission: &str) -> Option<(Group, bool)> {
    PERMISSION_KINDS
        .iter()
        .find(|(token, ..)| *token == permission)
        .map(|&(_, group, strong)| (group, strong))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceTrust {
    OfficialVerified,
    ThirdParty,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
struct Repo(String);

impl TryFrom<String> for Repo {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        let valid = value.split_once('/').is_some_and(|(owner, name)| {
            token(owner, 39) && token(name, 100) && !name.to_ascii_lowercase().ends_with(".git")
        });
        if !valid {
            return Err("Enter a GitHub repository as owner/repo.".into());
        }
        Ok(Self(value))
    }
}

impl From<Repo> for String {
    fn from(value: Repo) -> Self {
        value.0
    }
}

impl Repo {
    fn matches(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }

    fn trust(&self) -> SourceTrust {
        if self.0.eq_ignore_ascii_case(OFFICIAL) {
            SourceTrust::OfficialVerified
        } else {
            SourceTrust::ThirdParty
        }
    }

    fn verified(&self) -> bool {
        self.trust() == SourceTrust::OfficialVerified
    }

    fn url(&self) -> String {
        format!("https://github.com/{}", self.0)
    }

    fn asset(&self, tag: &str, file: &str) -> String {
        format!("{}/releases/download/{tag}/{file}", self.url())
    }

    fn release_path<'a>(&self, url: &'a str) -> Option<(&'a str, &'a str)> {
        let (repo, tail) = url
            .strip_prefix("https://github.com/")?
            .split_once("/releases/download/")?;
        if !repo.eq_ignore_ascii_case(&self.0) {
            return None;
        }
        tail.split_once('/')
    }

    fn is_release_asset(&self, url: &str, tag: &str, file: &str) -> bool {
        self.release_path(url) == Some((tag, file))
    }

    fn check_asset_url(&self, url: &str, tag: &str) -> Result<(), String> {
        let file = url.rsplit('/').next().unwrap_or_default();
        if !token(tag, 128)
            || !token(file, 180)
            || !file.ends_with(".zip")
            || !self.is_release_asset(url, tag, file)
        {
            return Err(format!("Invalid GitHub release asset URL for {}.", self.0));
        }
        Ok(())
    }
}

fn token(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

/// A permission's spelling. One this build doesn't know stops its own release, not the index.
fn permission_syntax(s: &str) -> bool {
    s.len() <= 64
        && s.split('.').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}

fn valid_id(id: &str) -> bool {
    (3..=40).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn https_uri(url: &str) -> Option<Uri> {
    if url
        .bytes()
        .any(|c| c.is_ascii_control() || b"\\#".contains(&c))
    {
        return None;
    }
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?;
    if uri.scheme_str() != Some("https")
        || authority.as_str().contains('@')
        || !authority.host().split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(uri)
}

fn add_source(input: &str) -> Result<Repo, String> {
    let input = input.trim();
    let query = if let Some(query) = input.strip_prefix("nvforever://add-source?") {
        query
    } else if input.starts_with("https://") {
        let uri = https_uri(input).filter(|uri| uri.path() == "/add-source");
        if uri.is_none() {
            return Err("Use an HTTPS /add-source link.".into());
        }
        input
            .split_once('?')
            .map(|(_, query)| query)
            .unwrap_or_default()
    } else {
        return input.to_owned().try_into();
    };
    let repo = query.strip_prefix("github=").unwrap_or_default();
    // The only encoded character needed by this query is the repository separator.
    repo.replace("%2F", "/").replace("%2f", "/").try_into()
}

pub(crate) fn writable_home(home: &fnv_install::EngineHome) -> bool {
    let ini = std::fs::read_to_string(home.config_file()).unwrap_or_default();
    fnv_install::guard_write(&home.root, install::game_install(&ini).as_ref()).is_ok()
}

pub(crate) fn cli_source(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Option<Result<String, String>> {
    let mut args = args.into_iter();
    let mut source = None;
    while let Some(arg) = args.next() {
        if arg != "--add-source" {
            continue;
        }
        if source.is_some() {
            return Some(Err("Use --add-source once.".into()));
        }
        let Some(value) = args.next().and_then(|s| s.into_string().ok()) else {
            return Some(Err(
                "Provide a repository or Add Source link after --add-source.".into(),
            ));
        };
        source = Some(add_source(&value).map(String::from));
    }
    source
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Tier {
    Visual,
    Gameplay,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Requirement {
    id: String,
    version: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct Load {
    requires: Vec<Requirement>,
    after: Vec<String>,
    plugins: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    #[serde(rename = "memory-mb")]
    memory_mb: u32,
    #[serde(rename = "motion-workers", skip_serializing_if = "Option::is_none")]
    motion_workers: Option<u8>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_mb: 32,
            motion_workers: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
struct ManifestInfo {
    name: String,
    version: String,
    api: String,
    /// The Wasm component, for compiled mods. Script mods have none (`scripts` instead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    component: Option<String>,
    /// `luau` or `script-host` for script mods; absent (compiled) or `wasm` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<String>,
    description: String,
    authors: Vec<String>,
    license: String,
    #[serde(rename = "function-prefix")]
    function_prefix: String,
    #[serde(default)]
    permissions: BTreeSet<String>,
    #[serde(
        default,
        rename = "script-permissions",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    script_permissions: BTreeSet<String>,
    #[serde(default)]
    limits: Limits,
}

impl ManifestInfo {
    /// The form a catalog entry and a package's manifest are compared in: an absent `runtime`
    /// and `runtime = "wasm"` mean the same (the source template leaves it out).
    fn compared(&self) -> Self {
        Self {
            runtime: self.runtime.clone().filter(|r| r != "wasm"),
            ..self.clone()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    #[serde(flatten)]
    info: ManifestInfo,
    #[serde(default)]
    load: Load,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

impl Manifest {
    /// `[load] requires`, then the `[dependencies]` that aren't optional: the game needs both,
    /// and a catalog lists both under `requires`.
    fn requires(&self) -> Vec<Requirement> {
        let dependencies = self.dependencies.iter().filter_map(|(id, spec)| {
            let version = match spec {
                Dependency::Version(version) => version,
                Dependency::Detailed { optional: true, .. } => return None,
                Dependency::Detailed { version, .. } => version,
            };
            Some(Requirement {
                id: id.clone(),
                version: version.clone(),
            })
        });
        self.load.requires.iter().cloned().chain(dependencies).collect()
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Dependency {
    Version(String),
    Detailed {
        version: String,
        #[serde(default)]
        optional: bool,
    },
}

/// A release is compiled (a `component`, nothing script-shaped) or a script mod (a Luau
/// `runtime` and `scripts`, no component), checked by the game's package rules
/// (`fnv_codemod::Manifest::parse`): script-permissions are a subset of permissions, paths are
/// safe relative Luau paths, and duplicates are refused without regard to case. Any other
/// runtime (`js` included) is refused. The API a script mod asks for is `unsupported`'s, so one
/// this build can't run stops only its own release.
fn kind_valid(info: &ManifestInfo) -> bool {
    match info.runtime.as_deref() {
        None | Some("wasm") => {
            info.component
                .as_deref()
                .is_some_and(|c| install::component_path(c).is_some())
                && info.scripts.is_empty()
                && info.script_permissions.is_empty()
        }
        Some("luau") | Some("script-host") => {
            info.component.is_none()
                && (1..=32).contains(&info.scripts.len())
                && info.scripts.iter().all(|s| install::safe_script_path(s))
                && info
                    .scripts
                    .iter()
                    .map(|s| s.to_ascii_lowercase())
                    .collect::<BTreeSet<_>>()
                    .len()
                    == info.scripts.len()
                && info.script_permissions.is_subset(&info.permissions)
        }
        Some(_) => false,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Release {
    #[serde(flatten)]
    info: ManifestInfo,
    requires: Vec<Requirement>,
    after: Vec<String>,
    plugins: Vec<String>,
    tier: Tier,
    tag: String,
    download_url: String,
    sha256: String,
    size_bytes: u64,
    changelog: String,
}

impl Release {
    /// Visual or Gameplay, from the permissions alone, by the source template's rule
    /// (`release_notes` in templates/codemods-repo/scripts/generate_index.py): Visual when it
    /// has a `visual.*` permission and nothing else but `config` and `ui`, else Gameplay. The
    /// index's own `tier` is not used [design].
    fn tier_shown(&self) -> Tier {
        let all = || self.info.permissions.union(&self.info.script_permissions);
        let visual = all().any(|p| p.starts_with("visual."));
        let gameplay =
            all().any(|p| !matches!(p.as_str(), "config" | "ui") && !p.starts_with("visual."));
        if visual && !gameplay {
            Tier::Visual
        } else {
            Tier::Gameplay
        }
    }

    fn compatible(&self) -> bool {
        self.unsupported().is_none()
    }

    /// Why this build can't run the release. The rest of its source still works.
    fn unsupported(&self) -> Option<String> {
        if !APIS.contains(&self.info.api.as_str()) {
            return Some(format!(
                "Needs an NVForever with code-mod API {}. This one supports {}.",
                self.info.api,
                APIS.join(", ")
            ));
        }
        if matches!(self.info.runtime.as_deref(), Some("luau" | "script-host"))
            && !SCRIPT_APIS.contains(&self.info.api.as_str())
        {
            return Some(format!(
                "The game can't run script mods with code-mod API {}. It supports {} for scripts.",
                self.info.api,
                SCRIPT_APIS.join(", ")
            ));
        }
        if matches!(self.info.runtime.as_deref(), Some("luau" | "script-host"))
            && self.info.permissions.union(&self.info.script_permissions).any(|p| {
                matches!(p.as_str(), "anim.pose" | "anim.movement" | "physics.rig" | "debug.draw" | "anim.assets")
            })
        {
            return Some("Motion-tier permissions require a compiled Wasm component.".into());
        }
        let unknown: Vec<_> = self.unknown_permissions().collect();
        (!unknown.is_empty()).then(|| {
            format!(
                "Needs a newer NVForever. This one doesn't know the permission {}.",
                unknown.join(", ")
            )
        })
    }

    fn unknown_permissions(&self) -> impl Iterator<Item = &str> {
        self.info
            .permissions
            .union(&self.info.script_permissions)
            .map(String::as_str)
            .filter(|p| !PERMISSIONS.iter().any(|(token, _)| p == token))
    }

    fn validate(&self, repo: &Repo) -> Result<(), String> {
        let info = &self.info;
        let script_prefix = info.function_prefix.as_bytes();
        let valid_prefix = script_prefix
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && script_prefix
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'_');
        if version::Version::parse(&info.version).is_none()
            || !version::api_syntax(&info.api)
            || [info.name.as_str(), &info.description, &info.license]
                .iter()
                .any(|s| s.trim().is_empty())
            || info.authors.is_empty()
            || info.authors.iter().any(|s| s.trim().is_empty())
            || !valid_prefix
            || !kind_valid(info)
            || !info.permissions.iter().all(|p| permission_syntax(p))
            || !info.script_permissions.iter().all(|p| permission_syntax(p))
            || self
                .requires
                .iter()
                .any(|r| !valid_id(&r.id) || version::Requirement::parse(&r.version).is_none())
            || self.after.iter().any(|id| !valid_id(id))
            || self
                .plugins
                .iter()
                .any(|name| !install::safe_leaf(name) || !fnv_install::plugins::is_plugin(name))
            || !valid_hash(&self.sha256)
            || !(1..=MAX_DOWNLOAD).contains(&self.size_bytes)
        {
            return Err(format!("Invalid release metadata for {}.", info.name));
        }
        repo.check_asset_url(&self.download_url, &self.tag)
    }

    fn file(&self) -> &str {
        self.download_url.rsplit('/').next().unwrap_or_default()
    }
}

/// An index entry as the launcher offers it: `current` is the newest release this build can
/// read and run (the index's own current when it can), `previous_versions` the readable ones
/// below it, `newer` the releases above it that this build can't use [design].
#[derive(Debug)]
struct Entry {
    id: String,
    current: Release,
    previous_versions: Vec<Release>,
    newer: Vec<Newer>,
}

/// A release above the offered one that this build can't use. Only its version and the reason
/// are kept, so it can never be installed.
#[derive(Debug)]
struct Newer {
    version: String,
    /// What this build lacks; `None` when it can't even read the release.
    why: Option<String>,
}

impl Newer {
    /// The line the details show for it.
    fn line(&self) -> String {
        match &self.why {
            Some(why) => format!("Version {}: {why}", self.version),
            None => format!("Version {} {RELEASE_UNREADABLE}", self.version),
        }
    }
}

#[derive(Debug)]
struct Catalog {
    source_id: String,
    name: String,
    generated_at: String,
    mods: Vec<Entry>,
    /// IDs of entries that use something this build doesn't know. They can be listed but never
    /// installed: a field this build doesn't know may be a safety rule it can't enforce.
    unreadable: Vec<String>,
}

/// The index as written, entries still raw so one entry this build can't read can't spoil the rest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalog {
    schema_version: u32,
    source_id: String,
    name: String,
    repo: Repo,
    homepage: String,
    generated_at: String,
    mods: Vec<serde_json::Value>,
}

/// What this build knows of an index entry. `the_launcher_knows_every_field_of_the_schema`
/// holds these to the schema.
const ENTRY_FIELDS: &[&str] = &["id", "previous_versions"];
const RELEASE_FIELDS: &[&str] = &[
    "name", "version", "api", "component", "runtime", "scripts", "description", "authors",
    "license", "function-prefix", "permissions", "script-permissions", "limits", "requires",
    "after", "plugins", "tier", "tag", "download_url", "sha256", "size_bytes", "changelog",
];
const REQUIREMENT_FIELDS: &[&str] = &["id", "version"];
const LIMIT_FIELDS: &[&str] = &["memory-mb", "motion-workers"];

/// Shown for an entry this build can't read; it doesn't promise that updating helps.
const UNREADABLE: &str = "This entry uses something this NVForever doesn't understand.";
/// Why a single release of an entry can't be used, when it has something this build doesn't know.
const RELEASE_UNREADABLE: &str = "uses something this NVForever doesn't understand.";

type Fields = serde_json::Map<String, serde_json::Value>;

fn outside(value: &serde_json::Value, known: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.keys().any(|k| !known.contains(&k.as_str())))
}

/// Whether a release (or an entry, which holds its current release) has a field this build doesn't know.
fn release_is_newer(fields: &Fields, own: &[&str]) -> bool {
    fields.iter().any(|(key, value)| match key.as_str() {
        "requires" => value
            .as_array()
            .is_some_and(|a| a.iter().any(|r| outside(r, REQUIREMENT_FIELDS))),
        "limits" => outside(value, LIMIT_FIELDS),
        key => !RELEASE_FIELDS.contains(&key) && !own.contains(&key),
    })
}

/// Whether a release (as written in the index) is too new for this build: a field, runtime or
/// tier it doesn't know. `js` is not new: it stays refused by `kind_valid`.
fn too_new(fields: &Fields, own: &[&str]) -> bool {
    let unknown = |key: &str, known: &[&str]| {
        fields
            .get(key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|v| !known.contains(&v))
    };
    release_is_newer(fields, own)
        || unknown("runtime", &["wasm", "luau", "script-host", "js"])
        || unknown("tier", &["visual", "gameplay"])
}

/// A release this build can't read keeps only its version and asset; the known fields it has
/// must all be there and are held to their rules, so a missing or bad one rejects the source as
/// for any release.
fn check_unread(fields: &Fields, repo: &Repo) -> Result<(String, (String, String)), String> {
    let bad = || "Invalid release metadata in the code-mod index.".to_string();
    let text = |key: &str| {
        fields
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(bad)
    };
    let version = text("version")?;
    if version::Version::parse(version).is_none() || !valid_hash(text("sha256")?) {
        return Err(bad());
    }
    if !fields
        .get("size_bytes")
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|n| (1..=MAX_DOWNLOAD).contains(&n))
    {
        return Err(bad());
    }
    let (tag, url) = (text("tag")?, text("download_url")?);
    repo.check_asset_url(url, tag)?;
    let file = url.rsplit('/').next().unwrap_or_default();
    Ok((version.to_string(), (tag.to_string(), file.to_string())))
}

/// Reads one entry release by release: each is judged on its own, and the newest this build can
/// read and run is offered. `None` when it can read none of them [design].
fn read_entry(
    id: String,
    value: serde_json::Value,
    repo: &Repo,
    assets: &mut BTreeSet<(String, String)>,
) -> Result<Option<Entry>, String> {
    let invalid = |e: serde_json::Error| format!("Invalid code-mod index: {e}");
    let serde_json::Value::Object(mut top) = value else {
        return Err("Invalid code-mod index: an entry is not an object.".into());
    };
    let top_new = too_new(&top, ENTRY_FIELDS);
    top.remove("id");
    let old = match top.remove("previous_versions") {
        None => Vec::new(),
        Some(serde_json::Value::Array(old)) => old,
        Some(_) => return Err("Invalid code-mod index: previous_versions is not a list.".into()),
    };
    let mut releases = vec![(top, top_new)];
    for release in old {
        let serde_json::Value::Object(fields) = release else {
            return Err("Invalid code-mod index: a release is not an object.".into());
        };
        let new = too_new(&fields, &[]);
        releases.push((fields, new));
    }
    // (version, the release when this build can read it)
    let mut all: Vec<(String, Option<Release>)> = Vec::new();
    for (fields, new) in releases {
        if new {
            let (version, asset) = check_unread(&fields, repo)?;
            if !assets.insert(asset) {
                return Err(format!("Duplicate release in the index for {id}."));
            }
            all.push((version, None));
        } else {
            let release: Release = serde_json::from_value(serde_json::Value::Object(fields)).map_err(invalid)?;
            release.validate(repo)?;
            if !assets.insert((release.tag.clone(), release.file().to_string())) {
                return Err(format!("Duplicate release in the index for {id}."));
            }
            all.push((release.info.version.clone(), Some(release)));
        }
    }
    let mut versions = BTreeSet::new();
    if !all.iter().all(|(v, _)| versions.insert(v.clone())) {
        return Err(format!("Duplicate release in the index for {id}."));
    }
    let declared = all[0].0.clone();
    if all.iter().any(|(v, _)| version::compare(v, &declared).is_some_and(|o| o.is_gt())) {
        return Err(format!(
            "Historical release is newer than the current release for {id}."
        ));
    }
    all.sort_by(|a, b| version::compare(&b.0, &a.0).unwrap_or(std::cmp::Ordering::Equal));
    let offered = all
        .iter()
        .position(|(_, r)| r.as_ref().is_some_and(Release::compatible))
        .or_else(|| all.iter().position(|(_, r)| r.is_some()));
    let Some(offered) = offered else {
        return Ok(None);
    };
    let mut rest = all.into_iter();
    let newer = rest
        .by_ref()
        .take(offered)
        .map(|(version, release)| Newer {
            why: release.and_then(|r| r.unsupported()),
            version,
        })
        .collect();
    let current = rest.next().and_then(|(_, r)| r).expect("the offered release is readable");
    Ok(Some(Entry {
        id,
        current,
        previous_versions: rest.filter_map(|(_, r)| r).collect(),
        newer,
    }))
}

impl Catalog {
    fn parse(bytes: &[u8], source: &Repo) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_METADATA {
            return Err("Code-mod index exceeds its size limit.".into());
        }
        let raw: RawCatalog =
            serde_json::from_slice(bytes).map_err(|e| format!("Invalid code-mod index: {e}"))?;
        if raw.schema_version != 1
            || !raw.repo.matches(source)
            || !valid_id(&raw.source_id)
            || raw.name.trim().is_empty()
            || !valid_timestamp(&raw.generated_at)
            || https_uri(&raw.homepage).is_none()
        {
            return Err(
                "Unsupported index version, repository mismatch, or invalid source metadata."
                    .into(),
            );
        }
        // An entry none of whose releases this build can read is set aside by its ID. Anything else
        // wrong with an entry (a bad hash, a foreign URL, a missing field) still rejects the source.
        let mut mods = Vec::new();
        let mut unreadable = Vec::new();
        let mut ids = BTreeSet::new();
        let mut assets = BTreeSet::new();
        for value in raw.mods {
            let id = value
                .get("id")
                .and_then(serde_json::Value::as_str)
                .filter(|id| valid_id(id))
                .map(str::to_string)
                .ok_or("Invalid or missing mod ID in the code-mod index.")?;
            if !ids.insert(id.clone()) {
                return Err(format!("Invalid or duplicate mod ID: {id}"));
            }
            match read_entry(id.clone(), value, &raw.repo, &mut assets)? {
                Some(entry) => mods.push(entry),
                None => unreadable.push(id),
            }
        }
        let catalog = Self {
            source_id: raw.source_id,
            name: raw.name,
            generated_at: raw.generated_at,
            mods,
            unreadable,
        };
        Ok(catalog)
    }
}

// Catalogs use UTC with seconds (no fractional seconds or offsets).
fn valid_timestamp(value: &str) -> bool {
    let s = value.as_bytes();
    if s.len() != 20 || [4, 7, 10, 13, 16, 19].map(|i| s[i]) != *b"--T::Z" {
        return false;
    }
    let Some((year, month, day, hour, minute, second)) = (|| {
        let n = |r| {
            std::str::from_utf8(s.get(r)?).ok().and_then(|s| {
                s.bytes()
                    .all(|c| c.is_ascii_digit())
                    .then(|| s.parse::<u32>().ok())
                    .flatten()
            })
        };
        Some((
            n(0..4)?,
            n(5..7)?,
            n(8..10)?,
            n(11..13)?,
            n(14..16)?,
            n(17..19)?,
        ))
    })() else {
        return false;
    };
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            28 + u32::from(
                year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)),
            )
        }
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day) && hour < 24 && minute < 60 && second < 60
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn parse_sums(bytes: &[u8]) -> Result<BTreeMap<&str, &str>, String> {
    if bytes.len() as u64 > MAX_METADATA {
        return Err("Checksum file exceeds its size limit.".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let mut sums = BTreeMap::new();
    for line in text.lines() {
        let (hash, file) = line
            .split_once("  ")
            .or_else(|| line.split_once(" *"))
            .ok_or("Malformed SHA256SUMS.txt line.")?;
        if !valid_hash(hash) || !token(file, 180) || sums.insert(file, hash).is_some() {
            return Err("Invalid or duplicate SHA256SUMS.txt entry.".into());
        }
    }
    Ok(sums)
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(std::time::Duration::from_secs(35)))
        .https_only(true)
        .max_redirects(0)
        .user_agent(concat!("NVForever-Launcher/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
});

fn redirect(repo: &Repo, from: &str, to: &str, file: &str) -> Result<String, String> {
    let to = if to.starts_with('/') && !to.starts_with("//") {
        format!("https://github.com{to}")
    } else {
        to.to_string()
    };
    let uri = https_uri(&to).ok_or("Unsafe release redirect.")?;
    let latest = format!("{}/releases/latest/download/{file}", repo.url());
    let direct_asset = |url: &str| {
        repo.release_path(url)
            .is_some_and(|(tag, name)| token(tag, 128) && name == file)
    };
    // GitHub may resolve latest to a tag, then serve the file from its release CDN.
    // The signed CDN URL is terminal; any redirection by that host fails.
    if (from == latest && direct_asset(&to))
        || ((from == latest || direct_asset(from))
            && uri
                .authority()
                .is_some_and(|a| a.as_str() == "release-assets.githubusercontent.com")
            && uri.path().starts_with("/github-production-release-asset/")
            && uri.query().is_some())
    {
        Ok(to)
    } else {
        Err("Release redirect left the selected GitHub repository or its asset server.".into())
    }
}

/// Held by each test that sets `NVF_LAUNCHER_CODEMODS_DIR`, which the whole process sees.
#[cfg(all(test, feature = "dev-source"))]
static DEV_SOURCE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Developer builds only (the `dev-source` feature, for testing the page with made-up mods):
/// with `NVF_LAUNCHER_CODEMODS_DIR=<folder>` set, a source's files are read from
/// `<folder>/<owner>/<repo>/<file>` instead of GitHub. Whoever sets it chooses what gets
/// installed under a source's name, the official one included, so the feature must never be
/// in a release or CI build.
#[cfg(feature = "dev-source")]
fn local_source(repo: &Repo, file: &str, cap: u64) -> Option<Result<Vec<u8>, String>> {
    let mut path = std::path::PathBuf::from(std::env::var_os("NVF_LAUNCHER_CODEMODS_DIR")?);
    path.extend(repo.0.split('/'));
    path.push(file);
    Some(
        std::fs::File::open(path)
            .map_err(|e| format!("Could not read {file} of {} locally: {e}", repo.0))
            .and_then(|source| read_capped(source, file, cap)),
    )
}

#[cfg(not(feature = "dev-source"))]
fn local_source(_: &Repo, _: &str, _: u64) -> Option<Result<Vec<u8>, String>> {
    None
}

fn read_capped(source: impl Read, file: &str, cap: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    source
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > cap {
        return Err(format!("{file} exceeds its download size limit."));
    }
    Ok(bytes)
}

fn fetch(repo: &Repo, mut url: String, file: &str, cap: u64) -> Result<Vec<u8>, String> {
    if let Some(local) = local_source(repo, file, cap) {
        return local;
    }
    for _ in 0..3 {
        let mut response = AGENT.get(&url).call().map_err(|e| match e {
            ureq::Error::StatusCode(code) => {
                format!("GitHub returned HTTP {code} for {} ({file}).", repo.0)
            }
            _ => format!("Could not download {file} from {}.", repo.0),
        })?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .and_then(|h| h.to_str().ok())
                .ok_or("Missing GitHub redirect destination.")?;
            url = redirect(repo, &url, location, file)?;
            continue;
        }
        if response.status() != 200 {
            return Err(format!("Unexpected download status {}.", response.status()));
        }
        return read_capped(response.body_mut().as_reader(), file, cap);
    }
    Err("Too many GitHub release redirects.".into())
}

/// The catalog and the index bytes it was read from (which the browser keeps for offline use).
fn fetch_index(repo: &Repo) -> Result<(Catalog, Vec<u8>), String> {
    let bytes = fetch(
        repo,
        format!("{}/releases/latest/download/{INDEX}", repo.url()),
        INDEX,
        MAX_METADATA,
    )?;
    let catalog = Catalog::parse(&bytes, repo)?;
    Ok((catalog, bytes))
}

#[cfg(test)]
mod tests;
