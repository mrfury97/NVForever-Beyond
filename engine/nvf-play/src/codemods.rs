//! Play-session ownership of the code-mod host (code-mods.md §9–10).

use bevy::prelude::*;
pub use fnv_codemod as host_api;
pub use fnv_codemod::surface_weather::{SurfaceWeatherLayer, SurfaceWeatherSample, WaterImpulse};
mod surface_weather;
pub use surface_weather::SurfaceWeatherBridge;
use fnv_codemod::{Discovery, DiscoveryOptions, GameTime, Host, PinnedPackage, Plan, Settings};
use fnv_game::{functions::codemod::ParamKind, game::RunCtx, Game};
use fnv_install::EngineHome;
use fnv_save::CodeModSaveState;
use fnv_script::vm::{number_text, Value, XVal};
use fnv_sim::FormId;
use fnv_vfs::Vfs;
use semver::Version;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// Pass a value already computed by the live engine through the M3a hook chain.
pub(crate) fn hook(
    script: Option<&mut crate::script::ScriptState>,
    sim: &mut crate::sim::SimState,
    hook: fnv_game::code_mod::Hook,
    original: f32,
) -> f32 {
    let Some(rt) = script
        .and_then(|state| state.rt.as_mut())
        .filter(|rt| rt.codemods.as_ref().is_some_and(|mods| mods.host.is_some()))
    else {
        return original;
    };
    let base = f64::from(original);
    let result = crate::script::with_world(rt, sim, |rt| rt.game.code_mod_hook(hook, base));
    if result.to_bits() == base.to_bits() {
        original
    } else {
        result as f32
    }
}

/// Run Phase 2B.1 `on-pre-damage` across all subscribed API 0.2 mods in
/// deterministic load order. Returns `None` when no mod subscribes or when
/// called re-entrantly (leaving vanilla damage untouched).
pub(crate) fn run_pre_damage(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    event: &fnv_codemod::phase2b1::PreDamageEvent,
) -> Option<fnv_codemod::phase2b1::FoldedDamageDecision> {
    let host = rt.codemods.as_ref().and_then(|s| s.host.clone())?;
    let mut guard = host.try_lock().ok()?;
    if !guard.has_pre_damage_subscribers() {
        return None;
    }
    crate::script::with_world(rt, sim, |rt| guard.run_pre_damage(Some(&mut rt.game), event))
}

pub(crate) fn run_dialogue_choice(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    owner_mod_id: &str,
    event: &fnv_codemod::phase2c::DialogueChoiceEvent,
) -> Option<fnv_codemod::phase2c::DialogueResponse> {
    let host = rt.codemods.as_ref().and_then(|s| s.host.clone())?;
    let mut guard = host.try_lock().ok()?;
    crate::script::with_world(rt, sim, |rt| {
        guard.run_dialogue_choice(owner_mod_id, Some(&mut rt.game), event)
    })
}

pub(crate) fn dispatch_custom_activate(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    owner_mod_id: String,
    target: u32,
    actor: u32,
) {
    let Some(host) = rt.codemods.as_ref().and_then(|s| s.host.clone()) else {
        return;
    };
    let Ok(mut guard) = host.try_lock() else {
        return;
    };
    let event = fnv_codemod::phase2b::EventV02::CustomActivate {
        owner_mod_id: Some(owner_mod_id),
        target,
        actor,
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_event_v02(Some(&mut rt.game), event);
    });
}

/// Dispatch any Phase 2B/2C.1 `EventV02` to loaded API 0.2 mods.
pub(crate) fn dispatch_event_v02(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    event: fnv_codemod::phase2b::EventV02,
) {
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.as_ref()).cloned() else {
        return;
    };
    let Ok(mut guard) = host.try_lock() else {
        return;
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_event_v02(Some(&mut rt.game), event);
    });
}

/// Dispatch an API 0.3 Pillar 1 (`events-v03`) event to loaded API 0.3 mods.
pub fn dispatch_event_v03(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    event: fnv_codemod::phase3a::EventV03,
) {
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.as_ref()).cloned() else {
        return;
    };
    let Ok(mut guard) = host.try_lock() else {
        return;
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_event_v03(Some(&mut rt.game), event);
    });
}

/// Dispatch an API 0.3.1 extension event (`events-v031`) to loaded API 0.3.1 mods.
pub fn dispatch_event_v031(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    event: fnv_codemod::phase3_1_world::ExtensionEvent,
) {
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.as_ref()).cloned() else {
        return;
    };
    let Ok(mut guard) = host.try_lock() else {
        return;
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_event_v031(Some(&mut rt.game), event);
    });
}

/// Dispatch an API 0.4 extension event (`events-v04`) to loaded API 0.4 mods.
pub fn dispatch_event_v04(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    event: fnv_codemod::phase4b::EventV04,
) {
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.as_ref()).cloned() else {
        return;
    };
    let Ok(mut guard) = host.try_lock() else {
        return;
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_event_v04(event, Some(&mut rt.game));
    });
}

mod preferences;
mod ui_xml;
pub(crate) use preferences::display as config_value_text;
pub(crate) use ui_xml::MenuSource;

type Records = BTreeMap<String, CodeModSaveState>;

#[derive(Default)]
pub(crate) struct Saved {
    pub records: Records,
    pub versions: Vec<(String, String)>,
    pub runtime_forms_v1: Option<fnv_save::RuntimeFormsSection>,
    pub codemod_world_v1: Option<fnv_save::CodemodWorldSection>,
    pub codemod_vehicles_v1: Option<fnv_save::CodemodVehiclesSection>,
}

/// Startup plan made using the same mounted Data and plugins as the game.
#[derive(Resource)]
pub struct Launch {
    discovery: Discovery,
    plan: Plan,
    vfs: Arc<Vfs>,
    options: DiscoveryOptions,
    root: Option<PathBuf>,
    home: Option<preferences::Home>,
    legacy: Settings,
    ini: preferences::Ini,
    order: Vec<String>,
    plugins: Vec<String>,
    schemas: BTreeMap<String, fnv_codemod::ConfigSchema>,
    visual: Option<Arc<dyn host_api::VisualHost>>,
    phase2a: Option<crate::codemod_p2a::Phase2aBridge>,
    phase2b: Option<crate::codemod_p2b::Phase2bBridge>,
    phase2b1: Option<crate::codemod_p2b1::Phase2b1Bridge>,
    phase2c: Option<crate::codemod_p2c::Phase2cBridge>,
    phase2c1: Option<crate::codemod_p2c1::Phase2c1Bridge>,
    phase2d: Option<crate::codemod_p2d::Phase2dBridge>,
    phase3a: Option<crate::codemod_p3a::Phase3aBridge>,
    phase3_1_assets: Option<crate::codemod_p3_1_assets::Phase3_1AssetsBridge>,
    phase3b: Option<crate::codemod_p3b::Phase3bBridge>,
    phase3c: Option<crate::codemod_p3c::Phase3cBridge>,
    phase3e: Option<crate::codemod_p3e::Phase3eBridge>,
    phase3f: Option<crate::codemod_p3f::Phase3fBridge>,
    phase3g: Option<crate::codemod_p3g::Phase3gBridge>,
    phase3h: Option<crate::codemod_p3h::Phase3hBridge>,
    audio_live: Option<crate::codemod_audio_live::AudioLiveBridge>,
    phase4a: Option<crate::codemod_p4a::Phase4aBridge>,
    surface_weather: Option<SurfaceWeatherBridge>,
    phase4b: Option<crate::codemod_p4b::Phase4bBridge>,
    phase4c_procedural: Option<crate::codemod_p4c_procedural::Phase4cProceduralBridge>,
    phase4c_bridge: Option<crate::codemod_p4c_bridge::Phase4cBridge>,
    phase4c_world: Option<crate::codemod_p4c_world::Phase4cWorldBridge>,
    /// Set by developer mode's first refresh: a mod switched on keeps running whatever
    /// permissions it asks for now, without a new approval (#8186).
    keep_approvals: bool,
    refresh_key: Option<KeyCode>,
    /// The `Refresh_Key` value already warned about.
    bad_refresh_key: Option<String>,
    file_reload: bool,
    /// Where compiled code is cached between starts and the folder of its key
    /// (`fnv_codemod::CacheTrust::persistent`, #6194); `None` compiles every start.
    compile_cache: Option<(PathBuf, PathBuf)>,
}

/// What one developer-mode refresh did (#8186).
#[derive(Debug, Default)]
pub struct Refreshed {
    /// Mods now running, in load order.
    pub loaded: Vec<String>,
    /// Mods that were running or are switched on and did not start, with why.
    pub failed: Vec<(String, String)>,
    /// Other notes from discovery, not those of a mod in `failed`.
    pub notes: Vec<String>,
    /// Applied to a running game; else the next load takes it.
    pub live: bool,
}

/// Find the packages, falling back to the installed ones when the `--codemod` folder is bad.
fn find_packages(
    root: Option<&Path>,
    vfs: &Vfs,
    options: &DiscoveryOptions,
) -> Result<Discovery, String> {
    fnv_codemod::discover_with_home(root, Some(vfs), options)
        .or_else(|error| {
            if options.dev_override.is_none() {
                return Err(error);
            }
            warn!("codemod[dev]: {error:#}");
            fnv_codemod::discover_with_home(root, Some(vfs), &DiscoveryOptions::default())
        })
        .map_err(|error| format!("{error:#}"))
}

/// The mod and the message of a discovery note (`codemod[id]: message`).
fn split_note(note: &str) -> Option<(&str, &str)> {
    note.strip_prefix("codemod[")?.split_once("]: ")
}

fn read_load_order(root: Option<&Path>) -> Vec<String> {
    root.map(Plan::read_order)
        .transpose()
        .unwrap_or_else(|error| {
            warn!("codemod[host]: could not read load order: {error:#}");
            None
        })
        .unwrap_or_default()
}

fn config_schemas(discovery: &Discovery) -> BTreeMap<String, fnv_codemod::ConfigSchema> {
    discovery
        .packages
        .iter()
        .filter_map(|(id, package)| {
            if !package.manifest.permissions.contains("config") {
                return None;
            }
            match package.config_schema() {
                Ok(schema) => Some((id.clone(), schema)),
                Err(error) => {
                    warn!("codemod[{id}]: could not read config.toml: {error:#}");
                    None
                }
            }
        })
        .collect()
}

impl Launch {
    pub fn discover(
        home: Option<&EngineHome>,
        vfs: Arc<Vfs>,
        plugins: &[String],
        dev_folder: Option<&Path>,
    ) -> Option<Self> {
        Self::discover_with(home, vfs, plugins, dev_folder, false)
    }

    /// [`Self::discover`] for developer mode: there even with no package yet, so a mod
    /// installed during the game can be refreshed in (#8186).
    pub fn discover_for_development(
        home: Option<&EngineHome>,
        vfs: Arc<Vfs>,
        plugins: &[String],
        dev_folder: Option<&Path>,
    ) -> Option<Self> {
        Self::discover_with(home, vfs, plugins, dev_folder, true)
    }

    fn discover_with(
        home: Option<&EngineHome>,
        vfs: Arc<Vfs>,
        plugins: &[String],
        dev_folder: Option<&Path>,
        keep_empty: bool,
    ) -> Option<Self> {
        let root = home.map(|home| home.root.as_path());
        let legacy = match root.map(Settings::read).transpose() {
            Ok(settings) => settings.unwrap_or_default(),
            Err(error) => {
                warn!("codemod[host]: could not read settings: {error:#}");
                return None;
            }
        };
        let dev_folder = dev_folder.and_then(|folder| match std::path::absolute(folder) {
            Ok(folder) => Some(folder),
            Err(error) => {
                warn!("codemod[dev]: could not resolve package folder: {error}");
                None
            }
        });
        let options = DiscoveryOptions {
            no_codemods: false,
            dev_override: dev_folder.clone(),
        };
        let discovery = match find_packages(root, &vfs, &options) {
            Ok(discovery) => discovery,
            Err(error) => {
                warn!("codemod[host]: discovery failed: {error}");
                return None;
            }
        };
        if discovery.packages.is_empty() && !keep_empty {
            return None;
        }
        let order = read_load_order(root);
        let root = root.map(Path::to_path_buf);
        let home = root.as_deref().and_then(|path| match preferences::Home::open(path) {
            Ok(home) => Some(home),
            Err(error) => {
                warn!("codemod[host]: could not anchor settings directory: {error}");
                None
            }
        });
        let ini = home
            .as_ref()
            .map_or_else(preferences::Ini::default, |home| {
                home.read().unwrap_or_else(|error| {
                    warn!("codemod[host]: could not read codemods.ini: {error}");
                    preferences::Ini::default()
                })
            });
        let schemas = config_schemas(&discovery);
        let mut launch = Self {
            discovery,
            plan: Plan::default(),
            vfs,
            options,
            root,
            home,
            legacy,
            ini,
            order,
            plugins: plugins.to_vec(),
            schemas,
            visual: None,
            phase2a: None,
            phase2b: None,
            phase2b1: None,
            phase2c: None,
            phase2c1: None,
            phase2d: None,
            phase3a: None,
            phase3_1_assets: None,
            phase3b: None,
            phase3c: None,
            phase3e: None,
            phase3f: None,
            phase3g: None,
            phase3h: None,
            audio_live: None,
            phase4a: None,
            surface_weather: None,
            phase4b: None,
            phase4c_procedural: None,
            phase4c_bridge: None,
            phase4c_world: None,
            keep_approvals: false,
            refresh_key: None,
            bad_refresh_key: None,
            file_reload: true,
            compile_cache: None,
        };
        launch.read_developer_keys();
        launch.resolve();
        Some(launch)
    }

    /// Only prewarm offscreen world pipelines for a selected RTT guest.
    pub fn uses_render_cameras(&self) -> bool {
        self.plan.order.iter().any(|id| self.discovery.packages[id].manifest.permissions.contains("render.rtt"))
    }

    /// Load order and frame budget when the plan includes a visual guest.
    pub fn visual_plan(&self) -> Option<(&[String], Duration)> {
        // Developer mode may switch a visual mod on later (#8186).
        let wanted = self.developer()
            || self.plan.order.iter().any(|id| {
                self.discovery.packages[id]
                    .manifest
                    .permissions
                    .contains("visual.bones")
            });
        wanted.then_some((&self.plan.order, self.legacy.visual_budget()))
    }

    /// The plan's mods in load order.
    pub fn load_order(&self) -> &[String] {
        &self.plan.order
    }

    fn developer(&self) -> bool {
        self.phase3g.as_ref().is_some_and(|b| b.is_dev_mode())
    }

    /// The key that refreshes the code mods, when the developer set one (#8186).
    pub fn refresh_key(&self) -> Option<KeyCode> {
        self.refresh_key
    }

    /// Whether loaded mods reload when their files change ("Reload when files change").
    pub fn file_reload(&self) -> bool {
        self.file_reload
    }

    fn read_developer_keys(&mut self) {
        use crate::bindings::{parse_input, Input, RESERVED_KEYS};
        self.file_reload = self.ini.file_reload();
        let text = self.ini.refresh_key();
        self.refresh_key = text.and_then(|name| match parse_input(name) {
            // F8 opens the panel.
            Some(Input::Key(key)) if !RESERVED_KEYS.contains(&key) && key != KeyCode::F8 => {
                Some(key)
            }
            _ => None,
        });
        let bad = text
            .filter(|_| self.refresh_key.is_none())
            .map(str::to_owned);
        if let Some(name) = bad.as_ref().filter(|_| bad != self.bad_refresh_key) {
            warn!("codemod[dev]: Refresh_Key={name} in codemods.ini cannot be the refresh key; none is set");
        }
        self.bad_refresh_key = bad;
    }

    /// The mods the plan runs, with their package folders.
    fn planned_folders(&self) -> Vec<(String, PathBuf)> {
        self.plan
            .order
            .iter()
            .filter_map(|id| {
                let package = self.discovery.packages.get(id)?;
                Some((id.clone(), package.folder().to_path_buf()))
            })
            .collect()
    }

    /// No folder of this package is left. The file index is the start's, so discovery still
    /// tries (and notes) a package removed from `Data` since.
    fn removed(&self, id: &str) -> bool {
        let in_home = self.root.as_ref().map(|root| root.join("codemods").join(id));
        let in_data = self
            .vfs
            .loose_path(&format!("{}/{id}/codemod.toml", fnv_codemod::DATA_MODS))
            .and_then(|manifest| manifest.parent().map(Path::to_path_buf));
        !in_home.into_iter().chain(in_data).any(|folder| folder.exists())
    }

    /// Mods switched on, or running `before`, that the plan leaves out, with why. A package
    /// whose folder is gone was removed: not named.
    fn left_out(&self, before: &[(String, PathBuf)]) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self
            .plan
            .disabled
            .iter()
            .filter(|(id, _)| {
                self.ini.switched_on(id) || self.discovery.dev_id() == Some(id.as_str())
            })
            .map(|(id, reason)| (id.clone(), reason.clone()))
            .collect();
        // Packages discovery could not take are in no plan: its notes name them.
        for note in &self.discovery.diagnostics {
            let Some((id, reason)) = split_note(note) else {
                continue;
            };
            if self.removed(id) {
                continue;
            }
            if !self.discovery.packages.contains_key(id)
                && (self.ini.switched_on(id) || before.iter().any(|(was, _)| was == id))
            {
                out.insert(id.to_owned(), reason.to_owned());
            }
        }
        for (id, folder) in before {
            if !self.discovery.packages.contains_key(id) && folder.exists() {
                out.entry(id.clone())
                    .or_insert_with(|| "its package could not be read".into());
            }
        }
        out
    }

    /// Read the home and the packages again. On an error nothing changes.
    fn rescan(&mut self) -> Result<(), String> {
        let root = self.root.as_deref();
        let legacy = root
            .map(Settings::read)
            .transpose()
            .map_err(|e| format!("could not read settings: {e:#}"))?
            .unwrap_or_default();
        let ini = match &self.home {
            Some(home) => home
                .read()
                .map_err(|e| format!("could not read codemods.ini: {e}"))?,
            None => preferences::Ini::default(),
        };
        let discovery = find_packages(root, &self.vfs, &self.options)
            .map_err(|e| format!("discovery failed: {e}"))?;
        self.order = read_load_order(root);
        self.schemas = config_schemas(&discovery);
        self.discovery = discovery;
        self.legacy = legacy;
        self.ini = ini;
        self.keep_approvals = true;
        self.read_developer_keys();
        self.resolve();
        if let Some(bridge) = self.phase2a.clone() {
            self.set_phase2a_bridge(bridge);
        }
        if let Some(bridge) = self.phase3a.clone() {
            self.set_phase3a_bridge(bridge);
        }
        if let Some(bridge) = self.phase4a.clone() {
            self.set_phase4a_bridge(bridge);
        }
        if let Some(bridge) = self.phase4b.clone() {
            self.set_phase4b_bridge(bridge);
        }
        self.sync_phase4c_bridge_policies();
        Ok(())
    }

    /// The engine supplies the render adapter before the play session starts.
    pub fn set_visual_host(&mut self, visual: Arc<dyn host_api::VisualHost>) {
        self.visual = Some(visual);
    }

    /// Attach the shared Phase 2A (`weather-sky`, `vfx-render`, `audio-3d`) bridge
    /// before the play session starts, registering every discovered package root.
    pub fn set_phase2a_bridge(&mut self, bridge: crate::codemod_p2a::Phase2aBridge) {
        for (id, package) in &self.discovery.packages {
            bridge.register_package_root(id.clone(), package.folder().to_path_buf());
        }
        self.phase2a = Some(bridge);
    }

    /// Attach the shared Phase 2B (`physics-movement`, `input-camera`, `animations`,
    /// `spatial-query`, `events-v02`) bridge before the play session starts.
    pub fn set_phase2b_bridge(&mut self, bridge: crate::codemod_p2b::Phase2bBridge) {
        self.phase2b = Some(bridge);
    }

    /// Attach the shared Phase 2B.1 (`hud-overlay`, `combat-pipeline`) bridge
    /// before the play session starts.
    pub fn set_phase2b1_bridge(&mut self, bridge: crate::codemod_p2b1::Phase2b1Bridge) {
        self.phase2b1 = Some(bridge);
    }

    pub fn set_phase2c_bridge(&mut self, bridge: crate::codemod_p2c::Phase2cBridge) {
        self.phase2c = Some(bridge);
    }

    pub fn set_phase2c1_bridge(&mut self, bridge: crate::codemod_p2c1::Phase2c1Bridge) {
        self.phase2c1 = Some(bridge);
    }

    pub(crate) fn phase2c1_bridge(&self) -> Option<&crate::codemod_p2c1::Phase2c1Bridge> {
        self.phase2c1.as_ref()
    }

    pub fn set_phase2d_bridge(&mut self, bridge: crate::codemod_p2d::Phase2dBridge) {
        self.phase2d = Some(bridge);
    }

    pub fn set_phase3a_bridge(&mut self, bridge: crate::codemod_p3a::Phase3aBridge) {
        let mut manifests = Vec::new();
        for id in &self.plan.order {
            if let Some(package) = self.discovery.packages.get(id) {
                if package.manifest.permissions.contains("net.sync") {
                    if let Ok(sha256) = package.package_digest(Some(&self.vfs)) {
                        manifests.push(fnv_codemod::phase3a::LocalModManifest {
                            mod_id: package.manifest.id.clone(),
                            version: package.manifest.version.to_string(),
                            api: package.manifest.api.clone(),
                            sha256,
                        });
                    }
                }
            }
        }
        bridge.set_local_manifests(manifests);
        self.phase3a = Some(bridge);
    }

    pub fn phase3a_bridge(&self) -> Option<&crate::codemod_p3a::Phase3aBridge> {
        self.phase3a.as_ref()
    }

    pub fn set_phase3_1_assets_bridge(
        &mut self,
        bridge: crate::codemod_p3_1_assets::Phase3_1AssetsBridge,
    ) {
        self.phase3_1_assets = Some(bridge);
    }

    pub fn set_phase3b_bridge(&mut self, bridge: crate::codemod_p3b::Phase3bBridge) {
        self.phase3b = Some(bridge);
    }

    pub fn phase3b_bridge(&self) -> Option<&crate::codemod_p3b::Phase3bBridge> {
        self.phase3b.as_ref()
    }

    pub fn set_phase3c_bridge(&mut self, bridge: crate::codemod_p3c::Phase3cBridge) {
        self.phase3c = Some(bridge);
    }

    pub fn phase3c_bridge(&self) -> Option<&crate::codemod_p3c::Phase3cBridge> {
        self.phase3c.as_ref()
    }

    pub fn set_phase3e_bridge(&mut self, bridge: crate::codemod_p3e::Phase3eBridge) {
        self.phase3e = Some(bridge);
    }

    pub fn phase3e_bridge(&self) -> Option<&crate::codemod_p3e::Phase3eBridge> {
        self.phase3e.as_ref()
    }

    pub fn set_phase3f_bridge(&mut self, bridge: crate::codemod_p3f::Phase3fBridge) {
        self.phase3f = Some(bridge);
    }

    pub fn phase3f_bridge(&self) -> Option<&crate::codemod_p3f::Phase3fBridge> {
        self.phase3f.as_ref()
    }

    pub fn set_phase3g_bridge(&mut self, bridge: crate::codemod_p3g::Phase3gBridge) {
        self.phase3g = Some(bridge);
    }

    pub fn phase3g_bridge(&self) -> Option<&crate::codemod_p3g::Phase3gBridge> {
        self.phase3g.as_ref()
    }

    pub fn set_phase3h_bridge(&mut self, bridge: crate::codemod_p3h::Phase3hBridge) {
        self.phase3h = Some(bridge);
    }

    pub fn phase3h_bridge(&self) -> Option<&crate::codemod_p3h::Phase3hBridge> {
        self.phase3h.as_ref()
    }

    /// Keep compiled code in `<cache>/codemods/` between starts, its key in `key_dir`
    /// (which must lie outside `cache`; docs/design/code-mods.md §6.1, #6194).
    pub fn set_compile_cache(&mut self, cache: PathBuf, key_dir: PathBuf) {
        self.compile_cache = Some((cache, key_dir));
    }

    /// The compile cache's trust for a new host, or `None` (logged) when it cannot be used.
    fn compile_cache_trust(&self) -> Option<fnv_codemod::CacheTrust<'_>> {
        let (cache, key_dir) = self.compile_cache.as_ref()?;
        fnv_codemod::CacheTrust::persistent(cache, key_dir)
            .inspect_err(|e| warn!("codemod[host]: compiled-code cache unavailable: {e:#}"))
            .ok()
    }

    pub fn set_audio_live_bridge(&mut self, bridge: crate::codemod_audio_live::AudioLiveBridge) {
        self.audio_live = Some(bridge);
    }

    pub fn audio_live_bridge(&self) -> Option<&crate::codemod_audio_live::AudioLiveBridge> {
        self.audio_live.as_ref()
    }

    /// Attach the Code Mods 0.4 motion bridge before the play session starts,
    /// registering every discovered package root for `anim-assets`.
    pub fn set_phase4a_bridge(&mut self, bridge: crate::codemod_p4a::Phase4aBridge) {
        for (id, package) in &self.discovery.packages {
            bridge.register_package_root(id.clone(), package.folder().to_path_buf());
        }
        self.phase4a = Some(bridge);
    }

    pub fn phase4a_bridge(&self) -> Option<&crate::codemod_p4a::Phase4aBridge> {
        self.phase4a.as_ref()
    }

    pub fn set_surface_weather_bridge(&mut self, bridge: SurfaceWeatherBridge) {
        self.surface_weather = Some(bridge);
    }

    pub fn set_phase4b_bridge(&mut self, bridge: crate::codemod_p4b::Phase4bBridge) {
        for (id, package) in &self.discovery.packages {
            bridge.register_package_root(id.clone(), package.folder().to_path_buf());
        }
        self.phase4b = Some(bridge);
    }

    pub fn phase4b_bridge(&self) -> Option<&crate::codemod_p4b::Phase4bBridge> {
        self.phase4b.as_ref()
    }

    pub fn set_phase4c_procedural_bridge(
        &mut self,
        bridge: crate::codemod_p4c_procedural::Phase4cProceduralBridge,
    ) {
        self.phase4c_procedural = Some(bridge);
    }

    pub fn phase4c_procedural_bridge(
        &self,
    ) -> Option<&crate::codemod_p4c_procedural::Phase4cProceduralBridge> {
        self.phase4c_procedural.as_ref()
    }

    pub fn set_phase4c_bridge(&mut self, bridge: crate::codemod_p4c_bridge::Phase4cBridge) {
        self.phase4c_bridge = Some(bridge);
        self.sync_phase4c_bridge_policies();
    }

    pub fn phase4c_bridge(&self) -> Option<&crate::codemod_p4c_bridge::Phase4cBridge> {
        self.phase4c_bridge.as_ref()
    }

    pub fn set_phase4c_world_bridge(
        &mut self,
        bridge: crate::codemod_p4c_world::Phase4cWorldBridge,
    ) {
        self.phase4c_world = Some(bridge);
    }

    pub fn phase4c_world_bridge(
        &self,
    ) -> Option<&crate::codemod_p4c_world::Phase4cWorldBridge> {
        self.phase4c_world.as_ref()
    }

    /// Synchronize every discovered mod's persisted opt-in network approval into `Phase4cBridge`.
    pub fn sync_phase4c_bridge_policies(&self) {
        let Some(bridge) = &self.phase4c_bridge else {
            return;
        };
        for (id, package) in &self.discovery.packages {
            if !package.manifest.has_network_permissions() {
                continue;
            }
            let approved = self.network_approved(id);
            bridge.set_mod_policy(id, &package.manifest.network.allow_hosts, approved);
        }
    }

    /// Canonical approval signature for a mod's `[network].allow_hosts`.
    /// Changing `allow_hosts` in a mod update changes this signature and automatically
    /// invalidates any prior approval.
    pub(crate) fn network_approval_signature(&self, id: &str) -> Option<String> {
        let package = self.discovery.packages.get(id)?;
        if !package.manifest.has_network_permissions() {
            return None;
        }
        let sig = package.manifest.network_hosts_signature();
        Some(if sig.is_empty() {
            "__none__".to_owned()
        } else {
            sig
        })
    }

    pub(crate) fn network_hosts_display(&self, id: &str) -> Option<String> {
        let package = self.discovery.packages.get(id)?;
        if !package.manifest.has_network_permissions() {
            return None;
        }
        let sig = package.manifest.network_hosts_signature();
        Some(if sig.is_empty() {
            "(none declared in [network].allow_hosts)".to_owned()
        } else {
            sig.replace(',', ", ")
        })
    }

    /// Strictly OFF by default (`false`). Returns `true` ONLY if the player explicitly
    /// approved this mod's exact current `[network].allow_hosts` set in `codemods.ini`.
    pub fn network_approved(&self, id: &str) -> bool {
        let Some(sig) = self.network_approval_signature(id) else {
            return false;
        };
        self.ini.network_approved(id, &sig)
    }

    pub fn set_network_approved(
        &mut self,
        id: &str,
        approved_sig: Option<&str>,
    ) -> std::io::Result<()> {
        let home = self
            .home
            .as_ref()
            .ok_or_else(|| std::io::Error::other("no code-mod settings home"))?;
        let expected = self
            .network_approval_signature(id)
            .ok_or_else(|| std::io::Error::other("code mod does not request network permissions"))?;
        if approved_sig.is_some_and(|sig| sig != expected) {
            return Err(std::io::Error::other("code-mod network allow_hosts changed"));
        }
        self.ini = preferences::Ini::set_network_approved(home, id, approved_sig)?;
        self.sync_phase4c_bridge_policies();
        Ok(())
    }

    pub(crate) fn phase2d_bridge(&self) -> Option<&crate::codemod_p2d::Phase2dBridge> {
        self.phase2d.as_ref()
    }

    pub(crate) fn phase2c_bridge(&self) -> Option<&crate::codemod_p2c::Phase2cBridge> {
        self.phase2c.as_ref()
    }

    pub(crate) fn enabled_mod_ids(&self) -> std::collections::BTreeSet<String> {
        self.plan.order.iter().cloned().collect()
    }

    fn resolve(&mut self) {
        let mods = self
            .discovery
            .packages
            .keys()
            .map(|id| (id.clone(), self.enabled(id)))
            .collect();
        let settings = Settings {
            mods,
            enabled: self.legacy.enabled,
            visual_budget_ms: self.legacy.visual_budget_ms,
        };
        self.plan = fnv_codemod::resolve(
            &self.discovery,
            &settings,
            &self.options,
            &self.order,
            &self.plugins,
        );
        if settings.enabled {
            for (id, reason) in &mut self.plan.disabled {
                if settings.mods.get(id) == Some(&false) {
                    *reason = "off in codemods.ini or permissions have not been approved".into();
                }
            }
        }
    }

    pub(crate) fn packages(&self) -> impl Iterator<Item = (&str, &fnv_codemod::Package)> {
        self.discovery
            .packages
            .iter()
            .map(|(id, package)| (id.as_str(), package))
    }

    pub(crate) fn enabled(&self, id: &str) -> bool {
        let Some(package) = self.discovery.packages.get(id) else {
            return false;
        };
        self.legacy.enabled
            && (self.discovery.dev_id() == Some(id)
                || self.ini.enabled(id, &permissions(package))
                || (self.keep_approvals && self.ini.approved_before(id)))
    }

    pub(crate) fn can_toggle(&self, id: &str) -> bool {
        self.home.is_some() && self.legacy.enabled && self.discovery.dev_id() != Some(id)
    }

    pub(crate) fn can_configure(&self, id: &str) -> bool {
        self.home.is_some()
            && self.enabled(id)
            && self.discovery.packages[id]
                .manifest
                .permissions
                .contains("config")
    }

    pub(crate) fn disabled_reason(&self, id: &str) -> Option<&str> {
        self.enabled(id)
            .then(|| self.plan.disabled.get(id).map(String::as_str))
            .flatten()
    }

    pub(crate) fn schema(&self, id: &str) -> Option<&fnv_codemod::ConfigSchema> {
        self.schemas.get(id)
    }

    pub(crate) fn configurable_value(
        &self,
        id: &str,
        key: &str,
        row: &fnv_codemod::ConfigKey,
    ) -> String {
        self.ini.value(id, key, row)
    }

    pub(crate) fn set_enabled(&mut self, id: &str, approved: Option<&str>) -> std::io::Result<()> {
        if !self.can_toggle(id) {
            return Err(std::io::Error::other("code mod cannot be toggled"));
        }
        let package = self
            .discovery
            .packages
            .get(id)
            .ok_or_else(|| std::io::Error::other("unknown code mod"))?;
        if approved.is_some_and(|summary| summary != permissions(package)) {
            return Err(std::io::Error::other("code-mod permissions changed"));
        }
        self.ini =
            preferences::Ini::enable(self.home.as_ref().expect("settings home"), id, approved)?;
        self.resolve();
        Ok(())
    }

    fn set_config(&mut self, id: &str, key: &str, text: &str) -> std::io::Result<PathBuf> {
        if !self.can_configure(id) {
            return Err(std::io::Error::other(
                "code mod is disabled or has no settings home",
            ));
        }
        let value = self
            .schema(id)
            .and_then(|schema| schema.keys.get(key))
            .and_then(|row| preferences::validated_text(row, text))
            .ok_or_else(|| std::io::Error::other("invalid code-mod setting value"))?;
        let home = self.home.as_ref().expect("settings home");
        self.ini = home.edit(&[(id, key, &value)])?;
        Ok(home.path.clone())
    }

    pub(crate) fn xml(&self) -> Vec<(&str, Vec<fnv_codemod::UiXml>)> {
        self.plan
            .order
            .iter()
            .filter_map(|id| match self.discovery.packages[id].ui_xml() {
                Ok(files) if !files.is_empty() => Some((id.as_str(), files)),
                Ok(_) => None,
                Err(error) => {
                    warn!("codemod[{id}]: could not read UI XML: {error:#}");
                    None
                }
            })
            .collect()
    }
}

pub(crate) fn permissions(package: &fnv_codemod::Package) -> String {
    package
        .manifest
        .permissions
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn change_config(
    world: &mut World,
    id: &str,
    key: &str,
    text: &str,
) -> std::io::Result<()> {
    let home = world.resource_mut::<Launch>().set_config(id, key, text)?;
    if world.contains_resource::<crate::sim::SimState>() {
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            if let Some(rt) = world
                .get_resource_mut::<crate::script::ScriptState>()
                .and_then(|state| state.into_inner().rt.as_mut())
            {
                crate::script::with_world(rt, &mut sim, |rt| {
                    if let Some(host) = rt.codemods.as_ref().and_then(|mods| mods.host.as_ref()) {
                        host.lock()
                            .unwrap()
                            .reload_config(&home, Some(&mut rt.game));
                    }
                });
            }
        });
    }
    Ok(())
}

/// Apply a selection without restarting guests that remain enabled [design, #6714].
/// If the new plan cannot preserve store order, defer it until the next load.
/// Bevy run condition: `true` only while an active Code Mods host is loaded in the
/// current session. Keeps stock gameplay (`codemods == None`) from running per-frame
/// code-mod bridge systems.
pub fn host_active(script: Option<Res<crate::script::ScriptState>>) -> bool {
    script.is_some_and(|s| {
        s.rt.as_ref()
            .is_some_and(|rt| rt.codemods.as_ref().is_some_and(|c| c.host.is_some()))
    })
}

/// Same as [`host_active`] in live play, while allowing isolated unit-test Bevy apps
/// that construct a plugin without [`crate::script::ScriptState`] to still step.
pub(crate) fn host_active_or_standalone(script: Option<Res<crate::script::ScriptState>>) -> bool {
    script.is_none_or(|s| {
        s.rt.as_ref()
            .is_some_and(|rt| rt.codemods.as_ref().is_some_and(|c| c.host.is_some()))
    })
}

pub(crate) fn sync_live_session(world: &mut World) -> bool {
    if !world.contains_resource::<crate::sim::SimState>() || !world.contains_resource::<Launch>() {
        return false;
    }
    let mut applied = false;
    world.resource_scope(|world, launch: Mut<Launch>| {
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            if let Some(rt) = world.get_resource_mut::<crate::script::ScriptState>()
                .and_then(|state| state.into_inner().rt.as_mut())
            {
                crate::script::with_world(rt, &mut sim, |rt| {
                    if let Some(session) = rt.codemods.as_mut().filter(|s| s.host.is_some()) {
                        let host = session.host.as_ref().unwrap().clone();
                        let result = host
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .sync_plan_in_game(
                                &launch.discovery,
                                &launch.plan,
                                Some(&launch.vfs),
                                &mut rt.game,
                            );
                        if let Some(failed) = result {
                            for (id, status) in &mut session.status {
                                status.state = if let Some(reason) = failed.get(id) {
                                    PlannedState::Faulted(reason.clone())
                                } else if let Some(reason) = launch.plan.disabled.get(id) {
                                    PlannedState::Disabled(reason.clone())
                                } else {
                                    PlannedState::Enabled
                                };
                            }
                            applied = true;
                        }
                    } else {
                        let records = rt.codemods.as_ref().map_or_else(Records::default, |old| old.snapshot());
                        rt.codemods = None;
                        rt.game.set_code_mod_runtime(None);
                        rt.codemods = Session::start(Some(&launch), Saved { records, ..Saved::default() }, &mut rt.game);
                        if let Some(session) = &rt.codemods {
                            session.game_loaded(&mut rt.game);
                        }
                        applied = true;
                    }
                });
            }
        });
    });
    applied
}

/// The current play session's host, for the engine's render stage.
pub fn visual_host(script: &crate::script::ScriptState) -> Option<Arc<Mutex<Host>>> {
    script.rt.as_ref()?.codemods.as_deref()?.host.clone()
}

enum PlannedState {
    Enabled,
    Disabled(String),
    Faulted(String),
}

struct ModStatus {
    version: Version,
    state: PlannedState,
}

/// Reserved `CodeModSaveState` record key carrying the versioned `world-builder-v04`
/// `PlaceKey` (`v1`) inside NVForever save files.
pub const WORLD_V04_PLACE_RECORD_MOD: &str = "__nvf_world_v04__";
pub const WORLD_V04_PLACE_RECORD_KEY: &str = "place_v1";

/// Persist the active `Phase4cWorldBridge` `PlaceKey` (`v1`) into save `Records`.
pub fn save_place_key_into_records(
    records: &mut Records,
    bridge: &crate::codemod_p4c_world::Phase4cWorldBridge,
) {
    let place = bridge.current_place_snapshot();
    if place.mod_id.is_empty() && place.world_key.is_empty() && place.cell_key.is_empty() {
        return;
    }
    let mut storage = BTreeMap::new();
    storage.insert(
        WORLD_V04_PLACE_RECORD_KEY.to_owned(),
        bridge.encode_place_state_v1(),
    );
    records.insert(
        WORLD_V04_PLACE_RECORD_MOD.to_owned(),
        CodeModSaveState {
            version: "1".to_owned(),
            storage,
            rng: fnv_save::CodeModRngState {
                seed: [0u8; 32],
                stream: 0,
                word_pos: 0,
            },
        },
    );
}

/// Extract and restore the persisted `world-builder-v04` `PlaceKey` (`v1`) from
/// save `Records`, removing the synthetic record so `Host::restore` only sees mod saves.
pub fn restore_place_key_from_records(
    records: &mut Records,
    bridge: &crate::codemod_p4c_world::Phase4cWorldBridge,
) -> Option<fnv_codemod::phase4c_world::PlaceKey> {
    let entry = records.remove(WORLD_V04_PLACE_RECORD_MOD)?;
    let bytes = entry.storage.get(WORLD_V04_PLACE_RECORD_KEY)?;
    bridge.restore_place_state_v1(bytes).ok()
}

pub(crate) struct Session {
    pub(crate) host: Option<Arc<Mutex<Host>>>,
    parked: Records,
    status: BTreeMap<String, ModStatus>,
    dev: Option<(String, PinnedPackage)>,
    pinned: BTreeMap<String, PinnedPackage>,
    load_order: Vec<String>,
    dependents: BTreeMap<String, Vec<String>>,
    phase3g: Option<crate::codemod_p3g::Phase3gBridge>,
    phase4c_world: Option<crate::codemod_p4c_world::Phase4cWorldBridge>,
    pub(crate) live_pipboy_page: Option<u16>,
    engine_frame: Option<u32>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            if let Ok(mut guard) = host.lock() {
                guard.shutdown();
            }
        }
    }
}

impl Session {
    pub(crate) fn start(
        launch: Option<&Launch>,
        saved: Saved,
        game: &mut Game<'_>,
    ) -> Option<Box<Self>> {
        if launch.is_none() && saved.records.is_empty() && saved.versions.is_empty() {
            return None;
        }
        let mut saved_records = saved.records;
        let saved_place_v1 = saved_records
            .remove(WORLD_V04_PLACE_RECORD_MOD)
            .and_then(|entry| entry.storage.get(WORLD_V04_PLACE_RECORD_KEY).cloned());
        let mut session = Box::new(Self {
            host: None,
            parked: saved_records,
            status: BTreeMap::new(),
            dev: None,
            pinned: BTreeMap::new(),
            load_order: Vec::new(),
            dependents: BTreeMap::new(),
            phase3g: launch.and_then(|l| l.phase3g.clone()),
            phase4c_world: launch.and_then(|l| l.phase4c_world.clone()),
            live_pipboy_page: None,
            engine_frame: None,
        });
        if let Some(launch) = launch {
            game.expect_code_mods();
            session.index(launch);
            if !launch.plan.order.is_empty()
                || launch.phase3g.as_ref().is_some_and(|b| b.is_dev_mode())
            {
                let cache = launch.compile_cache_trust();
                match Host::new(cache, game.world.config().seed, Duration::ZERO) {
                    Ok(mut host) => {
                        if let Some(adapter) = &launch.visual {
                            host.set_visual_host(Arc::clone(adapter))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2a {
                            host.set_phase2a_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2b {
                            host.set_phase2b_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2b1 {
                            host.set_phase2b1_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2c {
                            host.set_phase2c_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2c1 {
                            host.set_phase2c1_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase2d {
                            host.set_phase2d_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3a {
                            host.set_phase3a_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3_1_assets {
                            host.set_phase3_1_assets_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3b {
                            host.set_phase3b_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3c {
                            host.set_phase3c_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3e {
                            host.set_phase3e_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3f {
                            host.set_phase3f_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase3g {
                            host.set_dev_mode(bridge.is_dev_mode());
                        }
                        if let Some(bridge) = &launch.phase3h {
                            host.set_phase3h_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.audio_live {
                            host.set_audio_live_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase4a {
                            host.set_motion_workers(bridge.motion_workers());
                            host.set_phase4a_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.surface_weather {
                            host.set_surface_weather(bridge.0.clone())
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase4b {
                            host.set_phase4b_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase4c_procedural {
                            host.set_phase4c_procedural_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase4c_bridge {
                            launch.sync_phase4c_bridge_policies();
                            host.set_phase4c_bridge_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        if let Some(bridge) = &launch.phase4c_world {
                            host.set_phase4c_world_host(Arc::new(bridge.clone()))
                                .expect("fresh code-mod host has no guests");
                        }
                        host.begin_frame(game_time(game, &game.world));
                        match host.restore(session.parked.clone()) {
                            Ok(()) => {
                                session.parked.clear();
                                let host = Arc::new(Mutex::new(host));
                                Host::attach_to_game(Arc::clone(&host), game);
                                {
                                    let mut runtime = host.lock().unwrap();
                                    for (id, error) in runtime.load_plan_in_game(
                                        &launch.discovery,
                                        &launch.plan,
                                        Some(&launch.vfs),
                                        game,
                                    ) {
                                        session.status.get_mut(&id).expect("planned package").state =
                                            PlannedState::Faulted(error);
                                    }
                                }
                                session.host = Some(host);
                            }
                            Err(error) => {
                                warn!(
                                    "codemod[host]: could not restore code-mod records: {error:#}"
                                );
                            }
                        }
                    }
                    Err(error) => warn!("codemod[host]: initialization failed: {error:#}"),
                }
            }
        }
        if let (Some(bytes), Some(bridge)) = (saved_place_v1.as_deref(), session.phase4c_world.as_ref()) {
            if let Err(err) = bridge.restore_place_state_v1(bytes) {
                warn!("codemod[world-v04]: could not restore saved PlaceKey: {err}");
            }
        }
        let notices = save_warnings(&saved.versions, |id| session.loaded_version(id));
        for notice in notices {
            warn!("{notice}");
        }
        Some(session)
    }

    /// The tables of `launch`'s packages and plan: states, pinned folders, load order.
    fn index(&mut self, launch: &Launch) {
        self.status.clear();
        self.dev = None;
        self.pinned.clear();
        self.dependents.clear();
        for (id, package) in &launch.discovery.packages {
            let state = launch
                .plan
                .disabled
                .get(id)
                .map_or(PlannedState::Enabled, |reason| {
                    PlannedState::Disabled(reason.clone())
                });
            self.status.insert(
                id.clone(),
                ModStatus {
                    version: package.manifest.version.clone(),
                    state,
                },
            );
        }
        if let Some(id) = launch.discovery.dev_id() {
            if launch.plan.order.iter().any(|planned| planned == id) {
                self.dev = launch
                    .options.dev_override
                    .clone()
                    .map(|folder| (id.to_owned(), launch.discovery.packages[id].pin(folder)));
            }
        }
        self.load_order = launch.plan.order.clone();
        for id in &launch.plan.order {
            if let Some(pkg) = launch.discovery.packages.get(id) {
                let folder = pkg.folder().to_path_buf();
                self.pinned.insert(id.clone(), pkg.pin(folder));
                for dep_id in pkg.manifest.dependencies.keys() {
                    self.dependents
                        .entry(dep_id.clone())
                        .or_default()
                        .push(id.clone());
                }
            }
        }
    }

    fn loaded_version(&self, id: &str) -> Option<&Version> {
        let host = self.host.as_ref()?.lock().unwrap();
        if !host.gameplay_active(id) {
            return None;
        }
        self.status.get(id).map(|status| &status.version)
    }

    pub(crate) fn game_loaded(&self, game: &mut Game<'_>) {
        if let Some(host) = &self.host {
            host.lock().unwrap().game_loaded(game);
            game.code_mod_game_loaded();
        }
    }

    pub(crate) fn snapshot(&self) -> Records {
        let mut records = self.host.as_ref().map_or_else(
            || self.parked.clone(),
            |host| host.lock().unwrap().snapshot(),
        );
        if let Some(bridge) = &self.phase4c_world {
            save_place_key_into_records(&mut records, bridge);
        }
        records
    }

    pub(crate) fn begin_frame(&mut self, game: &Game<'_>, world: &fnv_sim::World<'_>, frame: Option<u32>) {
        if let Some(host) = &self.host {
            let mut host = host.lock().unwrap();
            let time = game_time(game, world);
            if let Some(frame) = frame {
                host.begin_engine_frame(time, frame);
            } else {
                host.begin_frame(time);
            }
            self.engine_frame = frame;
        }
    }

    pub(crate) fn tick(&self, game: &mut Game<'_>) {
        if let Some(host) = &self.host {
            host.lock().unwrap().gameplay_frame(game);
        }
    }

    fn list(&self) -> Vec<String> {
        let host = self.host.as_ref().map(|host| host.lock().unwrap());
        let times: BTreeMap<_, _> = host
            .iter()
            .flat_map(|host| host.last_frame_times())
            .collect();
        self.status
            .iter()
            .map(|(id, status)| {
                let state = match &status.state {
                    PlannedState::Disabled(reason) => format!("disabled ({reason})"),
                    PlannedState::Faulted(error) => format!("faulted ({error})"),
                    PlannedState::Enabled
                        if host.as_ref().is_some_and(|host| host.gameplay_active(id)) =>
                    {
                        "loaded".into()
                    }
                    PlannedState::Enabled => "faulted".into(),
                };
                let ms = times
                    .get(id.as_str())
                    .map_or(0.0, |time| time.as_secs_f64() * 1000.0);
                format!(
                    "codemod[{id}]: {} {state}, {ms:.3} ms last frame",
                    status.version
                )
            })
            .collect()
    }

    fn reload_targets_for(&self, id: &str) -> Vec<String> {
        let mut affected = std::collections::BTreeSet::new();
        let mut queue = std::collections::VecDeque::new();
        affected.insert(id.to_owned());
        queue.push_back(id.to_owned());
        while let Some(curr) = queue.pop_front() {
            if let Some(deps) = self.dependents.get(&curr) {
                for dep in deps {
                    if affected.insert(dep.clone()) {
                        queue.push_back(dep.clone());
                    }
                }
            }
        }
        let mut ordered: Vec<String> = self
            .load_order
            .iter()
            .filter(|m| affected.contains(*m))
            .cloned()
            .collect();
        if ordered.is_empty() {
            ordered.push(id.to_owned());
        }
        ordered
    }

    fn reload_one_timed(&mut self, id: &str, game: &mut Game<'_>) -> Result<f64, String> {
        let dev_mode = self.phase3g.as_ref().is_some_and(|b| b.is_dev_mode());
        let pinned = if let Some((dev_id, p)) = &self.dev {
            if dev_id == id {
                Some(p)
            } else if dev_mode {
                self.pinned.get(id)
            } else {
                None
            }
        } else if dev_mode {
            self.pinned.get(id)
        } else {
            None
        };
        let Some(pinned) = pinned else {
            if let Some((dev_id, _)) = &self.dev {
                return Err(format!(
                    "codemod[{id}]: reload is only for the --codemod package ({dev_id}) unless --codemod-dev is enabled"
                ));
            }
            return Err(format!(
                "codemod[{id}]: reload requires --codemod or --codemod-dev"
            ));
        };
        let host = self
            .host
            .as_ref()
            .ok_or_else(|| format!("codemod[{id}]: host unavailable"))?;
        let package =
            pinned.reopen().map_err(|e| format!("codemod[{id}]: reload failed: {e:#}"))?;
        if package.manifest.id != id {
            return Err(format!(
                "codemod[{id}]: reload failed: package ID changed to {}",
                package.manifest.id
            ));
        }
        let mut host = host.lock().unwrap();
        let status = self
            .status
            .entry(id.to_owned())
            .or_insert_with(|| ModStatus {
                version: package.manifest.version.clone(),
                state: PlannedState::Enabled,
            });
        match host.reload_in_game_timed(&package, game) {
            Ok(elapsed_ms) => {
                status.version = package.manifest.version;
                status.state = PlannedState::Enabled;
                if let Some(p3g) = &self.phase3g {
                    p3g.note_reload(id);
                    p3g.push_log(
                        fnv_codemod::phase3g::DevLogLevel::Reload,
                        id,
                        format!("reloaded {} in {:.2} ms", status.version, elapsed_ms),
                    );
                }
                Ok(elapsed_ms)
            }
            Err(e) => {
                let error = format!("{e:#}");
                if !host.gameplay_active(id) {
                    status.version = package.manifest.version;
                    status.state = PlannedState::Faulted(error.clone());
                }
                if let Some(p3g) = &self.phase3g {
                    p3g.push_log(
                        fnv_codemod::phase3g::DevLogLevel::Error,
                        id,
                        format!("reload failed: {error}"),
                    );
                }
                Err(format!("codemod[{id}]: reload failed: {error}"))
            }
        }
    }

    pub(crate) fn reload_with_dependents(
        &mut self,
        id: &str,
        game: &mut Game<'_>,
    ) -> Result<f64, String> {
        let targets = self.reload_targets_for(id);
        let mut total_ms = 0.0;
        for target in targets {
            total_ms += self.reload_one_timed(&target, game)?;
        }
        Ok(total_ms)
    }

    fn reload(&mut self, id: &str, game: &mut Game<'_>) -> Result<String, String> {
        let ms = self.reload_with_dependents(id, game)?;
        let version = self
            .status
            .get(id)
            .map(|s| s.version.to_string())
            .unwrap_or_default();
        if self.phase3g.as_ref().is_some_and(|b| b.is_dev_mode()) {
            Ok(format!("codemod[{id}]: reloaded {version} ({ms:.1} ms)"))
        } else {
            Ok(format!("codemod[{id}]: reloaded {version}"))
        }
    }

    pub(crate) fn call(
        &self,
        game: &mut Game<'_>,
        name: &str,
        words: &[String],
        on: Option<FormId>,
    ) -> Option<Result<String, String>> {
        let host = self.host.as_ref()?.lock().unwrap();
        let (id, signature) = host.function_signature(game, name)?;
        let id = id.to_owned();
        let result = parse_args(game, words, signature);
        // The VM dispatch itself acquires the host lock.
        drop(host);
        Some(
            result
                .and_then(|args| {
                    let ctx = RunCtx {
                        self_ref: on,
                        ..Default::default()
                    };
                    let value = game.run_function(
                        &XVal::Str(name.into()),
                        on.map(|id| Value::Ref(id.0)),
                        args,
                        None,
                        ctx,
                    )?;
                    let shown = match value {
                        XVal::Num(n) => number_text(n),
                        XVal::Ref(0) => "none".into(),
                        XVal::Ref(r) => format!("{} {}", FormId(r), game.data.name(FormId(r))),
                        XVal::Str(text) => format!("{text:?}"),
                        XVal::Array(id) => format!("array #{id}"),
                    };
                    Ok(format!("codemod[{id}]: {name} >> {shown}"))
                })
                .map_err(|error| format!("codemod[{id}]: {name}: {error}")),
        )
    }
}

fn parse_args(
    game: &Game<'_>,
    words: &[String],
    signature: &fnv_game::functions::codemod::Signature,
) -> Result<Vec<XVal>, String> {
    if words.len() > signature.params.len() {
        return Err("too many arguments".into());
    }
    words
        .iter()
        .zip(&signature.params)
        .map(|(word, param)| {
            let quoted = word
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'));
            let text = quoted.unwrap_or(word);
            let form = || {
                fnv_game::runner::resolve(game, text)
                    .ok()
                    .or_else(|| crate::console::parse_form_id(text))
                    .map(|id| XVal::Ref(id.0))
            };
            let number = || text.parse::<f64>().ok().map(XVal::Num);
            let value = match param.kind {
                _ if param.optional && quoted.is_none() && text.eq_ignore_ascii_case("none") => {
                    Some(XVal::Ref(0))
                }
                ParamKind::Int | ParamKind::Number => number(),
                ParamKind::Form | ParamKind::Ref => form(),
                ParamKind::Text | ParamKind::ActorValue => Some(XVal::Str(text.into())),
                ParamKind::Any if quoted.is_some() => Some(XVal::Str(text.into())),
                ParamKind::Any => number()
                    .or_else(form)
                    .or_else(|| Some(XVal::Str(text.into()))),
            };
            value.ok_or_else(|| format!("invalid argument {}", param.name))
        })
        .collect()
}

fn game_time(game: &Game<'_>, world: &fnv_sim::World<'_>) -> GameTime {
    let calendar = world.calendar().ok();
    GameTime {
        frame: game.frame,
        game_days_passed: calendar
            .as_ref()
            .map_or(0.0, |calendar| f64::from(calendar.days_passed)),
        game_hour: calendar.map_or(0.0, |calendar| calendar.hour),
        time_scale: world.time_scale().unwrap_or(0.0) as f32,
        in_menu_mode: game.in_menu(),
    }
}

/// Compare save metadata against the live session, or the enabled plan on the title screen.
pub(crate) fn load_menu_warnings(
    script: Option<&crate::script::ScriptState>,
    launch: Option<&Launch>,
    header: &fnv_save::SaveHeader,
) -> Vec<String> {
    if let Some(rt) = script.and_then(|script| script.rt.as_ref()) {
        return save_warnings(&header.codemods, |id| rt.codemods.as_deref()?.loaded_version(id));
    }
    save_warnings(&header.codemods, |id| {
        let launch = launch?;
        if !launch.plan.order.iter().any(|enabled| enabled == id) {
            return None;
        }
        launch.discovery.packages.get(id).map(|package| &package.manifest.version)
    })
}

fn save_warnings<'a>(
    versions: &[(String, String)],
    mut loaded: impl FnMut(&str) -> Option<&'a Version>,
) -> Vec<String> {
    versions
        .iter()
        // [design] The engine restores this record itself, outside the mod loader.
        .filter(|(id, _)| id != WORLD_V04_PLACE_RECORD_MOD)
        .filter_map(|(id, version)| match loaded(id) {
            None => Some(format!(
                "codemod[{id}]: save used {version}, but the mod is missing or inactive"
            )),
            Some(current)
                if Version::parse(version)
                    .is_ok_and(|saved| current.cmp_precedence(&saved).is_lt()) =>
            {
                Some(format!(
                    "codemod[{id}]: save used {version}, but loaded version {current} is older"
                ))
            }
            Some(_) => None,
        })
        .collect()
}

pub(crate) fn console_command(
    rt: &mut crate::script::Runtime,
    word: &str,
    args: &[String],
) -> Option<Vec<String>> {
    if word.eq_ignore_ascii_case("codemods") {
        let mut lines = rt.codemods.as_deref().map_or_else(Vec::new, Session::list);
        if lines.is_empty() {
            lines.push("codemod[host]: no code mods available".into());
        }
        return Some(lines);
    }
    if word.eq_ignore_ascii_case("codemod") {
        let [verb, id] = args else {
            return Some(vec!["codemod[host]: usage: codemod reload <id>".into()]);
        };
        if !verb.eq_ignore_ascii_case("reload") {
            return Some(vec!["codemod[host]: usage: codemod reload <id>".into()]);
        }
        let result = match rt.codemods.as_deref_mut() {
            Some(session) => session.reload(id, &mut rt.game),
            None => Err(format!(
                "codemod[{id}]: reload requires --codemod for this mod"
            )),
        };
        return Some(vec![result.unwrap_or_else(|error| error)]);
    }
    None
}

/// [`begin_frame`]'s set: before the frame's script input (`crate::script_input`, #7899).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameBegin;

pub(crate) fn schedule_frame_begin(app: &mut App) {
    app.add_systems(PreUpdate, begin_frame.in_set(FrameBegin));
}

/// Roll over before gameplay systems in Update can invoke inline hooks.
fn begin_frame(
    mut script: ResMut<crate::script::ScriptState>,
    sim: Res<crate::sim::SimState>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
) {
    if let Some(rt) = script.rt.as_mut() {
        if let Some(mods) = rt.codemods.as_deref_mut() {
            mods.begin_frame(&rt.game, &sim.world, frame.as_deref().map(|frame| frame.0));
        }
    }
}

pub fn frame_times(script: &crate::script::ScriptState, frame: u32) -> BTreeMap<String, u64> {
    let Some(session) = script.rt.as_ref().and_then(|rt| rt.codemods.as_deref()) else {
        return BTreeMap::new();
    };
    if session.engine_frame != Some(frame) {
        return BTreeMap::new();
    }
    let Some(host) = &session.host else {
        return BTreeMap::new();
    };
    host.lock()
        .unwrap()
        .frame_times()
        .map(|(id, time)| {
            (
                id.to_owned(),
                time.as_nanos().try_into().unwrap_or(u64::MAX),
            )
        })
        .collect()
}

/// Pull a live read-only Pillar 7 (`3G`) DevTools inspector snapshot from the active session.
pub fn devtools_snapshot(
    script: &crate::script::ScriptState,
) -> Option<fnv_codemod::phase3g::DevToolsSnapshot> {
    let session = script.rt.as_ref()?.codemods.as_deref()?;
    let host = session.host.as_ref()?;
    let guard = host.try_lock().ok()?;
    Some(guard.devtools_snapshot())
}

/// List `(mod_id, folder)` pairs of loaded on-disk code mods for `--codemod-dev` file watching.
pub fn watched_mod_dirs(script: &crate::script::ScriptState) -> Vec<(String, PathBuf)> {
    let Some(session) = script.rt.as_ref().and_then(|rt| rt.codemods.as_deref()) else {
        return Vec::new();
    };
    session
        .pinned
        .iter()
        .map(|(id, pin)| (id.clone(), pin.folder().to_path_buf()))
        .collect()
}

/// Hot-reload one code mod (and its `3D` dependents in topological order), returning
/// elapsed wall-clock milliseconds on success.
pub fn reload_mod(
    script: &mut crate::script::ScriptState,
    sim: &mut crate::sim::SimState,
    id: &str,
) -> Result<f64, String> {
    let Some(rt) = script.rt.as_mut() else {
        return Err("script runtime unavailable".into());
    };
    crate::script::with_world(rt, sim, |rt| match rt.codemods.as_deref_mut() {
        Some(session) => session.reload_with_dependents(id, &mut rt.game),
        None => Err(format!("codemod[{id}]: no active code-mod session")),
    })
}

/// Hot-reload all loaded on-disk code mods in topological load order.
pub fn reload_all_mods(
    script: &mut crate::script::ScriptState,
    sim: &mut crate::sim::SimState,
) -> Vec<(String, Result<f64, String>)> {
    let Some(rt) = script.rt.as_mut() else {
        return Vec::new();
    };
    let order: Vec<String> = rt
        .codemods
        .as_deref()
        .map(|s| s.load_order.clone())
        .unwrap_or_default();
    let mut results = Vec::with_capacity(order.len());
    for id in order {
        let res = crate::script::with_world(rt, sim, |rt| match rt.codemods.as_deref_mut() {
            Some(session) => session.reload_one_timed(&id, &mut rt.game),
            None => Err(format!("codemod[{id}]: no active code-mod session")),
        });
        results.push((id, res));
    }
    results
}

/// Developer mode's refresh (#8186): read the packages and `codemods.ini` again and
/// restart the running session's mods from the new plan. The only path that takes a
/// replaced package folder. `None` without developer mode: nothing is touched.
pub fn refresh_mods(
    launch: &mut Launch,
    script: Option<&mut crate::script::ScriptState>,
    sim: Option<&mut crate::sim::SimState>,
) -> Option<Result<Refreshed, String>> {
    if !launch.developer() {
        return None;
    }
    let before = launch.planned_folders();
    if let Err(error) = launch.rescan() {
        return Some(Err(error));
    }
    let failed = launch.left_out(&before);
    // A mod named in `failed` has its reason there; a removed one has nothing to say.
    let notes = launch.discovery.diagnostics.iter().filter(|note| {
        split_note(note).is_none_or(|(id, _)| !failed.contains_key(id) && !launch.removed(id))
    });
    let mut done = Refreshed {
        notes: notes.cloned().collect(),
        failed: failed.into_iter().collect(),
        ..Refreshed::default()
    };
    let (Some(rt), Some(sim)) = (script.and_then(|s| s.rt.as_mut()), sim) else {
        return Some(Ok(done));
    };
    done.live = true;
    crate::script::with_world(rt, sim, |rt| {
        match rt.codemods.as_deref_mut().filter(|s| s.host.is_some()) {
            Some(session) => {
                session.index(launch);
                let host = session.host.as_ref().expect("filtered").clone();
                let failed = host
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .restart_plan_in_game(
                        &launch.discovery,
                        &launch.plan,
                        Some(&launch.vfs),
                        &mut rt.game,
                    );
                for (id, error) in failed {
                    if let Some(status) = session.status.get_mut(&id) {
                        status.state = PlannedState::Faulted(error);
                    }
                }
            }
            None => {
                let records = rt
                    .codemods
                    .as_ref()
                    .map_or_else(Records::default, |old| old.snapshot());
                rt.codemods = None;
                rt.game.set_code_mod_runtime(None);
                let saved = Saved {
                    records,
                    ..Saved::default()
                };
                rt.codemods = Session::start(Some(launch), saved, &mut rt.game);
                if let Some(session) = &rt.codemods {
                    session.game_loaded(&mut rt.game);
                }
            }
        }
        if let Some(session) = &rt.codemods {
            for id in &launch.plan.order {
                match session.status.get(id).map(|status| &status.state) {
                    Some(PlannedState::Faulted(error)) => {
                        done.failed.push((id.clone(), error.clone()))
                    }
                    _ if session.loaded_version(id).is_some() => done.loaded.push(id.clone()),
                    _ => done.failed.push((id.clone(), "did not start".into())),
                }
            }
        }
    });
    // The engine drops the models and sounds it holds for these mods in this frame, as it
    // does after a reload: a replaced folder has others, a removed one none.
    if let Some(bridge) = launch.phase3g_bridge() {
        for id in before.iter().map(|(id, _)| id).chain(&done.loaded) {
            bridge.note_reload(id);
        }
    }
    Some(Ok(done))
}

/// Evaluate a sandboxed Luau snippet in the DevTools REPL.
pub fn eval_repl(
    script: &mut crate::script::ScriptState,
    sim: &mut crate::sim::SimState,
    runtime: fnv_codemod::phase3g::ReplRuntime,
    target_mod: Option<&str>,
    source: &str,
) -> Result<fnv_codemod::phase3g::ReplResult, String> {
    let Some(rt) = script.rt.as_mut() else {
        return Err("script runtime unavailable".into());
    };
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.clone()) else {
        return Err("no active code-mod host".into());
    };
    let Ok(mut guard) = host.try_lock() else {
        return Err("code-mod host is busy".into());
    };
    crate::script::with_world(rt, sim, |rt| {
        guard.eval_repl(runtime, target_mod, source, Some(&mut rt.game))
    })
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) mod m3b_tests;

#[cfg(test)]
mod refresh_tests;
