//! What `nvse_jip9` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use fnv_sim::FormId;
use crate::game::RunCtx;

/// What this batch keeps for the session; none of it is saved [hypothesis: the pages
/// say nothing of saves; the immortal mode and the disabled types are a mod's to set
/// again on load, as JIP's other session switches].
#[derive(Debug)]
pub struct Jip9State {
    /// ToggleHUDCursor: the cursor works the HUD; off when any menu opens [documented].
    pub hud_cursor: bool,
    /// ToggleMouseMovement: bit 0 horizontal, bit 1 vertical [documented: 0-3].
    pub mouse_axes: u8,
    /// ToggleVanityWheel: the wheel moves the third-person camera.
    pub vanity_wheel: bool,
    /// ToggleCameraCollision: the third-person camera stops in front of walls.
    pub camera_collision: bool,
    /// SetCursorPos for the engine: (x, y, in XML coordinates).
    pub cursor_warp: Option<(f64, f64, bool)>,
    /// A pending XML warp belongs to StartMenu's scaled frame. The held page's
    /// temporary context ends before the engine consumes it (mcm-page-key-events.md).
    pub cursor_warp_start_menu: bool,
    /// Engine-owned acknowledgement receipt; transient and cleared when this game is replaced.
    pub cursor_warp_receipt: Option<u64>,
    /// Game-level issuer of the last explicit request, for engine diagnostics.
    pub cursor_warp_origin: RunCtx,
    /// Cursor ownership generation, advanced when a menu or HUD cursor lifetime ends.
    pub cursor_warp_generation: u64,
    /// Generation that accepted the queued request, before any later owner transition.
    pub cursor_warp_requested_generation: u64,
    /// The cursor in the window's pixels from its top left, as the engine last told it.
    pub cursor_px: Option<(f64, f64)>,
    /// The window's size in pixels, as the engine last told it; `None` until it does
    /// (a headless run: the INI's display size, [`window`]).
    pub window: Option<(f64, f64)>,
    /// The game volumes 0-100 in GetGameVolume's order, as the engine last told them
    /// (SetGameVolume's change at once).
    pub volumes: [f32; 6],
    /// SetGameVolume's changes for the engine.
    pub volume_sets: Vec<(usize, f32)>,
    /// SetFontFile's files, by font type (`Game::font_file`).
    pub fonts: BTreeMap<i64, String>,
    /// SetSystemColor's colours, by interface 1-5.
    pub colours: BTreeMap<u8, [u8; 3]>,
    /// SetSystemColor's changes for the engine.
    pub colour_sets: Vec<(u8, [u8; 3])>,
    /// The actor whose health bar the HUD shows, as the engine last told it.
    pub enemy_target: Option<FormId>,
    /// ToggleImmortalMode's value as set, stored as a `u8` byte (`-1` wraps to `255`)
    /// [observed: jip9 immortal.5 reads 5 back; Fallout: New Vegas 1.4.0.525 + xNVSE
    /// 6.4.9 + JIP LN 57.30, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10
    /// official base masters, `w4d_18_immortal_mode_oob`
    /// (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679):
    /// `m0=0|neg(prev=0,cur=255)|m3(prev=255,cur=3,hp=200.0->190.0)|m99(prev=3,cur=99)|rest(prev=99,cur=0)`;
    /// no DLL or source consulted]; 1 health not below 1, 2 no health or limb damage,
    /// others off.
    pub immortal: u8,
    /// SetInteractionDisabledType's form type codes.
    pub disabled_types: BTreeSet<i32>,
}

impl Game<'_> {
    /// The player's immortal mode (ToggleImmortalMode): 0 off, 1 Health not below 1,
    /// 2 no Health or limb damage.
    pub fn immortal_mode(&self) -> u8 {
        // Another byte value is kept and read back and holds nothing [observed: jip9
        // immortal.5; w4d_18_immortal_mode_oob: mode 3 lets DamageAV Health 10 drop
        // HP 200.0->190.0].
        match self.other.jip9.immortal {
            m @ (1 | 2) => m,
            _ => 0,
        }
    }
}

impl Default for Jip9State {
    fn default() -> Self {
        Jip9State {
            hud_cursor: false,
            mouse_axes: 3,
            vanity_wheel: true,
            camera_collision: true,
            cursor_warp: None,
            cursor_warp_start_menu: false,
            cursor_warp_receipt: None,
            cursor_warp_origin: RunCtx::default(),
            cursor_warp_generation: 0,
            cursor_warp_requested_generation: 0,
            cursor_px: None,
            window: None,
            volumes: DEFAULT_VOLUMES,
            volume_sets: Vec::new(),
            fonts: BTreeMap::new(),
            colours: BTreeMap::new(),
            colour_sets: Vec::new(),
            enemy_target: None,
            immortal: 0,
            disabled_types: BTreeSet::new(),
        }
    }
}

impl Jip9State {
    /// Retire cursor intent across an owner transition; no native success is implied.
    pub fn invalidate_cursor_warp(&mut self) {
        self.cursor_warp_receipt = None;
        self.cursor_warp_generation = self.cursor_warp_generation.wrapping_add(1);
    }
}

/// The volumes a new player starts with, 0-100, in GetGameVolume's order (master,
/// footsteps, voice, effects, music, radio) [observed: the original's GetGameVolume on an
/// install left at its defaults, 60 50 60 100 50 for music, footsteps, voice, effects and
/// radio (engine `audio_out::DEFAULT_VOLUMES`); master 100]. SetGameVolume with a
/// negative or omitted level goes back to these [observed: `b3_jip9_02_game_volume_neg_and_default`
/// (`wave4b_extenders.json`) and `w4c_a04_set_game_volume_gt100` (`wave4c_extenders.json`),
/// see docs/spec-notes/jip-ui-9.md §2].
pub const DEFAULT_VOLUMES: [f32; 6] = [100.0, 50.0, 60.0, 100.0, 60.0, 50.0];

/// The form type code of a base form's record type, for SetInteractionDisabledType: the
/// numbering GetIsUsedItemType and RemoveAllTypedItems take, with NPC_ 42 [observed:
/// `jip_46_interaction_disabled_type_npc` (`wave4a_extenders.json`), see
/// docs/spec-notes/jip-ui-9.md §3] and CREA 43 [hypothesis: the same numbering continued,
/// as `functions::furniture` has it].
pub fn type_code(sig: &[u8; 4]) -> Option<i32> {
    match sig {
        b"NPC_" => Some(42),
        b"CREA" => Some(43),
        _ => crate::functions::furniture::used_type_code(sig),
    }
}

impl Game<'_> {
    /// The player may not activate `target` by hand, nor see its rollover text: its
    /// form type is one SetInteractionDisabledType disabled, or SetInteractionDisabled
    /// disabled the reference [documented: both pages; scripted Activate still works].
    pub fn player_interaction_disabled(&self, target: FormId) -> bool {
        if self.gaps.interaction_disabled.contains(&target) {
            return true;
        }
        let types = &self.other.jip9.disabled_types;
        !types.is_empty() && crate::functions::base_of(self, target).and_then(|b| self.data.sig(b)).and_then(|s| type_code(&s)).is_some_and(|c| types.contains(&c))
    }

    /// A menu opened: the HUD cursor goes off [documented: ToggleHUDCursor, "switched off
    /// upon opening any game menu"].
    pub fn hud_cursor_menu_opened(&mut self) {
        self.other.jip9.invalidate_cursor_warp();
        self.other.jip9.hud_cursor = false;
    }
}
