//! Unified sound decision point, lock-free live sound registry, and `AudioDecideSet`
//! for Code Mods 0.3.1 (`audio-live` / `audio.control`).
//!
//! Architectural invariants:
//! - DSP remains 100% in Rust on the audio thread (`sfx::Pan` / `SoundControls`, `reverb::Reverb`,
//!   `audio_out::MixBus`). Decoders never call Wasm and never block on main-thread locks.
//! - With `--no-codemods` or no audio mods loaded, [`decide`] produces bit-for-bit identical
//!   vanilla [`RoomSend`] and [`SoundControls`] values with zero extra allocations.
//! - [`AudioDecideSet`] runs in `PostUpdate`, strictly after `sfx::late_start` and
//!   `occlusion::occlude` and strictly before `audio_out::AudioOutSystems`, preserving
//!   `#6029`'s first-sample guarantee for both vanilla occlusion and mod decisions.

use crate::audio_out::SoundCategory;
use crate::music::LayeredMusic;
use crate::radio::RadioSound;
use crate::player::Player;
use crate::reverb::{Preset, RoomReverb, RoomSend};
use crate::sfx::{
    is_interface, Pan, Panned, PcmSound, SoundControls, MAX_EASE_MS, MAX_GAIN_DB,
    MAX_LOWPASS_HZ, MIN_GAIN_DB, MIN_LOWPASS_HZ,
};
use crate::Location;
use bevy::audio::{AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource};
use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_combat::fx::Sound;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Maximum active sounds returned by `audio-live.active-sounds()`.
pub const MAX_ACTIVE_SOUNDS_SNAPSHOT: usize = 1024;
/// Minimum/maximum scale for declarative `send_scale` and `muffle_scale`.
pub const MIN_RULE_SCALE: f32 = 0.0;
pub const MAX_RULE_SCALE: f32 = 2.0;

/// Monotonic session-unique sound identifier (never reused in a session).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundId(pub u64);

static NEXT_SOUND_ID: AtomicU64 = AtomicU64::new(1);

/// Allocate the next monotonic session-unique [`SoundId`].
pub fn next_sound_id() -> SoundId {
    SoundId(NEXT_SOUND_ID.fetch_add(1, Ordering::Relaxed))
}

/// Component attached to every tracked sound entity so `AudioDecideSet` can correlate
/// despawns, occlusion updates, and sample-0 reverb updates.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundEntityId(pub SoundId);

/// System set in `PostUpdate` scheduled strictly after `sfx::late_start` + `occlusion::occlude`
/// and strictly before `audio_out::AudioOutSystems`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioDecideSet;

/// Snapshot of a sound passed to [`decide`], `on-sounds-start`, and `active-sounds()`.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundInfo {
    pub id: SoundId,
    pub form: Option<FormId>,
    pub path: String,
    /// Open string category (`"shot"`, `"explosion"`, `"voice"`, `"footstep"`, `"impact"`,
    /// `"ambient"`, `"radio"`, `"music"`, `"ui"`, `"other"`).
    pub category: String,
    pub source: Option<FormId>,
    pub position: Option<[f32; 3]>,
    pub looping: bool,
    pub reverb_control: u8,
    pub min_distance: f32,
    pub max_distance: f32,
    pub distance_gain: f32,
}

/// Listener pose and acoustic space snapshot for `audio-live.listener()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerInfo {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub cell: Option<u32>,
    pub interior: bool,
}

impl Default for ListenerInfo {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            cell: None,
            interior: false,
        }
    }
}

/// Built-in or mod-returned decision for a sound at start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDecision {
    pub send: Option<f32>,
    pub preset: Option<Arc<Preset>>,
    pub no_reverb: bool,
    pub level_db: Option<f32>,
    pub lift: Option<f32>,
    pub muffle: Option<f32>,
    pub lowpass_hz: Option<f32>,
}

/// Declarative host-side rule evaluated natively in Rust inside [`decide`] (0 Wasm calls/sound).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CategoryAudioRule {
    pub send_scale: Option<f32>,
    pub muffle_scale: Option<f32>,
    pub level_db: Option<f32>,
    pub lowpass_hz: Option<f32>,
    pub no_reverb: Option<bool>,
}

/// Context passed into [`decide`].
pub struct DecideCtx<'a> {
    pub room_preset: Option<Arc<Preset>>,
    pub room_wet_scale: f32,
    pub reverb_enabled: bool,
    pub voice_reverb_enabled: bool,
    pub occlusion_muffle: f32,
    pub is_voice: bool,
    pub is_placed: bool,
    /// True for sounds that vanilla keeps out of reverb (UI, menu, Environment Ignored,
    /// background loops, music, radio, LoopSound).
    pub skip_reverb: bool,
    pub initial_decision: Option<&'a AudioDecision>,
    pub category_rules: Option<&'a BTreeMap<String, Vec<CategoryRuleEntry>>>,
}

/// One registered declarative rule entry with its mod owner & deterministic load ordinal.
#[derive(Clone, Debug, PartialEq)]
pub struct CategoryRuleEntry {
    pub owner: OwnerScope,
    pub load_ordinal: u32,
    pub rule: CategoryAudioRule,
}

/// Resolved output of [`decide`].
#[derive(Clone, Debug, PartialEq)]
pub struct SoundParams {
    pub reverb: Option<RoomSend>,
    pub level_db: f32,
    pub muffle: f32,
    pub lowpass_hz: Option<f32>,
    pub muffle_scales: Vec<f32>,
    pub muffle_locked_by_start: bool,
    pub built_in: AudioDecision,
}

/// Classify a sound into the Code Mods 0.3.1 open string category taxonomy.
pub fn classify_sound_category(
    edid: Option<&str>,
    path: &str,
    base: SoundCategory,
) -> &'static str {
    match base {
        SoundCategory::Voice => return "voice",
        SoundCategory::Radio => return "radio",
        SoundCategory::Music => return "music",
        SoundCategory::Footstep => return "footstep",
        SoundCategory::Effects => {}
    }
    if is_interface(edid) {
        return "ui";
    }
    let e = edid.unwrap_or("");
    let e_up = e.to_ascii_uppercase();
    let p_lo = path.to_ascii_lowercase();
    if e_up.starts_with("WPN")
        || e_up.contains("SHOT")
        || e_up.contains("FIRE")
        || p_lo.contains("\\wpn\\")
        || p_lo.contains("/wpn/")
    {
        return "shot";
    }
    if e_up.starts_with("EXP")
        || e_up.contains("EXPLOS")
        || e_up.contains("GRENADE")
        || e_up.contains("MINE")
        || p_lo.contains("explosion")
    {
        return "explosion";
    }
    if e_up.starts_with("PHY")
        || e_up.starts_with("IMP")
        || e_up.contains("IMPACT")
        || e_up.contains("BULLET")
        || p_lo.contains("\\phy\\")
        || p_lo.contains("\\imp\\")
    {
        return "impact";
    }
    if e_up.starts_with("AMB")
        || e_up.starts_with("EMT")
        || e_up.starts_with("OBJ")
        || p_lo.contains("\\amb\\")
        || p_lo.contains("\\emt\\")
    {
        return "ambient";
    }
    if e_up.starts_with("FST") || p_lo.contains("\\fst\\") {
        return "footstep";
    }
    "other"
}

/// Build a [`SoundInfo`] for a standard SOUN record.
#[allow(clippy::too_many_arguments)]
pub fn sound_info_for_soun(
    id: SoundId,
    form: FormId,
    s: &Sound,
    path: &str,
    base_category: SoundCategory,
    position: Option<[f32; 3]>,
    looping: bool,
    distance_gain: f32,
) -> SoundInfo {
    SoundInfo {
        id,
        form: Some(form),
        path: path.to_string(),
        category: classify_sound_category(s.edid.as_deref(), path, base_category).to_string(),
        source: None,
        position,
        looping,
        reverb_control: s.reverb_attenuation_percent.clamp(0.0, 100.0).round() as u8,
        min_distance: s.min_distance,
        max_distance: s.max_distance,
        distance_gain,
    }
}

/// Unified sound decision point (`Phase 3.1A`).
///
/// Computes vanilla built-in reverb/muffle/level identically to `reverb::for_sound` /
/// `reverb::for_voice` + `scale_room_send`, then layers declarative category rules and
/// any `initial_decision` cleanly. When no category rules and no `initial_decision` are
/// present, output is bit-for-bit identical to vanilla.
pub fn decide(info: &SoundInfo, ctx: &DecideCtx<'_>) -> SoundParams {
    // 1. Exact vanilla built-in RoomSend computation.
    let base_reverb = if ctx.skip_reverb || !ctx.reverb_enabled {
        None
    } else if ctx.is_voice {
        crate::reverb::scale_room_send(
            crate::reverb::for_voice(
                ctx.room_preset.as_ref(),
                ctx.reverb_enabled,
                ctx.voice_reverb_enabled,
                ctx.is_placed,
            ),
            ctx.room_wet_scale,
        )
    } else {
        let send = crate::reverb::send_of(f32::from(info.reverb_control));
        let raw = ctx
            .room_preset
            .as_ref()
            .filter(|_| send > 0.0)
            .map(|preset| RoomSend {
                preset: Arc::clone(preset),
                send,
                cut_at_end: false,
            });
        crate::reverb::scale_room_send(raw, ctx.room_wet_scale)
    };

    let base_muffle = if ctx.occlusion_muffle.is_finite() {
        ctx.occlusion_muffle.clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Fast path: bit-for-bit vanilla identity when no declarative rules and no initial decision.
    let has_rules = ctx.category_rules.is_some_and(|map| {
        map.get("*").is_some_and(|v| !v.is_empty())
            || map.get(&info.category).is_some_and(|v| !v.is_empty())
    });
    if !has_rules && ctx.initial_decision.is_none() {
        let built_in = AudioDecision {
            send: base_reverb.as_ref().map(|r| r.send),
            preset: base_reverb.as_ref().map(|r| Arc::clone(&r.preset)),
            no_reverb: base_reverb.is_none(),
            level_db: Some(0.0),
            lift: None,
            muffle: Some(base_muffle),
            lowpass_hz: None,
        };
        return SoundParams {
            reverb: base_reverb,
            level_db: 0.0,
            muffle: base_muffle,
            lowpass_hz: None,
            muffle_scales: Vec::new(),
            muffle_locked_by_start: false,
            built_in,
        };
    }

    let mut reverb = base_reverb;
    let mut level_db = 0.0f32;
    let mut lowpass_hz: Option<f32> = None;
    let mut muffle_scales = Vec::new();
    let mut muffle_locked_by_start = false;

    // 2. Apply declarative host-side category rules natively in Rust (wildcard "*" then exact).
    if let Some(rules_map) = ctx.category_rules {
        for key in ["*", info.category.as_str()] {
            if let Some(entries) = rules_map.get(key) {
                for entry in entries {
                    let r = &entry.rule;
                    if r.no_reverb == Some(true) {
                        reverb = None;
                    } else if let Some(scale) = r.send_scale {
                        if scale.is_finite() {
                            let s = scale.clamp(MIN_RULE_SCALE, MAX_RULE_SCALE);
                            if s <= 0.0 {
                                reverb = None;
                            } else if let Some(ref mut rv) = reverb {
                                rv.send = (rv.send * s).clamp(0.0, 2.0);
                            }
                        }
                    }
                    if let Some(ms) = r.muffle_scale {
                        if ms.is_finite() {
                            let s = ms.clamp(MIN_RULE_SCALE, MAX_RULE_SCALE);
                            muffle_scales.push(s);
                        }
                    }
                    if let Some(db) = r.level_db {
                        if db.is_finite() {
                            level_db = (level_db + db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
                        }
                    }
                    if let Some(hz) = r.lowpass_hz {
                        if hz.is_finite() {
                            let clamped = hz.clamp(MIN_LOWPASS_HZ, MAX_LOWPASS_HZ);
                            lowpass_hz = Some(match lowpass_hz {
                                Some(prev) => prev.min(clamped),
                                None => clamped,
                            });
                        }
                    }
                }
            }
        }
    }

    let mut muffle = scale_occlusion(base_muffle, &muffle_scales);

    // 3. Apply explicit initial_decision (e.g. from audio-3d play-sound-ex).
    if let Some(dec) = ctx.initial_decision {
        if dec.muffle.is_some_and(f32::is_finite) {
            muffle_locked_by_start = true;
        }
        apply_decision_to_params(
            dec,
            ctx.room_preset.as_ref(),
            ctx.is_voice,
            &mut reverb,
            &mut level_db,
            &mut muffle,
            &mut lowpass_hz,
        );
    }

    // Store the post-rule effective AudioDecision as the start baseline so `on-sounds-start`
    // sees and preserves declarative CategoryAudioRule effects when returning `built_in`.
    let built_in = AudioDecision {
        send: reverb.as_ref().map(|r| r.send),
        preset: reverb.as_ref().map(|r| Arc::clone(&r.preset)),
        no_reverb: reverb.is_none(),
        level_db: Some(level_db),
        lift: None,
        muffle: Some(muffle),
        lowpass_hz,
    };

    SoundParams {
        reverb,
        level_db,
        muffle,
        lowpass_hz,
        muffle_scales,
        muffle_locked_by_start,
        built_in,
    }
}

fn scale_occlusion(share: f32, scales: &[f32]) -> f32 {
    scales.iter().fold(share, |value, scale| (value * scale).clamp(0.0, 1.0))
}

/// Apply an [`AudioDecision`] onto resolved sound parameters with strict host clamping.
pub fn apply_decision_to_params(
    dec: &AudioDecision,
    fallback_room: Option<&Arc<Preset>>,
    cut_at_end: bool,
    reverb: &mut Option<RoomSend>,
    level_db: &mut f32,
    muffle: &mut f32,
    lowpass_hz: &mut Option<f32>,
) {
    if dec.no_reverb {
        *reverb = None;
    } else {
        if let Some(ref custom_preset) = dec.preset {
            let safe = Arc::new(custom_preset.clamped());
            let send = dec
                .send
                .filter(|s| s.is_finite())
                .map(|s| s.clamp(0.0, 1.0))
                .or_else(|| reverb.as_ref().map(|r| r.send))
                .unwrap_or(1.0);
            if send > 0.0 {
                *reverb = Some(RoomSend {
                    preset: safe,
                    send,
                    cut_at_end,
                });
            } else {
                *reverb = None;
            }
        } else if let Some(send) = dec.send {
            if send.is_finite() {
                let s = send.clamp(0.0, 1.0);
                if s <= 0.0 {
                    *reverb = None;
                } else if let Some(ref mut rv) = reverb {
                    rv.send = s;
                } else if let Some(room) = fallback_room {
                    *reverb = Some(RoomSend {
                        preset: Arc::clone(room),
                        send: s,
                        cut_at_end,
                    });
                }
            }
        }
    }
    if let Some(db) = dec.level_db {
        if db.is_finite() {
            *level_db = db.clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        }
    }
    if let Some(lift) = dec.lift {
        if lift.is_finite() {
            *level_db = (*level_db + lift).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        }
    }
    if let Some(m) = dec.muffle {
        if m.is_finite() {
            *muffle = m.clamp(0.0, 1.0);
        }
    }
    if let Some(hz) = dec.lowpass_hz {
        if hz.is_finite() {
            *lowpass_hz = Some(hz.clamp(MIN_LOWPASS_HZ, MAX_LOWPASS_HZ));
        }
    }
}

/// Which control channel on a live sound a mod owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ControlSlot {
    Muffle,
    Send,
    Gain,
    Lowpass,
}

impl ControlSlot {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Muffle => "muffle",
            Self::Send => "send",
            Self::Gain => "gain",
            Self::Lowpass => "lowpass",
        }
    }
}

#[derive(Clone, Debug)]
struct ControlOverride {
    owner: OwnerScope,
    load_ordinal: u32,
    value: f32,
    ease_ms: u32,
}

/// One live tracked sound registered with [`AudioPipeline`].
#[derive(Clone, Debug)]
pub struct TrackedSound {
    pub entity: Entity,
    pub info: SoundInfo,
    pub controls: SoundControls,
    pub built_in: AudioDecision,
    pub base_muffle: f32,
    pub base_gain_db: f32,
    pub base_lowpass_hz: Option<f32>,
    pub muffle_scales: Vec<f32>,
    pub muffle_locked_by_start: bool,
    pub is_voice: bool,
    /// Per-control mod overrides stacked by `load_ordinal` (highest wins).
    overrides: BTreeMap<ControlSlot, Vec<ControlOverride>>,
}

impl TrackedSound {
    /// Whether any mod currently holds an active `Muffle` override on this sound.
    pub fn has_mod_muffle_override(&self) -> bool {
        self.overrides
            .get(&ControlSlot::Muffle)
            .is_some_and(|v| !v.is_empty())
    }

    fn winning(&self, slot: ControlSlot) -> Option<&ControlOverride> {
        self.overrides
            .get(&slot)
            .and_then(|v| v.iter().max_by_key(|o| (o.load_ordinal, &o.owner)))
    }

    /// Commit effective values (mod override if present, else built-in/base) atomically to [`SoundControls`].
    pub fn commit_controls(&self) {
        if let Some(ov) = self.winning(ControlSlot::Muffle) {
            self.controls.set_muffle_eased(ov.value, ov.ease_ms);
        } else {
            self.controls.set_muffle(self.base_muffle);
        }
        if let Some(ov) = self.winning(ControlSlot::Send) {
            self.controls.set_send(Some(ov.value), ov.ease_ms);
        } else {
            self.controls.set_send(None, 0);
        }
        if let Some(ov) = self.winning(ControlSlot::Gain) {
            self.controls.set_gain_db(ov.value, ov.ease_ms);
        } else {
            self.controls.set_gain_db(self.base_gain_db, 0);
        }
        if let Some(ov) = self.winning(ControlSlot::Lowpass) {
            self.controls.set_lowpass_hz(Some(ov.value), ov.ease_ms);
        } else {
            self.controls.set_lowpass_hz(self.base_lowpass_hz, 0);
        }
    }
}

/// Live audio pipeline state shared across `sfx`, `voice`, `ambient`, `radio`, `occlusion`,
/// `codemod_p2a`, and `AudioDecideSet`.
#[derive(Resource, Default)]
pub struct AudioPipeline {
    /// Whether any `audio.control` Code Mod is currently active. When false, 2D sounds keep
    /// zero-overhead vanilla paths and `AudioDecideSet` skips Wasm dispatch entirely.
    pub audio_mods_active: bool,
    /// Active sounds indexed by monotonic session-unique [`SoundId`].
    pub active: BTreeMap<SoundId, TrackedSound>,
    /// Reverse lookup from ECS entity to [`SoundId`].
    pub entity_to_id: BTreeMap<Entity, SoundId>,
    /// Sounds started since the last `AudioDecideSet` pass.
    pub started_this_frame: Vec<SoundId>,
    /// Sounds stopped/despawned since the last `AudioDecideSet` pass.
    pub stopped_this_frame: Vec<SoundId>,
    /// Declarative host-side category rules keyed by category (`"*"` or specific category).
    pub category_rules: BTreeMap<String, Vec<CategoryRuleEntry>>,
    /// Latest listener snapshot refreshed each frame before `AudioDecideSet`.
    pub listener: ListenerInfo,
    /// One-time conflict log deduplication: `(winner_mod, loser_mod, slot)`.
    conflict_logged: BTreeSet<(String, String, ControlSlot)>,
    /// One-time clamp warning deduplication per mod.
    clamp_warned: BTreeSet<String>,
}

impl AudioPipeline {
    /// Register a newly spawned sound entity with the pipeline.
    #[allow(clippy::too_many_arguments)]
    pub fn register_started(
        &mut self,
        entity: Entity,
        info: SoundInfo,
        controls: SoundControls,
        params: &SoundParams,
        is_voice: bool,
    ) -> SoundId {
        let id = info.id;
        // Apply any non-default initial params from declarative rules or initial_decision.
        if params.level_db != 0.0 {
            controls.set_gain_db(params.level_db, 0);
        }
        if params.muffle > 0.0 {
            controls.set_muffle_eased(params.muffle, 0);
        }
        if let Some(hz) = params.lowpass_hz {
            controls.set_lowpass_hz(Some(hz), 0);
        }
        let tracked = TrackedSound {
            entity,
            info,
            controls,
            built_in: params.built_in.clone(),
            base_muffle: params.muffle,
            base_gain_db: params.level_db,
            base_lowpass_hz: params.lowpass_hz,
            muffle_scales: params.muffle_scales.clone(),
            muffle_locked_by_start: params.muffle_locked_by_start,
            is_voice,
            overrides: BTreeMap::new(),
        };
        self.active.insert(id, tracked);
        self.entity_to_id.insert(entity, id);
        if self.audio_mods_active {
            self.started_this_frame.push(id);
        }
        id
    }

    /// Update vanilla occlusion base muffle for a sound entity without clobbering
    /// active `audio-live` mod muffle overrides or start-time explicit muffle decisions,
    /// while honoring composed declarative `muffle_scale` rules.
    pub fn update_occlusion_muffle(&mut self, entity: Entity, pan: &Pan, share: f32) {
        let safe_share = if share.is_finite() {
            share.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some(&id) = self.entity_to_id.get(&entity) {
            if let Some(tracked) = self.active.get_mut(&id) {
                if !tracked.muffle_locked_by_start {
                    let scaled = scale_occlusion(safe_share, &tracked.muffle_scales);
                    tracked.built_in.muffle = Some(scaled);
                    tracked.base_muffle = scaled;
                    if !tracked.has_mod_muffle_override() {
                        pan.set_muffle(scaled);
                    }
                }
                return;
            }
        }
        pan.set_muffle(safe_share);
    }

    /// Keep tracked live spatial coordinates fresh when an emitter ref or `update-sound` moves.
    pub fn update_sound_position(&mut self, id: SoundId, pos: [f32; 3]) {
        if let Some(tracked) = self.active.get_mut(&id) {
            tracked.info.position = Some(pos);
        }
    }

    /// Read-only view of declarative host-side category rules.
    pub fn category_rules(&self) -> &BTreeMap<String, Vec<CategoryRuleEntry>> {
        &self.category_rules
    }

    /// Set a declarative host-side category rule for `owner` (`load_ordinal` orders chains).
    pub fn set_category_rule(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        category: &str,
        rule: CategoryAudioRule,
    ) {
        let key = category.to_ascii_lowercase();
        let list = self.category_rules.entry(key).or_default();
        list.retain(|e| &e.owner != owner);
        list.push(CategoryRuleEntry {
            owner: owner.clone(),
            load_ordinal,
            rule,
        });
        list.sort_by(|a, b| a.load_ordinal.cmp(&b.load_ordinal).then(a.owner.cmp(&b.owner)));
    }

    /// Clear a declarative category rule owned by `owner`. Returns true if removed.
    pub fn clear_category_rule(&mut self, owner: &OwnerScope, category: &str) -> bool {
        let key = category.to_ascii_lowercase();
        let Some(list) = self.category_rules.get_mut(&key) else {
            return false;
        };
        let before = list.len();
        list.retain(|e| &e.owner != owner);
        let removed = list.len() < before;
        if list.is_empty() {
            self.category_rules.remove(&key);
        }
        removed
    }

    fn clamp_with_warn(&mut self, mod_id: &str, label: &str, value: f32, min: f32, max: f32, fallback: f32) -> f32 {
        if !value.is_finite() {
            if self.clamp_warned.insert(mod_id.to_string()) {
                warn!("codemod[{mod_id}]: audio-live {label} was non-finite ({value}); clamped safely (further clamp warnings suppressed)");
            }
            return fallback;
        }
        let clamped = value.clamp(min, max);
        if (clamped - value).abs() > 1e-6 && self.clamp_warned.insert(mod_id.to_string()) {
            warn!("codemod[{mod_id}]: audio-live {label} ({value}) clamped to {min}..={max} (further clamp warnings suppressed)");
        }
        clamped
    }

    fn clamp_ease_ms(&mut self, mod_id: &str, ease_ms: u32) -> u32 {
        if ease_ms > MAX_EASE_MS {
            if self.clamp_warned.insert(mod_id.to_string()) {
                warn!("codemod[{mod_id}]: audio-live ease_ms ({ease_ms}) clamped to 0..={MAX_EASE_MS} (further clamp warnings suppressed)");
            }
            MAX_EASE_MS
        } else {
            ease_ms
        }
    }

    /// Apply a live per-control override from `owner` on `id` with ownership/conflict tracking.
    /// Returns `true` if `id` exists and was updated.
    pub fn set_live_control(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        id: SoundId,
        slot: ControlSlot,
        raw_value: f32,
        raw_ease_ms: u32,
    ) -> bool {
        let mod_id = owner.mod_id.as_ref();
        let value = match slot {
            ControlSlot::Muffle => self.clamp_with_warn(mod_id, "muffle", raw_value, 0.0, 1.0, 0.0),
            ControlSlot::Send => self.clamp_with_warn(mod_id, "send", raw_value, 0.0, 1.0, 0.0),
            ControlSlot::Gain => {
                self.clamp_with_warn(mod_id, "gain_db", raw_value, MIN_GAIN_DB, MAX_GAIN_DB, 0.0)
            }
            ControlSlot::Lowpass => self.clamp_with_warn(
                mod_id,
                "lowpass_hz",
                raw_value,
                MIN_LOWPASS_HZ,
                MAX_LOWPASS_HZ,
                MAX_LOWPASS_HZ,
            ),
        };
        let ease_ms = self.clamp_ease_ms(mod_id, raw_ease_ms);
        let Some(tracked) = self.active.get_mut(&id) else {
            return false;
        };
        let list = tracked.overrides.entry(slot).or_default();
        let prev_winner = list
            .iter()
            .max_by_key(|o| (o.load_ordinal, &o.owner))
            .map(|o| (o.owner.mod_id.to_string(), o.load_ordinal));
        list.retain(|o| &o.owner != owner);
        list.push(ControlOverride {
            owner: owner.clone(),
            load_ordinal,
            value,
            ease_ms,
        });
        let new_winner = list
            .iter()
            .max_by_key(|o| (o.load_ordinal, &o.owner))
            .map(|o| (o.owner.mod_id.to_string(), o.load_ordinal));
        if let (Some((prev_mod, _)), Some((win_mod, _))) = (prev_winner, new_winner) {
            if prev_mod != win_mod {
                let key = (win_mod.clone(), prev_mod.clone(), slot);
                if self.conflict_logged.insert(key) {
                    warn!(
                        "codemod[{win_mod}]: audio-live {} control override won over codemod[{prev_mod}] (later load order wins)",
                        slot.name()
                    );
                }
            }
        }
        tracked.commit_controls();
        true
    }

    /// Clear all live overrides owned by `owner` on sound `id`, restoring any previous owner or built-in.
    pub fn clear_live_controls(&mut self, owner: &OwnerScope, id: SoundId) -> bool {
        let Some(tracked) = self.active.get_mut(&id) else {
            return false;
        };
        let mut changed = false;
        for list in tracked.overrides.values_mut() {
            let before = list.len();
            list.retain(|o| &o.owner != owner);
            changed |= list.len() < before;
        }
        tracked.overrides.retain(|_, v| !v.is_empty());
        if changed {
            tracked.commit_controls();
        }
        changed
    }

    /// Release the category rules and live overrides belonging to the retiring scopes.
    pub fn retire_owners(&mut self, retiring: impl Fn(&OwnerScope) -> bool) {
        for list in self.category_rules.values_mut() {
            list.retain(|e| !retiring(&e.owner));
        }
        self.category_rules.retain(|_, v| !v.is_empty());
        for tracked in self.active.values_mut() {
            let mut changed = false;
            for list in tracked.overrides.values_mut() {
                let before = list.len();
                list.retain(|o| !retiring(&o.owner));
                changed |= list.len() < before;
            }
            tracked.overrides.retain(|_, v| !v.is_empty());
            if changed {
                tracked.commit_controls();
            }
        }
    }

    /// Return up to [`MAX_ACTIVE_SOUNDS_SNAPSHOT`] active sounds ordered by [`SoundId`].
    pub fn snapshot_active_sounds(&self) -> Vec<SoundInfo> {
        self.active
            .values()
            .take(MAX_ACTIVE_SOUNDS_SNAPSHOT)
            .map(|t| t.info.clone())
            .collect()
    }

    /// Mark an entity as finished/despawned and queue its [`SoundId`] into `stopped_this_frame`.
    pub fn mark_stopped(&mut self, id: SoundId) {
        if let Some(tracked) = self.active.remove(&id) {
            self.entity_to_id.remove(&tracked.entity);
            if self.audio_mods_active {
                self.stopped_this_frame.push(id);
            }
        }
    }
}

/// Update `AudioPipeline::listener` and reap any despawned or finished tracked sound entities.
/// Runs inside [`AudioDecideSet`], strictly after `sfx::late_start` + `occlusion::occlude` and
/// strictly before `audio_out::AudioOutSystems`.
#[allow(clippy::too_many_arguments)]
pub fn maintain_audio_pipeline(
    mut pipeline: ResMut<AudioPipeline>,
    player: Option<Res<Player>>,
    location: Option<Res<Location>>,
    sinks: Query<Option<&AudioSink>>,
    entities: &bevy::ecs::entity::Entities,
) {
    if let Some(p) = player.as_deref() {
        let heading = p.heading;
        let pitch = p.pitch;
        let cp = pitch.cos();
        // Game space: +Y north (heading 0), +X east (heading pi/2), +Z up.
        let forward = [heading.sin() * cp, heading.cos() * cp, pitch.sin()];
        let up = [-heading.sin() * pitch.sin(), -heading.cos() * pitch.sin(), cp];
        pipeline.listener = ListenerInfo {
            position: p.eye(),
            forward,
            up,
            cell: location.as_deref().and_then(|l| l.interior),
            interior: location.as_deref().is_some_and(|l| l.interior.is_some()),
        };
    }

    // Reap despawned or finished sounds into `stopped_this_frame`.
    let dead: Vec<SoundId> = pipeline
        .active
        .iter()
        .filter_map(|(&id, t)| {
            if !entities.contains(t.entity) {
                return Some(id);
            }
            if let Ok(Some(sink)) = sinks.get(t.entity) {
                if sink.empty() {
                    return Some(id);
                }
            }
            None
        })
        .collect();
    for id in dead {
        pipeline.mark_stopped(id);
    }

    // Keep active sound snapshots fresh for any newly started sounds whose occlusion just ran.
    if !pipeline.audio_mods_active {
        pipeline.started_this_frame.clear();
        pipeline.stopped_this_frame.clear();
    }
}

/// Apply a final `on-sounds-start` [`AudioDecision`] onto a newly spawned sound entity
/// BEFORE `AudioOutSystems::play_queued` creates its decoder, ensuring sample-0 fidelity for
/// custom reverb presets, `no_reverb`, muffle, gain, and low-pass.
#[allow(clippy::too_many_arguments)]
pub fn apply_start_decision_to_entity(
    pipeline: &mut AudioPipeline,
    id: SoundId,
    decision: &AudioDecision,
    room: Option<&RoomReverb>,
    pcm_players: &Query<&AudioPlayer<PcmSound>>,
    panned_pcm_players: &Query<&AudioPlayer<Panned<PcmSound>>>,
    panned_layered_players: &Query<&AudioPlayer<Panned<LayeredMusic>>>,
    panned_source_players: &Query<&AudioPlayer<Panned<AudioSource>>>,
    radio_players: &Query<&AudioPlayer<Panned<RadioSound>>>,
    radio_assets: &mut Assets<Panned<RadioSound>>,
    pcm_assets: &mut Assets<PcmSound>,
    panned_pcm_assets: &mut Assets<Panned<PcmSound>>,
    panned_layered_assets: &mut Assets<Panned<LayeredMusic>>,
    panned_source_assets: &mut Assets<Panned<AudioSource>>,
) {
    let Some(tracked) = pipeline.active.get_mut(&id) else {
        return;
    };
    if decision == &tracked.built_in {
        return;
    }
    let muffle_overridden =
        decision.muffle != tracked.built_in.muffle && decision.muffle.is_some_and(f32::is_finite);
    let reverb_changed = decision.no_reverb != tracked.built_in.no_reverb
        || decision.send != tracked.built_in.send
        || decision.preset != tracked.built_in.preset;
    let entity = tracked.entity;
    let fallback_room = room.and_then(|r| r.preset.as_ref());
    let mut reverb = tracked.built_in.preset.as_ref().and_then(|p| {
        tracked
            .built_in
            .send
            .filter(|&s| s > 0.0 && !tracked.built_in.no_reverb)
            .map(|send| RoomSend {
                preset: Arc::clone(p),
                send,
                cut_at_end: tracked.is_voice,
            })
    });
    let mut level_db = tracked.base_gain_db;
    let mut muffle = tracked.base_muffle;
    let mut lowpass_hz = tracked.base_lowpass_hz;

    // An echoed send may include a category boost above the guest authoring range.
    // Keep that resolved send when applying a preset-only edit.
    let mut edit = decision.clone();
    if edit.send == tracked.built_in.send {
        edit.send = None;
    }
    if edit.preset == tracked.built_in.preset {
        edit.preset = None;
    }
    apply_decision_to_params(
        &edit,
        fallback_room,
        tracked.is_voice,
        &mut reverb,
        &mut level_db,
        &mut muffle,
        &mut lowpass_hz,
    );

    // Update the sound's asset reverb BEFORE AudioOutSystems creates its decoder.
    if reverb_changed && (decision.no_reverb || decision.preset.is_some() || decision.send.is_some())
    {
        if let Ok(player) = pcm_players.get(entity) {
            if let Some(mut asset) = pcm_assets.get_mut(&player.0) {
                asset.set_reverb(reverb.clone());
            }
        } else if let Ok(player) = panned_pcm_players.get(entity) {
            if let Some(mut asset) = panned_pcm_assets.get_mut(&player.0) {
                asset.reverb = reverb.clone();
            }
        } else if let Ok(player) = panned_layered_players.get(entity) {
            if let Some(mut asset) = panned_layered_assets.get_mut(&player.0) {
                asset.reverb = reverb.clone();
            }
        } else if let Ok(player) = panned_source_players.get(entity) {
            if let Some(mut asset) = panned_source_assets.get_mut(&player.0) {
                asset.reverb = reverb.clone();
            }
        } else if let Ok(player) = radio_players.get(entity) {
            if let Some(mut asset) = radio_assets.get_mut(&player.0) {
                asset.reverb = reverb;
            }
        }
    }

    if muffle_overridden {
        tracked.muffle_locked_by_start = true;
    }
    tracked.base_gain_db = level_db;
    tracked.base_muffle = muffle;
    tracked.base_lowpass_hz = lowpass_hz;
    tracked.commit_controls();
}

/// Register `AudioPipeline` and `AudioDecideSet` ordering. Added by [`crate::sfx::SfxPlugin`].
pub(crate) fn build(app: &mut App) {
    app.init_resource::<AudioPipeline>()
        .configure_sets(
            PostUpdate,
            AudioDecideSet
                .after(crate::sfx::late_start)
                .after(crate::occlusion::occlude)
                .before(crate::audio_out::AudioOutSystems),
        )
        .add_systems(PostUpdate, maintain_audio_pipeline.in_set(AudioDecideSet));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reverb::{preset, static_preset_arc};
    use crate::sfx::SfxSettings;

    fn owner(id: &str) -> OwnerScope {
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        OwnerScope::new(SessionEpoch(1), id, InstanceGeneration(1), TierKind::Gameplay)
    }

    fn sample_sound() -> Sound {
        Sound {
            edid: Some("WPNPistol9mmFire3D".to_string()),
            reverb_attenuation_percent: 20.0,
            min_distance: 100.0,
            max_distance: 2000.0,
            ..Default::default()
        }
    }

    #[test]
    fn vanilla_decide_is_bit_for_bit_identical_to_for_sound() {
        let s = sample_sound();
        let room = Some(static_preset_arc(preset(Some("Stone Corridor")).unwrap()));
        let settings = SfxSettings::default();
        let expected = crate::reverb::for_sound(room.as_ref(), &settings, &s);

        let info = sound_info_for_soun(
            next_sound_id(),
            FormId(0x1234),
            &s,
            "sound\\fx\\wpn\\pistol9mm\\wpn_pistol9mm_fire_3d.wav",
            SoundCategory::Effects,
            Some([100.0, 200.0, 0.0]),
            false,
            0.85,
        );
        assert_eq!(info.category, "shot");

        let params = decide(
            &info,
            &DecideCtx {
                room_preset: room,
                room_wet_scale: 1.0,
                reverb_enabled: settings.reverb,
                voice_reverb_enabled: true,
                occlusion_muffle: 0.0,
                is_voice: false,
                is_placed: true,
                skip_reverb: false,
                initial_decision: None,
                category_rules: None,
            },
        );
        assert_eq!(params.reverb, expected);
        assert_eq!(params.level_db, 0.0);
        assert_eq!(params.muffle, 0.0);
        assert_eq!(params.lowpass_hz, None);
    }

    #[test]
    fn declarative_category_rules_apply_in_load_order_and_clamp() {
        let s = sample_sound();
        let room = Some(static_preset_arc(preset(Some("Cave")).unwrap()));
        let info = sound_info_for_soun(
            next_sound_id(),
            FormId(0x1234),
            &s,
            "sound\\fx\\wpn\\fire.wav",
            SoundCategory::Effects,
            Some([0.0, 0.0, 0.0]),
            false,
            1.0,
        );
        let mut pipe = AudioPipeline::default();
        pipe.set_category_rule(
            &owner("mod-a"),
            0,
            "shot",
            CategoryAudioRule {
                send_scale: Some(0.5),
                muffle_scale: Some(1.5),
                level_db: Some(-3.0),
                lowpass_hz: Some(4000.0),
                no_reverb: None,
            },
        );
        pipe.set_category_rule(
            &owner("mod-b"),
            1,
            "shot",
            CategoryAudioRule {
                send_scale: None,
                muffle_scale: None,
                level_db: Some(-2.0),
                lowpass_hz: Some(2500.0),
                no_reverb: None,
            },
        );
        let params = decide(
            &info,
            &DecideCtx {
                room_preset: room,
                room_wet_scale: 1.0,
                reverb_enabled: true,
                voice_reverb_enabled: true,
                occlusion_muffle: 0.4,
                is_voice: false,
                is_placed: true,
                skip_reverb: false,
                initial_decision: None,
                category_rules: Some(&pipe.category_rules),
            },
        );
        assert!((params.reverb.as_ref().unwrap().send - 0.4).abs() < 1e-6);
        assert!((params.muffle - 0.6).abs() < 1e-6);
        assert!((params.level_db - (-5.0)).abs() < 1e-6);
        assert_eq!(params.lowpass_hz, Some(2500.0));
    }

    #[test]
    fn live_control_ownership_later_mod_wins_and_retire_restores_previous() {
        let mut pipe = AudioPipeline::default();
        let controls = Pan::center();
        let id = next_sound_id();
        let info = SoundInfo {
            id,
            form: None,
            path: "test.wav".into(),
            category: "shot".into(),
            source: None,
            position: None,
            looping: false,
            reverb_control: 0,
            min_distance: 0.0,
            max_distance: 1000.0,
            distance_gain: 1.0,
        };
        let params = SoundParams {
            reverb: None,
            level_db: 0.0,
            muffle: 0.0,
            lowpass_hz: None,
            muffle_scales: Vec::new(),
            muffle_locked_by_start: false,
            built_in: AudioDecision::default(),
        };
        pipe.register_started(Entity::from_bits(1), info, controls.clone(), &params, false);

        assert!(pipe.set_live_control(&owner("mod-a"), 0, id, ControlSlot::Muffle, 0.3, 50));
        assert!((controls.muffle() - 0.3).abs() < 1e-6);
        assert!(pipe.set_live_control(&owner("mod-b"), 1, id, ControlSlot::Muffle, 0.8, 100));
        assert!((controls.muffle() - 0.8).abs() < 1e-6);

        // Retiring mod-b restores mod-a's muffle override cleanly.
        pipe.retire_owners(|scope| scope == &owner("mod-b"));
        assert!((controls.muffle() - 0.3).abs() < 1e-6);

        // Retiring mod-a restores vanilla base muffle (0.0).
        pipe.retire_owners(|scope| scope == &owner("mod-a"));
        assert_eq!(controls.muffle(), 0.0);
    }

    #[test]
    fn sound_ids_are_strictly_monotonic() {
        let a = next_sound_id();
        let b = next_sound_id();
        let c = next_sound_id();
        assert!(a.0 < b.0 && b.0 < c.0);
    }

    #[test]
    fn update_occlusion_muffle_updates_built_in_applies_muffle_scale_and_respects_locks() {
        let mut pipe = AudioPipeline::default();
        pipe.set_category_rule(
            &owner("muffle-mod"),
            0,
            "shot",
            CategoryAudioRule {
                muffle_scale: Some(1.5),
                ..Default::default()
            },
        );
        pipe.set_category_rule(&owner("later"), 1, "shot", CategoryAudioRule {
            muffle_scale: Some(0.5), ..Default::default()
        });
        let room = Some(static_preset_arc(preset(Some("Cave")).unwrap()));
        let s = sample_sound();

        // 1. Unlocked sound: live occlusion scales with muffle_scale and updates built_in.muffle.
        let info = sound_info_for_soun(
            next_sound_id(),
            FormId(0x1234),
            &s,
            "sound\\fx\\wpn\\fire.wav",
            SoundCategory::Effects,
            Some([10.0, 20.0, 30.0]),
            false,
            1.0,
        );
        let params = decide(
            &info,
            &DecideCtx {
                room_preset: room.clone(),
                room_wet_scale: 1.0,
                reverb_enabled: true,
                voice_reverb_enabled: true,
                occlusion_muffle: 0.8,
                is_voice: false,
                is_placed: true,
                skip_reverb: false,
                initial_decision: None,
                category_rules: Some(&pipe.category_rules),
            },
        );
        assert_eq!(params.muffle, 0.5); // clamp(0.8 * 1.5) * 0.5
        assert!(!params.muffle_locked_by_start);
        let entity = Entity::from_bits(10);
        let controls = Pan::center();
        let id = pipe.register_started(entity, info, controls.clone(), &params, false);
        pipe.update_occlusion_muffle(entity, &controls, 0.8);
        assert!((controls.muffle() - 0.5).abs() < 1e-6);
        assert!((pipe.active[&id].base_muffle - 0.5).abs() < 1e-6);
        assert_eq!(pipe.active[&id].built_in.muffle, Some(0.5));

        // 2. Active mod live override blocks occlusion overwrite.
        assert!(pipe.set_live_control(&owner("live-mod"), 1, id, ControlSlot::Muffle, 0.9, 0));
        pipe.update_occlusion_muffle(entity, &controls, 0.1);
        assert!((controls.muffle() - 0.9).abs() < 1e-6);

        assert!(pipe.clear_live_controls(&owner("live-mod"), id));
        assert!((controls.muffle() - 0.075).abs() < 1e-6);
        assert!(pipe.set_live_control(&owner("live-mod"), 1, id, ControlSlot::Muffle, 0.9, 0));
        pipe.update_occlusion_muffle(entity, &controls, 0.4);
        assert_eq!(controls.muffle(), 0.9);
        pipe.retire_owners(|scope| scope == &owner("live-mod"));
        assert!((controls.muffle() - 0.3).abs() < 1e-6);

        // 3. Explicit initial_decision.muffle locks against subsequent occlusion frames.
        let info_locked = sound_info_for_soun(
            next_sound_id(),
            FormId(0x1235),
            &s,
            "sound\\fx\\wpn\\fire2.wav",
            SoundCategory::Effects,
            Some([10.0, 20.0, 30.0]),
            false,
            1.0,
        );
        let init_dec = AudioDecision {
            muffle: Some(0.75),
            ..Default::default()
        };
        let params_locked = decide(
            &info_locked,
            &DecideCtx {
                room_preset: room,
                room_wet_scale: 1.0,
                reverb_enabled: true,
                voice_reverb_enabled: true,
                occlusion_muffle: 0.0,
                is_voice: false,
                is_placed: true,
                skip_reverb: false,
                initial_decision: Some(&init_dec),
                category_rules: Some(&pipe.category_rules),
            },
        );
        assert!(params_locked.muffle_locked_by_start);
        let ent2 = Entity::from_bits(11);
        let ctrl2 = Pan::center();
        let id2 = pipe.register_started(ent2, info_locked, ctrl2.clone(), &params_locked, false);
        pipe.update_occlusion_muffle(ent2, &ctrl2, 0.2);
        assert!((ctrl2.muffle() - 0.75).abs() < 1e-6);
        assert!((pipe.active[&id2].base_muffle - 0.75).abs() < 1e-6);
    }

    #[test]
    fn start_decision_preserves_declarative_category_rules_when_unchanged_or_other_fields_edit() {
        assert_start_decision_preserves_asset_reverb(false);
    }

    #[test]
    fn on_sounds_start_muffle_stays_locked_and_declarative_no_reverb_keeps_pcm_dry() {
        assert_start_decision_preserves_asset_reverb(true);
    }

    fn assert_start_decision_preserves_asset_reverb(no_reverb: bool) {
        let mut pipe = AudioPipeline::default();
        pipe.set_category_rule(
            &owner("rule-mod"),
            0,
            "shot",
            CategoryAudioRule {
                send_scale: Some(0.5),
                level_db: Some(-3.0),
                no_reverb: no_reverb.then_some(true),
                muffle_scale: None,
                lowpass_hz: None,
            },
        );
        let room = Some(static_preset_arc(preset(Some("Cave")).unwrap()));
        let s = sample_sound(); // send_of(20.0) = 0.8 -> scaled 0.5 = 0.4
        let info = sound_info_for_soun(
            next_sound_id(),
            FormId(0x1236),
            &s,
            "sound\\fx\\wpn\\fire3.wav",
            SoundCategory::Effects,
            Some([0.0, 0.0, 0.0]),
            false,
            1.0,
        );
        let params = decide(
            &info,
            &DecideCtx {
                room_preset: room.clone(),
                room_wet_scale: 1.0,
                reverb_enabled: true,
                voice_reverb_enabled: true,
                occlusion_muffle: 0.0,
                is_voice: false,
                is_placed: true,
                skip_reverb: false,
                initial_decision: None,
                category_rules: Some(&pipe.category_rules),
            },
        );
        if no_reverb {
            assert!(params.built_in.no_reverb);
            assert!(params.reverb.is_none());
        } else {
            assert!((params.built_in.send.unwrap() - 0.4).abs() < 1e-6);
        }
        assert_eq!(params.built_in.level_db, Some(-3.0));

        let controls = Pan::center();
        let mut pcm_assets = Assets::<PcmSound>::default();
        let pcm_handle = pcm_assets.add(
            PcmSound::from_samples(vec![0.1, -0.1], 1, 22050).with_controls(
                None,
                params.reverb.clone(),
                false,
            ),
        );
        let mut world = World::new();
        let ent = world.spawn(AudioPlayer(pcm_handle.clone())).id();
        let id = pipe.register_started(ent, info, controls.clone(), &params, false);

        let mut panned_pcm = Assets::<Panned<PcmSound>>::default();
        let mut panned_layered = Assets::<Panned<LayeredMusic>>::default();
        let mut panned_src = Assets::<Panned<AudioSource>>::default();
        let mut room_rev = RoomReverb::default();
        room_rev.preset = room;
        let mut sys_state = bevy::ecs::system::SystemState::<(
            Query<&AudioPlayer<PcmSound>>,
            Query<&AudioPlayer<Panned<PcmSound>>>,
            Query<&AudioPlayer<Panned<LayeredMusic>>>,
            Query<&AudioPlayer<Panned<AudioSource>>>,
            Query<&AudioPlayer<Panned<RadioSound>>>,
        )>::new(&mut world);
        let (q1, q2, q3, q4, radios) = sys_state.get(&world).unwrap();

        // Edits to gain or muffle in on-sounds-start must preserve the category-rule reverb.
        let mut edited = params.built_in.clone();
        edited.level_db = Some(-6.0);
        if no_reverb {
            pipe.update_occlusion_muffle(ent, &controls, 0.25);
            assert_eq!(controls.muffle(), 0.25);
            assert!(!pipe.active[&id].muffle_locked_by_start);
            edited.muffle = Some(0.75);
        }
        apply_start_decision_to_entity(
            &mut pipe,
            id,
            &edited,
            Some(&room_rev),
            &q1,
            &q2,
            &q3,
            &q4,
            &radios,
            &mut Assets::default(),
            &mut pcm_assets,
            &mut panned_pcm,
            &mut panned_layered,
            &mut panned_src,
        );
        assert!((pipe.active[&id].base_gain_db - (-6.0)).abs() < 1e-6);
        let asset_reverb = pcm_assets.get(&pcm_handle).unwrap().reverb();
        if no_reverb {
            assert!(asset_reverb.is_none());
            assert_eq!(controls.send_eased().0, None);
            assert!(pipe.active[&id].muffle_locked_by_start);
            pipe.update_occlusion_muffle(ent, &controls, 0.125);
            assert_eq!(controls.muffle(), 0.75);
            assert_eq!(pipe.active[&id].base_muffle, 0.75);
        } else {
            assert!((asset_reverb.unwrap().send - 0.4).abs() < 1e-6);
        }
    }
}
