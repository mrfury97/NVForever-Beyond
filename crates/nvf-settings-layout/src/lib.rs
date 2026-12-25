//! The settings page's menu: its tabs, the categories (headings) in each and the rows in
//! each category, in the page's order [design: #1953, the owner's menu overhaul 2026-11-15;
//! docs/design/settings-page.md]. One table for both menus that show the settings: the
//! game's pause menu (`engine/nvf-play/src/settings_layout.rs` applies it to the rows a run
//! registers) and the launcher's Settings page (`crates/nvf-launcher/src/catalog.rs`), so the
//! launcher never shows a tab or category the game does not have [design: owner 2026-11-16].
//!
//! [`menu`] is the file the game writes beside `NVForever.ini` once every row is registered:
//! the page as that run lays it out, with each row's label, note and kind, which the
//! launcher shows in place of its built-in copy while the versions match.
//!
//! Presentation only: a row keeps its key, note, default and registry group in the game
//! (`crate::settings` there); this table only says where the page draws it.

pub mod gpu;
pub mod known_crash;
pub mod menu;
pub mod mod_overlap;

/// Where a row is shown: its tab, the Tweaks tab's group, the category (heading) over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Placement {
    pub tab: &'static str,
    /// The Tweaks tab's group (`None` on every other tab).
    pub subgroup: Option<&'static str>,
    pub heading: Option<&'static str>,
}

impl Placement {
    /// A tab of its own, with no heading.
    pub const fn tab(tab: &'static str) -> Placement {
        Placement { tab, subgroup: None, heading: None }
    }

    /// Its tab, group and heading in English joined by " > " (`Gameplay > Dialogue`), as
    /// the log names it.
    pub fn path(&self) -> String {
        [Some(self.tab), self.subgroup, self.heading].into_iter().flatten().collect::<Vec<_>>().join(" > ")
    }

    /// A category of the Tweaks tab (closed until the player opens it) [design: owner
    /// 2026-11-15].
    pub fn closed_by_default(&self) -> bool {
        self.tab == TWEAKS_TAB
    }
}

/// A run of rows under one heading: registered rows by their key, the Controls tab's own by
/// [`CONTROL_PREFIX`] and their name.
pub struct Section {
    pub placement: Placement,
    pub keys: &'static [&'static str],
}

/// The tabs, in the order the page lists them [design: #1953; the overhaul].
pub const TAB_ORDER: [&str; 10] = ["Gameplay", "Display", "Audio", "Controls", "Graphics", COOP_TAB, NVF_FEATURES_TAB, TWEAKS_TAB, "Debug", "Code Mods"];
/// Code-mod developer mode's rows of `codemods.ini`, section `[CodeMods]`, written by the
/// launcher and read by the game (#8186). Their `_` keeps them apart from mod IDs, which
/// are `[a-z0-9-]` [design].
pub mod codemod_dev;

/// The tab whose own rows (the game's `crate::bindings`) the table names by [`CONTROL_PREFIX`].
pub const CONTROLS_TAB: &str = "Controls";
/// What only a co-op game uses, a tab of its own [design: owner 2026-12-23, #9746].
pub const COOP_TAB: &str = "Co-op";
/// The tab #1892's tweaks register under.
pub const TWEAKS_TAB: &str = "Tweaks";
/// NVForever's own features the owner names [design: owner 2026-11-15].
pub const NVF_FEATURES_TAB: &str = "NVF Features";
/// A Controls row in the table: `controls:` and its name (`crate::settings_view::ControlRow`).
pub const CONTROL_PREFIX: &str = "controls:";

pub const fn section(tab: &'static str, heading: Option<&'static str>, keys: &'static [&'static str]) -> Section {
    Section { placement: Placement { tab, subgroup: None, heading }, keys }
}

/// A category of the Tweaks tab: under its group `subgroup`, headed `heading`.
pub const fn group_section(subgroup: &'static str, heading: &'static str, keys: &'static [&'static str]) -> Section {
    Section { placement: Placement { tab: TWEAKS_TAB, subgroup: Some(subgroup), heading: Some(heading) }, keys }
}

pub const MOBILE_TAB: &str = "Mobile";
pub const MOBILE_TAB_ORDER: [&str; 11] = ["Gameplay", "Display", "Audio", "Controls", MOBILE_TAB, "Graphics", COOP_TAB, NVF_FEATURES_TAB, TWEAKS_TAB, "Debug", "Code Mods"];

/// Additional controller rows registered by the port.
pub const ANDROID_CONTROLLER_KEYS: [&str; 4] = [
    "controller-ads-v1", "controller-dead-zone-v1",
    "controller-toggle-aim-v1", "controller-hold-sneak-v1",
];

// Android adds only its own rows; the shared Main table stays authoritative.
// A matching category appends these keys after its shared rows.
pub const ANDROID_SECTIONS: &[Section] = &[
    section("Gameplay", Some("Camera"), &["touch-pipboy-size-v1", "touch-pipboy-tab-swipes"]),
    section("Gameplay", Some("Dialogue"), &["touch-dialogue", "dialogue-choice-text-size", "dialogue-subtitle-text-size", "dialogue-touch-choice", "dialogue-speaker-side", "dialogue-device-side-v1", "dialogue-theme-v1", "dialogue-background-opacity-v1", "dialogue-background-tint-v1", "dialogue-frame-opacity-v1", "dialogue-hints-v1"]),
    section("Display", Some("Interface"), &["hud-scale-v2", "hud-health-size-v1", "hud-action-points-size-v1", "hud-compass-size-v1", "settings-menu-scale-v1", "barter-menu-size-v1", "repair-menu-size-v1", "workbench-menu-size-v1"]),
    section("Gameplay", Some("Inventory menus"), &["touch-barter-v1", "touch-maintenance-v1", "touch-terminal-v1", "touch-companion-v1"]),
    section("Controls", Some("Touch"), &["touch-layout-editor-v1", "touch-practice-v1", "touch-hotbar", "touch-hotbar-slots", "touch-hotbar-size", "touch-hotbar-tray", "touch-tray-editor-v1", "touch-bottom-swipe-target-v1", "touch-pipboy-swipe-v1", "touch-pipboy-distance-v1", "touch-pipboy-dismiss-left", "touch-pipboy-dismiss-right", "touch-pipboy-dismiss-side-v2", "touch-pipboy-dismiss-travel-v1", "touch-pipboy-close-button", "touch-pipboy-button-graphics", "touch-pipboy-model-wheel", "touch-direct-pipboy-v1", "touch-world-activation-v1", "touch-icon-family", "adaptive-touch-actions", "lockpick-touch", "lockpick-touch-size", "lockpick-touch-hints", "touch-gyro-v1", "touch-gyro-sensitivity-v1", "touch-gyro-ads-v1", "touch-gyro-toggle-v1", "touch-gyro-ads-only-v1", "touch-gyro-recenter-v1", "touch-gyro-invert-x-v1", "touch-gyro-invert-y-v1", "touch-analog-movement-v1", "touch-fire-drag-look-v1", "touch-auto-move-lock-v1", "touch-vats-double-tap-v1", "touch-vats-targeting-v1"]),
    section(CONTROLS_TAB, Some("Controller"), &ANDROID_CONTROLLER_KEYS),
    section("Display", Some("Mobile performance"), &["mobile-performance", "mobile-fps", "mobile-resolution", "mobile-thermal-auto", "mobile-thermal-status"]),
];

/// Android claims only its named presentation overrides. Main's original controller
/// rows keep their Input/Aim Assist categories, while all hardware routes stay Controls.
pub const MOBILE_SECTIONS: &[Section] = &[
    section(MOBILE_TAB, Some("Touch layout and guide"), &[
        "touch-layout-editor-v1", "touch-practice-v1", "touch-icon-family", "adaptive-touch-actions",
    ]),
    section(MOBILE_TAB, Some("Movement and gestures"), &[
        "touch-analog-movement-v1", "touch-fire-drag-look-v1",
        "touch-auto-move-lock-v1", "touch-vats-double-tap-v1", "touch-vats-targeting-v1", "touch-world-activation-v1",
    ]),
    section(MOBILE_TAB, Some("Gyroscope"), &[
        "touch-gyro-v1", "touch-gyro-recenter-v1", "touch-gyro-toggle-v1",
        "touch-gyro-ads-only-v1", "touch-gyro-invert-x-v1", "touch-gyro-invert-y-v1",
        "touch-gyro-sensitivity-v1", "touch-gyro-ads-v1",
    ]),
    section(MOBILE_TAB, Some("Inventory and quick access"), &[
        "touch-hotbar", "touch-hotbar-slots", "touch-hotbar-tray", "touch-tray-editor-v1", "touch-hotbar-size",
        "touch-pipboy-swipe-v1", "touch-bottom-swipe-target-v1", "touch-pipboy-distance-v1", "touch-pipboy-size-v1", "touch-pipboy-tab-swipes", "touch-direct-pipboy-v1",
        "touch-pipboy-dismiss-left", "touch-pipboy-dismiss-right", "touch-pipboy-dismiss-side-v2", "touch-pipboy-dismiss-travel-v1", "touch-pipboy-close-button",
        "touch-pipboy-button-graphics", "touch-pipboy-model-wheel",
        "touch-barter-v1", "touch-maintenance-v1", "touch-terminal-v1", "touch-companion-v1",
    ]),
    section(MOBILE_TAB, Some("Dialogue"), &[
        "touch-dialogue", "dialogue-theme-v1", "dialogue-touch-choice", "dialogue-speaker-side",
        "dialogue-device-side-v1", "dialogue-background-tint-v1", "dialogue-hints-v1", "dialogue-choice-text-size",
        "dialogue-subtitle-text-size", "dialogue-background-opacity-v1", "dialogue-frame-opacity-v1",
    ]),
    section(MOBILE_TAB, Some("Lockpicking"), &["lockpick-touch", "lockpick-touch-hints", "lockpick-touch-size"]),
    section(MOBILE_TAB, Some("Interface size"), &[
        "menu-scale", "settings-menu-scale-v1", "ui-scale", "hud-scale-v2", "hud-health-size-v1", "hud-action-points-size-v1", "hud-compass-size-v1",
        "barter-menu-size-v1", "repair-menu-size-v1", "workbench-menu-size-v1",
    ]),
    section(MOBILE_TAB, Some("Mobile performance"), &[
        "mobile-performance", "mobile-fps", "mobile-resolution", "mobile-thermal-auto", "mobile-thermal-status",
    ]),
];

/// The rows the NVF Features tab may hold: only what the owner named there [design: owner
/// 2026-11-15]. Adding a key needs the owner's word; a bigger gameplay change is offered to
/// the owner for this tab, never moved here unasked (docs/design/settings-page.md).
pub const NVF_FEATURES_KEYS: [&str; 32] = [
    "advanced-movement",
    "movement-weight",
    "movement-inertia",
    "weapon-handling",
    "advanced-recoil",
    "sprint",
    "poker-tables",
    "PipBoyGlance",
    // The glance's two sizes beside its switch [owner 2026-12-23, #9746].
    "pipboy-glance-size-first-person",
    "pipboy-glance-size-third-person",
    "weapon-inertia",
    "animation-smoothing",
    "camera-motion",
    // Third-person body motion, in Visual Only after Camera Motion [owner 2026-12-07, #6536].
    "third-person-motion",
    "third-person-head-look",
    "third-person-diagonal",
    "third-person-lean",
    "third-person-lag",
    "third-person-turn-sway",
    "third-person-head-bob",
    "third-person-interior-drop",
    // [owner 2026-12-23, #9746]
    "npc-diagonal-movement",
    "grass-fire",
    // Lighting cold campfires (#4884) [owner 2026-11-28, #4885].
    "light-campfires",
    // Seamless doors (#5771) [owner 2026-12-04; confirmed on its tab, owner 2026-12-06, #6118].
    "seamless-doors",
    // The seamless door transition under it (#8227) [owner 2026-12-15].
    "seamless-door-transition",
    // The Quick Loot menu and its columns [design, #2933].
    "quick-loot",
    "quick-loot-scale",
    "quick-loot-background",
    "quick-loot-weight",
    "quick-loot-value",
    "quick-loot-value-per-weight",
];

/// Every named row's tab and category, in the order the page shows them [design: the
/// owner's menu overhaul, 2026-11-15, tab by tab; docs/design/settings-page.md §2]. A key
/// not registered in a run is left out (`resolve_layout`), so rows of features still to
/// come (the movement rows, #1892's tweaks) can have their place already. The Tweaks tab's
/// groups come in the plugin's order: Gameplay, Combat, Quality of Life, HUD, Menus,
/// Hotkeys, Cheats, Misc.
pub const SECTIONS: &[Section] = &[
    // Where a row goes [design: owner 2026-12-23, #9746]: one a player changes for looks,
    // comfort or speed is on the tab of what it changes; one that only makes the game look
    // broken when off is on Debug.
    section("Gameplay", Some("Game"), &["difficulty", "difficulty-player-damage", "difficulty-npc-damage", "difficulty-kill-xp", "hardcore"]),
    // How the world's rules work beside the original's: #2688's sound cover (a bigger gameplay
    // change: NVF Features is the owner's call, recommended to them, not moved there). Lie
    // down in beds: #7423.
    section("Gameplay", Some("Rules"), &["reload-slows", "sound-cover", "npc-weapon-mods", "localized-dt-dr", "sneak-bounding-box", "bed-lie-down"]),
    // "V.A.T.S." as the data spells it (MESG `HelpVATS`).
    section("Gameplay", Some("V.A.T.S."), &["vats-style", "vats-slowdown", "kill-camera"]),
    // The detached camera's 360-degree movement rows right after its switch: the list, the
    // switches, then the sliders [owner 2026-12-07, #6536].
    // The holstered camera spot after the detached camera, its two sliders right after it;
    // then the aiming camera spot, its three sliders right after it [owner 2026-12-07 and
    // 2026-12-08, #6536].
    // The vanity camera on a key after the holstered camera spot, its three sliders right
    // after it [owner 2026-12-07, #6536].
    section("Gameplay", Some("Camera"), &["detached-camera", "detached-camera-sneak", "detached-camera-weapon-out", "detached-camera-idles", "detached-camera-lean", "detached-camera-turn", "detached-camera-face-turn", "holstered-camera", "holstered-camera-x", "holstered-camera-z", "aim-shoulder-camera", "aim-shoulder-camera-x", "aim-shoulder-camera-z", "aim-shoulder-camera-distance", "vanity-camera-key", "vanity-camera-swing-x", "vanity-camera-swing-y", "vanity-camera-distance", "true-iron-sights", "first-person-body", "weapon-lower", "gore-shake"]),
    section("Gameplay", Some("Dialogue"), &["dialogue-zoom", "dialogue-free-camera", "dialogue-look", "dialogue-recentre", "menu-pause"]),
    section("Gameplay", Some("Saving"), &["autosave-travel", "autosave-fast-travel", "autosave-wait", "autosave-sleep", "autosave-scripts"]),
    section("Gameplay", Some("Bug Reports"), &["send-reports", "reports-delete"]),
    section("Display", Some("Screen"), &["monitor", "gpu", "resolution", "hdr-output", "borderless", "split-layout", "field-of-view", "viewmodel-field-of-view"]),
    section("Display", Some("Frame Rate"), &["display-sync", "frame-cap", "physics-rate", "adaptive-quality"]),
    section("Display", Some("Upscaling and Anti-Aliasing"), &["upscaler", "upscaler-quality", "dlss-model", "fsr-library", "anti-aliasing", "sharpen", "pipboy-native-res"]),
    section("Display", Some("Frame Generation and Latency"), &["frame-generation", "frame-generation-frames", "latency-reduction"]),
    section("Display", Some("Interface"), &["language", "menu-font", "box-background", "dialogue-subtitles", "general-subtitles", "subtitle-position", "dialogue-goodbye-hint", "UsePipBoy", "quantity-select-short-keys", SETTINGS_VIEW_KEY, "restart-prompt", "sneak-gauges", "caravan-tips", "location-load-screens", "ui-scale", "menu-scale"]),
    // The crosshair's own category (#6663): the switch first, the style right after it;
    // the look's lists, Own opacity with its Opacity right after it; what shows in each
    // situation; how the spread moves it; then the switches.
    section(
        "Display",
        Some("Crosshair"),
        &[
            "dynamic-crosshair",
            "crosshair-style",
            "crosshair-size",
            "crosshair-thickness",
            "crosshair-gap",
            "crosshair-colour",
            "crosshair-own-opacity",
            "crosshair-opacity",
            "crosshair-first-person",
            "crosshair-third-person",
            "crosshair-aim-first-person",
            "crosshair-aim-third-person",
            "crosshair-scoped",
            "crosshair-no-gun",
            "crosshair-spread-shows",
            "crosshair-spread-limit",
            "crosshair-spread-speed",
            "crosshair-spread-scale",
            "crosshair-shotguns",
            "crosshair-shotgun-style",
            "crosshair-outline",
            "crosshair-aim-no-sights",
        ],
    ),
    section("Display", Some("Colours"), &["hud-colour", "hud-red", "hud-green", "hud-blue", "pipboy-colour", "pipboy-red", "pipboy-green", "pipboy-blue"]),
    section(
        "Display",
        Some("Performance Overlay"),
        &[
            "fps-counter",
            "fps-counter-fps",
            "fps-counter-graph",
            "fps-counter-split",
            "fps-counter-cpu",
            "fps-counter-gpu",
            "fps-counter-vram",
            "fps-counter-ram",
            "fps-counter-loaded",
            "fps-counter-upscaling",
            "fps-counter-version",
            "fps-counter-low",
        ],
    ),
    section("Audio", Some("Volume"), &["volume-master", "volume-music", "volume-footstep", "volume-voice", "volume-effects", "volume-radio"]),
    section("Audio", Some("Sound"), &["music", "voice", "reverb", "voice-reverb", "sound-occlusion"]),
    // Hold time, Double-tap window and Combo window: the controller's binding kinds
    // (controller.md §2a).
    section("Controls", Some("Input"), &["controls:device", "button-style", "controls:automatic-input", "controls:rumble", "controls:hold-time", "controls:double-tap", "controls:combo-window"]),
    section("Controls", Some("Look"), &["controls:invert", "controls:sensitivity", "controls:vertical", "controls:aim-pixel-velocity", "controls:aim-sensitivity"]),
    section("Controls", Some("Aim Assist"), &["aim-assist", "aim-slowdown", "aim-lock"]),
    section(
        "Controls",
        Some("Movement"),
        &[
            "controls:bind:Forward",
            "controls:bind:Back",
            "controls:bind:Slide Left",
            "controls:bind:Slide Right",
            "controls:bind:Jump",
            "controls:bind:Crouch/Sneak",
            "controls:bind:Run",
            "controls:bind:Always Run",
            "controls:bind:Auto Move",
            // NVForever's own, greyed while its NVF Features switch is off (#3000).
            "controls:bind:Sprint",
            // Its Hold or Toggle right after it, greyed the same way (#6634).
            "sprint-mode",
        ],
    ),
    // The controller's split holds (`controls:padbind:`, nvf-play `bindings::SPLITS`) stand
    // after the control they came out of; with the keyboard Holster Weapon and Toggle Light
    // stay with the tweaks' keys below [design: a split control is found where its original is].
    section(
        "Controls",
        Some("Combat"),
        &["controls:bind:Use", "controls:bind:Block", "aim-down-sights", "controls:bind:Ready Item", "controls:padbind:Holster Weapon", "controls:bind:Vats", "controls:bind:Ammo Swap", "controls:bind:Lower Weapon"],
    ),
    section(
        "Controls",
        Some("Actions"),
        &[
            "controls:bind:Activate",
            "controls:padbind:Activate Grab",
            "controls:bind:Grab",
            "controls:bind:Menu Mode",
            "controls:padbind:Toggle Light",
            "controls:bind:Rest",
            "controls:bind:Toggle POV",
            "controls:padbind:Orbit Camera",
            // NVForever's own, greyed while its Gameplay › Camera switch is off (#6536).
            "controls:bind:Vanity Camera",
            "controls:bind:QuickSave",
            "controls:bind:QuickLoad",
            "controls:bind:Photo Mode",
        ],
    ),
    section(
        "Controls",
        Some("Hotkeys"),
        &["controls:bind:Hotkey1", "controls:bind:Hotkey3", "controls:bind:Hotkey4", "controls:bind:Hotkey5", "controls:bind:Hotkey6", "controls:bind:Hotkey7", "controls:bind:Hotkey8", "controls:padbind:Weapon Wheel"],
    ),
    // The tweaks' own keys (#1892, `crate::bindings::TWEAK_CONTROLS` on), none bound until the
    // player binds one, and the console's and the screenshot's (bound): their own category
    // after the game's [design: the menu overhaul, merged with #1892; owner 2026-11-16:
    // "Additional Features", the console and screenshot keys moved here as bindings].
    section(
        "Controls",
        Some("Additional Features"),
        &[
            // NVForever's own glance key, unbound until the player binds it, in the
            // bindings table's order.
            "controls:bind:Pip-Boy Glance",
            // Its tab keys (Q and E, read only while the glance is up).
            "controls:bind:Glance Previous Page",
            "controls:bind:Glance Next Page",
            "controls:bind:Holster Weapon",
            "controls:bind:Toggle Light",
            "controls:bind:Toggle Crosshair",
            "controls:bind:Toggle Sneak Label",
            "controls:bind:Toggle Menus",
            "controls:bind:Exit to Main Menu",
            "controls:bind:Exit Game",
            "controls:bind:No Collision",
            "controls:bind:Pip-Boy Stats",
            "controls:bind:Pip-Boy Items",
            "controls:bind:Pip-Boy Data",
            "controls:bind:Local Map",
            "controls:bind:World Map",
            "controls:bind:Quests",
            "controls:bind:Radio",
            "controls:bind:Toggle Iron Sights",
            "controls:bind:Drop Weapon",
            "controls:bind:Radio Volume Up",
            "controls:bind:Radio Volume Down",
            "controls:bind:Last Weapon",
            "controls:bind:Smooth Camera",
            "controls:bind:Repeat Activate",
            "controls:bind:Toggle Sighting Node",
            "controls:bind:Place Marker Here",
            "controls:bind:Hide HUD",
            "controls:bind:Skip Radio Song",
            "controls:bind:Ping",
            "controls:bind:Emote",
            "controls:bind:Voice: Push to Talk",
            "controls:bind:Chat",
            "controls:bind:Accept",
            "controls:bind:Decline",
            "controls:bind:Toggle Visual Preset",
            "controls:bind:Visual Preset Editor",
            "controls:bind:Console",
            "controls:bind:Screenshot",
        ],
    ),
    section("Graphics", Some("Quality"), &["quality"]),
    // Shadow resolution sizes the flashlight's maps too, so it needs no Sun shadows (no NEEDS
    // line) (#2843).
    section("Graphics", Some("Shadows"), &["sun-shadows", "shadow-filter", "shadow-resolution", "shadow-distance", "fine-shadows", "no-interior-sun-shadows", "cloud-shadows", "terrain-shadows", "screen-space-shadows", "light-shadows"]),
    section("Graphics", Some("Lighting and Effects"), &["ambient-occlusion", "volumetric-clouds", "cloud-height", "light-shafts", "heat-haze", "desert-haze", "volumetric-light", "volumetric-light-strength", "aerial-perspective", "night-sky-detail", "physical-pbr", "subsurface-scattering", "ssgi", "rt-bounce-light", "rt-bounce-light-outdoors", "rt-bounce-look", "rt-lamp-shadows", "tonemap-preset", "bloom", "grade", "glow", "eye-adaptation", "neon-glow"]),
    section("Graphics", Some("Water"), &["water-reflections", "water-mirror", "water-effects"]),
    section("Graphics", Some("Detail and Distance"), &["distant-lod", "full-detail", "distant-objects", "grass", "texture-size", "texture-streaming", "anisotropic", "authored-materials", "authored-reflections", "screen-space-reflections", "screen-space-reflections-reach", "terrain-height-blend", "terrain-anti-tiling", "terrain-parallax", "terrain-parallax-depth", "terrain-parallax-contrast", "mesh-terrain-blend", "occlusion-culling", "smooth-terrain", "decal-limit", "object-distance", "actor-distance", "item-distance", "grass-distance", "tree-distance", "distant-lights"]),
    // Co-op: its switch, its networking (docs/design/coop-networking.md §10), then what only
    // a co-op game uses: the name tags (their switch first, its two distances right after),
    // the voice rows, then who can skip scenes (#6009: the host's choice applies to its
    // session) (the host's other lobby choices are rows of the Lobby menu, not here).
    section(COOP_TAB, None, &["coop", "coop-connection", "coop-router-port", "coop-relay", "name-tags", "name-tag-near", "name-tag-far", "coop-voice", "coop-voice-input", "coop-voice-mode", "coop-voice-threshold", "coop-voice-mic", "coop-voice-volume", "coop-skip-scenes"]),
    // The owner's own layout of the movement work (tech/movement-inertia, 2026-11-15).
    section(NVF_FEATURES_TAB, Some("Advanced Movement"), &["advanced-movement", "movement-weight"]),
    // Sprint after Advanced Recoil (#3000).
    section(NVF_FEATURES_TAB, Some("Gameplay"), &["movement-inertia", "weapon-handling", "advanced-recoil", "sprint", "poker-tables", "PipBoyGlance", "pipboy-glance-size-first-person", "pipboy-glance-size-third-person"]),
    // Third-person body motion after Camera Motion: its main switch, the list, the switch,
    // then the sliders [owner 2026-12-07, #6536]. NPC diagonal movement last [owner 2026-12-23].
    section(NVF_FEATURES_TAB, Some("Visual Only"), &["weapon-inertia", "animation-smoothing", "camera-motion", "third-person-motion", "third-person-head-look", "third-person-diagonal", "third-person-lean", "third-person-lag", "third-person-turn-sway", "third-person-head-bob", "third-person-interior-drop", "npc-diagonal-movement"]),
    section(NVF_FEATURES_TAB, Some("World Interaction"), &["grass-fire", "light-campfires", "seamless-doors", "seamless-door-transition"]),
    // The Quick Loot menu (docs/design/quick-loot.md) [design, #2933].
    section(NVF_FEATURES_TAB, Some("Quick Loot"), &["quick-loot", "quick-loot-scale", "quick-loot-background", "quick-loot-weight", "quick-loot-value", "quick-loot-value-per-weight"]),
    // The Tweaks tab (#1892), placed ahead of it: Stewie's Tweaks' groups, each in its
    // categories (docs/design/settings-tweaks-layout.md) [design: owner 2026-11-15].
    // Tweaks > Gameplay.
    group_section(
        "Gameplay",
        "Character and Experience",
        &[
            "tweak-perks-per-level",
            "tweak-free-wild-wasteland",
            "tweak-frenzy-kill-xp",
            "tweak-merge-race-hairs-and-eyes",
            "tweak-no-skill-tags",
            "tweak-share-playable-hairs-and-eyes",
            "tweak-custom-skill-points",
            "tweak-skill-point-base",
            "tweak-skill-points-per-int",
            "tweak-cap-skills-by-special",
            "tweak-cap-skills-spare-tagged",
            "tweak-skill-cap-base",
            "tweak-skill-cap-most",
            "tweak-skill-cap-per-special",
            "tweak-skill-cap-per-luck",
            "tweak-xp-multiplier",
            "tweak-key-xp-share",
            "tweak-password-xp-share",
            "tweak-kill-xp-per-level",
            "tweak-max-level",
            "tweak-special-points",
        ],
    ),
    group_section(
        "Gameplay",
        "Movement and Jumping",
        &[
            "tweak-armor-sinks",
            "tweak-no-aiming-slowdown",
            "tweak-jump-swims-up",
            "tweak-speed-scales-jump",
            "tweak-jump-ap-cost",
            "tweak-jump-ap-danger-only",
            "tweak-jump-without-enough-ap",
            "tweak-run-ap-cost",
            "tweak-sneak-run-ap-cost",
            "tweak-sneak-run-ap-endurance",
            "tweak-agility-speed",
            "tweak-agility-jump",
            "tweak-back-pace",
            "tweak-crippled-leg-jump",
            "tweak-strafe-pace",
            "tweak-breath-regain",
            "tweak-walk-angle",
            "tweak-wading-pace",
        ],
    ),
    group_section(
        "Gameplay",
        "Weapons and Reloading",
        &[
            "tweak-aiming-draws-weapon",
            "tweak-full-reload-swaps",
            "tweak-hold-breath",
            "tweak-breath-activate",
            "tweak-breath-sights",
            "tweak-breath-ap",
            "tweak-breath-sway",
            "tweak-jam-reload-pace",
            "tweak-wheel-cycles-hotkeys",
            "tweak-no-hotkeys-reloading",
            "tweak-god-mode-no-jams",
            "tweak-npcs-earn-casings",
            "tweak-per-bullet-reload",
            "tweak-reload-press-queue",
            "tweak-reload-rounds-per-press",
            "tweak-power-attack-if-blocking",
            "tweak-ready-does-not-draw",
            "tweak-reload-when-empty",
            "tweak-reload-while-firing",
            "tweak-weapons-unhurt-by-hits",
            "tweak-no-wear-on-dead",
            "tweak-scope-wheel-zoom",
            "tweak-melee-reach",
            "tweak-npc-weapon-volume",
            "tweak-scope-zoom-time",
            "tweak-semi-auto-queue",
            "tweak-player-weapon-volume",
        ],
    ),
    group_section(
        "Gameplay",
        "V.A.T.S.",
        &[
            "tweak-vats-target-projectiles",
            "tweak-vats-target-mines",
            "tweak-vats-ignore-non-explosive",
            "tweak-vats-target-own-projectiles",
            "tweak-vats-drops-disarmed-shots",
            "tweak-vats-hip-fire",
            "tweak-vats-throw-visibility",
        ],
    ),
    group_section(
        "Gameplay",
        "Explosives",
        &[
            "tweak-contact-mines-npcs",
            "tweak-contact-mines-player",
            "tweak-disarm-needs-skill",
            "tweak-disarm-mult",
            "tweak-disarm-explode-mult",
            "tweak-explosion-radius-buff",
            "tweak-blasts-spare-items",
            "tweak-mine-blasts-heard",
            "tweak-npcs-drop-live-grenades",
            "tweak-planting-needs-skill",
            "tweak-knockdown-by-strength",
        ],
    ),
    group_section(
        "Gameplay",
        "Damage and Health",
        &[
            "tweak-aid-at-full-health",
            "tweak-crit-ignores-fire-rate",
            "tweak-character-radiation",
            "tweak-character-radiation-stages",
            "tweak-crippling-never-disarms",
            "tweak-fall-deaths-dismember",
            "tweak-drowning-drains-ap",
            "tweak-hardcore-tweaks",
            "tweak-hardcore-ammo-weight",
            "tweak-hardcore-essential-companions",
            "tweak-hardcore-sleep-heals",
            "tweak-keep-fall-height-on-load",
            "tweak-no-npc-addiction",
            "tweak-no-player-stagger",
            "tweak-power-armor-radiation",
            "tweak-power-armor-no-training",
            "tweak-standing-sneak-attacks",
            "tweak-armor-condition-penalty",
            "tweak-crippled-fall-pain",
            "tweak-fall-height-endurance",
            "tweak-power-armor-fall",
            "tweak-power-armor-limbs",
            "tweak-sleep-heal-min-hours",
            "tweak-sleep-misc-stat-requires-duration",
        ],
    ),
    group_section(
        "Gameplay",
        "Weight",
        &[
            "tweak-grabbed-weighs",
            "tweak-run-overencumbered",
            "tweak-over-jump-ap",
            "tweak-over-run-ap",
            "tweak-weightless-worn-armor",
            "tweak-weightless-worn-power-armor",
            "tweak-encumbered-ap-regen",
        ],
    ),
    group_section(
        "Gameplay",
        "Locks, Hacking and Stealing",
        &[
            "tweak-pickpocket-caught-detects",
            "tweak-force-spares-lock",
            "tweak-grabbing-is-theft",
            "tweak-grabbing-is-theft-min-value",
            "tweak-hack-dud-when-full",
            "tweak-hack-spare-guessed",
            "tweak-hack-no-repeat-words",
            "tweak-hack-no-single-chars",
            "tweak-hack-mark-guesses-as-duds",
            "tweak-hack-keep-matching-chars",
            "tweak-hack-compact-guesses",
            "tweak-hack-replenish-bonus",
            "tweak-key-name",
            "tweak-no-grab-owned",
            "tweak-no-terminal-lockout",
            "tweak-pick-without-skill",
            "tweak-pickpocket-overhaul",
            "tweak-pp-reward-xp",
            "tweak-pp-free-items",
            "tweak-pp-agility",
            "tweak-pp-base",
            "tweak-pp-detection",
            "tweak-pp-value",
            "tweak-pp-weight",
            "tweak-pp-luck",
            "tweak-pp-sneak",
            "tweak-pp-perception",
            "tweak-pp-worn",
            "tweak-pickpocket-fleeing",
            "tweak-stealing-no-alarm",
            "tweak-remember-pin-health",
            "tweak-loot-unconscious",
            "tweak-auto-unlock-terminals",
            "tweak-auto-unlock-margin",
            "tweak-skip-easy-locks",
            "tweak-skip-lock-margin",
            "tweak-lockpick-force-near",
        ],
    ),
    group_section(
        "Gameplay",
        "Trading and Repair",
        &[
            "tweak-barter-by-kind",
            "tweak-barter-water-unscaled",
            "tweak-barter-buy-aid",
            "tweak-barter-buy-ammo",
            "tweak-barter-buy-armor",
            "tweak-barter-buy-misc",
            "tweak-barter-buy-weapon",
            "tweak-barter-buy-weapon-mod",
            "tweak-barter-sell-aid",
            "tweak-barter-sell-ammo",
            "tweak-barter-sell-armor",
            "tweak-barter-sell-misc",
            "tweak-barter-sell-weapon",
            "tweak-barter-sell-weapon-mod",
            "tweak-repair-scales-crafting",
            "tweak-vendor-lists",
            "tweak-repair-caps-container",
            "tweak-repair-kits-in-list",
            "tweak-repair-at-workbench",
            "tweak-modding-needs-skill",
            "tweak-barter-repair-discount",
            "tweak-crafted-item-health-pct",
            "tweak-repair-xp",
            "tweak-free-item-price",
        ],
    ),
    group_section(
        "Gameplay",
        "Companions",
        &[
            "tweak-hostiles-prefer-player",
            "tweak-prefer-player-start",
            "tweak-prefer-player-mid",
            "tweak-prefer-player-detection",
            "tweak-light-step-companions",
            "tweak-no-companion-item-damage",
            "tweak-revive-companions",
            "tweak-revive-down-seconds",
            "tweak-revive-on-cell-change",
            "tweak-map-summon-companions",
            "tweak-summon-unconscious",
        ],
    ),
    group_section(
        "Gameplay",
        "Travel and World",
        &[
            "tweak-travel-costs-bottle",
            "tweak-fast-travel-encumbered",
            "tweak-hold-activate",
            "tweak-hold-containers",
            "tweak-hold-furniture",
            "tweak-hold-water",
            "tweak-no-lock-encounter-zone-levels",
            "tweak-disable-fast-travel",
            "tweak-no-travel-crippled-leg",
            "tweak-quick-use",
            "tweak-sleep-on-chairs",
            "tweak-wait-only-seated",
            "tweak-clear-marker-within",
            "tweak-mark-nearby-places",
        ],
    ),
    // Tweaks > Combat.
    group_section("Combat", "In Combat", &["tweak-no-combat-music", "tweak-hide-enemy-markers", "tweak-no-healing-in-combat", "tweak-no-pipboy-in-combat", "tweak-kill-reward-ap"]),
    group_section("Combat", "V.A.T.S.", &["tweak-first-person-vats", "tweak-vats-burst-stops-on-kill", "tweak-vats-ignores-companions", "tweak-vats-auto-head", "tweak-vats-entry-ap"]),
    group_section(
        "Combat",
        "Criticals and Sneak Attacks",
        &["tweak-fatal-crits-gib", "tweak-no-sneak-criticals", "tweak-npcs-sneak-crit-player", "tweak-sneak-criticals-head", "tweak-sneak-criticals-melee", "tweak-crit-damage-scale"],
    ),
    group_section(
        "Combat",
        "Weapons and Armour",
        &[
            "tweak-npcs-disarm-player",
            "tweak-npc-melee-part-damage",
            "tweak-hold-release-throws",
            "tweak-keep-chosen-ammo",
            "tweak-no-condition-damage-buffer",
            "tweak-no-condition-damage-penalty",
            "tweak-no-spin-up",
            "tweak-npc-dr-ignores-condition",
            "tweak-npc-dt-ignores-condition",
            "tweak-npc-weapons-whole",
            "tweak-weapon-requirements-matter",
            "tweak-power-attack-ap",
        ],
    ),
    group_section(
        "Combat",
        "Companions and Blasts",
        &[
            "tweak-no-disarm-companions",
            "tweak-teammates-meltdown",
            "tweak-no-self-meltdown",
            "tweak-no-companion-kill-xp",
            "tweak-no-self-explosion-damage",
            "tweak-no-self-explosion-non-hostiles",
        ],
    ),
    // Tweaks > Quality of Life.
    group_section(
        "Quality of Life",
        "Controls and Movement",
        &[
            "tweak-seat-keeps-on-activate",
            "tweak-console-skips-player",
            "tweak-repeat-jumping",
            "tweak-hold-to-sneak",
            "tweak-hold-to-wait",
            "tweak-move-during-pipboy-raise",
            "tweak-no-knockdown-god",
            "tweak-no-land-clip",
            "tweak-toggle-device",
            "tweak-seated-wide",
        ],
    ),
    group_section(
        "Quality of Life",
        "Weapons and Aiming",
        &[
            "tweak-dpad-cycles-hotkeys",
            "tweak-double-tap-ammo",
            "tweak-hotkey-two",
            "tweak-hi-res-npc-weapons",
            "tweak-holster-real-time",
            "tweak-hotkey-toggles-in-hand",
            "tweak-night-vision-toggle",
            "tweak-night-vision-by-day",
            "tweak-night-vision-off-first",
            "tweak-no-sight-zoom",
            "tweak-no-weapon-move-penalty",
            "tweak-npcs-drop-holstered",
            "tweak-empty-reload-swaps-ammo",
            "tweak-vats-shift-ignores-friends",
            "tweak-swap-ammo-holstered",
            "tweak-deselect-hotkeys",
            "tweak-vats-keeps-holstered",
            "tweak-aim-turn-x",
            "tweak-aim-turn-y",
            "tweak-scope-delay",
        ],
    ),
    group_section(
        "Quality of Life",
        "Items and Repair",
        &[
            "tweak-equip-broken-items",
            "tweak-hide-misc-quest",
            "tweak-keep-broken-equipped",
            "tweak-no-poison-confirm",
            "tweak-repair-needs-weapon-skill",
            "tweak-unequip-broken-armor",
            "tweak-stack-figures",
        ],
    ),
    group_section("Quality of Life", "Companions", &["tweak-quiet-followers", "tweak-robots-heal-with-scrap", "tweak-robot-heal-base", "tweak-robot-heal-per-repair", "tweak-robot-heal-expert"]),
    group_section(
        "Quality of Life",
        "Minigames and Machines",
        &["tweak-faster-hacking", "tweak-no-tutorials", "tweak-pick-locks-with-key", "tweak-vigor-review-first", "tweak-show-current-skill", "tweak-slots-hold-to-spin"],
    ),
    group_section("Quality of Life", "Travel and Loading", &["tweak-unsafe-fast-travel", "tweak-midair-fast-travel", "tweak-faster-sleep-wait", "tweak-pause-on-load", "tweak-plain-going-out"]),
    group_section(
        "Quality of Life",
        "Messages and Sounds",
        &[
            "tweak-mark-unspoken",
            "tweak-no-quest-set-on-complete",
            "tweak-no-quest-set-on-objective",
            "tweak-no-empty-book-message",
            "tweak-god-mode-quiet-landing",
            "tweak-no-reputation-messages",
            "tweak-xp-sound-at-cap",
            "tweak-player-pain-gap",
        ],
    ),
    group_section("Quality of Life", "Conversations and Radio", &["tweak-no-auto-continue-dialogue", "tweak-select-unavailable-radios", "tweak-dialogue-music", "tweak-dialogue-radio"]),
    group_section(
        "Quality of Life",
        "Screen and Camera",
        &[
            "tweak-faster-pad-orbit",
            "tweak-move-during-vats-camera",
            "tweak-no-chem-wore-off",
            "tweak-no-explosion-blur",
            "tweak-no-interior-fog",
            "tweak-scale-explosion-shake",
            "tweak-explosion-shake",
            "tweak-shift-screenshot-hides",
            "tweak-skip-death-cam",
            "tweak-skip-death-cam-attack",
            "tweak-kill-cam-exit-key",
            "tweak-min-splatter",
        ],
    ),
    // The flashlight's own rows (nvforever `flashlight.rs`), not one of #1892's: the switch,
    // the lists, then the sliders [design: not in the original].
    group_section(
        "Quality of Life",
        "Flashlight",
        &[
            "flashlight-shadows",
            "flashlight-type",
            "flashlight-colour",
            "flashlight-red",
            "flashlight-green",
            "flashlight-blue",
            "flashlight-range",
            "flashlight-brightness",
            "flashlight-beam-width",
            "flashlight-beam-softness",
        ],
    ),
    // Tweaks > HUD.
    group_section(
        "HUD",
        "Messages",
        &[
            "tweak-crit-message-limb",
            "tweak-discovered-in-corner",
            "tweak-descriptive-marker-added",
            "tweak-no-caps-added",
            "tweak-no-dehydration-messages",
            "tweak-no-location-popup",
            "tweak-no-objective-popup",
            "tweak-no-quest-failed",
            "tweak-no-sleep-messages",
            "tweak-no-unconscious-message",
            "tweak-no-xp-meter-combat",
            "tweak-objectives-on-arrival",
            "tweak-objectives-gap",
            "tweak-no-xp-messages",
            "tweak-no-karma-messages",
            "tweak-item-added-seconds",
        ],
    ),
    group_section(
        "HUD",
        "Compass and Place Names",
        &[
            "tweak-companion-pip",
            "tweak-compass-fade-left",
            "tweak-compass-pips-danger",
            "tweak-hide-unmapped-places",
            "tweak-compass-doors",
            "tweak-compass-doors-fade",
            "tweak-compass-doors-interior",
            "tweak-compass-doors-exterior",
            "tweak-compass-pips-fade",
            "tweak-compass-places-fade",
            "tweak-neutral-foes-compass",
            "tweak-nearest-unfound",
            "tweak-hud-marker-name",
            "tweak-marker-name-units",
            "tweak-marker-name-hide-unfound",
            "tweak-marker-name-angle",
            "tweak-compass-quest-height",
            "tweak-hud-region-names",
            "tweak-compass-marker-height",
            "tweak-quest-marker-reach",
            "tweak-recent-dead-secs",
        ],
    ),
    group_section(
        "HUD",
        "Crosshair",
        &["tweak-crosshair-when-aiming", "tweak-no-red-crosshair-cloaked", "tweak-hide-crosshair-first", "tweak-hide-crosshair-third", "tweak-hide-crosshair-reloading", "tweak-no-red-crosshair"],
    ),
    group_section(
        "HUD",
        "Bars and Indicators",
        &[
            "tweak-ammo-label-under",
            "tweak-armor-condition",
            "tweak-armor-in-weapon-place",
            "tweak-armor-flash-below",
            "tweak-armor-red-below",
            "tweak-armor-visible-below",
            "tweak-hud-fatigue",
            "tweak-buffed-health-bars",
            "tweak-no-grenade-indicator",
            "tweak-grenade-indicator-destructibles",
            "tweak-precise-rad-meter",
            "tweak-rad-decimals",
            "tweak-hide-ammo-label",
            "tweak-no-limb-indicator",
            "tweak-grenade-indicator-harmless",
            "tweak-weapon-cnd-flash-below",
            "tweak-red-ap-below",
            "tweak-red-hp-below",
            "tweak-weapon-cnd-red-below",
        ],
    ),
    group_section("HUD", "Sneaking", &["tweak-detected-by-whom", "tweak-detected-names", "tweak-no-sneak-label", "tweak-shift-talks-sneaking", "tweak-sneak-label-standing"]),
    group_section(
        "HUD",
        "Prompts and Subtitles",
        &["tweak-hide-unknown-names", "tweak-mark-unvisited-doors", "tweak-terminal-password-prompt", "tweak-subtitle-names", "tweak-water-shows-h2o", "tweak-subtitle-distance"],
    ),
    group_section("HUD", "Other", &["tweak-date-style", "tweak-female-facial-hair", "tweak-no-hotkey-wheel"]),
    // Tweaks > Menus.
    group_section(
        "Menus",
        "Pip-Boy Items",
        &[
            "tweak-tab-click-sorts",
            "tweak-compare-armor",
            "tweak-compare-weapons",
            "tweak-mark-other-ammo",
            "tweak-hide-quest-item-figures",
            "tweak-no-right-click-drop",
            "tweak-single-item-figures",
            "tweak-drop-key",
            "tweak-remember-item-places",
            "tweak-weapon-ammo-use",
            "tweak-show-poison-effects",
            "tweak-book-effects",
            "tweak-usable-ammo-first",
            "menu-list-virtualization",
        ],
    ),
    group_section(
        "Menus",
        "Pip-Boy Stats and Data",
        &[
            "tweak-pipboy-12-hour",
            "tweak-detailed-stats",
            "tweak-effect-time-left",
            "tweak-stats-xp-percent",
            "tweak-hide-empty-reputation",
            "tweak-hide-completed-quests",
            "tweak-hide-read-notes",
            "tweak-mark-notes-unread",
            "tweak-mark-recurring-challenges",
            "tweak-no-show-quest-location",
            "tweak-notes-of-all-quests",
            "tweak-quest-text-in-menus",
            "tweak-show-fame-infamy",
            "tweak-sort-misc-stats",
            "tweak-embolden-tags",
        ],
    ),
    group_section(
        "Menus",
        "Maps",
        &[
            "tweak-companions-location-font",
            "tweak-no-min-companion-distance",
            "tweak-map-door-kinds",
            "tweak-map-unconscious-companions",
            "tweak-local-map-reset-cells",
            "tweak-map-marker-distance",
            "tweak-map-recentre-key",
            "tweak-map-remembers",
            "tweak-map-zoom-at-pointer",
            "tweak-recent-markers-red",
            "tweak-no-marker-popup",
            "tweak-marker-removed-on-it",
            "tweak-marker-shift-removes",
            "tweak-hide-marker-reputation",
            "tweak-quiet-undiscovered",
        ],
    ),
    group_section(
        "Menus",
        "Containers and Barter",
        &[
            "tweak-barter-caps-change",
            "tweak-full-barter-total",
            "tweak-containers-show-ammo",
            "tweak-hide-hotkeyed-barter",
            "tweak-hide-hotkeyed-containers",
            "tweak-hide-equipped-barter",
            "tweak-hide-equipped-containers",
            "tweak-sync-categories",
            "tweak-sync-categories-keep-empty",
            "tweak-quantity-shows-price",
            "tweak-quantity-shows-weight",
            "tweak-quantity-companion-cap",
            "tweak-title-case-categories",
            "tweak-invert-title-wheel",
            "tweak-right-click-previous-category",
            "tweak-store-all",
            "tweak-take-all-confirm",
            "tweak-take-all-confirm-min",
            "tweak-take-all-stays",
            "tweak-warn-encumbrance",
        ],
    ),
    group_section(
        "Menus",
        "Repair and Crafting",
        &[
            "tweak-hide-hotkeyed-repair",
            "tweak-recipe-caps",
            "tweak-repair-all-confirm",
            "tweak-repair-all-threshold",
            "tweak-repair-preview",
            "tweak-repair-low-first",
            "tweak-repair-same-first",
            "tweak-repair-any-armor",
        ],
    ),
    group_section(
        "Menus",
        "Level-Up and Perks",
        &["tweak-levelup-wheel", "tweak-living-anatomy-dr", "tweak-hide-trait-ranks", "tweak-perk-plugin-names", "tweak-skip-skill-page", "tweak-preview-perks"],
    ),
    group_section(
        "Menus",
        "Terminals and Minigames",
        &[
            "tweak-blackjack-total",
            "tweak-grey-read-notes",
            "tweak-minigames-timescale",
            "tweak-lockpick-move-keys",
            "tweak-lockpick-mouse",
            "tweak-no-exit-hacking",
            "tweak-terminal-number-keys",
            "tweak-tab-closes-terminals",
        ],
    ),
    group_section("Menus", "Messages and Conversations", &["tweak-need-icons", "tweak-keep-acting-notes", "tweak-no-pointer-dialogue", "tweak-no-pointer-message-box"]),
    group_section("Menus", "Main and Pause Menus", &["tweak-continue-shows-save", "tweak-no-loading-tips", "tweak-quick-load-in-menus", "tweak-tab-back-in-pause"]),
    group_section(
        "Menus",
        "Keys and Mouse",
        &["tweak-key-repeat-accel", "tweak-key-repeat-delay", "tweak-key-repeat-mult", "tweak-key-repeat-delay-alt", "tweak-key-repeat-mult-alt", "tweak-wasd-as-arrow-keys", "tweak-horizontal-look"],
    ),
    // Tweaks > Hotkeys.
    group_section("Hotkeys", "Hide HUD Key", &["tweak-hide-hud-ammo", "tweak-hide-hud-needs", "tweak-hide-hud-compass", "tweak-hide-hud-on-load", "tweak-hide-hud-sneak"]),
    group_section("Hotkeys", "Other Keys", &["tweak-place-marker-here-says", "tweak-repeat-activate-takes-only"]),
    // Tweaks > Cheats.
    group_section("Cheats", "Weight", &["tweak-weightless-aid", "tweak-weightless-ammo", "tweak-weightless-armor", "tweak-weightless-misc", "tweak-weightless-weapons"]),
    group_section(
        "Cheats",
        "Hacking, Stealing and Casinos",
        &["tweak-hack-without-skill", "tweak-no-casino-bans", "tweak-no-max-casino-bet", "tweak-pickpocket-after-caught", "tweak-pickpocket-worn"],
    ),
    group_section(
        "Cheats",
        "Travel, Rest and Skills",
        &["tweak-console-homes", "tweak-fast-travel-enemies", "tweak-god-mode-free-crafting", "tweak-reallocate-skill-points", "tweak-sleep-in-owned-beds", "tweak-wait-anywhere"],
    ),
    // Tweaks > Misc.
    group_section(
        "Misc",
        "Sound and Radio",
        &[
            "tweak-level-sound-a",
            "tweak-level-sound-every-a",
            "tweak-level-sound-b",
            "tweak-level-sound-every-b",
            "tweak-discovered-sound",
            "tweak-armor-sounds-3d",
            "tweak-heartbeat-fade",
            "tweak-heartbeat-fade-seconds",
            "tweak-no-voice-filter",
            "tweak-quiet-hotkeys",
            "tweak-quiet-teammate-steps",
            "tweak-radiation-radio-static",
            "tweak-radio-music",
            "tweak-radio-talk",
        ],
    ),
    group_section(
        "Misc",
        "Camera",
        &[
            "tweak-kill-cam-hit-location",
            "tweak-kill-cam-outside-vats",
            "tweak-vats-stop-following-dead",
            "tweak-vanity-returns-first",
            "tweak-pov-follows-weapon",
            "tweak-camera-wheel-pov",
            "tweak-kill-cam-chance",
        ],
    ),
    group_section(
        "Misc",
        "Effects and Animation",
        &[
            "tweak-armor-blocks-blood",
            "tweak-scale-ash-piles",
            "tweak-detached-beams",
            "tweak-power-armor-no-screen-blood",
            "tweak-no-stealth-shimmer-pipboy",
            "tweak-no-turn-clip",
            "tweak-splash-torso-gib",
            "tweak-weapon-impacts",
        ],
    ),
    group_section(
        "Misc",
        "Controller and Keys",
        &[
            "tweak-custom-dead-zones",
            "tweak-left-dead-zone",
            "tweak-right-dead-zone",
            "tweak-invert-x",
            "tweak-keys-with-pad",
            "tweak-responsive-stick",
            "tweak-no-weapon-hotkeys",
            "tweak-pipboy-buzz",
            "tweak-duplicate-binds",
            "tweak-custom-trigger-dead-zones",
            "tweak-lt-dead-zone",
            "tweak-rt-dead-zone",
        ],
    ),
    group_section(
        "Misc",
        "Console",
        &[
            "tweak-better-flycam",
            "tweak-help-is-console",
            "tweak-print-plugin-names",
            "tweak-console-output-file",
            "tweak-console-model-details",
            "tweak-console-text-shadow",
            "tweak-console-timestamps",
            "tweak-console-compress-repeats",
            "tweak-remember-console-history",
        ],
    ),
    group_section("Misc", "Menus and Conversations", &["tweak-no-skip-dialogue", "tweak-pipboy-opens-items", "tweak-terminal-fade", "tweak-terminal-fade-seconds"]),
    group_section("Misc", "Starting and Loading", &["tweak-auto-continue", "tweak-god-mode-off-on-load", "tweak-no-respec", "tweak-no-name-limit", "tweak-click-to-exit-loading"]),
    group_section(
        "Misc",
        "World and Items",
        &[
            "tweak-no-travel-time",
            "tweak-improved-weather",
            "tweak-weather-trip-distance",
            "tweak-lethal-knockdowns",
            "tweak-no-selling",
            "tweak-no-skill-books-at-max",
            "tweak-no-ammo-casings",
            "tweak-pick-up-disarmed",
            "tweak-no-container-after-pick",
            "tweak-no-door-after-pick",
            "tweak-region-borders-message-only",
        ],
    ),
    // The developer rows, then those that only make the game look broken when off, and the
    // experimental Deferred present [design: owner 2026-12-23, #9746].
    section("Debug", None, &["overlay", "hit-markers", "god-mode", "navmesh", "terrain-wireframe", "phys-step-off-chain", "lip-sync", "head-tracking", "foot-ik", "sky-clock", "child-world-door-handoff", "deferred-present"]),
    section("Code Mods", Some("Asset budget"), &[
        "codemod-asset-budget",
        "codemod-legacy-gltf-import",
        "codemod-gltf-max-texture-dim",
        "codemod-gltf-max-file-mb",
        "codemod-gltf-max-texture-mb",
        "codemod-gltf-max-textures",
        "codemod-gltf-max-nodes",
        "codemod-gltf-max-vertices",
        "codemod-gltf-max-keyframes",
    ]),
    section("Code Mods", Some("Shader budget"), &[
        "codemod-shader-max-loops",
        "codemod-shader-max-textures",
        "codemod-shader-max-statements",
        "codemod-shader-max-expressions",
    ]),
    section("Code Mods", Some("Motion budget"), &[
        "codemod-motion-frame-ms",
        "codemod-motion-instances",
        "codemod-motion-cache-mb",
    ]),
];

/// Rows that cannot apply while another row is off: (the row, the row it needs, why), the
/// row greyed with its value kept and the reason in its note while that row is off (a
/// switch off, a list on its first choice) [design: the menu overhaul, owner 2026-11-15:
/// "rows that can't apply: grey them out"]. `crate::settings::Settings::disabled_status`
/// reads it; a row of a missing module is passed over.
pub const NEEDS: &[(&str, &str, &str)] = &[
    // Sharp Pip-Boy screen (#6619) acts on the view an upscaler draws below the window's
    // size. The macOS render scale also counts there, but follows the resolution, not a row.
    ("pipboy-native-res", "upscaler", "Needs an upscaler."),
    ("subsurface-scattering", "physical-pbr", "Needs Physical Lighting."),
    ("dialogue-recentre", "dialogue-look", "Needs Turn to Each Other."),
    ("dialogue-free-camera", "dialogue-zoom", "Needs Close In on the Speaker."),
    // What only a co-op game uses greys with the Co-op switch off (#4875); a name tag's
    // distances say Co-op first, then the name tags' own switch.
    ("name-tags", "coop", "Needs Co-op."),
    ("name-tag-near", "coop", "Needs Co-op."),
    ("name-tag-far", "coop", "Needs Co-op."),
    ("name-tag-near", "name-tags", "Needs Player name tags."),
    ("name-tag-far", "name-tags", "Needs Player name tags."),
    ("split-layout", "coop", "Needs Co-op."),
    // Voice chat (#5224): the switch needs a co-op game, its rows need the switch.
    ("coop-voice", "coop", "Needs Co-op."),
    ("coop-voice-input", "coop-voice", "Needs Voice chat."),
    ("coop-voice-mode", "coop-voice", "Needs Voice chat."),
    ("coop-voice-threshold", "coop-voice", "Needs Voice chat."),
    ("coop-voice-mic", "coop-voice", "Needs Voice chat."),
    ("coop-voice-volume", "coop-voice", "Needs Voice chat."),
    ("coop-skip-scenes", "coop", "Needs Co-op."),
    ("volume-music", "music", "Needs Play Music."),
    // Play Music off silences the radios' songs (#8455), so their own volume has nothing to set.
    ("tweak-radio-music", "music", "Needs Play Music."),
    ("volume-voice", "voice", "Needs Dialogue Voice."),
    ("crosshair-style", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-size", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-thickness", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-gap", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-outline", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-opacity", "crosshair-own-opacity", "Needs Own opacity."),
    ("crosshair-first-person", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-third-person", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-no-gun", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-spread-shows", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-spread-limit", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-spread-speed", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-spread-scale", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-shotguns", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-shotgun-style", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-aim-third-person", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-scoped", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("crosshair-aim-no-sights", "dynamic-crosshair", "Needs Dynamic Crosshair."),
    ("pipboy-glance-size-first-person", "PipBoyGlance", "Needs Pip-Boy Glance (NVF Features)."),
    ("pipboy-glance-size-third-person", "PipBoyGlance", "Needs Pip-Boy Glance (NVF Features)."),
    ("quick-loot-scale", "quick-loot", "Needs Quick Loot."),
    ("quick-loot-background", "quick-loot", "Needs Quick Loot."),
    ("quick-loot-weight", "quick-loot", "Needs Quick Loot."),
    ("quick-loot-value", "quick-loot", "Needs Quick Loot."),
    ("quick-loot-value-per-weight", "quick-loot", "Needs Quick Loot."),
    // The door transition applies only with Seamless doors on (#8227).
    ("seamless-door-transition", "seamless-doors", "Needs Seamless doors."),
    ("aim-slowdown", "aim-assist", "Needs Aim Assist."),
    // Sprint's Hold or Toggle (#6634): the Global Toggle first, then Sprint's own switch.
    ("sprint-mode", "advanced-movement", "Needs Global Toggle."),
    ("sprint-mode", "sprint", "Needs Sprint."),
    ("aim-lock", "aim-assist", "Needs Aim Assist."),
    ("shadow-filter", "sun-shadows", "Needs Sun Shadows."),
    ("shadow-distance", "sun-shadows", "Needs Sun Shadows."),
    ("fine-shadows", "sun-shadows", "Needs Sun Shadows."),
    ("no-interior-sun-shadows", "sun-shadows", "Needs Sun Shadows."),
    ("eye-adaptation", "glow", "Needs Light Glow (HDR)."),
    ("neon-glow", "glow", "Needs Light Glow (HDR)."),
    ("volumetric-light-strength", "volumetric-light", "Needs Volumetric Light."),
    // #4727 part B: the cloud base's height moves only the archetype clouds, drawn with
    // Volumetric clouds on under Physical lighting (the game's page also by its own rule,
    // nvforever settings.rs `cloud_height_status`, which follows this run's Physical lighting).
    ("cloud-height", "volumetric-clouds", "Needs Volumetric Clouds."),
    ("cloud-height", "physical-pbr", "Needs Physical Lighting."),
    ("grass-distance", "grass", "Needs Grass."),
    // #3322: the terrain parallax draws the authored height maps.
    ("terrain-parallax", "authored-materials", "Needs Authored Materials."),
    // #7342: the depth of the terrain parallax applies only where the parallax draws, so it
    // greys as that row does (the game's page also by its own rule, nvforever settings.rs
    // `parallax_depth_status`).
    ("terrain-parallax-depth", "authored-materials", "Needs Authored Materials."),
    ("terrain-parallax-depth", "terrain-parallax", "Needs Terrain Parallax."),
    // #7403: the contrast of the terrain parallax likewise (nvforever settings.rs uses
    // `parallax_depth_status` for it too).
    ("terrain-parallax-contrast", "authored-materials", "Needs Authored Materials."),
    ("terrain-parallax-contrast", "terrain-parallax", "Needs Terrain Parallax."),
    // #3014: the distant objects stand where the distant LOD's blocks leave gaps.
    ("distant-objects", "distant-lod", "Needs Distant terrain and objects."),
    ("tree-distance", "distant-lod", "Needs Distant terrain and objects."),
    // #2981: the reflections act only on authored materials, so the row greys while they are off.
    ("authored-reflections", "authored-materials", "Needs Authored materials."),
    // #6151: the screen-space reflections replace the cube's reflection on authored materials, so
    // they need both rows (the run's cube, surface_buffer/reflect.rs `running`).
    ("screen-space-reflections", "authored-materials", "Needs Authored materials."),
    ("screen-space-reflections", "authored-reflections", "Needs Reflections on authored materials."),
    // Its reach applies only where it draws, so it greys as the row does, then while the row is off.
    ("screen-space-reflections-reach", "authored-materials", "Needs Authored materials."),
    ("screen-space-reflections-reach", "authored-reflections", "Needs Reflections on authored materials."),
    ("screen-space-reflections-reach", "screen-space-reflections", "Needs Screen-space reflections."),
    // #3009: the ray-traced rows act only with the bounce light (the lamp shadows trace the room
    // its live updates keep).
    ("rt-bounce-light-outdoors", "rt-bounce-light", "Needs Ray-traced bounce light."),
    ("rt-bounce-look", "rt-bounce-light", "Needs Ray-traced bounce light."),
    ("rt-lamp-shadows", "rt-bounce-light", "Needs Ray-traced bounce light."),
    ("fps-counter-fps", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-graph", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-split", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-cpu", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-gpu", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-vram", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-ram", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-loaded", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-upscaling", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-low", "fps-counter", "Needs the Frame Rate Counter."),
    ("fps-counter-low", "fps-counter-fps", "Needs Counter: Frame Rate."),
    ("tweak-hack-keep-matching-chars", "tweak-hack-mark-guesses-as-duds", "Needs Hacking: Mark Guesses as Duds."),
    ("tweak-breath-activate", "tweak-hold-breath", "Needs Hold Breath Through a Scope."),
    ("tweak-breath-sights", "tweak-hold-breath", "Needs Hold Breath Through a Scope."),
    ("tweak-sync-categories-keep-empty", "tweak-sync-categories", "Needs Matching Categories."),
    ("tweak-revive-on-cell-change", "tweak-revive-companions", "Needs Revive Unconscious Companions."),
    // The three Hardcore rules are read only with their master switch on
    // (`teammates_unprotected` and the like); off, the Hardcore setting decides (#6328).
    ("tweak-hardcore-ammo-weight", "tweak-hardcore-tweaks", "Needs Hardcore Rules One by One."),
    ("tweak-hardcore-essential-companions", "tweak-hardcore-tweaks", "Needs Hardcore Rules One by One."),
    ("tweak-hardcore-sleep-heals", "tweak-hardcore-tweaks", "Needs Hardcore Rules One by One."),
    ("tweak-no-self-explosion-non-hostiles", "tweak-no-self-explosion-damage", "Needs Own Blasts Spare the Player."),
    ("tweak-grabbing-is-theft-min-value", "tweak-grabbing-is-theft", "Needs Grabbing Is Stealing."),
    ("tweak-marker-name-units", "tweak-hud-marker-name", "Needs Place Name on the HUD."),
    // Stewie's subtitle rows change only overheard subtitles, which are off with their switch (#7519).
    ("tweak-subtitle-names", "general-subtitles", "Needs Overheard Subtitles."),
    ("tweak-subtitle-distance", "general-subtitles", "Needs Overheard Subtitles."),
    ("dialogue-choice-text-size", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-subtitle-text-size", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-touch-choice", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-theme-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-speaker-side", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-device-side-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-background-opacity-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-background-tint-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-frame-opacity-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("dialogue-hints-v1", "touch-dialogue", "Needs Touch dialogue."),
    ("touch-gyro-toggle-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-ads-only-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-recenter-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-invert-x-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-invert-y-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-sensitivity-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-gyro-ads-v1", "touch-gyro-v1", "Needs Gyroscope."),
    ("touch-hotbar-slots", "touch-hotbar", "Needs Touch hotbar."),
    ("touch-hotbar-size", "touch-hotbar", "Needs Touch hotbar."),
    ("touch-hotbar-tray", "touch-hotbar", "Needs Touch hotbar."),
    ("touch-pipboy-distance-v1", "touch-pipboy-swipe-v1", "Needs Bottom swipe handle."),
    ("touch-direct-pipboy-v1", "touch-pipboy-swipe-v1", "Needs Bottom swipe handle."),
    ("touch-pipboy-dismiss-travel-v1", "touch-pipboy-dismiss-side-v2", "Needs Pip-Boy downward dismissal."),
    ("lockpick-touch-hints", "lockpick-touch", "Needs Touch lockpicking."),
    ("lockpick-touch-size", "lockpick-touch", "Needs Touch lockpicking."),
    // Third-person body motion's parts apply only with its main switch on [owner 2026-12-07, #6536].
    ("third-person-head-look", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-diagonal", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-lean", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-lag", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-turn-sway", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-head-bob", "third-person-motion", "Needs Third-person body motion."),
    ("third-person-interior-drop", "third-person-motion", "Needs Third-person body motion."),
    // The vanity camera on a key's rows apply only with its switch on [owner 2026-12-07, #6536].
    ("vanity-camera-swing-x", "vanity-camera-key", "Needs Vanity camera on a key."),
    ("vanity-camera-swing-y", "vanity-camera-key", "Needs Vanity camera on a key."),
    ("vanity-camera-distance", "vanity-camera-key", "Needs Vanity camera on a key."),
    // The holstered camera spot's place applies only with its switch on [owner 2026-12-07, #6536].
    ("holstered-camera-x", "holstered-camera", "Needs Holstered camera spot."),
    ("holstered-camera-z", "holstered-camera", "Needs Holstered camera spot."),
    // The aiming camera spot's place applies only with its switch on [owner 2026-12-08, #6536].
    ("aim-shoulder-camera-x", "aim-shoulder-camera", "Needs Closer camera while aiming."),
    ("aim-shoulder-camera-z", "aim-shoulder-camera", "Needs Closer camera while aiming."),
    ("aim-shoulder-camera-distance", "aim-shoulder-camera", "Needs Closer camera while aiming."),
    // The detached camera's 360-degree movement rows apply only with it on [owner 2026-12-07, #6536].
    ("detached-camera-sneak", "detached-camera", "Needs Detached third-person camera."),
    ("detached-camera-weapon-out", "detached-camera", "Needs Detached third-person camera."),
    ("detached-camera-idles", "detached-camera", "Needs Detached third-person camera."),
    ("detached-camera-lean", "detached-camera", "Needs Detached third-person camera."),
    ("detached-camera-turn", "detached-camera", "Needs Detached third-person camera."),
    ("detached-camera-face-turn", "detached-camera", "Needs Detached third-person camera."),
];

/// The Controls tab's rows that are shown only while the input device is a controller
/// (`crate::bindings::InputDevice`) [design: #1953].
pub const CONTROLLER_KEYS: [&str; 8] = ["button-style", "aim-assist", "aim-slowdown", "aim-lock",
    ANDROID_CONTROLLER_KEYS[0], ANDROID_CONTROLLER_KEYS[1], ANDROID_CONTROLLER_KEYS[2], ANDROID_CONTROLLER_KEYS[3]];

/// Whether row `key` is shown only with a controller ([`CONTROLLER_KEYS`]).
pub fn controller_only(key: &str) -> bool {
    CONTROLLER_KEYS.contains(&key)
}

/// The Controls tab's Input Device row, as a rule names it ([`Rule::parent`]): kept as
/// `[Controls] Input Device`, not in `[Settings]`.
pub const DEVICE_ROW: &str = "controls:device";

/// The Settings View row (#7674): which of the settings page's views it opens in, Simple
/// (the single list beside the pause column) or Advanced (the rows in columns, the pause
/// column slimmed); both list every row. The launcher's page is not changed by it; only
/// the game's page reads it.
pub const SETTINGS_VIEW_KEY: &str = "settings-view";

/// The Settings View row's choices, the default first.
pub const SETTINGS_VIEW_CHOICES: [&str; 2] = ["Simple", "Advanced"];

/// The input device [`CONTROLLER_KEYS`] need, by the name `[Controls] Input Device` keeps.
pub const CONTROLLER_DEVICE: &str = "Controller";

/// Rows shown only while a list row has one of the named choices: (the row, the list row,
/// the choices by name) [design: the menu overhaul, owner 2026-11-15: the upscaler's own rows
/// and Generated Frames are hidden, not greyed, while they cannot apply]. While hidden, the
/// list row stands for the row (the search, the Changed list). The game's page
/// (`nvf_play::settings::Settings::hidden`) and the launcher both go by this table: a row
/// hidden by another row's choice is written here, not in code, so the two stay one.
pub const SHOWN_WITH: &[(&str, &str, &[&str])] = &[
    ("upscaler-quality", "upscaler", &["FSR 3.1", "DLSS", "SGSR 2", "Bilinear", "MetalFX"]),
    ("dlss-model", "upscaler", &["DLSS"]),
    ("fsr-library", "upscaler", &["FSR 3.1"]),
    // Bilinear (#2414) only stretches the picture: FXAA and SMAA stay under it.
    ("anti-aliasing", "upscaler", &["Off", "Bilinear"]),
    ("frame-generation-frames", "frame-generation", &["DLSS"]),
    // Open Mic's threshold only means something in Open Mic (#5224).
    ("coop-voice-threshold", "coop-voice-mode", &["Open Mic"]),
];

/// The Colour list's choices the Red, Green and Blue sliders do not apply under Pip-Boy:
/// every name but Pip-Boy (`flashlight-colour`).
const FLASHLIGHT_COLOUR_NAMES: &[&str] = &["Warm white", "Cool white", "Amber", "Red", "Green", "Blue", "Custom"];

/// Rows greyed unless a list row has one of the named choices: (the row, the list row, the
/// choices by name, why) [design: the menu overhaul], as [`NEEDS`] for a row that needs a
/// choice rather than a row switched on. The game's page
/// (`nvf_play::settings::Settings::disabled_status`) and the launcher both go by it.
pub const NEEDS_CHOICE: &[(&str, &str, &[&str], &str)] = &[
    ("codemod-gltf-max-texture-dim", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-file-mb", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-texture-mb", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-textures", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-nodes", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-vertices", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("codemod-gltf-max-keyframes", "codemod-asset-budget", &["Custom"], "Choose Custom to edit this limit."),
    ("vats-slowdown", "vats-style", &["Classic"], "Classic V.A.T.S. only."),
    // The drawn crosshair's rows: the arrows are the game's picture (#6663).
    ("crosshair-size", "crosshair-style", &["Cross", "Dot", "Cross and dot", "Circle"], "Not with the Arrows style."),
    ("crosshair-thickness", "crosshair-style", &["Cross", "Cross and dot", "Circle"], "Not with the Dot or Arrows style."),
    ("crosshair-gap", "crosshair-style", &["Cross", "Cross and dot"], "Cross styles only."),
    ("crosshair-outline", "crosshair-style", &["Cross", "Dot", "Cross and dot", "Circle"], "Not with the Arrows style."),
    ("crosshair-spread-shows", "crosshair-style", &["Cross", "Dot", "Cross and dot"], "Not with the Circle or Arrows style."),
    // A point light has no cone (Bevy's `PointLight`).
    ("flashlight-beam-width", "flashlight-type", &["Spot"], "Spot flashlight only."),
    // The light takes the Pip-Boy's colour, not the sliders'.
    ("flashlight-red", "flashlight-colour", FLASHLIGHT_COLOUR_NAMES, "Not while Colour is Pip-Boy."),
    ("flashlight-green", "flashlight-colour", FLASHLIGHT_COLOUR_NAMES, "Not while Colour is Pip-Boy."),
    ("flashlight-blue", "flashlight-colour", FLASHLIGHT_COLOUR_NAMES, "Not while Colour is Pip-Boy."),
    ("flashlight-beam-softness", "flashlight-type", &["Spot"], "Spot flashlight only."),
    // The Custom difficulty's own three, greyed under the five levels [design: #3570
    // review, maintainer decision 2026-11-24: greyed, not hidden].
    ("difficulty-player-damage", "difficulty", &["Custom"], "Custom difficulty only."),
    ("difficulty-npc-damage", "difficulty", &["Custom"], "Custom difficulty only."),
    ("difficulty-kill-xp", "difficulty", &["Custom"], "Custom difficulty only."),
    // #3009: the lamp shadows do not act under Physical lighting yet (its light loop has no
    // hook of theirs), nor the bounce light outdoors (the physical hook keeps the sky's own light
    // where the exterior window is bound, so the window is not made there). The look acts in
    // both: under Physical lighting it sets the bounce's gain.
    ("rt-bounce-light-outdoors", "physical-pbr", &["Off"], "Not with Physical lighting yet."),
    ("rt-lamp-shadows", "physical-pbr", &["Off"], "Not with Physical lighting yet."),
    ("dialogue-speaker-side", "dialogue-theme-v1", &["Field Notes", "Retro Console", "Wrist Terminal"], "Available with Field Notes, Retro Console and Wrist Terminal."),
    ("dialogue-device-side-v1", "dialogue-theme-v1", &["Retro Console", "Wrist Terminal"], "Available with Retro Console and Wrist Terminal."),
    ("dialogue-background-opacity-v1", "dialogue-theme-v1", &["Field Notes"], "Available with the Field Notes theme."),
    ("dialogue-background-tint-v1", "dialogue-theme-v1", &["Field Notes"], "Available with the Field Notes theme."),
    ("dialogue-frame-opacity-v1", "dialogue-theme-v1", &["Field Notes"], "Available with the Field Notes theme."),
    ("dialogue-hints-v1", "dialogue-theme-v1", &["Field Notes"], "Available with the Field Notes theme."),
    ("coop-router-port", "coop-connection", &["Automatic", "Direct only"], "Not with LAN only."),
    ("coop-relay", "coop-connection", &["Automatic", "Direct only"], "Not with LAN only."),
    // The game's font keeps upstream's boxes and places: these two apply to the sharp
    // letters' screens only [design: Menu Font Original draws as upstream].
    ("box-background", "menu-font", &["Sharp"], "Menu Font Sharp only."),
    ("subtitle-position", "menu-font", &["Sharp"], "Menu Font Sharp only."),
    // (#7343: the terrain parallax rows are no longer greyed under Terrain anti-tiling; the
    // march runs over its taps, engine terrain.wesl `parallax_shift_taps`. #5135 greyed them
    // while no march ran there.)
    // The presenter cannot run with frame generation (its presenter owns the stand-ins) or
    // latency reduction (whose markers describe the render thread's own present);
    // deferred_present.rs keeps both off whatever the row says. "Off" here is the parent's
    // state that keeps the row usable: the row greys with either mode on.
    ("deferred-present", "frame-generation", &["Off"], "Not with frame generation."),
    ("deferred-present", "latency-reduction", &["Off"], "Not with Latency reduction."),
];

/// What a row needs of another row to apply: `parent` on (a switch on, a list past its first
/// choice) when `choices` is empty, else `parent` on one of `choices` (by name; a switch's
/// choices are "On" and "Off"). `why` is
/// what the page says while it does not hold (English; the game shows it translated).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub parent: &'static str,
    pub choices: &'static [&'static str],
    pub why: &'static str,
}

/// The rule that hides row `key` while it does not hold: [`SHOWN_WITH`], or a controller
/// row's need of the controller ([`CONTROLLER_KEYS`], parent [`DEVICE_ROW`]).
pub fn shown_with(key: &str) -> Option<Rule> {
    if controller_only(key) {
        return Some(Rule { parent: DEVICE_ROW, choices: &[CONTROLLER_DEVICE], why: "" });
    }
    SHOWN_WITH.iter().find(|(k, _, _)| *k == key).map(|(_, parent, choices)| Rule { parent, choices, why: "" })
}

/// The Global Toggle's row (NVF Features › Advanced Movement).
pub const GLOBAL_TOGGLE_KEY: &str = "advanced-movement";

/// The rows the Global Toggle switched off too until they went by their own switches alone
/// [owner 2026-12-23, #9744].
pub const FREED_ROWS: [&str; 2] = ["advanced-recoil", "weapon-inertia"];

/// The `[Settings]` line that says the INI was saved since then ([`freed_rows_off`]): `1`,
/// written by the game with the Global Toggle's row and by the launcher with an edit of these
/// rows. No row has this key.
pub const FREED_MARK: &str = "recoil-and-inertia-apart";

/// Whether an INI, its `[Settings]` values given by `get`, was saved with the Global Toggle off
/// while that switched [`FREED_ROWS`] off too: the game and the launcher then read both as off,
/// so a player who had everything off does not find the two switched on [design, #9744]. Once
/// [`FREED_MARK`] is there the rows' own values count.
pub fn freed_rows_off(get: impl Fn(&str) -> Option<String>) -> bool {
    get(FREED_MARK).is_none() && get(GLOBAL_TOGGLE_KEY).as_deref().and_then(parse_switch) == Some(false)
}

/// A switch's value as the INI may hold it: `1`/`0`, also true/false, on/off, yes/no, any case,
/// spaces around it ignored; `None` for anything else. The game (`nvf_play::settings::parse_switch`)
/// and the launcher (its rules on a switch, [`NEEDS_CHOICE`]) read a switch by it, so a row
/// written by hand as `true` or `on` is the same switch on both sides.
pub fn parse_switch(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

/// The rules that grey row `key` while one does not hold, in the page's order ([`NEEDS`],
/// then [`NEEDS_CHOICE`]); the page names the first that does not.
pub fn needs(key: &str) -> Vec<Rule> {
    let off = NEEDS.iter().filter(|(k, _, _)| *k == key).map(|(_, parent, why)| Rule { parent, choices: &[], why });
    let choice = NEEDS_CHOICE.iter().filter(|(k, _, _, _)| *k == key).map(|(_, parent, choices, why)| Rule { parent, choices, why });
    off.chain(choice).collect()
}

/// A stamp of this table (its tabs, every category and row in order, the rules): 16 hex
/// digits, the same in every build of the same table and different once a row moves, is
/// renamed, added or dropped or a rule changes. The game writes it in its menu file
/// ([`menu::Menu::layout`]) and the launcher takes the file only while it is its own, as dev
/// builds between releases share a version [design: #2830 review: the version alone let a
/// launcher show an older build's rows].
pub fn layout_stamp() -> String {
    stamp_of(SECTIONS)
}

/// The Android layout has its own identity, including its Mobile placements.
pub fn mobile_layout_stamp() -> String {
    stamp(&MOBILE_TAB_ORDER, MOBILE_SECTIONS.iter().chain(SECTIONS).chain(ANDROID_SECTIONS))
}

/// [`layout_stamp`] with `sections` for [`SECTIONS`].
pub(crate) fn stamp_of(sections: &[Section]) -> String {
    stamp(&TAB_ORDER, sections.iter())
}

fn stamp<'a>(tabs: &[&str], sections: impl Iterator<Item = &'a Section>) -> String {
    // FNV-1a, 64 bits: fixed by its definition, unlike std's hasher, so every build and
    // platform agrees; the separators keep `["ab"]` and `["a", "b"]` apart.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut put = |s: &str, end: u8| {
        for b in s.bytes().chain([end]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for t in tabs {
        put(t, 0x1f);
    }
    for s in sections {
        let p = s.placement;
        put(p.tab, 0x1f);
        put(p.subgroup.unwrap_or(""), 0x1f);
        put(p.heading.unwrap_or(""), 0x1f);
        for k in s.keys {
            put(k, 0x1f);
        }
        put("", 0x1e);
    }
    for (row, parent, why) in NEEDS {
        put(&format!("{row}\u{1f}{parent}\u{1f}{why}"), 0x1e);
    }
    for (row, parent, choices) in SHOWN_WITH {
        put(&format!("{row}\u{1f}{parent}\u{1f}{}", choices.join("\u{1f}")), 0x1e);
    }
    for (row, parent, choices, why) in NEEDS_CHOICE {
        put(&format!("{row}\u{1f}{parent}\u{1f}{}\u{1f}{why}", choices.join("\u{1f}")), 0x1e);
    }
    for k in CONTROLLER_KEYS {
        put(k, 0x1f);
    }
    format!("{h:016x}")
}

/// The table's faults: a key named twice, a tab not in [`TAB_ORDER`], a group outside the
/// Tweaks tab, a category without a heading on a tab with categories, a key in NVF Features
/// the owner did not name.
pub fn check(sections: &[Section]) -> Result<(), String> {
    let mut seen: Vec<&str> = Vec::new();
    for s in sections {
        if !TAB_ORDER.contains(&s.placement.tab) {
            return Err(format!("{}: not one of the tabs", s.placement.tab));
        }
        if s.placement.subgroup.is_some() && s.placement.tab != TWEAKS_TAB {
            return Err(format!("{}: a group is for the Tweaks tab only", s.placement.path()));
        }
        if s.keys.is_empty() {
            return Err(format!("{}: an empty category", s.placement.path()));
        }
        for k in s.keys {
            if seen.contains(k) {
                return Err(format!("{k}: placed twice"));
            }
            if s.placement.tab == NVF_FEATURES_TAB && !NVF_FEATURES_KEYS.contains(k) {
                return Err(format!("{k}: NVF Features holds only what the owner named there"));
            }
            if k.starts_with(CONTROL_PREFIX) && s.placement.tab != CONTROLS_TAB {
                return Err(format!("{k}: a Controls row outside the Controls tab"));
            }
            seen.push(k);
        }
    }
    for tab in TAB_ORDER {
        let of_tab: Vec<&Section> = sections.iter().filter(|s| s.placement.tab == tab).collect();
        if of_tab.len() > 1 && of_tab.iter().any(|s| s.placement.heading.is_none()) {
            return Err(format!("{tab}: every category of a tab with several needs a heading"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_switch_reads_as_the_ini_may_hold_it() {
        for v in ["1", "true", "On", " YES "] {
            assert_eq!(super::parse_switch(v), Some(true), "{v:?}");
        }
        for v in ["0", "False", " off", "no"] {
            assert_eq!(super::parse_switch(v), Some(false), "{v:?}");
        }
        for v in ["", "2", "Quality", "onn"] {
            assert_eq!(super::parse_switch(v), None, "{v:?}");
        }
    }
}
