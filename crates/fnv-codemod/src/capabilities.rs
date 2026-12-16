//! Versioned code-mod capability descriptors and import policy.
//!
//! One table names every manifest permission token, the API version that
//! introduced it, its approval label and the WIT interfaces it unlocks.
//! Manifest validation, component preflight and per-store checks share it.

use crate::ApiVersion;
use anyhow::{bail, Result};

/// A manifest permission token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityDescriptor {
    /// Exact token spelled in `codemod.toml`.
    pub token: &'static str,
    /// First API version that accepts the token.
    pub since: ApiVersion,
    /// Human-readable approval label.
    pub label: &'static str,
    /// WIT interfaces whose callable imports need this token. Empty for
    /// tokens reserved ahead of the slice that ships their interfaces.
    pub interfaces: &'static [&'static str],
}

impl CapabilityDescriptor {
    /// Whether a manifest declaring `api` may request this token.
    pub fn available_in(&self, api: ApiVersion) -> bool {
        api >= self.since
    }
}

const fn v01(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V01,
        label,
        interfaces,
    }
}

const fn v02(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V02,
        label,
        interfaces,
    }
}

const fn v03(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V03,
        label,
        interfaces,
    }
}

const fn v031(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V031,
        label,
        interfaces,
    }
}

const fn v04(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V04,
        label,
        interfaces,
    }
}

/// Every capability, 0.1 tokens first, in a stable order.
pub const CAPABILITIES: &[CapabilityDescriptor] = &[
    v01(
        "game.read",
        "Read game data",
        &[
            "forms",
            "refs",
            "actors",
            "inventory",
            "quests",
            "globals",
            "spatial-query",
            "spatial-query-ext",
        ],
    ),
    v01(
        "game.write",
        "Change the game world",
        &["refs", "actors", "inventory", "quests", "globals", "script"],
    ),
    v01("events", "Receive game events", &["events", "events-v02", "events-v03", "events-v031"]),
    v01("script.functions", "Add script functions", &["script"]),
    v01("hooks", "Adjust game calculations", &["hooks"]),
    v01("save", "Store data in saves", &["storage"]),
    v01("config", "Read its settings", &["config"]),
    v01("ui", "Show messages and menus", &["ui"]),
    v01("visual.bones", "Pose skeleton bones", &["visual-bones"]),
    v01("visual.nif-data", "Read model metadata", &["nif-data"]),
    v01("visual.world", "Query the visible world", &["world-query"]),
    v02("weather.write", "Change weather and sky", &["weather-sky"]),
    v02("vfx.draw", "Draw lights and effects", &["vfx-render"]),
    v02("audio.play", "Play sounds and music", &["audio-3d", "audio-3d-ext"]),
    v02(
        "physics.write",
        "Change movement and physics",
        &["physics-movement"],
    ),
    v02(
        "input.bind",
        "Add controls and camera changes",
        &["input-camera", "pad-input", "input-camera-ext"],
    ),
    v02("anim.play", "Play animations", &["animations"]),
    v02("ui.overlay", "Draw 2D HUD overlays", &["hud-overlay"]),
    v02(
        "combat.write",
        "Modify combat damage and spawn projectiles",
        &["combat-pipeline"],
    ),
    v02(
        "content.define",
        "Add items, actors and world objects",
        &["content", "quests-world", "rpg-economy", "status-effects"],
    ),
    v02("ai.control", "Direct actors and companions", &["ai-patrols"]),
    v02("dialogue.write", "Add dialogue", &["dialogue-audio"]),
    v02("vehicles.control", "Spawn and drive vehicles", &["vehicles"]),
    v03(
        "net.sync",
        "Sync code-mod messages and state in co-op",
        &["coop-net"],
    ),
    v03(
        "world.build",
        "Build interior cells, door portals, navmesh regions, and terrain sculpts",
        &["world-builder", "world-builder-ext"],
    ),
    v03(
        "render.rtt",
        "Create render-to-texture cameras and bind their images",
        &["render-fx"],
    ),
    v03(
        "render.material",
        "Override material properties",
        &["render-fx"],
    ),
    v03(
        "interop.export",
        "Export functions and publish interop topics for other code mods",
        &["mod-interop"],
    ),
    v03(
        "interop.call",
        "Call exported functions and subscribe to topics from other code mods",
        &["mod-interop"],
    ),
    v03(
        "anim.rig",
        "Load skinned glTF rigs, procedural IK targets, and active physics ragdoll blends",
        &["anim-ik", "anim-ik-ext"],
    ),
    v03(
        "ui.menus",
        "Open interactive custom UI panels, controls, inventory grids, and 3D model previews",
        &["ui-menus"],
    ),
    v03(
        "world.sim",
        "Run off-screen A-Life simulation agents and spatial audio reverb/occlusion zones",
        &["world-sim", "world-sim-ext"],
    ),
    CapabilityDescriptor {
        token: "render.shader",
        since: ApiVersion::V031,
        label: "Run bounded fullscreen post-processing on the main camera",
        interfaces: &["render-fx"],
    },
    v031(
        "assets.preload",
        "Preload code-mod assets in the background and inspect per-mod asset budgets",
        &["assets"],
    ),
    v031(
        "audio.control",
        "Control live audio acoustics, declarative category rules, and batched sound hooks",
        &["audio-live"],
    ),
    v04(
        "anim.pose",
        "Animate characters in place of the game",
        &["pose-control", "motion-kernels", "anim-events"],
    ),
    v04(
        "anim.movement",
        "Move characters in place of the game",
        &["movement-control"],
    ),
    v04(
        "physics.rig",
        "Drive physical bodies on living characters",
        &["physical-rig"],
    ),
    v04(
        "debug.draw",
        "Draw debug shapes over the world (development mode only)",
        &["motion-debug"],
    ),
    v04(
        "anim.assets",
        "Read its own animation data files",
        &["anim-assets"],
    ),
];

/// Look up a token regardless of API version.
pub fn capability(token: &str) -> Option<&'static CapabilityDescriptor> {
    CAPABILITIES.iter().find(|c| c.token == token)
}

/// Tokens a manifest with `api` may request, in table order.
pub fn tokens(api: ApiVersion) -> impl Iterator<Item = &'static str> {
    CAPABILITIES
        .iter()
        .filter(move |c| c.available_in(api) && !c.interfaces.is_empty())
        .map(|c| c.token)
}

/// Reject unknown tokens and 0.2 tokens in a 0.1 manifest.
pub fn validate_permission(api: ApiVersion, token: &str) -> Result<()> {
    match capability(token) {
        None => bail!("unknown permission {token:?}"),
        Some(c) if !c.available_in(api) => bail!(
            "permission {token:?} requires api = \"{}\" (manifest declares api = \"{}\")",
            c.since.as_str(),
            api.as_str()
        ),
        Some(c) if c.interfaces.is_empty() => {
            bail!("permission {token:?} is reserved and not yet available")
        }
        Some(_) => Ok(()),
    }
}

/// Interfaces in `nvforever:api@0.1.0` that need no manifest token.
const V01_UNGATED: &[&str] = &["types", "log", "game-time", "random", "codemod"];

/// Gated interfaces in `nvforever:api@0.1.0`.
const V01_GATED: &[&str] = &[
    "forms",
    "refs",
    "actors",
    "inventory",
    "quests",
    "globals",
    "script",
    "storage",
    "events",
    "hooks",
    "config",
    "ui",
    "visual-bones",
    "nif-data",
    "world-query",
];

/// Interfaces in `nvforever:api@0.2.0`. Both are ungated: `modifier-types`
/// holds only types and `mod-scope` affects only caller-owned resources.
const V02_UNGATED: &[&str] = &["modifier-types", "mod-scope"];

/// Gated interfaces in `nvforever:api@0.2.0`.
const V02_GATED: &[&str] = &[
    "weather-sky",
    "vfx-render",
    "audio-3d",
    "physics-movement",
    "input-camera",
    "animations",
    "spatial-query",
    "events-v02",
    "hud-overlay",
    "combat-pipeline",
    "content",
    "ai-patrols",
    "dialogue-audio",
    "quests-world",
    "rpg-economy",
    "status-effects",
    "vehicles",
];

/// Gated interfaces in `nvforever:api@0.3.0`.
const V03_GATED: &[&str] = &[
    "coop-net",
    "world-builder",
    "render-fx",
    "mod-interop",
    "anim-ik",
    "ui-menus",
    "world-sim",
    "events-v03",
    "pad-input",
];

/// Gated interfaces in `nvforever:api@0.3.1`.
const V031_GATED: &[&str] = &[
    "input-camera-ext",
    "assets",
    "world-builder-ext",
    "anim-ik-ext",
    "events-v031",
    "audio-3d-ext",
    "spatial-query-ext",
    "world-sim-ext",
    "audio-live",
];

/// Interfaces in `nvforever:api@0.4.0` that need no manifest token
/// (`motion-types` holds only types).
const V04_UNGATED: &[&str] = &["motion-types"];

/// Gated interfaces in `nvforever:api@0.4.0`.
const V04_GATED: &[&str] = &[
    "pose-control",
    "movement-control",
    "anim-assets",
    "motion-kernels",
    "anim-events",
    "physical-rig",
    "motion-debug",
];

/// How preflight treats one `nvforever:api/<interface>@<version>` import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportRule {
    /// Always linkable.
    Ungated,
    /// Linkable; callable members are checked against [`import_permission`].
    Gated,
}

/// Classify an import by its package line. `line` is `(major, minor, patch)` of a
/// release version; prereleases never reach this function.
pub(crate) fn import_rule(
    api: ApiVersion,
    line: (u64, u64, u64),
    interface: &str,
) -> Result<ImportRule> {
    match line {
        (0, 1, 0) if V01_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 1, 0) if V01_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 1, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 2, 0) if api < ApiVersion::V02 => bail!(
            "nvforever:api/{interface}@0.2 requires api = \"0.2\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 2, 0) if V02_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 2, 0) if V02_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 2, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 3, 0) if api < ApiVersion::V03 => bail!(
            "nvforever:api/{interface}@0.3 requires api = \"0.3\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 3, 0) if V03_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 3, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 3, 1) if api < ApiVersion::V031 => bail!(
            "nvforever:api/{interface}@0.3.1 requires api = \"0.3.1\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 3, 1) if V031_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 3, 1) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 4, 0) if api < ApiVersion::V04 => bail!(
            "nvforever:api/{interface}@0.4 requires api = \"0.4\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 4, 0) if V04_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 4, 0) if V04_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 4, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (major, minor, patch) => bail!(
            "nvforever:api/{interface}@{major}.{minor}.{patch} is incompatible with code-mod API {}",
            api.as_str()
        ),
    }
}

/// The token a callable 0.1 import member needs. `function` is `None` for an
/// interface whose members are unknown.
pub(crate) fn import_permission(interface: &str, function: Option<&str>) -> Option<&'static str> {
    match interface {
        "forms" => Some("game.read"),
        "refs" | "actors" | "inventory" | "quests" | "globals" => match function {
            Some(
                "move-to" | "set-position" | "enable" | "disable" | "place-at" | "set-av"
                | "mod-av" | "damage-av" | "restore-av" | "equip" | "unequip" | "kill"
                | "start-combat" | "add" | "remove" | "set-stage" | "set-variable" | "start"
                | "stop" | "set",
            ) => Some("game.write"),
            _ => Some("game.read"),
        },
        "script" => Some(if function == Some("call") {
            "game.write"
        } else {
            "script.functions"
        }),
        "events" => Some("events"),
        "hooks" => Some("hooks"),
        "storage" => Some("save"),
        "config" => Some("config"),
        "ui" => Some("ui"),
        "visual-bones" | "visual-tick" => Some("visual.bones"),
        "nif-data" => Some("visual.nif-data"),
        "world-query" => Some("visual.world"),
        "weather-sky" => Some("weather.write"),
        "vfx-render" => Some("vfx.draw"),
        "audio-3d" => Some("audio.play"),
        "physics-movement" => Some("physics.write"),
        "input-camera" => Some("input.bind"),
        "animations" => Some("anim.play"),
        "spatial-query" => Some("game.read"),
        "events-v02" => Some("events"),
        "hud-overlay" => Some("ui.overlay"),
        "combat-pipeline" => Some("combat.write"),
        "content" | "quests-world" | "rpg-economy" | "status-effects" => Some("content.define"),
        "ai-patrols" => Some("ai.control"),
        "dialogue-audio" => Some("dialogue.write"),
        "vehicles" => Some("vehicles.control"),
        "coop-net" => Some("net.sync"),
        "world-builder" => Some("world.build"),
        "render-fx" => match function {
            Some("register-post-shader" | "update-post-shader-uniforms" | "remove-post-shader") => {
                Some("render.shader")
            }
            Some("set-material-override-layer" | "clear-material-override-layer") => {
                Some("render.material")
            }
            _ => Some("render.rtt"),
        },
        "mod-interop" => match function {
            Some("export-function" | "unexport-function" | "publish-topic") => {
                Some("interop.export")
            }
            _ => Some("interop.call"),
        },
        "anim-ik" | "anim-ik-ext" => Some("anim.rig"),
        "ui-menus" => Some("ui.menus"),
        "world-sim" => Some("world.sim"),
        "events-v03" => Some("events"),
        "pad-input" => Some("input.bind"),
        "input-camera-ext" => Some("input.bind"),
        "world-builder-ext" => Some("world.build"),
        "assets" => Some("assets.preload"),
        "events-v031" => Some("events"),
        "audio-3d-ext" => Some("audio.play"),
        "spatial-query-ext" => Some("game.read"),
        "world-sim-ext" => Some("world.sim"),
        "audio-live" => Some("audio.control"),
        "pose-control" => Some("anim.pose"),
        "movement-control" => Some("anim.movement"),
        "anim-assets" => Some("anim.assets"),
        "motion-kernels" => Some("anim.pose"),
        "anim-events" => Some("anim.pose"),
        "physical-rig" => Some("physics.rig"),
        "motion-debug" => Some("debug.draw"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_tables_match_the_design() {
        let v01: Vec<_> = tokens(ApiVersion::V01).collect();
        assert_eq!(
            v01,
            [
                "game.read",
                "game.write",
                "events",
                "script.functions",
                "hooks",
                "save",
                "config",
                "ui",
                "visual.bones",
                "visual.nif-data",
                "visual.world",
            ]
        );
        let added: Vec<_> = tokens(ApiVersion::V02).skip(v01.len()).collect();
        assert_eq!(added, ["weather.write", "vfx.draw", "audio.play", "physics.write", "input.bind", "anim.play", "ui.overlay", "combat.write", "content.define", "ai.control", "dialogue.write", "vehicles.control"]);
        assert_eq!(tokens(ApiVersion::V02).count(), 23);
        let added_v03: Vec<_> = tokens(ApiVersion::V03).skip(23).collect();
        assert_eq!(
            added_v03,
            [
                "net.sync",
                "world.build",
                "render.rtt",
                "render.material",
                "interop.export",
                "interop.call",
                "anim.rig",
                "ui.menus",
                "world.sim",
            ]
        );
        let v03: Vec<_> = tokens(ApiVersion::V03).collect();
        assert_eq!(v03.len(), 32);
        assert!(tokens(ApiVersion::V031).take(v03.len()).eq(v03.iter().copied()));
        for token in v03 {
            validate_permission(ApiVersion::V031, token).unwrap();
        }
        assert_eq!(
            tokens(ApiVersion::V031).skip(32).collect::<Vec<_>>(),
            ["render.shader", "assets.preload", "audio.control"]
        );
        let added_v04: Vec<_> = tokens(ApiVersion::V04).skip(35).collect();
        assert_eq!(
            added_v04,
            ["anim.pose", "anim.movement", "physics.rig", "debug.draw", "anim.assets"]
        );
        let mut unique: Vec<_> = CAPABILITIES.iter().map(|c| c.token).collect();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), CAPABILITIES.len());
    }

    #[test]
    fn version_gate_rejects_new_tokens_in_old_manifests() {
        validate_permission(ApiVersion::V01, "game.read").unwrap();
        validate_permission(ApiVersion::V02, "game.read").unwrap();
        for token in CAPABILITIES.iter().filter(|c| c.interfaces.is_empty()) {
            assert!(validate_permission(token.since, token.token)
                .unwrap_err()
                .to_string()
                .contains("reserved"));
        }
        let error = validate_permission(ApiVersion::V01, "vfx.draw").unwrap_err();
        assert!(error.to_string().contains("requires api = \"0.2\""));
        let v03_err = validate_permission(ApiVersion::V02, "net.sync").unwrap_err();
        assert!(v03_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "net.sync").unwrap();
        let wb_err = validate_permission(ApiVersion::V02, "world.build").unwrap_err();
        assert!(wb_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "world.build").unwrap();
        for api in [ApiVersion::V02, ApiVersion::V03] {
            let error = validate_permission(api, "render.shader").unwrap_err();
            assert!(error.to_string().contains("requires api = \"0.3.1\""));
        }
        validate_permission(ApiVersion::V031, "render.shader").unwrap();
        validate_permission(ApiVersion::V03, "render.rtt").unwrap();
        validate_permission(ApiVersion::V03, "render.material").unwrap();
        let ie_err = validate_permission(ApiVersion::V02, "interop.export").unwrap_err();
        assert!(ie_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "interop.export").unwrap();
        let ic_err = validate_permission(ApiVersion::V02, "interop.call").unwrap_err();
        assert!(ic_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "interop.call").unwrap();
        let ar_err = validate_permission(ApiVersion::V02, "anim.rig").unwrap_err();
        assert!(ar_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "anim.rig").unwrap();
        let um_err = validate_permission(ApiVersion::V02, "ui.menus").unwrap_err();
        assert!(um_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "ui.menus").unwrap();
        let ws_err = validate_permission(ApiVersion::V02, "world.sim").unwrap_err();
        assert!(ws_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "world.sim").unwrap();
        let ap_err = validate_permission(ApiVersion::V03, "assets.preload").unwrap_err();
        assert!(ap_err.to_string().contains("requires api = \"0.3.1\""));
        validate_permission(ApiVersion::V031, "assets.preload").unwrap();
        let ac_err = validate_permission(ApiVersion::V03, "audio.control").unwrap_err();
        assert!(ac_err.to_string().contains("requires api = \"0.3.1\""));
        validate_permission(ApiVersion::V031, "audio.control").unwrap();
        assert!(validate_permission(ApiVersion::V03, "net.http")
            .unwrap_err()
            .to_string()
            .contains("unknown permission"));
    }

    #[test]
    fn every_gated_interface_maps_to_a_token_of_its_line() {
        for interface in V01_GATED {
            let token = import_permission(interface, None).unwrap();
            assert_eq!(capability(token).unwrap().since, ApiVersion::V01);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        for interface in V02_UNGATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2, 0), interface).unwrap(),
                ImportRule::Ungated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2, 0), interface).is_err());
        }
        for interface in V02_GATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2, 0), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V02);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert!(import_rule(ApiVersion::V02, (0, 2, 0), "forms").is_err());
        assert!(import_rule(ApiVersion::V02, (0, 3, 0), "mod-scope").is_err());
        assert!(import_rule(ApiVersion::V02, (0, 3, 0), "coop-net").is_err());
        for interface in V03_GATED {
            assert_eq!(
                import_rule(ApiVersion::V03, (0, 3, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V02, (0, 3, 0), interface).is_err());
            assert!(import_rule(ApiVersion::V01, (0, 3, 0), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V03);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        for interface in V031_GATED {
            assert_eq!(
                import_rule(ApiVersion::V031, (0, 3, 1), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V03, (0, 3, 1), interface).is_err());
            assert!(import_rule(ApiVersion::V02, (0, 3, 1), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V031);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert!(import_rule(ApiVersion::V03, (0, 3, 0), "mod-scope").is_err());
        for interface in V04_GATED {
            assert_eq!(
                import_rule(ApiVersion::V04, (0, 4, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V03, (0, 4, 0), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert_eq!(
            import_rule(ApiVersion::V04, (0, 4, 0), "motion-types").unwrap(),
            ImportRule::Ungated
        );
        assert!(import_rule(ApiVersion::V03, (0, 4, 0), "motion-types").is_err());
        let pose_err = validate_permission(ApiVersion::V03, "anim.pose").unwrap_err();
        assert!(pose_err.to_string().contains("requires api = \"0.4\""));
        validate_permission(ApiVersion::V04, "anim.pose").unwrap();
        assert!(import_rule(ApiVersion::V03, (1, 0, 0), "forms").is_err());
        assert_eq!(
            import_rule(ApiVersion::V02, (0, 1, 0), "storage").unwrap(),
            ImportRule::Gated
        );
    }

    /// The launcher, the source template and the schema take their lists from here through
    /// the schema, so a new API or permission is added to all of them or a test fails.
    #[test]
    fn the_catalog_schema_lists_what_the_game_takes() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../schemas/codemod/codemods-index.schema.json"
        ))
        .unwrap();
        let fields = &schema["$defs"]["release"]["properties"];
        assert_eq!(
            fields["api"]["enum"],
            serde_json::json!(crate::manifest::API_VERSIONS)
        );
        let newest = ApiVersion::parse(crate::manifest::API_VERSIONS.last().unwrap()).unwrap();
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        let listed: Vec<String> =
            serde_json::from_value(fields["permissions"]["items"]["enum"].clone()).unwrap();
        assert_eq!(
            sorted(listed),
            sorted(tokens(newest).map(String::from).collect()),
            "update the schema, then the launcher's and the source template's lists"
        );
    }
}
