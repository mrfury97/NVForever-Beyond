use super::{needs, *};
use fnv_install::{guard_write, ini_get, ini_pairs, ini_set, plugins, EngineHome, GameInstall};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Write};
use std::path::{Component, Path, PathBuf};

const REGISTRY: &str = "codemod_sources.toml";
const RECEIPT: &str = ".nvforever-source.json";
/// The installed package's SHA-256, in its own file: a launcher from before it refuses a
/// receipt with a field it doesn't know.
const RECEIPT_HASH: &str = ".nvforever-source.sha256";
const BROWSER: &str = ".codemod-browser";
/// Which sources are switched off, in the browser's own folder: `codemod_sources.toml` has
/// `deny_unknown_fields`, so a launcher from before must find that file as it always was [design].
const OFF: &str = "sources-off.json";
/// Each source's last catalog, one file per source, under `BROWSER` [design].
const CATALOGS: &str = "catalogs";
/// The most a saved catalog's file may hold: the index (at most `MAX_METADATA`) and its date, the
/// index written as a JSON string. Valid JSON at most doubles when escaped (`"`, `\` and line
/// breaks become two bytes; anything else stays as it is, a raw control character being invalid),
/// so a largest index fits with room to spare [design].
const MAX_SAVED: u64 = 4 * MAX_METADATA;
const MANIFEST: u64 = 64 * 1024;
/// Where the game keeps which code mods are on and the permissions accepted for each
/// (docs/design/code-mods.md §5); NVForever.ini only has the switch for all of them.
const SWITCHES: &str = "codemods.ini";
const MAX_SWITCHES: u64 = 256 * 1024;
// M1's component reader applies this to the extracted Wasm file.
const MAX_COMPONENT: u64 = 32 * 1024 * 1024;
// The game's script package rules (`fnv_codemod::MAX_SCRIPT_*`).
const MAX_SCRIPT_FILES: usize = 32;
const MAX_SCRIPT_BYTES: u64 = 128 * 1024;
const MAX_TOTAL_SCRIPT_BYTES: u64 = 512 * 1024;
const MAX_EXPANDED: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 1024;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    #[serde(default)]
    github: Vec<Repo>,
}

pub(super) fn sources(home: &EngineHome) -> Result<Vec<Repo>, String> {
    let mut repos = vec![Repo(OFFICIAL.to_string())];
    if let Some(bytes) = read_local(&home.root.join(REGISTRY), MAX_METADATA).map_err(string)? {
        let registry: Registry =
            fnv_util::parse_toml(std::str::from_utf8(&bytes).map_err(string)?)?;
        if registry.github.len() > 31 {
            return Err("The browser supports up to 32 sources.".into());
        }
        for repo in registry.github {
            if !repos.iter().any(|r| r.matches(&repo)) {
                repos.push(repo);
            }
        }
    }
    Ok(repos)
}

pub(super) fn add_repo(home: &EngineHome, repo: Repo) -> Result<(), String> {
    edit_sources(home, |repos| {
        if repos.iter().any(|r| r.matches(&repo)) {
            return Err("This GitHub repository is already a source.".into());
        }
        repos.push(repo);
        Ok(())
    })
}

pub(super) fn remove_repo(home: &EngineHome, repo: &Repo) -> Result<(), String> {
    // One lock for the registry and the off-list, so a busy lock cannot leave one done.
    let guard = lock(home)?;
    edit_sources_locked(home, &guard, |repos| {
        if repo.verified() {
            return Err("The stock source is part of NVForever.".into());
        }
        repos.retain(|r| !r.matches(repo));
        Ok(())
    })?;
    // What was kept for it is of no use now; a leftover is harmless, so a failure is not one.
    let _ = fs::remove_file(saved_path(home, repo));
    if sources_off(home).is_ok_and(|off| off.iter().any(|r| r.matches(repo))) {
        let _ = write_off(home, &guard, &[], |off| off.retain(|r| !r.matches(repo)));
    }
    Ok(())
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Off {
    #[serde(default)]
    off: Vec<Repo>,
}

/// The sources switched off (the official one may be among them).
pub(super) fn sources_off(home: &EngineHome) -> Result<Vec<Repo>, String> {
    let path = home.root.join(BROWSER).join(OFF);
    match read_local(&path, MAX_METADATA).map_err(string)? {
        None => Ok(Vec::new()),
        Some(bytes) => Ok(serde_json::from_slice::<Off>(&bytes)
            .map_err(|e| format!("Could not read which sources are off: {e}"))?
            .off),
    }
}

/// Rewrite the off-list. A file that cannot be parsed is replaced, starting from `known` (what
/// the page believes is off) instead of failing on every press; a file that cannot be read still fails.
fn write_off(
    home: &EngineHome,
    _lock: &HomeLock,
    known: &[Repo],
    edit: impl FnOnce(&mut Vec<Repo>),
) -> Result<(), String> {
    let path = home.root.join(BROWSER).join(OFF);
    let mut off = match read_local(&path, MAX_METADATA).map_err(string)? {
        None => Vec::new(),
        Some(bytes) => serde_json::from_slice::<Off>(&bytes).map_or_else(|_| known.to_vec(), |o| o.off),
    };
    edit(&mut off);
    let body = serde_json::to_vec(&Off { off }).map_err(string)?;
    make_dir(&home.root.join(BROWSER)).map_err(string)?;
    write_atomic(&home.root.join(BROWSER).join(OFF), &body).map_err(string)
}

/// Switch a source on or off: one locked, atomic write that changes nothing when it fails.
pub(super) fn set_source_on(
    home: &EngineHome,
    known: &[Repo],
    repo: &Repo,
    on: bool,
) -> Result<(), String> {
    let guard = lock(home)?;
    write_off(home, &guard, known, |off| {
        off.retain(|r| !r.matches(repo));
        if !on {
            off.push(repo.clone());
        }
    })
    .map_err(|e| format!("Could not save the switch, so nothing changed: {e}"))
}

/// A source's catalog as last fetched.
pub(super) struct Saved {
    pub(super) date: String,
    pub(super) index: Vec<u8>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedFile {
    date: String,
    index: String,
}

fn saved_path(home: &EngineHome, repo: &Repo) -> PathBuf {
    // Repository names hold only letters, digits and `._-`, so `~` cannot be part of one.
    let name = repo.0.to_ascii_lowercase().replace('/', "~");
    home.root.join(BROWSER).join(CATALOGS).join(format!("{name}.json"))
}

/// Keep `index`, a catalog this fetch read, with the day it was read; replaces the earlier copy whole.
pub(super) fn save_catalog(
    home: &EngineHome,
    repo: &Repo,
    index: &[u8],
    date: &str,
) -> Result<(), String> {
    let file = SavedFile {
        date: date.to_owned(),
        index: String::from_utf8(index.to_vec()).map_err(string)?,
    };
    let body = serde_json::to_vec(&file).map_err(string)?;
    if body.len() as u64 > MAX_SAVED {
        return Err("The catalog is too big to keep.".into());
    }
    make_dir(&home.root.join(BROWSER)).map_err(string)?;
    make_dir(&home.root.join(BROWSER).join(CATALOGS)).map_err(string)?;
    write_atomic(&saved_path(home, repo), &body).map_err(string)
}

/// The kept catalog, if any; a copy that cannot be read is an error, not a copy.
pub(super) fn read_saved(home: &EngineHome, repo: &Repo) -> Result<Option<Saved>, String> {
    let Some(bytes) = read_local(&saved_path(home, repo), MAX_SAVED).map_err(string)? else {
        return Ok(None);
    };
    let file: SavedFile = serde_json::from_slice(&bytes)
        .map_err(|e| format!("The saved catalog of {} is unreadable: {e}", repo.0))?;
    Ok(Some(Saved {
        date: file.date,
        index: file.index.into_bytes(),
    }))
}

/// The UTC day of a Unix time, as `YYYY-MM-DD`.
pub(super) fn civil_date(seconds: u64) -> String {
    // Days since 1970-01-01 to a calendar date (the proleptic Gregorian one).
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    civil_date(seconds)
}

fn edit_sources(
    home: &EngineHome,
    edit: impl FnOnce(&mut Vec<Repo>) -> Result<(), String>,
) -> Result<(), String> {
    let guard = lock(home)?;
    edit_sources_locked(home, &guard, edit)
}

/// `edit_sources` for a caller that holds the lock.
fn edit_sources_locked(
    home: &EngineHome,
    _lock: &HomeLock,
    edit: impl FnOnce(&mut Vec<Repo>) -> Result<(), String>,
) -> Result<(), String> {
    let mut repos = sources(home)?;
    edit(&mut repos)?;
    if repos.len() > 32 {
        return Err("The browser supports up to 32 sources.".into());
    }
    let github = repos
        .into_iter()
        .filter(|r| !r.verified())
        .map(String::from)
        .collect::<Vec<_>>();
    // A JSON array of these ASCII repository tokens is also a TOML array of strings.
    let body = format!(
        "github = {}\n",
        serde_json::to_string(&github).map_err(string)?
    );
    if body.len() as u64 > MAX_METADATA {
        return Err("Source registry exceeds its size limit.".into());
    }
    write_atomic(&home.root.join(REGISTRY), body.as_bytes()).map_err(string)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub(super) repo: Repo,
    pub(super) version: String,
    pub(super) pinned: bool,
    /// None for an install from before the hash was recorded: nothing is compared.
    #[serde(skip)]
    pub(super) sha256: Option<String>,
}

impl Receipt {
    /// Whether `release` has the installed version's number but other files.
    pub(super) fn changed(&self, release: &Release) -> bool {
        version::compare(&release.info.version, &self.version).is_some_and(|o| o.is_eq())
            && self.sha256.as_ref().is_some_and(|h| *h != release.sha256)
    }
}

/// Where an installed package lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Origin {
    /// In the home's `codemods/`, put there by the browser.
    Browser,
    /// In the home's `codemods/`, copied in by hand.
    ByHand,
    /// In `Data/NVForever/CodeMods`.
    Data,
    /// In an enabled mod of the Mods page.
    Mod(String),
}

/// An installed package, as its own manifest describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Package {
    pub(super) name: String,
    pub(super) version: String,
    pub(super) authors: Vec<String>,
    pub(super) description: String,
    pub(super) permissions: BTreeSet<String>,
    pub(super) required: Vec<Requirement>,
    pub(super) optional: Vec<Requirement>,
    pub(super) after: Vec<String>,
    pub(super) origin: Origin,
    /// Why the game cannot take this package.
    pub(super) broken: Option<String>,
}

pub(super) struct Local {
    pub(super) installed: BTreeMap<String, Option<Receipt>>,
    /// Each installed mod as the game finds it: a later layer's copy over `Data`'s, the
    /// home's over both.
    pub(super) packages: BTreeMap<String, Package>,
    plugins: BTreeSet<String>,
    /// `codemods.ini` as text.
    pub(super) switches: String,
    /// NVForever.ini's switch for all code mods.
    pub(super) all_on: bool,
}

impl Local {
    pub(super) fn read(
        home: &EngineHome,
        active_plugins: BTreeSet<String>,
        data: Option<&Path>,
    ) -> Result<Self, String> {
        let mut local = Self {
            installed: BTreeMap::new(),
            packages: BTreeMap::new(),
            plugins: active_plugins,
            switches: switches(home).map_err(string)?,
            // As the rest of the launcher reads it: a file that cannot be read is empty.
            all_on: needs::all_on(&ini_text(home).unwrap_or_default()),
        };
        if let Some(folder) = data.and_then(data_codemods) {
            local.scan_layer(&folder, &Origin::Data)?;
        }
        // Under Mod Organizer 2 as well: this launcher's Play passes these to the game.
        let mods = home.mods();
        for layer in plugins::mod_content_layers(&mods) {
            let folder = match layer.parent() {
                Some(parent) if parent != mods => parent,
                _ => layer.as_path(),
            };
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            if let Some(codemods) = data_codemods(&layer) {
                local.scan_layer(&codemods, &Origin::Mod(name.into_owned()))?;
            }
        }
        local.scan_home(&home.root.join("codemods"))?;
        Ok(local)
    }

    /// The home's copy over a layer's: a copy the game cannot take leaves an earlier readable
    /// one in use. Between layers the later file replaces the earlier, readable or not.
    fn add(&mut self, id: String, package: Package) {
        if package.broken.is_some() && self.package(&id).is_some() {
            return;
        }
        self.packages.insert(id, package);
    }

    /// A `NVForever/CodeMods` folder of `Data` or of a mod: what has a `codemod.toml`. The
    /// game's file index folds names to lower case.
    fn scan_layer(&mut self, root: &Path, origin: &Origin) -> Result<(), String> {
        let Ok(entries) = fs::read_dir(root) else {
            return Ok(());
        };
        for entry in entries {
            let path = entry.map_err(string)?.path();
            let Some(manifest) = fnv_install::child_ci(&path, "codemod.toml") else {
                continue;
            };
            let id = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            let mut bytes = Vec::new();
            let text = File::open(manifest)
                .and_then(|file| file.take(MANIFEST + 1).read_to_end(&mut bytes))
                .map_err(string);
            let present = text.and_then(|size| {
                if size as u64 > MANIFEST {
                    return Err("codemod.toml is too large.".into());
                }
                parse_present(&bytes)
            });
            let package = package(&id, present, origin.clone());
            self.installed.insert(id.clone(), None);
            self.packages.insert(id, package);
        }
        Ok(())
    }

    /// The home's `codemods/`: every folder is a package to the game.
    fn scan_home(&mut self, root: &Path) -> Result<(), String> {
        if !directory_exists(root).map_err(string)? {
            return Ok(());
        }
        for entry in fs::read_dir(root).map_err(string)? {
            let entry = entry.map_err(string)?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if id.starts_with('.') || !entry.file_type().map_err(string)?.is_dir() {
                continue;
            }
            let path = entry.path();
            let receipt = receipt(&path).unwrap_or(None);
            let origin = if receipt.is_some() {
                Origin::Browser
            } else {
                Origin::ByHand
            };
            let package = package(&id, read_present(&path), origin);
            self.installed.insert(id.clone(), receipt);
            self.add(id, package);
        }
        Ok(())
    }

    pub(super) fn warnings(&self, release: &Release) -> Vec<String> {
        let mut warnings = Vec::new();
        for r in &release.requires {
            let found = self
                .package(&r.id)
                .and_then(|p| version::Version::parse(&p.version));
            let matches = found
                .zip(version::Requirement::parse(&r.version))
                .is_some_and(|(version, requirement)| requirement.matches(version));
            if !matches {
                warnings.push(format!(
                    "Required code mod missing or incompatible: {}",
                    version::needed_mod(&r.id, &r.version)
                ));
            } else if !self.is_on(&r.id) {
                warnings.push(format!("Required code mod is disabled: {}", r.id));
            }
        }
        for name in &release.plugins {
            if !self.plugins.contains(&name.to_ascii_lowercase()) {
                warnings.push(format!(
                    "Plugin is missing from the active load order: {name}"
                ));
            }
        }
        warnings
    }
}

pub(super) fn game_install(ini: &str) -> Option<GameInstall> {
    std::env::var_os("NVFOREVER_DATA")
        .map(PathBuf::from)
        .or_else(fnv_install::mo2::game_dir)
        .and_then(|path| GameInstall::open(path).ok())
        .or_else(|| crate::launch::game_from_ini(ini))
}

pub(crate) fn has_package_manifests(home: Option<&EngineHome>, ini: &str) -> bool {
    let data = game_install(ini).and_then(|game| data_codemods(&game.data));
    let home = home.map(|home| home.root.join("codemods"));
    [data, home].iter().flatten().any(|root| contains_package_manifest(root))
}

fn contains_package_manifest(root: &Path) -> bool {
    fs::read_dir(root).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && valid_id(&entry.file_name().to_string_lossy())
                && entry.path().join("codemod.toml").is_file()
        })
    })
}

fn data_codemods(data: &Path) -> Option<PathBuf> {
    fnv_install::child_ci(data, "NVForever")
        .and_then(|folder| fnv_install::child_ci(&folder, "CodeMods"))
}

fn refuse_data_collision(game: Option<&GameInstall>, id: &str) -> Result<(), String> {
    let Some(folder) = game.and_then(|game| data_codemods(&game.data)) else {
        return Ok(());
    };
    for entry in fs::read_dir(folder).map_err(string)? {
        let entry = entry.map_err(string)?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(id))
        {
            return Err(format!(
                "A package with ID {id} already exists under Data/NVForever/CodeMods."
            ));
        }
    }
    Ok(())
}

pub(super) fn active_plugins(
    home: &EngineHome,
    game: Option<&GameInstall>,
) -> Result<BTreeSet<String>, String> {
    let lowercase = |name: String| name.to_ascii_lowercase();
    let mo2 = game
        .map(fnv_install::mo2::sync)
        .transpose()
        .map_err(string)?
        .flatten();
    if let Some((_, sync)) = mo2 {
        return Ok(sync.load.into_iter().map(lowercase).collect());
    }
    let file = home.plugins_file();
    let mut list = match fs::read_to_string(file) {
        Ok(text) => plugins::PluginList::parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => plugins::PluginList::default(),
        Err(error) => return Err(string(error)),
    };
    if let Some(game) = game {
        let mods = home.mods();
        let present = plugins::present_plugins(game, &mods).map_err(string)?;
        let layers = plugins::mod_content_layers(&mods);
        let layered = plugins::layered_plugin_files(&layers, Some(&mods));
        let available: Vec<_> = present
            .into_iter()
            .filter(|name| {
                game.data_file(name).is_some() || layered.contains_key(&name.to_ascii_lowercase())
            })
            .collect();
        list.add_new(&available);
        let (load, _, _) = list.load_order(&available);
        return Ok(load.into_iter().map(lowercase).collect());
    }
    Ok(list
        .entries
        .into_iter()
        .filter(|e| e.active)
        .map(|e| lowercase(e.name))
        .collect())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn install(
    home: &EngineHome,
    repo: &Repo,
    id: &str,
    release: &Release,
    previous: Option<&Receipt>,
    pin: bool,
    needing: &[String],
    may_change: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    prepare(repo, id, release)?;
    let sums = fetch(repo, repo.asset(&release.tag, SUMS), SUMS, MAX_METADATA)?;
    // Verify the index and checksum list agree before requesting the package.
    check_sums(release, &sums)?;
    let bytes = fetch(
        repo,
        release.download_url.clone(),
        release.file(),
        release.size_bytes,
    )?;
    // The game may have started during the download.
    may_change()?;
    install_bytes(home, repo, id, release, previous, pin, needing, &sums, &bytes)
}

fn prepare(repo: &Repo, id: &str, release: &Release) -> Result<(), String> {
    check_install_id(id)?;
    release.validate(repo)?;
    release.unsupported().map_or(Ok(()), Err)
}

fn check_sums(release: &Release, sums: &[u8]) -> Result<(), String> {
    if parse_sums(sums)?.get(release.file()).copied() != Some(&release.sha256) {
        return Err("SHA256SUMS.txt does not agree with the catalog for this package.".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn install_bytes(
    home: &EngineHome,
    repo: &Repo,
    id: &str,
    release: &Release,
    previous: Option<&Receipt>,
    pin: bool,
    // The mods that are on and need this one: switched off with it.
    needing: &[String],
    sums: &[u8],
    bytes: &[u8],
) -> Result<(), String> {
    prepare(repo, id, release)?;
    check_sums(release, sums)?;
    if bytes.len() as u64 != release.size_bytes
        || format!("{:x}", Sha256::digest(bytes)) != release.sha256
    {
        return Err("Downloaded archive does not match its declared size and SHA-256.".into());
    }
    let _lock = lock(home)?;
    let ini = ini_text(home).map_err(string)?;
    let game = game_install(&ini);
    guard_write(&home.root, game.as_ref()).map_err(string)?;
    refuse_data_collision(game.as_ref(), id)?;
    let state = home.root.join(BROWSER);
    let root = home.root.join("codemods");
    make_dir(&root).map_err(string)?;
    let target = root.join(id);
    let backup = state.join(format!("previous-{id}"));
    recover_swap(&target, &backup)?;
    verify_owner(&target, repo, previous)?;
    if previous.is_some_and(|r| r.pinned) && !pin {
        return Err("Unpin the installed version before updating.".into());
    }
    if previous.is_some_and(|r| r.changed(release)) {
        return Err("The source changed this package without a new version.".into());
    }

    let stage = state.join("staging");
    remove_tree(&stage).map_err(string)?;
    make_dir(&stage).map_err(string)?;
    let result = (|| {
        unpack(bytes, &stage)?;
        let manifest = read_manifest(&stage)?;
        if manifest.id != id
            || manifest.info.compared() != release.info.compared()
            || manifest.requires() != release.requires
            || manifest.load.after != release.after
            || manifest.load.plugins != release.plugins
        {
            return Err(
                "The archive manifest does not match the reviewed catalog metadata.".into(),
            );
        }
        // The catalog already passed kind_valid and the manifest must equal it, so this is the
        // package's own files against the game's limits (component size, or script sizes).
        match manifest.info.runtime.as_deref() {
            None | Some("wasm") => {
                let component = manifest
                    .info
                    .component
                    .as_deref()
                    .and_then(component_path)
                    .ok_or("Component must be a relative .wasm path inside the mod folder.")?;
                let component = metadata(&stage.join(component))
                    .map_err(string)?
                    .filter(fs::Metadata::is_file)
                    .ok_or("Archive is missing its declared Wasm component.")?;
                if component.len() > MAX_COMPONENT {
                    return Err(format!("Wasm component exceeds {MAX_COMPONENT} bytes."));
                }
            }
            Some("luau") | Some("script-host") => {
                if manifest.info.scripts.len() > MAX_SCRIPT_FILES {
                    return Err(format!(
                        "Script code mods list at most {MAX_SCRIPT_FILES} script files."
                    ));
                }
                let mut total: u64 = 0;
                for script in &manifest.info.scripts {
                    let path = safe_script_path(script)
                        .then(|| Path::new(script))
                        .ok_or("Scripts must be relative .lua or .luau paths inside the mod folder.")?;
                    let file = metadata(&stage.join(path))
                        .map_err(string)?
                        .filter(fs::Metadata::is_file)
                        .ok_or("Archive is missing a declared script file.")?;
                    if file.len() > MAX_SCRIPT_BYTES {
                        return Err(format!(
                            "Script file {script} exceeds {MAX_SCRIPT_BYTES} bytes."
                        ));
                    }
                    total += file.len();
                    if total > MAX_TOTAL_SCRIPT_BYTES {
                        return Err(format!(
                            "Script files together exceed {MAX_TOTAL_SCRIPT_BYTES} bytes."
                        ));
                    }
                    // The game reads scripts as text.
                    if std::str::from_utf8(&fs::read(stage.join(path)).map_err(string)?).is_err() {
                        return Err(format!("Script file {script} is not valid UTF-8."));
                    }
                }
            }
            Some(other) => {
                return Err(format!("Unsupported code-mod runtime {other:?}."));
            }
        }
        store_receipt(
            &stage,
            &Receipt {
                repo: repo.clone(),
                version: manifest.info.version,
                pinned: pin,
                sha256: Some(release.sha256.clone()),
            },
        )?;
        // A manual package can appear while the archive is being unpacked.
        refuse_data_collision(game.as_ref(), id)?;
        // Disable before exposing any new bytes, including updates and rollback.
        let off: Vec<&str> = needing.iter().map(String::as_str).chain([id]).collect();
        disable_all(home, &off)?;
        if previous.is_some() {
            fs::rename(&target, &backup).map_err(string)?;
        }
        if let Err(error) = fs::rename(&stage, &target) {
            if previous.is_some() {
                fs::rename(&backup, &target).map_err(|restore| {
                    format!("Install failed: {error}. Previous version could not be restored: {restore}.")
                })?;
            }
            return Err(string(error));
        }
        Ok(())
    })();
    // After a successful swap the new directory is authoritative. Cleanup can be retried.
    let _ = remove_tree(&stage);
    if result.is_ok() {
        let _ = remove_tree(&backup);
    }
    result
}

pub(super) fn set_pin(
    home: &EngineHome,
    id: &str,
    expected: &Receipt,
    pinned: bool,
) -> Result<(), String> {
    let _lock = lock(home)?;
    let target = checked_target(home, id)?;
    verify_owner(&target, &expected.repo, Some(expected))?;
    store_receipt(
        &target,
        &Receipt {
            pinned,
            ..expected.clone()
        },
    )
}

pub(super) fn uninstall(home: &EngineHome, id: &str, expected: &Receipt) -> Result<(), String> {
    let _lock = lock(home)?;
    let target = checked_target(home, id)?;
    verify_owner(&target, &expected.repo, Some(expected))?;
    let removed = home.root.join(BROWSER).join(format!("removed-{id}"));
    remove_tree(&removed).map_err(string)?;
    disable(home, id)?;
    fs::rename(&target, &removed).map_err(string)?;
    // The install directory is gone even if a file handle delays trash cleanup.
    let _ = remove_tree(&removed);
    Ok(())
}

fn checked_target(home: &EngineHome, id: &str) -> Result<PathBuf, String> {
    check_install_id(id)?;
    let root = home.root.join("codemods");
    if !directory_exists(&root).map_err(string)? {
        return Err("Code-mod folder is missing.".into());
    }
    let path = root.join(id);
    recover_swap(
        &path,
        &home.root.join(BROWSER).join(format!("previous-{id}")),
    )?;
    Ok(path)
}

fn check_install_id(id: &str) -> Result<(), String> {
    if !valid_id(id) || !safe_leaf(id) || matches!(id, "enabled" | "visualbudgetms") {
        return Err("Code-mod ID is invalid or reserved by the launcher.".into());
    }
    Ok(())
}

pub(super) fn recover_pending(home: &EngineHome) -> Result<(), String> {
    let state = home.root.join(BROWSER);
    if !directory_exists(&state).map_err(string)? {
        return Ok(());
    }
    let _lock = lock(home)?;
    remove_tree(&state.join("staging")).map_err(string)?;
    let root = home.root.join("codemods");
    if !directory_exists(&root).map_err(string)? {
        return Ok(());
    }
    for path in fs::read_dir(&state).map_err(string)? {
        let path = path.map_err(string)?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if let Some(id) = name
            .strip_prefix("previous-")
            .filter(|id| check_install_id(id).is_ok())
        {
            recover_swap(&root.join(id), &path)?;
        } else if name
            .strip_prefix("removed-")
            .is_some_and(|id| check_install_id(id).is_ok())
        {
            let _ = remove_tree(&path);
        }
    }
    Ok(())
}

fn recover_swap(target: &Path, backup: &Path) -> Result<(), String> {
    if directory_exists(backup).map_err(string)? {
        if directory_exists(target).map_err(string)? {
            remove_tree(backup).map_err(string)?;
        } else {
            fs::rename(backup, target).map_err(string)?;
        }
    }
    Ok(())
}

fn verify_owner(target: &Path, repo: &Repo, expected: Option<&Receipt>) -> Result<(), String> {
    if directory_exists(target).map_err(string)? {
        let existing = receipt(target)?.ok_or("This code mod is managed outside the browser.")?;
        if !existing.repo.matches(repo) {
            return Err("This code mod belongs to a different source.".into());
        }
        if Some(&existing) != expected {
            return Err("The installed version changed. Refresh the browser and try again.".into());
        }
    } else if expected.is_some() {
        return Err("The installed version changed. Refresh the browser and try again.".into());
    }
    Ok(())
}

/// What the launcher needs of a mod already in a folder, however it got there (installed by
/// hand, by a mod manager, a script mod). It takes a manifest with fields this build doesn't
/// know, which only an install refuses.
#[derive(Deserialize)]
struct Present {
    id: String,
    name: Option<String>,
    version: String,
    api: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    permissions: BTreeSet<String>,
    #[serde(default)]
    load: Load,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

fn parse_present(bytes: &[u8]) -> Result<Present, String> {
    fnv_util::parse_toml(std::str::from_utf8(bytes).map_err(string)?)
}

fn read_present(folder: &Path) -> Result<Present, String> {
    let bytes = read_local(&folder.join("codemod.toml"), MANIFEST)
        .map_err(string)?
        .ok_or("Missing codemod.toml.")?;
    parse_present(&bytes)
}

/// The package of the folder named `id`, with why the game would refuse its manifest.
fn package(id: &str, present: Result<Present, String>, origin: Origin) -> Package {
    let broken = |why: String| Package {
        name: id.to_owned(),
        version: String::new(),
        authors: Vec::new(),
        description: String::new(),
        permissions: BTreeSet::new(),
        required: Vec::new(),
        optional: Vec::new(),
        after: Vec::new(),
        origin: origin.clone(),
        broken: Some(why),
    };
    let present = match present {
        Ok(present) => present,
        Err(error) => return broken(error),
    };
    let unknown = present
        .permissions
        .iter()
        .find(|p| !PERMISSIONS.iter().any(|(known, _)| known == p));
    if !valid_id(&present.id) || present.id != id {
        return broken("The manifest's ID does not match its folder.".into());
    }
    if !APIS.contains(&present.api.as_str()) {
        return broken(format!("Needs code-mod API {}, which this build lacks.", present.api));
    }
    if version::Version::parse(&present.version).is_none() {
        return broken(format!("{:?} is not a version number.", present.version));
    }
    if let Some(permission) = unknown {
        return broken(format!("Unknown permission: {permission}"));
    }
    let mut required = present.load.requires;
    let mut optional = Vec::new();
    for (id, spec) in present.dependencies {
        let (version, is_optional) = match spec {
            Dependency::Version(version) => (version, false),
            Dependency::Detailed { version, optional } => (version, optional),
        };
        let list = if is_optional { &mut optional } else { &mut required };
        list.push(Requirement { id, version });
    }
    Package {
        name: present.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| id.to_owned()),
        version: present.version,
        authors: present.authors,
        description: present.description,
        permissions: present.permissions,
        required,
        optional,
        after: present.load.after,
        origin,
        broken: None,
    }
}

fn read_manifest(folder: &Path) -> Result<Manifest, String> {
    let bytes = read_local(&folder.join("codemod.toml"), MANIFEST)
        .map_err(string)?
        .ok_or("Missing codemod.toml.")?;
    let manifest: Manifest = fnv_util::parse_toml(std::str::from_utf8(&bytes).map_err(string)?)?;
    if manifest.info.runtime.as_deref() == Some("js") {
        return Err("Script code mods are Luau-only; runtime = \"js\" is unsupported.".into());
    }
    Ok(manifest)
}

fn receipt(folder: &Path) -> Result<Option<Receipt>, String> {
    let receipt: Option<Receipt> = read_local(&folder.join(RECEIPT), MAX_METADATA)
        .map_err(string)?
        .map(|b| serde_json::from_slice(&b).map_err(string))
        .transpose()?;
    Ok(receipt.map(|mut receipt| {
        // A hash that can't be read checks nothing; it never takes the mod from the browser.
        receipt.sha256 = read_local(&folder.join(RECEIPT_HASH), 128)
            .ok()
            .flatten()
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|hash| valid_hash(hash));
        receipt
    }))
}

fn store_receipt(folder: &Path, receipt: &Receipt) -> Result<(), String> {
    let bytes = serde_json::to_vec(receipt).map_err(string)?;
    write_atomic(&folder.join(RECEIPT), &bytes).map_err(string)?;
    if let Some(hash) = &receipt.sha256 {
        write_atomic(&folder.join(RECEIPT_HASH), hash.as_bytes()).map_err(string)?;
    }
    Ok(())
}

/// NVForever.ini as the rest of the launcher reads it (`launch::write_ini`): through a link,
/// of any size.
pub(super) fn ini_text(home: &EngineHome) -> io::Result<String> {
    match fs::read_to_string(home.config_file()) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        text => text,
    }
}

fn switches(home: &EngineHome) -> io::Result<String> {
    let bytes = read_local(&home.root.join(SWITCHES), MAX_SWITCHES)?.unwrap_or_default();
    let text = String::from_utf8(bytes).map_err(io::Error::other)?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

/// `codemods.ini` as text; empty when there is none.
pub(super) fn switches_text(home: &EngineHome) -> Result<String, String> {
    switches(home).map_err(string)
}

/// Rewrite `codemods.ini`, under the home's lock.
pub(super) fn edit_switches(
    home: &EngineHome,
    edit: impl FnOnce(&str) -> String,
) -> Result<(), String> {
    let _lock = lock(home)?;
    let ini = switches(home).map_err(string)?;
    let text = edit(&ini);
    if text.len() as u64 > MAX_SWITCHES {
        return Err("Code-mod settings are too large.".into());
    }
    if text != ini {
        write_atomic(&home.root.join(SWITCHES), text.as_bytes()).map_err(string)?;
    }
    Ok(())
}

/// Store `codemods.ini`, under the caller's lock.
pub(super) fn write_switches(home: &EngineHome, old: &str, text: &str) -> Result<(), String> {
    if text.len() as u64 > MAX_SWITCHES {
        return Err("Code-mod settings are too large.".into());
    }
    guard_write(&home.root, None).map_err(string)?;
    if text != old {
        write_atomic(&home.root.join(SWITCHES), text.as_bytes()).map_err(string)?;
    }
    Ok(())
}

pub(super) fn restore_switches(home: &EngineHome, old: &str) -> Result<(), String> {
    write_atomic(&home.root.join(SWITCHES), old.as_bytes()).map_err(string)
}

pub(super) fn write_ini_text(home: &EngineHome, text: &str) -> Result<(), String> {
    let path = home.config_file();
    guard_write(&path, None).map_err(string)?;
    fnv_install::write_whole(&path, text.as_bytes()).map_err(string)
}

pub(super) fn disable(home: &EngineHome, id: &str) -> Result<(), String> {
    disable_all(home, &[id])
}

/// Switch `ids` off in one write.
pub(super) fn disable_all(home: &EngineHome, ids: &[&str]) -> Result<(), String> {
    let ini = switches(home).map_err(string)?;
    let mut disabled = ini.clone();
    for id in ids {
        disabled = ini_set(&disabled, "CodeMods", id, "0");
        // ini_set replaces the first occurrence. Refuse ambiguous hand-edited settings.
        if ini_pairs(&disabled, "CodeMods")
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case(id) && value != "0")
            || ini_get(&disabled, "CodeMods", id).as_deref() != Some("0")
        {
            return Err(
                "Resolve duplicate code-mod settings in codemods.ini before installing.".into(),
            );
        }
    }
    if disabled != ini {
        write_atomic(&home.root.join(SWITCHES), disabled.as_bytes()).map_err(string)?;
    }
    Ok(())
}

/// RAII guard for the engine-home codemod lock file.
///
/// Explicitly calls [`File::unlock`] before closing the handle so an
/// open-file-description lock (`flock(2)` on Linux, `UnlockFileEx` on Windows)
/// is released immediately even if a concurrently spawned child process
/// transiently inherited a duplicate descriptor before `execve` (`O_CLOEXEC`)
/// [documented: Linux flock(2) / Rust std::fs::File::unlock].
pub(crate) struct HomeLock(File);

impl Drop for HomeLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
std::thread_local! {
    static LOCK_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn take_lock_calls() -> usize {
    LOCK_CALLS.with(|calls| calls.replace(0))
}

pub(crate) fn lock(home: &EngineHome) -> Result<HomeLock, String> {
    #[cfg(test)]
    LOCK_CALLS.with(|calls| calls.set(calls.get() + 1));
    guard_write(&home.root, None).map_err(string)?;
    fs::create_dir_all(&home.root).map_err(string)?;
    let state = home.root.join(BROWSER);
    make_dir(&state).map_err(string)?;
    let path = state.join("lock");
    regular_file(&path).map_err(string)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(string)?;
    lock.try_lock().map_err(|e| {
        format!("NVForever settings or the Code Mods browser are busy. Try again: {e}")
    })?;
    Ok(HomeLock(lock))
}

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(crate) fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(data) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const REPARSE_POINT: u32 = 0x400;
                if data.file_attributes() & REPARSE_POINT != 0 {
                    return Err(io::Error::other("Refusing a filesystem reparse point."));
                }
            }
            if data.is_symlink() {
                return Err(io::Error::other("Refusing a filesystem symbolic link."));
            }
            Ok(Some(data))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn directory_exists(path: &Path) -> io::Result<bool> {
    match metadata(path)? {
        Some(data) if data.is_dir() => Ok(true),
        None => Ok(false),
        _ => Err(io::Error::other("Expected a directory.")),
    }
}

fn regular_file(path: &Path) -> io::Result<bool> {
    match metadata(path)? {
        Some(data) if data.is_file() => Ok(true),
        None => Ok(false),
        _ => Err(io::Error::other("Expected a regular file.")),
    }
}

fn make_dir(path: &Path) -> io::Result<()> {
    guard_write(path, None).map_err(io::Error::other)?;
    if !directory_exists(path)? {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && directory_exists(path)? => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn remove_tree(path: &Path) -> io::Result<()> {
    if directory_exists(path)? {
        guard_write(path, None).map_err(io::Error::other)?;
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

fn read_local(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    if !regular_file(path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(
            "Code-mod metadata exceeds its size limit.",
        ));
    }
    Ok(Some(bytes))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    guard_write(path, None).map_err(io::Error::other)?;
    regular_file(path)?;
    let tmp = path.with_file_name(format!(".codemod-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = File::create_new(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(super) fn safe_leaf(s: &str) -> bool {
    let device = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let serial_port = device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 150
        && !s.ends_with(['.', ' '])
        && !s
            .chars()
            .any(|c| c.is_control() || "/\\:<>\"|?*".contains(c))
        && !matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !serial_port
}

pub(super) fn safe_relative(s: &str) -> bool {
    s.len() <= 220 && s.split('/').all(safe_leaf)
}

/// The game's script path rule (`fnv_codemod::Manifest::parse`): a relative `.lua`/`.luau`
/// path with forward slashes, no `.`/`..`/`target`/`.git` segments or trailing space or dot.
pub(super) fn safe_script_path(value: &str) -> bool {
    value.len() <= 220
        && !value.contains([':', '\\'])
        // `extension` is the game's test: a dot-file such as `.lua` has none.
        && Path::new(value)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lua") || e.eq_ignore_ascii_case("luau"))
        && value.split('/').all(|part| {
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

pub(super) fn component_path(value: &str) -> Option<&Path> {
    let path = Path::new(value);
    // Match M1's relative component rule and keep each archive name portable.
    if value.len() > 220
        || value.contains([':', '\\'])
        || !value.to_ascii_lowercase().ends_with(".wasm")
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        || !path.components().all(
            |part| matches!(part, Component::Normal(name) if name.to_str().is_some_and(safe_leaf)),
        )
    {
        return None;
    }
    Some(path)
}

/// Read a field from a ZIP record whose minimum length has already been checked.
fn zip_field<const N: usize>(record: &[u8], offset: usize) -> [u8; N] {
    record[offset..offset + N]
        .try_into()
        .expect("field fits the checked ZIP record")
}

fn zip64_directory(bytes: &[u8], footer_start: usize) -> Result<(usize, u64, u64, u64), String> {
    const LOCATOR_BYTES: usize = 20;
    const FOOTER_BYTES: usize = 56;
    let locator_start = footer_start
        .checked_sub(LOCATOR_BYTES)
        .ok_or("Missing ZIP64 locator.")?;
    let locator = &bytes[locator_start..footer_start];
    if !locator.starts_with(b"PK\x06\x07")
        || u32::from_le_bytes(zip_field(locator, 4)) != 0
        || u32::from_le_bytes(zip_field(locator, 16)) != 1
    {
        return Err("Invalid or multi-disk ZIP64 locator.".into());
    }
    let offset = usize::try_from(u64::from_le_bytes(zip_field(locator, 8))).map_err(string)?;
    let record = bytes
        .get(offset..locator_start)
        .filter(|record| record.len() >= FOOTER_BYTES && record.starts_with(b"PK\x06\x06"))
        .ok_or("Invalid ZIP64 directory footer.")?;
    let entries = u64::from_le_bytes(zip_field(record, 32));
    // The stored length omits the signature and length field.
    if u64::from_le_bytes(zip_field(record, 4)) != (record.len() - 12) as u64
        || record[16..24] != [0; 8]
        || u64::from_le_bytes(zip_field(record, 24)) != entries
    {
        return Err("Invalid or multi-disk ZIP64 directory footer.".into());
    }
    let size = u64::from_le_bytes(zip_field(record, 40));
    let start = u64::from_le_bytes(zip_field(record, 48));
    Ok((offset, start, size, entries))
}

fn check_central_directory(bytes: &[u8]) -> Result<(usize, usize), String> {
    const FOOTER_BYTES: usize = 22;
    const HEADER_BYTES: usize = 46;
    if bytes.len() as u64 > MAX_DOWNLOAD {
        return Err("ZIP exceeds its download size limit.".into());
    }

    // Use the last footer signature in the comment window, as the archive reader does.
    // Require its comment to reach EOF and its central directory to abut the footer,
    // so the reader opens the same directory that this check admits.
    let tail = bytes
        .len()
        .saturating_sub(FOOTER_BYTES + usize::from(u16::MAX));
    let footer_start = tail
        + bytes[tail..]
            .windows(4)
            .rposition(|window| window == b"PK\x05\x06")
            .ok_or("Missing ZIP directory footer.")?;
    let footer = &bytes[footer_start..];
    if footer.len() < FOOTER_BYTES
        || usize::from(u16::from_le_bytes(zip_field(footer, 20))) != footer.len() - FOOTER_BYTES
        || footer[4..8] != [0; 4]
    {
        return Err("Invalid or multi-disk ZIP directory footer.".into());
    }
    let count32 = u16::from_le_bytes(zip_field(footer, 10));
    let disk_count = u16::from_le_bytes(zip_field(footer, 8));
    let start32 = u32::from_le_bytes(zip_field(footer, 16));
    let size32 = u32::from_le_bytes(zip_field(footer, 12));
    let (end, start, size, declared) =
        if count32 == u16::MAX || start32 == u32::MAX || size32 == u32::MAX {
            let (end, start, size, entries) = zip64_directory(bytes, footer_start)?;
            if [
                (u64::from(count32), u64::from(u16::MAX), entries),
                (u64::from(disk_count), u64::from(u16::MAX), entries),
                (u64::from(start32), u64::from(u32::MAX), start),
                (u64::from(size32), u64::from(u32::MAX), size),
            ]
            .iter()
            .any(|(legacy, sentinel, actual)| legacy != sentinel && legacy != actual)
            {
                return Err("ZIP and ZIP64 directory footers disagree.".into());
            }
            (end, start, size, entries)
        } else {
            if disk_count != count32 {
                return Err("Multi-disk ZIP archives are not supported.".into());
            }
            (
                footer_start,
                u64::from(start32),
                u64::from(size32),
                u64::from(count32),
            )
        };

    if !(1..=MAX_FILES as u64).contains(&declared) {
        return Err("Archive file count is outside the allowed range.".into());
    }
    if start.checked_add(size) != Some(end as u64) {
        return Err("Invalid ZIP directory offset or size.".into());
    }
    let start = usize::try_from(start).map_err(string)?;
    let mut directory = &bytes[start..end];
    let mut names = BTreeSet::new();
    while !directory.is_empty() {
        let header = directory
            .get(..HEADER_BYTES)
            .filter(|header| header.starts_with(b"PK\x01\x02"))
            .ok_or("Invalid ZIP central-directory header.")?;
        let len = |i| usize::from(u16::from_le_bytes(zip_field(header, i)));
        let end_name = HEADER_BYTES + len(28);
        let end_entry = end_name + len(30) + len(32);
        let name = directory
            .get(HEADER_BYTES..end_name)
            .ok_or("Truncated ZIP entry name.")?;
        if !names.insert(name) {
            return Err("Archive contains duplicate names in its central directory.".into());
        }
        if names.len() > MAX_FILES {
            return Err("Archive file count is outside the allowed range.".into());
        }
        directory = directory
            .get(end_entry..)
            .ok_or("Truncated ZIP directory entry.")?;
    }
    if names.len() as u64 != declared {
        return Err("Archive file count does not match its central directory.".into());
    }
    Ok((start, names.len()))
}

fn unpack(bytes: &[u8], stage: &Path) -> Result<(), String> {
    // Duplicate names and excessive counts must fail before ZipArchive allocates its index.
    let (directory_start, count) = check_central_directory(bytes)?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(string)?;
    if zip.central_directory_start() != directory_start as u64 || zip.len() != count {
        return Err("The ZIP index does not match its central directory.".into());
    }
    let mut total = 0;
    // Track implicit directories as well as entries to catch file/dir and case aliases.
    let mut names = BTreeMap::<String, (String, bool, bool)>::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(string)?;
        let raw = std::str::from_utf8(entry.name_raw()).map_err(string)?;
        let is_dir = entry.is_dir();
        let name = if is_dir {
            raw.strip_suffix('/').unwrap_or(raw)
        } else {
            raw
        };
        let regular_type = matches!(
            entry.unix_mode().map(|m| m & 0o170000),
            None | Some(0 | 0o100000 | 0o040000)
        );
        if !safe_relative(name)
            || name.split('/').next().is_some_and(|s| {
                s.eq_ignore_ascii_case(RECEIPT) || s.eq_ignore_ascii_case(RECEIPT_HASH)
            })
            || entry.enclosed_name().is_none()
            || entry.is_symlink()
            || !regular_type
        {
            return Err(format!(
                "Unsafe path or entry type in the code-mod ZIP: {name:?}."
            ));
        }
        let mut pending = name;
        let mut is_directory = is_dir;
        let mut explicit = true;
        loop {
            let record = names
                .entry(pending.to_lowercase())
                .or_insert_with(|| (pending.to_owned(), is_directory, false));
            if record.0 != pending || record.1 != is_directory || (explicit && record.2) {
                return Err("Archive contains duplicate or conflicting paths.".into());
            }
            record.2 |= explicit;
            if names.len() > MAX_FILES {
                return Err("Archive has too many paths.".into());
            }
            let Some((parent, _)) = pending.rsplit_once('/') else {
                break;
            };
            pending = parent;
            is_directory = true;
            explicit = false;
        }
        let out = stage.join(name);
        if is_dir {
            fs::create_dir_all(out).map_err(string)?;
            continue;
        }
        let size = entry.size();
        if size > MAX_EXPANDED - total {
            return Err("Code-mod ZIP exceeds the extracted size limit.".into());
        }
        fs::create_dir_all(out.parent().ok_or("Invalid archive path.")?).map_err(string)?;
        let mut file = File::create_new(out).map_err(string)?;
        let written = io::copy(&mut entry.by_ref().take(size + 1), &mut file).map_err(string)?;
        if written != size {
            return Err("An archive entry did not match its declared size.".into());
        }
        total += written;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
