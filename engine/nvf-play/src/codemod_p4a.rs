//! Code Mods 0.4 (character motion tier, M1: the player) engine bridge (`nvf-play`).
//!
//! docs/design/code-mods-0.4-animation.md §4, §9. This side:
//! - keeps the claims committed by `pose-control` and `movement-control`
//!   ([`Phase4aBridge`], the `Phase4aHost`), dropping them on release and retire;
//! - reads files from a mod's own package for `anim-assets` (package-confined);
//! - runs `on-motion-prepare` before the player's movement step
//!   ([`motion_prepare`]) and hands the mod's root motion to `player::step`
//!   through [`RootMotionOverride`].
//!
//! `nvforever::codemod_motion` runs `on-pose-finalize` after the engine's own
//! animation and writes the poses through `BoneOverrides`.
//!
//! With no claim held nothing here runs and vanilla is untouched.

use crate::phys::PhysState;
use crate::player::{MoveIntent, MoveSpeeds, Player};
use crate::script::ScriptState;
use bevy::prelude::*;
pub use fnv_codemod;
use fnv_codemod::modifiers::{OwnerScope, TierKind};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase4a::{
    ActionFlags, ActorFrameIn, AnalogPush, AnimEvent, AnimKey, ClaimSpec, DebugShape, FrameFlags,
    GroundSample, HitInfo, Intent, Phase4aAction, Phase4aCommand, Phase4aHost, RigBalance,
    RigBodyState, RigCommand, RigInfo, RootMotionMode, RootTransform, SkeletonInfo, SpeedClass,
    Stance, SuspendReason, MAX_PACKAGE_FILE_BYTES,
};
use fnv_codemod::phase4a::{
    GameClip, GameClipTrack, GAME_CLIP_RATE, MAX_GAME_CLIP_SECONDS, MAX_GAME_CLIP_TRACKS,
};
use fnv_codemod::{read_bounded_handle, ScopeEvent};
use fnv_sim::FormId;
use fnv_vfs::anchored::AnchoredDir;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// The player's reference; M1 drives only the player.
pub const PLAYER: u32 = FormId::PLAYER_REF.0;

/// Default motion budget per frame, both stages and all mods (design §5.2; the
/// player's Code Mods › Motion budget › Frame time).
pub const MOTION_BUDGET: Duration =
    Duration::from_millis(fnv_codemod::phase4a::DEFAULT_MOTION_BUDGET_MS);

/// Default for the most motion instances a mod that asks for them runs (design §19;
/// the player's Code Mods › Motion budget › Motion instances).
pub const DEFAULT_MOTION_WORKERS: usize = 2;

/// A committed pose claim.
#[derive(Clone, Debug, PartialEq)]
pub struct PoseClaimInfo {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub actor: u32,
    pub spec: ClaimSpec,
}

/// A committed movement claim.
#[derive(Clone, Debug, PartialEq)]
pub struct MovementClaimInfo {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub actor: u32,
    pub mode: RootMotionMode,
}

#[derive(Default)]
struct Inner {
    pose: BTreeMap<(OwnerScope, HandleToken), (u32, ClaimSpec)>,
    movement: BTreeMap<(OwnerScope, HandleToken), (u32, RootMotionMode)>,
    finished: Vec<(OwnerScope, HandleToken)>,
    /// The player's Code Mods › Motion budget › Frame time; `None`: [`MOTION_BUDGET`].
    budget: Option<Duration>,
    /// The player's Motion instances; `None`: [`DEFAULT_MOTION_WORKERS`].
    workers: Option<usize>,
    /// The player's Cache per mod, bytes; `None`: `mod_cache::MAX_CACHE_TOTAL_BYTES`.
    cache_most: Option<u64>,
    /// Committed physical rigs: actor by (owner, token).
    rigs: BTreeMap<(OwnerScope, HandleToken), u32>,
    /// Published by the engine's rig system for `physical-rig` reads.
    layouts: HashMap<u32, RigInfo>,
    body_states: HashMap<u32, Vec<RigBodyState>>,
    balances: HashMap<u32, RigBalance>,
    /// Each mod's share of the motion budget the last frame (`motion-load`).
    loads: HashMap<String, f32>,
    /// Whether `motion-debug` shapes are drawn (`--codemod-dev`).
    debug_shown: bool,
}

/// Thread-safe engine bridge for API 0.4 (`pose-control`, `movement-control`,
/// `anim-assets`).
#[derive(Resource, Clone, Default)]
pub struct Phase4aBridge {
    inner: Arc<Mutex<Inner>>,
    package_roots: Arc<RwLock<BTreeMap<String, PathBuf>>>,
    /// Where mods' cache files go (`anim-assets` cache, `fnv_codemod::mod_cache`).
    cache: Arc<RwLock<Option<fnv_codemod::mod_cache::ModCache>>>,
    /// The game's files, for `read-game-clip` (set by the engine).
    game_files: Arc<RwLock<Option<nvf_assets::data::GameData>>>,
    /// Game clips already decoded and sampled, by path.
    game_clips: Arc<Mutex<HashMap<String, Arc<GameClip>>>>,
}

/// Game clips kept decoded at most; the cache starts again when full.
const GAME_CLIP_CACHE: usize = 64;

/// A decoded clip as `read-game-clip` returns it (design §25): every bone
/// track sampled at [`GAME_CLIP_RATE`] from the sequence's start to its stop
/// (the last sample at the stop), at most [`MAX_GAME_CLIP_SECONDS`] and
/// [`MAX_GAME_CLIP_TRACKS`]. Rotations `[x, y, z, w]` local to the parent, as
/// the engine plays them; a part the track does not key is an empty list.
pub fn sample_game_clip(clip: &nvf_assets::anim_play::Clip) -> GameClip {
    let length = (clip.stop - clip.start).clamp(0.0, MAX_GAME_CLIP_SECONDS);
    let steps = (length * GAME_CLIP_RATE).ceil() as usize;
    let times: Vec<f32> = (0..=steps)
        .map(|i| clip.start + (i as f32 / GAME_CLIP_RATE).min(length))
        .collect();
    let tracks = clip
        .tracks
        .iter()
        .take(MAX_GAME_CLIP_TRACKS)
        .map(|(bone, track)| {
            let rotations: Option<Vec<[f32; 4]>> = times
                .iter()
                .map(|&t| track.rotation_at(t).map(|[w, x, y, z]| [x, y, z, w]))
                .collect();
            let positions: Option<Vec<[f32; 3]>> =
                times.iter().map(|&t| track.translation.sample(t)).collect();
            GameClipTrack {
                bone: bone.clone(),
                rotations: rotations.unwrap_or_default(),
                positions: positions.unwrap_or_default(),
            }
        })
        .collect();
    GameClip {
        name: clip.name.clone(),
        length,
        rate: GAME_CLIP_RATE,
        looping: clip.cycle_type == 0,
        tracks,
        text_keys: clip
            .text_keys
            .iter()
            .map(|(t, text)| ((t - clip.start).clamp(0.0, length), text.clone()))
            .collect(),
    }
}

impl Phase4aBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep mods' cache files under `root` (`<root>\<mod id>\`).
    pub fn set_cache_root(&self, root: PathBuf) {
        *self.cache.write().unwrap_or_else(PoisonError::into_inner) =
            Some(fnv_codemod::mod_cache::ModCache::new(root));
    }

    fn mod_cache(&self) -> Result<fnv_codemod::mod_cache::ModCache, String> {
        let most = self.lock().cache_most;
        let mut cache = self
            .cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "no code-mod cache folder".to_owned())?;
        cache.most = most.unwrap_or(cache.most);
        Ok(cache)
    }

    /// The game's files `read-game-clip` reads through.
    pub fn set_game_files(&self, data: nvf_assets::data::GameData) {
        *self.game_files.write().unwrap_or_else(PoisonError::into_inner) = Some(data);
        self.game_clips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Actors with a physical rig, each once, ascending.
    pub fn rig_actors(&self) -> Vec<u32> {
        let mut actors: Vec<u32> = self.lock().rigs.values().copied().collect();
        actors.sort_unstable();
        actors.dedup();
        actors
    }

    /// Publish an actor's rig layout (`None`: the rig is gone).
    pub fn set_rig_layout(&self, actor: u32, layout: Option<RigInfo>) {
        let mut inner = self.lock();
        match layout {
            Some(l) => {
                inner.layouts.insert(actor, l);
            }
            None => {
                inner.layouts.remove(&actor);
                inner.body_states.remove(&actor);
                inner.balances.remove(&actor);
            }
        }
    }

    /// Publish an actor's rig bodies after a physics step.
    pub fn set_rig_body_states(&self, actor: u32, states: Vec<RigBodyState>) {
        self.lock().body_states.insert(actor, states);
    }

    /// Publish an actor's rig's centre of mass and contacts after a physics step.
    pub fn set_rig_balance(&self, actor: u32, balance: RigBalance) {
        self.lock().balances.insert(actor, balance);
    }

    /// Publish the share of the motion budget a mod's calls took this frame.
    pub fn set_motion_load(&self, mod_id: &str, load: f32) {
        self.lock().loads.insert(mod_id.to_owned(), load);
    }

    /// Whether mods' `motion-debug` shapes are drawn: the game runs with
    /// `--codemod-dev` (design §6.8). Off, the host drops them as they come.
    pub fn set_debug_shown(&self, shown: bool) {
        self.lock().debug_shown = shown;
    }

    /// The motion budget per frame (the player's Code Mods › Motion budget › Frame time).
    pub fn set_budget(&self, budget: Duration) {
        self.lock().budget = Some(budget);
    }

    /// The most motion instances a mod that asks for them runs (Motion instances): for
    /// mods loaded after the change.
    pub fn set_motion_workers(&self, workers: usize) {
        self.lock().workers = Some(workers);
    }

    /// The most motion instances a mod runs, [`DEFAULT_MOTION_WORKERS`] unless set.
    pub fn motion_workers(&self) -> usize {
        self.lock().workers.unwrap_or(DEFAULT_MOTION_WORKERS)
    }

    /// The most a mod's cache folder holds, bytes (Cache per mod).
    pub fn set_cache_most(&self, bytes: u64) {
        self.lock().cache_most = Some(bytes);
    }

    /// The most a mod's cache folder holds, bytes: the player's pick, else the default.
    pub fn cache_most(&self) -> u64 {
        self.lock().cache_most.unwrap_or(fnv_codemod::mod_cache::MAX_CACHE_TOTAL_BYTES)
    }

    /// The motion budget per frame, both stages and all mods.
    pub fn budget(&self) -> Duration {
        self.lock().budget.unwrap_or(MOTION_BUDGET)
    }

    /// Register a discovered mod's package folder for `anim-assets` reads.
    pub fn register_package_root(&self, mod_id: impl Into<String>, root: PathBuf) {
        self.package_roots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mod_id.into(), root);
    }

    /// Pose claims in (mod, generation, token) order.
    pub fn pose_claims(&self) -> Vec<PoseClaimInfo> {
        self.lock()
            .pose
            .iter()
            .map(|((owner, token), (actor, spec))| PoseClaimInfo {
                owner: owner.clone(),
                token: *token,
                actor: *actor,
                spec: spec.clone(),
            })
            .collect()
    }

    /// Movement claims in (mod, generation, token) order.
    pub fn movement_claims(&self) -> Vec<MovementClaimInfo> {
        self.lock()
            .movement
            .iter()
            .map(|((owner, token), (actor, mode))| MovementClaimInfo {
                owner: owner.clone(),
                token: *token,
                actor: *actor,
                mode: *mode,
            })
            .collect()
    }

    pub fn has_claims(&self) -> bool {
        let inner = self.lock();
        !inner.pose.is_empty() || !inner.movement.is_empty()
    }

    /// Drop a claim the engine cannot honour any more (the actor is gone);
    /// the host releases its handle on the next drain.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.pose.remove(&(owner.clone(), token));
        inner.movement.remove(&(owner.clone(), token));
        inner.finished.push((owner, token));
    }
}

impl Phase4aHost for Phase4aBridge {
    fn apply_actions(&self, actions: &[Phase4aAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase4aAction::Command { owner, command } => match command {
                    Phase4aCommand::ClaimPose { token, actor, spec } => {
                        inner
                            .pose
                            .insert((owner.clone(), *token), (*actor, spec.clone()));
                    }
                    Phase4aCommand::ReleasePose { token } => {
                        inner.pose.remove(&(owner.clone(), *token));
                    }
                    Phase4aCommand::ClaimMovement { token, actor, mode } => {
                        inner
                            .movement
                            .insert((owner.clone(), *token), (*actor, *mode));
                    }
                    Phase4aCommand::ReleaseMovement { token } => {
                        inner.movement.remove(&(owner.clone(), *token));
                    }
                    Phase4aCommand::CreateRig { token, actor } => {
                        inner.rigs.insert((owner.clone(), *token), *actor);
                    }
                    Phase4aCommand::DestroyRig { token } => {
                        inner.rigs.remove(&(owner.clone(), *token));
                    }
                },
                Phase4aAction::Scope(event) => match event {
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, res) in released {
                            match res.kind {
                                HandleKind::PoseClaim => {
                                    inner.pose.remove(&(owner.clone(), *token));
                                }
                                HandleKind::MovementClaim => {
                                    inner.movement.remove(&(owner.clone(), *token));
                                }
                                HandleKind::PhysicalRig => {
                                    inner.rigs.remove(&(owner.clone(), *token));
                                }
                                _ => {}
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        inner.pose.retain(|(o, _), _| o != owner);
                        inner.movement.retain(|(o, _), _| o != owner);
                        inner.rigs.retain(|(o, _), _| o != owner);
                    }
                    ScopeEvent::LayersCleared { .. } => {}
                },
            }
        }
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished)
    }

    fn read_package_file(&self, mod_id: &str, path: &str) -> Result<Vec<u8>, String> {
        // The host has already checked `path` (phase4a::validate_package_path).
        let root = self
            .package_roots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(mod_id)
            .cloned()
            .ok_or_else(|| format!("code mod {mod_id:?} has no registered package root"))?;
        let anchor = AnchoredDir::open(&root)
            .map_err(|e| format!("could not anchor mod folder for {mod_id}: {e}"))?;
        let (file, meta) = anchor
            .open_relative_file(Path::new(path))
            .map_err(|e| format!("could not open {path:?} in {mod_id}: {e}"))?;
        read_bounded_handle(file, meta, MAX_PACKAGE_FILE_BYTES)
            .map_err(|e| format!("could not read {path:?} in {mod_id}: {e}"))
    }

    fn read_cache_file(&self, mod_id: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.mod_cache()?.read(mod_id, name)
    }

    fn write_cache_file(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.mod_cache()?.write(mod_id, name, bytes)
    }

    fn read_game_clip(&self, path: &str) -> Result<GameClip, String> {
        // The host has already checked `path` (phase4a::validate_game_clip_path).
        if let Some(clip) = self
            .game_clips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
        {
            return Ok((**clip).clone());
        }
        let data = self
            .game_files
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or("the game's files are not loaded")?;
        let clip = nvf_assets::actor::read_game_clip(&data, path)
            .map_err(|e| format!("{path}: {e}"))?;
        let sampled = Arc::new(sample_game_clip(&clip));
        let mut cache = self.game_clips.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= GAME_CLIP_CACHE {
            cache.clear();
        }
        cache.insert(path.to_owned(), sampled.clone());
        Ok((*sampled).clone())
    }

    fn rig_info(&self, actor: u32) -> Option<RigInfo> {
        self.lock().layouts.get(&actor).cloned()
    }

    fn rig_body_states(&self, actor: u32) -> Option<Vec<RigBodyState>> {
        self.lock().body_states.get(&actor).cloned()
    }

    fn rig_balance(&self, actor: u32) -> Option<RigBalance> {
        self.lock().balances.get(&actor).cloned()
    }

    fn motion_load(&self, mod_id: &str) -> Option<f32> {
        self.lock().loads.get(mod_id).copied()
    }

    fn debug_shown(&self) -> Option<bool> {
        Some(self.lock().debug_shown)
    }

}

/// Root motion for this frame's player step, from the mod holding a movement
/// claim on the player in `mod-displacement` mode. Read by `player::step`.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct RootMotionOverride {
    /// Horizontal velocity, game units per second, replacing the keys' speed
    /// on the ground.
    pub player: Option<[f32; 2]>,
    /// This frame's displacement for the player when the mod asked for it to
    /// pass through (`motion-out.pass-through`): the step moves the capsule by
    /// it as given, height too, through what it meets, without gravity or a
    /// jump (a vault or a climb).
    pub player_pass: Option<[f32; 3]>,
    /// The first-person view's drop (game units) and roll (radians) this
    /// frame, from the mod moving the player (`motion-out.view`); read by
    /// `control::place_camera`.
    pub player_view: Option<[f32; 2]>,
    /// Walked actors' horizontal velocity by reference, replacing the one
    /// their walking system asked for (`NpcBody::velocity`).
    pub npcs: HashMap<u32, [f32; 2]>,
    /// Claimed NPCs a mod's root motion carries while the residents walk them
    /// not (a get-up, a stumble): this frame's displacement (game x, y). The
    /// residents give each a character for it and move it there, as an
    /// attack clip's travel does (`nvforever::residents` `Core::carry`); one
    /// stays listed while the motion carries it, its character the mod's.
    pub carried: HashMap<u32, [f32; 2]>,
}

/// The least speed (units/s) of a mod's root motion that carries an NPC
/// standing without a walking body ([`RootMotionOverride::carried`])
/// [design: below a standing NPC's settling drift].
pub const CARRY_FROM: f32 = 10.0;

/// Seconds a carried NPC stays carried after its root motion last reached
/// [`CARRY_FROM`], so a carry that slows for a frame (its new character held
/// back on its first step) is not ended and begun again every frame
/// [observed: smoke codemod-motion-overhaul-stumble, 2026-12-12].
pub const CARRY_HOLD: f32 = 0.3;

/// One motion mod's cost, for the F9 profiler (design §11 M2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MotionStats {
    /// Actors sent in this frame's prepare call.
    pub actors: usize,
    /// This frame's `on-motion-prepare` and `on-pose-finalize` time.
    pub prepare: Duration,
    pub finalize: Duration,
    /// Both stages per frame, microseconds: a running average and the peak.
    pub avg_us: f32,
    pub peak_us: f32,
    /// Frames measured.
    pub frames: u64,
    /// Animation keys taken from this mod since start.
    pub keys: u64,
    /// Since start: both stages' time (microseconds), the actors sent summed
    /// over frames, and the most actors sent in one frame (the exit report).
    pub total_us: f64,
    pub actor_frames: u64,
    pub most_actors: usize,
    /// Since start: each stage's time (microseconds), for the exit report's
    /// split.
    pub prepare_us: f64,
    pub finalize_us: f64,
}

impl MotionStats {
    /// Average cost per actor per frame, microseconds.
    pub fn per_actor_us(&self) -> f32 {
        if self.actors == 0 {
            0.0
        } else {
            self.avg_us / self.actors as f32
        }
    }
}

/// The motion tier's per-frame state shared by both stages.
#[derive(Resource, Default)]
pub struct MotionFrame {
    /// Claimed actors not sent last frame and why (logged when it changes).
    unsent: HashMap<u32, &'static str>,
    /// Actors claimed last frame (a claim's end is logged).
    claimed: HashSet<u32>,
    /// NPCs a mod's root motion carried last frame ([`RootMotionOverride::carried`]),
    /// each with the seconds since it last moved at [`CARRY_FROM`]: the character
    /// they have is the carry's, not a walk's.
    mod_carried: HashMap<u32, f32>,
    /// Per (mod, actor) state blob the mod returned last frame.
    states: HashMap<(String, u32), Vec<u8>>,
    /// Skeleton id last sent per (mod, actor).
    sent_skeleton: HashMap<(String, u32), u32>,
    /// Published by `nvforever::codemod_motion` from the live skeleton.
    pub skeletons: HashMap<u32, SkeletonInfo>,
    /// Actors' root position when prepare ran, for `actual-displacement`.
    pub prepared_root: HashMap<u32, [f32; 3]>,
    /// Time the motion tier spent this frame.
    pub spent: Duration,
    /// This frame's budget (the player's Frame time).
    pub budget: Duration,
    /// This frame's delta time, seconds.
    pub dt: f32,
    /// Calls and outputs refused or failed since start (logged by the render side).
    pub fallbacks: u64,
    /// Per-mod cost, by mod id.
    pub stats: BTreeMap<String, MotionStats>,
    /// Frames run, for LOD staggering.
    tick: u64,
    /// Each actor's root motion velocity from its last prepared frame, reused
    /// on the frames its LOD skips.
    last_root: HashMap<u32, [f32; 2]>,
    /// Actors in range that LOD skipped this frame: they keep their last
    /// root motion and pose (design §5.3).
    pub held: HashSet<u32>,
    /// What each actor in range looked like last frame, for its events.
    seen: HashMap<u32, Seen>,
    /// Events not yet sent (the actor is held by LOD).
    pending: HashMap<u32, Vec<AnimEvent>>,
    /// The player's attack and reload counts last frame ([`combat_events`]).
    player_counts: Option<CombatCounts>,
    /// Keys mods emitted this frame, for the engine's consumers.
    pub keys: Vec<(String, u32, AnimKey)>,
    /// Rig commands mods queued this frame, in order, for the rig system.
    pub rig: Vec<(String, RigCommand)>,
    /// `motion-debug` shapes mods drew this frame, for the overlay.
    pub debug: Vec<(String, DebugShape)>,
    /// Actors the engine owns this frame (dead, out cold, in conversation):
    /// still sent, flagged `suspended`, but their root motion and pose are
    /// not used (design §6.2 Suspension).
    pub suspended: HashSet<u32>,
    /// Actors whose physical rig has its root body out of the animation's
    /// hands (powered or limp), set by the engine's rig system: flagged
    /// `ragdolled` to mods, their walking held still and their attacks held
    /// (design §6.5).
    pub stunned: HashSet<u32>,
    /// Actors down in their rig or a moment past it (getting up), set by the
    /// engine's rig system: the engine's own idles do not suspend them.
    pub rising: HashSet<u32>,
    /// Actors whose rig's mod turned the engine's hit reactions off
    /// (`set-hit-reactions`), set by the engine's rig system.
    pub own_reactions: HashSet<u32>,
    /// Seconds of motion capture asked for (the F9 profiler, the test aid
    /// `NVF_PLAY_TEST_MOTION_CAPTURE`): it starts at the next prepare.
    pub capture_request: Option<f32>,
    /// Seconds left of the capture under way.
    pub capture_left: Option<f32>,
    /// A finished capture, for the engine to write to its cache.
    pub finished_capture: Option<fnv_codemod::motion_capture::Capture>,
    /// NPCs' and creatures' attacks and reloads since the last prepare, from
    /// the engine's combat (`nvforever::codemod_motion`), as events for their
    /// next frame (design §6.7).
    pub combat_in: Vec<(u32, AnimEvent)>,
    /// NPCs' weapons as the engine holds them (`nvforever::codemod_motion`):
    /// the animation prefix of the weapon in hand (`1hp`, `2hr`, `h2h`, …)
    /// and whether it is drawn, for their intent's `weapon-type` and
    /// `weapon-drawn` (design §6.7, §23). Creatures and actors with no
    /// weapon held are absent: an empty type, not drawn.
    pub npc_weapons: HashMap<u32, (String, bool)>,
    /// Each drawn NPC's heading (radians, clockwise from north), as its body
    /// is turned (`nvforever::codemod_motion::npc_weapons`): the root yaw sent,
    /// so a mod's foot rays and look points face the way the NPC does, standing
    /// too (before 2026-12-11 a standing NPC was sent a yaw of 0).
    pub npc_headings: HashMap<u32, f32>,
    /// Each drawn NPC's feet (game units), from its transform: where an NPC
    /// standing without a walking body is sent ([`npc_standing_frame`]), so a
    /// mod keeps posing a claimed NPC the residents stopped walking.
    pub npc_feet: HashMap<u32, [f32; 3]>,
    /// NPCs the engine animates itself for now: on furniture, or playing a
    /// special idle (a package's or a script's). Sent suspended (`scripted`),
    /// so a mod's locomotion does not take their pose.
    pub npc_busy: std::collections::HashSet<u32>,
    /// Where each mod-posed NPC looks (game space, its eyes' target): the
    /// player or another actor near it, as the engine's head tracking chooses
    /// (`nvforever::head_look`), which leaves that head's bones to the mod.
    /// Sent as the intent's `look-target`.
    pub npc_looks: HashMap<u32, [f32; 3]>,
    /// Each rig's death hold (`set-death-hold`, seconds, those above 0), set
    /// by the engine's rig system: a killing hit leaves the rig the mod's that
    /// long (`nvforever::deaths`).
    pub death_holds: HashMap<u32, f32>,
    /// Actors killed and held (`nvforever::deaths`): sent flagged dead but not
    /// suspended, so the mod's rig commands for them are kept until the
    /// corpse's ragdoll takes them.
    pub death_held: HashSet<u32>,
}

/// The animation prefix of `weapon` (WEAP Animation Type, `fnv_actor::weapon::
/// AnimType::prefix`), `h2h` for none (fists) or a weapon whose type is not
/// known [design §23].
pub fn weapon_prefix(forms: &fnv_combat::CombatForms, weapon: Option<FormId>) -> &'static str {
    weapon
        .and_then(|w| forms.weapons.get(&w))
        .and_then(|w| w.anim_type.as_deref())
        .and_then(fnv_actor::weapon::AnimType::from_name)
        .map_or("h2h", fnv_actor::weapon::AnimType::prefix)
}

impl MotionFrame {
    /// Whether the engine's own animation (a special idle, furniture) holds `actor`'s
    /// pose: never the player's, and an idle the engine plays (a cower) does not take
    /// the pose of an actor the mod has down or getting up ([`Self::rising`]) [observed in
    /// NVForever: the owner's play of 2026-12-13, a settler felled beside a house began
    /// CowerIdles, was suspended and never rose].
    fn busy(&self, actor: u32) -> bool {
        actor != PLAYER && self.npc_busy.contains(&actor) && !self.rising.contains(&actor)
    }

    /// Budget left this frame.
    pub fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.spent)
    }

    /// Skeleton info to send to `mod_id` for `actor`: only when it changed since
    /// the last frame sent to that mod.
    fn skeleton_for(&mut self, mod_id: &str, actor: u32) -> (u32, Option<SkeletonInfo>) {
        let Some(info) = self.skeletons.get(&actor) else {
            return (0, None);
        };
        let id = info.skeleton_id;
        let key = (mod_id.to_owned(), actor);
        if self.sent_skeleton.get(&key) == Some(&id) {
            return (id, None);
        }
        self.sent_skeleton.insert(key, id);
        (id, Some(info.clone()))
    }

    /// Keep a call's emitted keys, except for actors the engine owns now.
    pub fn take_keys(&mut self, mod_id: &str, keys: Vec<(u32, AnimKey)>) {
        let before = self.keys.len();
        for (actor, key) in keys {
            if self.suspended.contains(&actor) {
                continue;
            }
            debug!("codemod[{mod_id}]: anim key {key:?} for {actor:#x}");
            self.keys.push((mod_id.to_owned(), actor, key));
        }
        let taken = (self.keys.len() - before) as u64;
        self.stats.entry(mod_id.to_owned()).or_default().keys += taken;
    }

    /// Keep a call's rig commands, except for actors the engine owns now.
    pub fn take_rig(&mut self, mod_id: &str, commands: Vec<RigCommand>) {
        for c in commands {
            let actor = match &c {
                RigCommand::SetModes { actor, .. }
                | RigCommand::SetTargets { actor, .. }
                | RigCommand::Impulse { actor, .. }
                | RigCommand::HitReactions { actor, .. }
                | RigCommand::DeathHold { actor, .. } => *actor,
            };
            if !self.suspended.contains(&actor) {
                self.rig.push((mod_id.to_owned(), c));
            }
        }
    }

    /// Keep a call's debug shapes for this frame's drawing.
    pub fn take_debug(&mut self, mod_id: &str, shapes: Vec<DebugShape>) {
        self.debug
            .extend(shapes.into_iter().map(|s| (mod_id.to_owned(), s)));
    }

    /// Record a mod's prepare call this frame.
    pub fn record_prepare(&mut self, mod_id: &str, actors: usize, took: Duration) {
        let s = self.stats.entry(mod_id.to_owned()).or_default();
        s.actors = actors;
        s.actor_frames += actors as u64;
        s.most_actors = s.most_actors.max(actors);
        s.prepare = took;
        s.finalize = Duration::ZERO;
    }

    /// Record a mod's finalize call this frame and close its frame.
    pub fn record_finalize(&mut self, mod_id: &str, took: Duration) {
        let s = self.stats.entry(mod_id.to_owned()).or_default();
        s.finalize = took;
        let us = (s.prepare + took).as_secs_f32() * 1e6;
        s.avg_us = if s.frames == 0 {
            us
        } else {
            s.avg_us * 0.95 + us * 0.05
        };
        s.peak_us = s.peak_us.max(us);
        s.total_us += f64::from(us);
        s.prepare_us += s.prepare.as_secs_f64() * 1e6;
        s.finalize_us += took.as_secs_f64() * 1e6;
        s.frames += 1;
    }

    /// The share of the frame's budget `mod_id`'s two calls took this frame
    /// (after its finalize).
    pub fn load(&self, mod_id: &str) -> f32 {
        let Some(s) = self.stats.get(mod_id) else { return 0.0 };
        let budget = self.budget.as_secs_f32();
        if budget <= 0.0 {
            return 0.0;
        }
        (s.prepare + s.finalize).as_secs_f32() / budget
    }

    /// One line per mod for the end of a run: frames, the mean and peak time
    /// of both stages a frame, the actors sent, and the time per actor.
    pub fn summary(&self) -> Vec<String> {
        let mut ids: Vec<&String> = self.stats.keys().collect();
        ids.sort();
        ids.into_iter()
            .map(|id| {
                let s = &self.stats[id];
                let mean = if s.frames == 0 { 0.0 } else { s.total_us / s.frames as f64 };
                let actors = if s.frames == 0 { 0.0 } else { s.actor_frames as f64 / s.frames as f64 };
                let per_actor = if s.actor_frames == 0 { 0.0 } else { s.total_us / s.actor_frames as f64 };
                let stage = |us: f64| if s.frames == 0 { 0.0 } else { us / s.frames as f64 };
                format!(
                    "codemod[{id}] motion: {} frames, {mean:.0} us a frame on average, peak {:.0} us; {actors:.1} actors a frame on average, up to {}; {per_actor:.0} us per actor and frame; prepare {:.0} us and finalize {:.0} us a frame on average",
                    s.frames,
                    s.peak_us,
                    s.most_actors,
                    stage(s.prepare_us),
                    stage(s.finalize_us)
                )
            })
            .collect()
    }

    /// Forget a mod's per-actor state (claim gone or instance stopped).
    pub fn forget_mod(&mut self, mod_id: &str) {
        self.states.retain(|(m, _), _| m != mod_id);
        self.sent_skeleton.retain(|(m, _), _| m != mod_id);
    }

    /// Forget every mod's per-actor state and sent skeleton cache (session refresh).
    pub fn forget_all(&mut self) {
        self.states.clear();
        self.sent_skeleton.clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_mod_state_for_test(
        &mut self,
        mod_id: &str,
        actor: u32,
        skeleton_id: u32,
        state: Vec<u8>,
    ) {
        let key = (mod_id.to_owned(), actor);
        self.sent_skeleton.insert(key.clone(), skeleton_id);
        self.states.insert(key, state);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_cached_skeleton_for_test(&self, mod_id: &str, actor: u32) -> bool {
        self.sent_skeleton
            .contains_key(&(mod_id.to_owned(), actor))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_mod_state_for_test(&self, mod_id: &str, actor: u32) -> bool {
        self.states.contains_key(&(mod_id.to_owned(), actor))
    }
}

/// Mods that hold a pose claim on `actor`, best first: priority, then later
/// load (higher generation, then mod id) wins.
pub fn pose_owners(claims: &[PoseClaimInfo], actor: u32) -> Vec<PoseClaimInfo> {
    let mut owners: Vec<_> = claims
        .iter()
        .filter(|c| c.actor == actor && c.owner.tier == TierKind::Gameplay)
        .cloned()
        .collect();
    owners.sort_by_key(|c| std::cmp::Reverse(c.spec.priority));
    owners
}

fn player_frame(
    intent: &MoveIntent,
    speeds: MoveSpeeds,
    player: &Player,
    phys: &PhysState,
    first_person: bool,
    sprint: (f32, f32),
) -> ActorFrameIn {
    let [vx, vy] = crate::player::velocity(intent, player.heading, speeds);
    let moving = vx != 0.0 || vy != 0.0;
    // A sprint, as the step moves it: from the gait's velocity to a multiple of the run's
    // by its eased share (`crate::sprint`, `player::step`).
    let (share, multiple) = sprint;
    let [vx, vy] = if share > 0.0 && moving {
        let run = crate::player::velocity(
            &MoveIntent {
                walk: false,
                analog_scale: 1.0,
                ..*intent
            },
            player.heading,
            speeds,
        );
        crate::sprint::sprint_velocity([vx, vy], run, share, multiple)
    } else {
        [vx, vy]
    };
    let (velocity, grounded, swimming) =
        phys.player.as_ref().map_or(([0.0; 3], true, false), |c| {
            (
                [c.velocity[0], c.velocity[1], c.vertical_speed],
                c.grounded,
                c.swimming,
            )
        });
    let stance = if swimming {
        Stance::Swim
    } else if !grounded {
        Stance::Airborne
    } else if intent.sneak {
        Stance::Sneak
    } else {
        Stance::Stand
    };
    let speed_class = if !moving {
        SpeedClass::Idle
    } else if share >= crate::sprint::RUN_GAIT_FROM {
        SpeedClass::Sprint
    } else if intent.walk {
        SpeedClass::Walk
    } else {
        SpeedClass::Run
    };
    // A stick pushed part way: the push and the speeds a mod may shape the pace from
    // (the WIT `analog-push`). Keys push fully, the stick's length 1 or more.
    let push = intent.forward.hypot(intent.right);
    let analog = (moving && push < 0.999).then(|| {
        let speed_of = |walk: bool| {
            let full = MoveIntent {
                walk,
                analog_scale: 1.0,
                ..*intent
            };
            let [x, y] = crate::player::velocity(&full, player.heading, speeds);
            x.hypot(y)
        };
        AnalogPush {
            push,
            walk_speed: speed_of(true),
            full_speed: speed_of(intent.walk && !intent.walk_by_push),
        }
    });
    let mut actions = 0;
    if intent.jump {
        actions |= ActionFlags::JUMP;
    }
    let mut flags = 0;
    if first_person {
        flags |= FrameFlags::FIRST_PERSON;
    }
    ActorFrameIn {
        actor: PLAYER,
        lod: 0,
        root: RootTransform {
            pos: player.feet,
            yaw: player.heading,
        },
        velocity,
        ground: GroundSample {
            grounded,
            ..Default::default()
        },
        intent: Intent {
            desired_velocity: [vx, vy, 0.0],
            desired_facing: player.heading,
            stance,
            speed_class,
            actions: ActionFlags(actions),
            analog,
            ..Default::default()
        },
        speed_mult: 1.0,
        flags: FrameFlags(flags),
        ..Default::default()
    }
}

/// How far along the view the player's look and aim points are put (game
/// units) [engineering choice: far enough that the direction is the view's
/// from anywhere on the body].
pub const VIEW_REACH: f32 = 4096.0;

/// The player's look and aim points for the intent: where the view looks, and
/// the same while aiming with the weapon out (`aim-target` stays empty
/// otherwise), along the camera's heading (the detached camera's too) and
/// pitch from the eye.
fn view_targets(c: &crate::control::PlayerControl, player: &Player) -> (Option<[f32; 3]>, Option<[f32; 3]>) {
    let d = crate::space::look_dir(c.view_heading(player.heading), player.pitch);
    let eye = player.eye();
    let at = [
        eye[0] + d[0] * VIEW_REACH,
        eye[1] + d[1] * VIEW_REACH,
        eye[2] + d[2] * VIEW_REACH,
    ];
    (Some(at), (c.aiming && c.weapon_out).then_some(at))
}

/// Actors farther than this from the player are not sent (design §5.3, LOD 3);
/// they move and are posed by the engine alone [design; value hypothesis].
pub const MOTION_RANGE: f32 = 4096.0;

/// Within this distance of the player an actor runs every frame (LOD 0)
/// [design §5.3; value hypothesis].
pub const LOD_NEAR: f32 = 1024.0;
/// Within this distance, every 2nd frame (LOD 1); farther, up to
/// [`MOTION_RANGE`], every 4th (LOD 2) [design §5.3; value hypothesis].
pub const LOD_MID: f32 = 2048.0;

/// LOD level for an actor at `distance` from the player; `None` past
/// [`MOTION_RANGE`] (LOD 3: not sent).
pub fn lod_for(distance: f32) -> Option<u8> {
    if distance <= LOD_NEAR {
        Some(0)
    } else if distance <= LOD_MID {
        Some(1)
    } else if distance <= MOTION_RANGE {
        Some(2)
    } else {
        None
    }
}

/// Whether an actor at `lod` runs on frame `tick`. Actors are staggered by
/// reference so a crowd at one distance does not all run on the same frame.
pub fn lod_runs(lod: u8, tick: u64, actor: u32) -> bool {
    let step = 1u64 << lod.min(2);
    (tick + u64::from(actor)).is_multiple_of(step)
}

/// An actor's state as of its last frame, for [`derive_events`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    flags: u8,
    stance: Option<Stance>,
    grounded: bool,
    vertical_speed: f32,
    actions: u8,
    weapon_drawn: bool,
}

/// Events from the change between an actor's last frame and this one
/// (design §6.7): rising action flags, the weapon drawn or put away, sneak,
/// landing, death and suspension. The first frame seen sends none.
pub fn derive_events(prev: Option<&Seen>, now: &ActorFrameIn) -> (Vec<AnimEvent>, Seen) {
    derive_events_scripted(prev, now, false)
}

/// [`derive_events`], for an actor suspended because the engine animates it
/// itself (`scripted`: furniture, a special idle), so a suspension not for
/// death or a knock-out is said to be `scripted` rather than `dialogue`.
pub fn derive_events_scripted(prev: Option<&Seen>, now: &ActorFrameIn, scripted: bool) -> (Vec<AnimEvent>, Seen) {
    let seen = Seen {
        flags: now.flags.0,
        stance: Some(now.intent.stance),
        grounded: now.ground.grounded,
        vertical_speed: now.velocity[2],
        actions: now.intent.actions.0,
        weapon_drawn: now.intent.weapon_drawn,
    };
    let Some(prev) = prev else {
        return (Vec::new(), seen);
    };
    let mut events = Vec::new();
    let rose = |bit: u8| seen.actions & bit != 0 && prev.actions & bit == 0;
    let flag_rose = |bit: u8| seen.flags & bit != 0 && prev.flags & bit == 0;
    if flag_rose(FrameFlags::SUSPENDED) {
        events.push(AnimEvent::PoseSuspended(
            if seen.flags & FrameFlags::DEAD != 0 {
                SuspendReason::Dead
            } else if seen.flags & FrameFlags::RAGDOLLED != 0 {
                SuspendReason::OutCold
            } else if scripted {
                SuspendReason::Scripted
            } else {
                SuspendReason::Dialogue
            },
        ));
    } else if prev.flags & FrameFlags::SUSPENDED != 0 && seen.flags & FrameFlags::SUSPENDED == 0 {
        events.push(AnimEvent::PoseResumed);
    }
    if flag_rose(FrameFlags::DEAD) {
        events.push(AnimEvent::Death);
    }
    if seen.weapon_drawn && !prev.weapon_drawn {
        events.push(AnimEvent::Equip(now.intent.weapon_type.clone()));
    } else if !seen.weapon_drawn && prev.weapon_drawn {
        events.push(AnimEvent::Unequip);
    }
    if rose(ActionFlags::JUMP) {
        events.push(AnimEvent::Jump);
    }
    if seen.grounded && !prev.grounded {
        events.push(AnimEvent::Land(-prev.vertical_speed));
    }
    let sneak = |s: Option<Stance>| s == Some(Stance::Sneak);
    if sneak(seen.stance) && !sneak(prev.stance) {
        events.push(AnimEvent::SneakOn);
    } else if !sneak(seen.stance) && sneak(prev.stance) {
        events.push(AnimEvent::SneakOff);
    }
    if rose(ActionFlags::FIRE) {
        events.push(AnimEvent::Fire);
    }
    if rose(ActionFlags::RELOAD) {
        // No reload length is known here yet [design: M3 limit].
        events.push(AnimEvent::ReloadStart(0.0));
    }
    if rose(ActionFlags::MELEE) {
        events.push(AnimEvent::MeleeStart);
    }
    (events, seen)
}

/// The counts combat raises when the player's attack or reload starts
/// ([`crate::combat::WeaponAnim`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CombatCounts {
    attacks: u32,
    reloads: u32,
    reload_rounds: u32,
}

/// The player's stance and sprint, and the hits waiting for the code mods.
type PlayerExtras<'w> = (
    Option<Res<'w, crate::stance::StanceMotion>>,
    Option<Res<'w, crate::sprint::SprintTuning>>,
    Option<ResMut<'w, crate::combat::HitFeedback>>,
);

/// The player's hits as `hit-taken` events: where each struck and the way it
/// travelled (zeros when unknown); no shove (force 0), the weapon type not sent.
pub fn player_hit_events(hits: &[crate::combat::PlayerHitAt]) -> Vec<AnimEvent> {
    let mut events = Vec::new();
    for hit in hits {
        let part = usize::try_from(hit.location)
            .ok()
            .and_then(|l| fnv_combat::data::BODY_LOCATIONS.get(l))
            .map_or(String::new(), |n| (*n).to_owned());
        events.push(AnimEvent::HitTaken(HitInfo {
            point: hit.point,
            direction: hit.direction,
            force: 0.0,
            body_part: part.clone(),
            weapon_type: String::new(),
            crippled: hit.part_crippled,
        }));
        if hit.part_crippled && !part.is_empty() {
            events.push(AnimEvent::LimbCrippled(part));
        }
    }
    events
}

/// Fire or melee-start for each attack and reload-start for each reload
/// combat started since `prev` (none on the first frame). The reload time is
/// the reload clip's length at its rate, 0 when the clip is not known yet.
/// The events of the hits actors took this frame: `hit-taken` for each, with
/// the shove of the hit when there is one (its point, direction and speed
/// change, game units a second), and `limb-crippled` when it crippled one.
/// The weapon type is not sent (empty). A killing hit is the death event's,
/// except on an actor with a death hold (`held`): its mod plays the death,
/// so it is told the way the hit went.
pub fn hit_events(
    hits: &[crate::combat::ActorHit],
    pushes: &[crate::combat::ActorPush],
    held: &HashMap<u32, f32>,
) -> HashMap<u32, Vec<AnimEvent>> {
    let mut out: HashMap<u32, Vec<AnimEvent>> = HashMap::new();
    for hit in hits.iter().filter(|h| !h.died || held.contains_key(&h.form_id)) {
        let part = usize::try_from(hit.location)
            .ok()
            .and_then(|l| fnv_combat::data::BODY_LOCATIONS.get(l))
            .map_or(String::new(), |n| (*n).to_owned());
        let push = pushes.iter().find(|p| p.form_id == hit.form_id);
        let force = push.map_or(0.0, |p| p.dv.iter().map(|v| v * v).sum::<f32>().sqrt());
        let direction = push
            .filter(|_| force > 0.0)
            .map_or([0.0; 3], |p| p.dv.map(|v| v / force));
        let events = out.entry(hit.form_id).or_default();
        events.push(AnimEvent::HitTaken(HitInfo {
            point: push.map_or([0.0; 3], |p| p.point),
            direction,
            force,
            body_part: part.clone(),
            weapon_type: String::new(),
            crippled: hit.part_crippled,
        }));
        if hit.crippled && !part.is_empty() {
            events.push(AnimEvent::LimbCrippled(part));
        }
    }
    out
}

pub fn combat_events(
    prev: Option<CombatCounts>,
    anim: &crate::combat::WeaponAnim,
) -> (Vec<AnimEvent>, CombatCounts) {
    let now = CombatCounts {
        attacks: anim.attacks,
        reloads: anim.reloads,
        reload_rounds: anim.reload_rounds,
    };
    let Some(prev) = prev else {
        return (Vec::new(), now);
    };
    let mut events = Vec::new();
    // A few per frame at most; a counter that jumped further was reset.
    let attacks = now.attacks.wrapping_sub(prev.attacks).min(4);
    for _ in 0..attacks {
        events.push(if anim.swing.is_some() {
            AnimEvent::MeleeStart
        } else {
            AnimEvent::Fire
        });
    }
    let reloads = now.reloads.wrapping_sub(prev.reloads).min(4);
    let rate = if anim.reload_rate > 0.0 {
        anim.reload_rate
    } else {
        1.0
    };
    // A round-by-round reload: its opening clip, then each round the reload clip from its
    // start (its whole length: the next round cuts it short, the last plays on through the
    // close), as for NPCs (`codemod_motion::combat_event`).
    let time = anim.timing.reload_len.map_or(0.0, |len| len / rate);
    let opening = anim.timing.reload_open_len.map_or(time, |len| len / rate);
    for _ in 0..reloads {
        events.push(AnimEvent::ReloadStart(opening));
    }
    let rounds = now.reload_rounds.wrapping_sub(prev.reload_rounds).min(4);
    for _ in 0..rounds {
        events.push(AnimEvent::ReloadStart(time));
    }
    (events, now)
}

/// Frame flags for an actor the engine owns: dead, out cold (ragdolled) or
/// in a conversation [design §6.2; scripted idles, furniture and VATS are not
/// yet detected].
pub fn suspension_flags(dead: bool, out_cold: bool, talking: bool) -> u8 {
    let mut flags = 0;
    if dead {
        flags |= FrameFlags::DEAD;
    }
    if out_cold {
        flags |= FrameFlags::RAGDOLLED;
    }
    if dead || out_cold || talking {
        flags |= FrameFlags::SUSPENDED;
    }
    flags
}

/// [`suspension_flags`] from the script runtime's game state. The player is
/// in a conversation whenever one runs; an actor when it is the speaker.
/// Whether `actor` speaks in the conversation running now.
fn actor_talking(script: Option<&ScriptState>, actor: u32) -> bool {
    script
        .and_then(|s| s.rt.as_ref())
        .and_then(|rt| rt.game.dialogue.as_ref())
        .is_some_and(|c| c.actor == FormId(actor))
}

fn actor_suspension(script: Option<&ScriptState>, actor: u32) -> u8 {
    let Some(g) = script.and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else {
        return 0;
    };
    let a = FormId(actor);
    let talking = g
        .dialogue
        .as_ref()
        .is_some_and(|c| actor == PLAYER || c.actor == a);
    suspension_flags(g.is_dead(a), g.is_out_cold(a), talking)
}

/// Each mod's claimed actors, by mod id.
pub fn claims_by_mod(claims: &[PoseClaimInfo]) -> BTreeMap<String, Vec<u32>> {
    let mut out: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for claim in claims.iter().filter(|c| c.owner.tier == TierKind::Gameplay) {
        let actors = out.entry(claim.owner.mod_id.to_string()).or_default();
        if !actors.contains(&claim.actor) {
            actors.push(claim.actor);
        }
    }
    out
}

/// An NPC's root yaw: its body's heading when it is known, else the way it
/// walks (0 standing).
pub fn npc_yaw(body: &crate::phys::NpcBody, heading: Option<f32>) -> f32 {
    let [vx, vy] = body.velocity;
    heading.unwrap_or(if vx.hypot(vy) > 1.0 { vx.atan2(vy) } else { 0.0 })
}

/// A walked actor's frame. Its wanted velocity is what its walking system
/// asked for this step; it faces its body's heading ([`npc_yaw`]).
fn npc_frame(
    actor: u32,
    body: &crate::phys::NpcBody,
    lod: u8,
    weapon: Option<&(String, bool)>,
    heading: Option<f32>,
) -> ActorFrameIn {
    let [vx, vy] = body.velocity;
    let moving = vx.hypot(vy) > 1.0;
    let yaw = npc_yaw(body, heading);
    let ch = &body.ch;
    let stance = if ch.swimming {
        Stance::Swim
    } else if !ch.grounded {
        Stance::Airborne
    } else if body.sneak_crouch {
        Stance::Sneak
    } else {
        Stance::Stand
    };
    let mut actions = 0;
    if body.jump {
        actions |= ActionFlags::JUMP;
    }
    ActorFrameIn {
        actor,
        lod,
        root: RootTransform { pos: ch.feet, yaw },
        velocity: [ch.velocity[0], ch.velocity[1], ch.vertical_speed],
        ground: GroundSample {
            grounded: ch.grounded,
            ..Default::default()
        },
        intent: Intent {
            desired_velocity: [vx, vy, 0.0],
            desired_facing: yaw,
            stance,
            speed_class: if moving {
                SpeedClass::Walk
            } else {
                SpeedClass::Idle
            },
            actions: ActionFlags(actions),
            weapon_type: weapon.map_or(String::new(), |(t, _)| t.clone()),
            weapon_drawn: weapon.is_some_and(|&(_, drawn)| drawn),
            ..Default::default()
        },
        speed_mult: 1.0,
        ..Default::default()
    }
}

/// The frame of an NPC standing without a walking body at `feet` (the
/// residents keep a body only while they walk one): on the ground, still,
/// facing `heading`, wishing nothing.
fn npc_standing_frame(
    actor: u32,
    feet: [f32; 3],
    lod: u8,
    weapon: Option<&(String, bool)>,
    heading: Option<f32>,
) -> ActorFrameIn {
    let yaw = heading.unwrap_or(0.0);
    ActorFrameIn {
        actor,
        lod,
        root: RootTransform { pos: feet, yaw },
        ground: GroundSample {
            grounded: true,
            ..Default::default()
        },
        intent: Intent {
            desired_facing: yaw,
            stance: Stance::Stand,
            speed_class: SpeedClass::Idle,
            weapon_type: weapon.map_or(String::new(), |(t, _)| t.clone()),
            weapon_drawn: weapon.is_some_and(|&(_, drawn)| drawn),
            ..Default::default()
        },
        speed_mult: 1.0,
        ..Default::default()
    }
}

/// Whether a mod's root motion of velocity `v` carries an NPC this frame:
/// one the residents do not walk (`walked` false), moving at [`CARRY_FROM`]
/// or more, or carried already (`was`, the seconds since it last did) and
/// slow for less than [`CARRY_HOLD`]. The seconds since it last moved at
/// [`CARRY_FROM`], or none when it is not carried.
pub fn carry_step(walked: bool, v: [f32; 2], was: Option<f32>, dt: f32) -> Option<f32> {
    if walked {
        return None;
    }
    if v[0].hypot(v[1]) >= CARRY_FROM {
        return Some(0.0);
    }
    was.map(|slow| slow + dt).filter(|&slow| slow < CARRY_HOLD)
}

/// The root motion to use for `actor`: from its best pose owner that also
/// holds a `mod-displacement` movement claim on it and returned an output.
/// One mod's motion result for an actor: the displacement, whether it passes
/// through, and the first-person view's offset (`motion-out`).
type MotionResult = ([f32; 3], bool, Option<[f32; 2]>);

fn pick_root_motion<T: Copy>(
    claims: &[PoseClaimInfo],
    movement: &[MovementClaimInfo],
    outputs: &HashMap<(String, u32), T>,
    actor: u32,
) -> Option<T> {
    pose_owners(claims, actor).into_iter().find_map(|owner| {
        let moves = movement.iter().any(|m| {
            m.owner.mod_id == owner.owner.mod_id
                && m.actor == actor
                && m.mode == RootMotionMode::ModDisplacement
        });
        moves
            .then(|| {
                outputs
                    .get(&(owner.owner.mod_id.to_string(), actor))
                    .copied()
            })
            .flatten()
    })
}

/// `on-motion-prepare`, before the movement step: one call per mod with every
/// claimed actor in range (the player, and actors another system walks), then
/// each actor's root motion from its best owner goes to the step through
/// [`RootMotionOverride`].
#[allow(clippy::too_many_arguments)]
pub fn motion_prepare(
    time: Res<Time>,
    script: Option<Res<ScriptState>>,
    bridge: Option<Res<Phase4aBridge>>,
    intent: Res<MoveIntent>,
    speeds: Res<MoveSpeeds>,
    player: Res<Player>,
    control: Option<Res<crate::control::PlayerControl>>,
    (weapon, combat): (
        Option<Res<crate::combat::WeaponAnim>>,
        Option<Res<crate::combat::Combat>>,
    ),
    (mut hits, mut pushes): (
        MessageReader<crate::combat::ActorHit>,
        MessageReader<crate::combat::ActorPush>,
    ),
    (mut phys, mut frame, mut root): (
        ResMut<PhysState>,
        ResMut<MotionFrame>,
        ResMut<RootMotionOverride>,
    ),
    sprinting: PlayerExtras<'_>,
) {
    let (stance_motion, sprint_tuning, mut feedback) = sprinting;
    let sprinting = (stance_motion, sprint_tuning);
    root.player = None;
    root.player_pass = None;
    root.player_view = None;
    root.npcs.clear();
    root.carried.clear();
    let hits: Vec<_> = hits.read().copied().collect();
    let pushes: Vec<_> = pushes.read().copied().collect();
    let mut hit_events = hit_events(&hits, &pushes, &frame.death_holds);
    if let Some(f) = feedback.as_deref_mut() {
        let mine = player_hit_events(&std::mem::take(&mut f.player_hits_for_mods));
        if !mine.is_empty() {
            hit_events.entry(PLAYER).or_default().extend(mine);
        }
    }
    for (actor, event) in std::mem::take(&mut frame.combat_in) {
        if actor != PLAYER {
            hit_events.entry(actor).or_default().push(event);
        }
    }
    frame.tick = frame.tick.wrapping_add(1);
    frame.held.clear();
    frame.keys.clear();
    frame.rig.clear();
    frame.debug.clear();
    frame.suspended.clear();
    frame.spent = Duration::ZERO;
    frame.dt = time.delta_secs();
    frame.prepared_root.clear();
    if frame.capture_request.is_some() || frame.capture_left.is_some() {
        if let Some(h) = script.as_deref().and_then(crate::codemods::visual_host) {
            step_capture(
                &mut frame,
                &mut h.lock().unwrap_or_else(PoisonError::into_inner),
            );
        }
    }
    let Some(bridge) = bridge.filter(|b| b.has_claims()) else {
        return;
    };
    frame.budget = bridge.budget();
    let Some(host) = script.as_deref().and_then(crate::codemods::visual_host) else {
        return;
    };
    if frame.dt <= 0.0 {
        return;
    }
    let claims = bridge.pose_claims();
    let movement = bridge.movement_claims();
    let first_person = !control.as_deref().is_some_and(|c| c.own_third_person());
    let sprint = sprinting
        .0
        .as_deref()
        .zip(sprinting.1.as_deref())
        .map_or((0.0, 1.0), |(s, t)| (s.sprint_share, t.speed));
    let mut player_input = player_frame(&intent, *speeds, &player, &phys, first_person, sprint);
    // Drawn until the put-away clip is over, so a mod keeps the arms on the
    // game's clip for it (the weapon is put away the moment it is asked).
    player_input.intent.weapon_drawn = control.as_deref().is_some_and(|c| c.weapon_out)
        || weapon.as_deref().is_some_and(|w| w.holstering);
    if let Some(c) = control.as_deref() {
        (player_input.intent.look_target, player_input.intent.aim_target) =
            view_targets(c, &player);
    }
    if let Some(c) = combat.as_deref() {
        player_input.intent.weapon_type = weapon_prefix(&c.forms, c.player_weapon()).to_owned();
    }
    let player_combat = weapon
        .as_deref()
        .map(|w| {
            let (events, counts) = combat_events(frame.player_counts, w);
            frame.player_counts = Some(counts);
            events
        })
        .unwrap_or_default();
    // Every claimed actor in range, once.
    let mut inputs: HashMap<u32, ActorFrameIn> = HashMap::new();
    let mut unsent: HashMap<u32, &'static str> = HashMap::new();
    for actor in claims.iter().map(|c| c.actor) {
        if inputs.contains_key(&actor) {
            continue;
        }
        let (mut input, runs) = if actor == PLAYER {
            (player_input.clone(), true)
        } else {
            let body = phys.npcs.get(&actor);
            // No walking body: standing where it is drawn.
            let Some(f) = body.map(|b| b.ch.feet).or_else(|| frame.npc_feet.get(&actor).copied()) else {
                unsent.insert(actor, "it has no walking body and is not drawn");
                continue;
            };
            let d = (f[0] - player.feet[0]).hypot(f[1] - player.feet[1]);
            let Some(lod) = lod_for(d) else {
                unsent.insert(actor, "it is out of the motion range");
                continue;
            };
            let (weapon, heading) = (frame.npc_weapons.get(&actor), frame.npc_headings.get(&actor).copied());
            let mut input = match body {
                Some(body) => npc_frame(actor, body, lod, weapon, heading),
                None => npc_standing_frame(actor, f, lod, weapon, heading),
            };
            input.intent.look_target = frame.npc_looks.get(&actor).copied();
            (input, lod_runs(lod, frame.tick, actor))
        };
        let busy = frame.busy(actor);
        let mut suspension = actor_suspension(script.as_deref(), actor) | if busy { FrameFlags::SUSPENDED } else { 0 };
        // Killed and held: the mod plays its death on the rig (`set-death-hold`).
        if frame.death_held.contains(&actor) {
            suspension &= !FrameFlags::SUSPENDED;
        }
        let scripted = busy && suspension & (FrameFlags::DEAD | FrameFlags::RAGDOLLED) == 0 && !actor_talking(script.as_deref(), actor);
        input.flags.0 |= suspension;
        if frame.stunned.contains(&actor) {
            input.flags.0 |= FrameFlags::RAGDOLLED;
        }
        if suspension & FrameFlags::SUSPENDED != 0 {
            frame.suspended.insert(actor);
        }
        // Events are seen every frame and wait while LOD holds the actor.
        let (events, seen) = derive_events_scripted(frame.seen.get(&actor), &input, scripted);
        frame.seen.insert(actor, seen);
        let pending = frame.pending.entry(actor).or_default();
        pending.extend(events);
        if actor == PLAYER {
            pending.extend(player_combat.iter().cloned());
        }
        pending.extend(hit_events.remove(&actor).unwrap_or_default());
        if !runs {
            frame.held.insert(actor);
            continue;
        }
        input.events = std::mem::take(pending);
        frame.prepared_root.insert(actor, input.root.pos);
        inputs.insert(actor, input);
    }
    for (&actor, &why) in &unsent {
        if frame.unsent.get(&actor) != Some(&why) {
            info!("codemod motion: claimed actor {actor:08X} is not sent: {why}");
        }
    }
    for actor in frame.unsent.keys() {
        if !unsent.contains_key(actor) {
            info!("codemod motion: claimed actor {actor:08X} is sent again");
        }
    }
    frame.unsent = unsent;
    let claimed: HashSet<u32> = claims.iter().map(|c| c.actor).collect();
    for actor in frame.claimed.difference(&claimed) {
        info!("codemod motion: actor {actor:08X} is no longer claimed");
    }
    frame.claimed = claimed;
    // Held actors keep last frame's root motion; actors gone out of range
    // forget theirs.
    let MotionFrame {
        last_root,
        held,
        seen,
        pending,
        suspended,
        ..
    } = &mut *frame;
    let in_range = |a: &u32| inputs.contains_key(a) || held.contains(a);
    last_root.retain(|a, _| in_range(a));
    seen.retain(|a, _| in_range(a));
    pending.retain(|a, _| in_range(a));
    for &actor in held.iter() {
        if suspended.contains(&actor) {
            continue;
        }
        if let Some(&v) = last_root.get(&actor) {
            root.npcs.insert(actor, v);
        }
    }
    if inputs.is_empty() {
        return;
    }
    let dt = frame.dt;
    let mut displacements: HashMap<(String, u32), MotionResult> = HashMap::new();
    {
        let phys_cell = std::cell::RefCell::new(&mut *phys);
        let queries = crate::codemod_p2b::ScriptTickPhase2bQueries::new(&phys_cell, &[], 0, None);
        let mut host = host.lock().unwrap_or_else(PoisonError::into_inner);
        for (mod_id, actors) in claims_by_mod(&claims) {
            let mut batch = Vec::new();
            for actor in actors {
                let Some(base) = inputs.get(&actor) else {
                    continue;
                };
                let mut input = base.clone();
                input.state = frame
                    .states
                    .get(&(mod_id.clone(), actor))
                    .cloned()
                    .unwrap_or_default();
                let (skeleton_id, skeleton) = frame.skeleton_for(&mod_id, actor);
                input.skeleton_id = skeleton_id;
                input.skeleton = skeleton;
                batch.push(input);
            }
            if batch.is_empty() {
                continue;
            }
            let started = Instant::now();
            let budget = frame.remaining();
            let sent = batch.len();
            let result = crate::codemod_p2b::with_live_phase2b_queries(&queries, || {
                host.motion_prepare(&mod_id, dt, batch, budget)
            });
            let took = started.elapsed();
            frame.spent += took;
            frame.record_prepare(&mod_id, sent, took);
            match result {
                Ok(prepared) => {
                    frame.fallbacks += prepared.refused.len() as u64;
                    for refused in &prepared.refused {
                        debug!("codemod[{mod_id}]: motion output refused: {refused}");
                    }
                    for out in prepared.outputs {
                        displacements.insert(
                            (mod_id.clone(), out.actor),
                            (out.displacement, out.pass_through, out.view_offset()),
                        );
                        frame.states.insert((mod_id.clone(), out.actor), out.state);
                    }
                    frame.take_keys(&mod_id, prepared.keys);
                    frame.take_rig(&mod_id, prepared.rig);
                    frame.take_debug(&mod_id, prepared.debug);
                }
                Err(fnv_codemod::MotionCallError::NoMotionTier) => {}
                Err(e) => {
                    frame.fallbacks += 1;
                    if matches!(e, fnv_codemod::MotionCallError::Stopped(_)) {
                        frame.forget_mod(&mod_id);
                    }
                    debug!("codemod[{mod_id}]: motion prepare: {e}");
                }
            }
        }
    }
    let mut carried: HashMap<u32, f32> = HashMap::new();
    for &actor in inputs.keys() {
        let root_motion = (!frame.suspended.contains(&actor))
            .then(|| pick_root_motion(&claims, &movement, &displacements, actor))
            .flatten();
        let Some((d, pass, view)) = root_motion else {
            frame.last_root.remove(&actor);
            continue;
        };
        let v = [d[0] / dt, d[1] / dt];
        frame.last_root.insert(actor, v);
        if actor == PLAYER {
            root.player = Some(v);
            root.player_pass = pass.then_some(d);
            root.player_view = view;
        } else {
            root.npcs.insert(actor, v);
            // Standing without a walking body (or carried already): the
            // residents carry it while the motion moves it.
            let was = frame.mod_carried.get(&actor).copied();
            let walked = phys.npcs.contains_key(&actor) && was.is_none();
            if let Some(slow) = carry_step(walked, v, was, dt) {
                root.carried.insert(actor, [d[0], d[1]]);
                carried.insert(actor, slow);
            }
        }
    }
    for actor in carried.keys().filter(|a| !frame.mod_carried.contains_key(a)) {
        info!("codemod motion: a mod's root motion carries actor {actor:08X}, standing: it gets a character");
    }
    frame.mod_carried = carried;
}

/// Start an asked-for motion capture, count its time down, and finish it
/// (record and replay, `fnv_codemod::motion_capture`). Skeletons are sent
/// again at its start, so the capture holds them.
fn step_capture(frame: &mut MotionFrame, host: &mut fnv_codemod::Host) {
    if let Some(secs) = frame.capture_request.take() {
        if host.start_motion_capture() {
            info!("codemod motion capture: recording {secs:.0} s");
            frame.capture_left = Some(secs);
            frame.sent_skeleton.clear();
        }
    }
    let Some(left) = frame.capture_left.as_mut() else {
        return;
    };
    *left -= frame.dt;
    if *left <= 0.0 {
        frame.capture_left = None;
        frame.finished_capture = host.finish_motion_capture();
    }
}

/// Stunned actors ([`MotionFrame::stunned`]) do not walk: their root motion
/// is held at zero, whoever asked for it.
pub fn hold_stunned(
    frame: Res<MotionFrame>,
    mut root: ResMut<RootMotionOverride>,
    control: Option<ResMut<crate::control::PlayerControl>>,
) {
    hold_still(&frame.stunned, &mut root);
    if frame.stunned.contains(&PLAYER) {
        if let Some(mut c) = control {
            hold_hands(&mut c);
        }
    }
}

/// A stunned player cannot fire, swing, reload or swap ammunition (design
/// §6.5, §24): the controls combat reads this frame are taken back, as a
/// held object takes the trigger (`crate::grab`). The weapon stays out.
fn hold_hands(c: &mut crate::control::PlayerControl) {
    c.trigger = false;
    c.reload = false;
    c.ammo_swap = false;
    c.aiming = false;
}

fn hold_still(stunned: &HashSet<u32>, root: &mut RootMotionOverride) {
    for &actor in stunned {
        if actor == PLAYER {
            root.player = Some([0.0, 0.0]);
            root.player_pass = None;
            root.player_view = None;
        } else {
            root.npcs.insert(actor, [0.0, 0.0]);
            root.carried.remove(&actor);
        }
    }
}

/// Whether a code mod holds a pose claim on the player: the mod poses the body,
/// so the engine's own lean into starts, stops and turns stands aside
/// (`nvforever::player_body`), and the settings page shows that row as set by a
/// code mod.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerPosedByMod(pub bool);

/// Publishes [`PlayerPosedByMod`] from the claims held.
fn publish_posed(bridge: Option<Res<Phase4aBridge>>, mut posed: ResMut<PlayerPosedByMod>) {
    let now = bridge.is_some_and(|b| b.pose_claims().iter().any(|c| c.actor == PLAYER));
    if posed.0 != now {
        info!(
            "code mods: {}",
            if now {
                "a mod poses the player's body: the engine's lean into moves stands aside"
            } else {
                "the player's body leans into moves as the settings say again"
            }
        );
        posed.0 = now;
    }
}

/// Register the 0.4 resources and the prepare stage. Called by the launch
/// when a 0.4 bridge is attached.
pub fn install(app: &mut App) {
    let capture = std::env::var("NVF_PLAY_TEST_MOTION_CAPTURE")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s > 0.0);
    app.insert_resource(MotionFrame {
        capture_request: capture,
        ..Default::default()
    })
    .init_resource::<RootMotionOverride>()
    .init_resource::<PlayerPosedByMod>()
    .add_systems(Update, publish_posed.before(crate::PlaySet::Input))
    .add_systems(
        Update,
        (motion_prepare, hold_stunned)
            .chain()
            .after(crate::PlaySet::Input)
            .before(crate::PlaySet::Physics),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch};
    use fnv_codemod::owned_handles::OwnedResource;

    fn owner(id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    fn claim(token: u64, actor: u32, priority: u8) -> Phase4aCommand {
        Phase4aCommand::ClaimPose {
            token: HandleToken::new(token).unwrap(),
            actor,
            spec: ClaimSpec {
                priority,
                ..Default::default()
            },
        }
    }

    #[test]
    fn the_player_aims_at_the_view_only_while_aiming_with_the_weapon_out() {
        let mut c = crate::control::PlayerControl::default();
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 64.0,
            feet: [10.0, 20.0, 30.0],
            body_eye: None,
            body_view: None,
            placed: None,
        };
        let (look, aim) = view_targets(&c, &player);
        assert!(look.is_some());
        assert_eq!(aim, None);
        c.aiming = true;
        assert_eq!(view_targets(&c, &player).1, None, "aiming with the weapon away");
        c.weapon_out = true;
        let (look, aim) = view_targets(&c, &player);
        assert_eq!(aim, look);
        let eye = player.eye();
        let d = crate::space::look_dir(0.0, 0.0);
        let at = aim.unwrap();
        for i in 0..3 {
            assert!((at[i] - (eye[i] + d[i] * VIEW_REACH)).abs() < 1e-2);
        }
    }

    #[test]
    fn claims_follow_commands_releases_and_retire() {
        let bridge = Phase4aBridge::new();
        let a = owner("mod-a");
        let b = owner("mod-b");
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: a.clone(),
                command: claim(1, PLAYER, 1),
            },
            Phase4aAction::Command {
                owner: b.clone(),
                command: claim(2, PLAYER, 9),
            },
            Phase4aAction::Command {
                owner: a.clone(),
                command: Phase4aCommand::ClaimMovement {
                    token: HandleToken::new(3).unwrap(),
                    actor: PLAYER,
                    mode: RootMotionMode::ModDisplacement,
                },
            },
        ]);
        let owners = pose_owners(&bridge.pose_claims(), PLAYER);
        assert_eq!(owners.len(), 2);
        assert_eq!(&*owners[0].owner.mod_id, "mod-b", "higher priority first");
        assert_eq!(bridge.movement_claims().len(), 1);

        bridge.apply_actions(&[Phase4aAction::Scope(ScopeEvent::HandlesReleased {
            owner: b.clone(),
            released: vec![(
                HandleToken::new(2).unwrap(),
                OwnedResource::new(HandleKind::PoseClaim, u64::from(PLAYER)),
            )],
        })]);
        assert_eq!(bridge.pose_claims().len(), 1);

        bridge.apply_actions(&[Phase4aAction::Scope(ScopeEvent::OwnerRetired {
            owner: a.clone(),
            reason: fnv_codemod::RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert!(!bridge.has_claims());
    }

    #[test]
    fn batches_and_root_motion_follow_the_best_owner() {
        let bridge = Phase4aBridge::new();
        let (a, b) = (owner("mod-a"), owner("mod-b"));
        const NPC: u32 = 0x801;
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: a.clone(),
                command: claim(1, PLAYER, 1),
            },
            Phase4aAction::Command {
                owner: a.clone(),
                command: claim(2, NPC, 1),
            },
            Phase4aAction::Command {
                owner: b.clone(),
                command: claim(3, NPC, 9),
            },
            Phase4aAction::Command {
                owner: a.clone(),
                command: Phase4aCommand::ClaimMovement {
                    token: HandleToken::new(4).unwrap(),
                    actor: NPC,
                    mode: RootMotionMode::ModDisplacement,
                },
            },
        ]);
        let claims = bridge.pose_claims();
        let by_mod = claims_by_mod(&claims);
        assert_eq!(by_mod["mod-a"], [PLAYER, NPC]);
        assert_eq!(by_mod["mod-b"], [NPC]);
        let movement = bridge.movement_claims();
        let mut outputs = HashMap::new();
        outputs.insert(("mod-a".to_string(), NPC), ([1.0, 2.0, 0.0], false));
        outputs.insert(("mod-b".to_string(), NPC), ([9.0, 9.0, 0.0], true));
        // mod-b poses the NPC first but holds no movement claim: mod-a moves it.
        assert_eq!(
            pick_root_motion(&claims, &movement, &outputs, NPC),
            Some(([1.0, 2.0, 0.0], false))
        );
        assert_eq!(pick_root_motion(&claims, &movement, &outputs, PLAYER), None);
    }

    #[test]
    fn lod_follows_distance_and_staggers() {
        assert_eq!(lod_for(0.0), Some(0));
        assert_eq!(lod_for(LOD_NEAR + 1.0), Some(1));
        assert_eq!(lod_for(LOD_MID + 1.0), Some(2));
        assert_eq!(lod_for(MOTION_RANGE + 1.0), None);
        let runs = |lod, actor| (0..8).filter(|&t| lod_runs(lod, t, actor)).count();
        assert_eq!(runs(0, 7), 8);
        assert_eq!(runs(1, 7), 4);
        assert_eq!(runs(2, 7), 2);
        // Two actors at LOD 2 with neighbouring references run on different frames.
        assert!((0..4).all(|t| !(lod_runs(2, t, 8) && lod_runs(2, t, 9))));
    }

    #[test]
    fn suspension_flags_mark_what_the_engine_owns() {
        assert_eq!(suspension_flags(false, false, false), 0);
        let talking = FrameFlags(suspension_flags(false, false, true));
        assert!(talking.contains(FrameFlags::SUSPENDED));
        assert!(!talking.contains(FrameFlags::DEAD));
        let dead = FrameFlags(suspension_flags(true, false, false));
        assert!(dead.contains(FrameFlags::SUSPENDED) && dead.contains(FrameFlags::DEAD));
        let cold = FrameFlags(suspension_flags(false, true, false));
        assert!(cold.contains(FrameFlags::SUSPENDED) && cold.contains(FrameFlags::RAGDOLLED));
    }

    #[test]
    fn an_npc_busy_with_the_engines_own_animation_is_suspended_as_scripted() {
        let mut f = ActorFrameIn::default();
        let (_, seen) = derive_events_scripted(None, &f, false);
        f.flags = FrameFlags(FrameFlags::SUSPENDED);
        let (events, seen) = derive_events_scripted(Some(&seen), &f, true);
        assert_eq!(events, [AnimEvent::PoseSuspended(SuspendReason::Scripted)]);
        f.flags = FrameFlags(0);
        let (events, _) = derive_events_scripted(Some(&seen), &f, false);
        assert_eq!(events, [AnimEvent::PoseResumed]);
    }

    #[test]
    fn an_npc_down_in_its_rig_or_rising_is_not_suspended_by_the_engines_idle() {
        let mut frame = MotionFrame::default();
        frame.npc_busy.insert(7);
        assert!(frame.busy(7));
        frame.rising.insert(7);
        assert!(!frame.busy(7), "a cower does not hold an actor getting up");
        frame.npc_busy.insert(PLAYER);
        assert!(!frame.busy(PLAYER));
    }

    #[test]
    fn an_npc_standing_without_a_walking_body_is_sent_still_where_it_stands() {
        let weapon = ("1hp".to_string(), true);
        let f = npc_standing_frame(7, [10.0, 20.0, 30.0], 0, Some(&weapon), Some(1.5));
        assert_eq!((f.actor, f.root.pos, f.root.yaw), (7, [10.0, 20.0, 30.0], 1.5));
        assert!(f.ground.grounded);
        assert_eq!(f.intent.desired_velocity, [0.0; 3]);
        assert_eq!((f.intent.stance, f.intent.speed_class), (Stance::Stand, SpeedClass::Idle));
        assert!(f.intent.weapon_drawn && f.intent.weapon_type == "1hp");
    }

    #[test]
    fn a_mods_root_motion_carries_only_an_npc_the_residents_do_not_walk() {
        assert_eq!(carry_step(false, [30.0, 0.0], None, 0.1), Some(0.0));
        assert_eq!(carry_step(true, [30.0, 0.0], None, 0.1), None, "a walked NPC's body is its walk's");
        assert_eq!(carry_step(false, [3.0, 4.0], None, 0.1), None, "a standing NPC's drift carries nothing");
        // Carried, slow a moment: still carried, until it has been slow a while.
        assert_eq!(carry_step(false, [3.0, 4.0], Some(0.0), 0.1), Some(0.1));
        assert_eq!(carry_step(false, [3.0, 4.0], Some(0.25), 0.1), None);
        let mut root = RootMotionOverride::default();
        root.carried.insert(7, [1.0, 0.0]);
        hold_still(&HashSet::from([7]), &mut root);
        assert!(root.carried.is_empty(), "a stunned NPC is not carried");
    }

    #[test]
    fn a_mod_reads_the_share_of_the_budget_its_calls_took() {
        let mut frame = MotionFrame {
            budget: Duration::from_millis(4),
            ..Default::default()
        };
        assert_eq!(frame.load("m"), 0.0, "none before a frame is measured");
        frame.record_prepare("m", 4, Duration::from_micros(2000));
        frame.record_finalize("m", Duration::from_micros(1000));
        assert!((frame.load("m") - 0.75).abs() < 1e-6);
        let bridge = Phase4aBridge::default();
        assert_eq!(bridge.motion_load("m"), None);
        bridge.set_motion_load("m", frame.load("m"));
        assert_eq!(bridge.motion_load("m"), Some(0.75));
        assert_eq!(bridge.motion_load("other"), None);
    }

    #[test]
    fn stats_average_both_stages_per_actor() {
        let mut frame = MotionFrame::default();
        frame.record_prepare("m", 4, Duration::from_micros(300));
        frame.record_finalize("m", Duration::from_micros(100));
        let s = &frame.stats["m"];
        assert_eq!(
            (s.avg_us.round(), s.peak_us.round(), s.frames),
            (400.0, 400.0, 1)
        );
        assert_eq!(s.per_actor_us().round(), 100.0);
        frame.record_prepare("m", 4, Duration::from_micros(100));
        frame.record_finalize("m", Duration::from_micros(100));
        let s = &frame.stats["m"];
        assert_eq!((s.avg_us.round(), s.peak_us.round()), (390.0, 400.0));
        frame.record_prepare("m", 2, Duration::from_micros(100));
        frame.record_finalize("m", Duration::from_micros(100));
        assert_eq!(
            frame.summary(),
            ["codemod[m] motion: 3 frames, 267 us a frame on average, peak 400 us; 3.3 actors a frame on average, up to 4; 80 us per actor and frame; prepare 167 us and finalize 100 us a frame on average"]
        );
    }

    #[test]
    fn game_clips_are_sampled_from_their_start() {
        use fnv_nif::anim::{Channel, TransformTrack};
        let mut clip = nvf_assets::anim_play::Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
        clip.name = "Idle".into();
        clip.start = 1.0;
        clip.stop = 1.5;
        clip.cycle_type = 2;
        let half_turn = std::f32::consts::FRAC_1_SQRT_2;
        clip.tracks = vec![(
            "Bip01 Head".into(),
            Arc::new(TransformTrack {
                translation: Channel::Static(None),
                // w, x, y, z: 90° about Z.
                rotation: Channel::Static(Some([half_turn, 0.0, 0.0, half_turn])),
                euler: None,
                scale: Channel::Static(None),
                per_cycle: None,
            }),
        )];
        clip.text_keys = vec![(1.25, "hit".into())];
        let g = sample_game_clip(&clip);
        assert_eq!((g.name.as_str(), g.length, g.rate, g.looping), ("Idle", 0.5, 30.0, false));
        assert_eq!(g.tracks.len(), 1);
        let head = &g.tracks[0];
        assert_eq!(head.rotations.len(), 16, "0 to 0.5 s at 30 a second, both ends");
        let [x, y, z, w] = head.rotations[0];
        assert!(x.abs() < 1e-6 && y.abs() < 1e-6 && (z - half_turn).abs() < 1e-5 && (w - half_turn).abs() < 1e-5);
        assert!(head.positions.is_empty(), "no translation keys: none sent");
        assert_eq!(g.text_keys, vec![(0.25, "hit".to_owned())]);
    }

    #[test]
    fn a_stunned_player_cannot_fire_or_reload() {
        let mut app = App::new();
        app.insert_resource(MotionFrame::default())
            .init_resource::<RootMotionOverride>()
            .insert_resource(crate::control::PlayerControl {
                trigger: true,
                reload: true,
                ammo_swap: true,
                weapon_out: true,
                ..Default::default()
            })
            .add_systems(Update, hold_stunned);
        app.update();
        let c = app.world().resource::<crate::control::PlayerControl>();
        assert!(c.trigger && c.reload, "not stunned: the controls stand");
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .stunned
            .insert(PLAYER);
        app.update();
        let c = app.world().resource::<crate::control::PlayerControl>();
        assert!(!c.trigger && !c.reload && !c.ammo_swap);
        assert!(c.weapon_out, "the weapon stays out");
        assert_eq!(
            app.world().resource::<RootMotionOverride>().player,
            Some([0.0, 0.0])
        );
    }

    #[test]
    fn weapon_types_are_the_animation_prefixes() {
        let mut forms = fnv_combat::CombatForms::default();
        let gun = FormId(0x1000);
        let odd = FormId(0x1001);
        forms.weapons.insert(
            gun,
            fnv_combat::data::WeaponStats {
                anim_type: Some("Rifle - Automatic (2 Hand)".into()),
                ..Default::default()
            },
        );
        forms.weapons.insert(
            odd,
            fnv_combat::data::WeaponStats {
                anim_type: Some("Not a type".into()),
                ..Default::default()
            },
        );
        assert_eq!(weapon_prefix(&forms, Some(gun)), "2ha");
        assert_eq!(weapon_prefix(&forms, Some(odd)), "h2h");
        assert_eq!(weapon_prefix(&forms, None), "h2h");
    }

    #[test]
    fn events_follow_changes_between_frames() {
        let mut f = ActorFrameIn::default();
        let (none, seen) = derive_events(None, &f);
        assert!(none.is_empty(), "the first frame sends none");
        // Airborne and falling, then landed, crouched, drawn and jumping.
        f.ground.grounded = false;
        f.velocity[2] = -400.0;
        let (_, seen) = derive_events(Some(&seen), &f);
        f.ground.grounded = true;
        f.velocity[2] = 0.0;
        f.intent.stance = Stance::Sneak;
        f.intent.weapon_drawn = true;
        f.intent.weapon_type = "1hp".into();
        f.intent.actions = ActionFlags(ActionFlags::JUMP);
        let (events, seen) = derive_events(Some(&seen), &f);
        assert_eq!(
            events,
            [
                AnimEvent::Equip("1hp".into()),
                AnimEvent::Jump,
                AnimEvent::Land(400.0),
                AnimEvent::SneakOn,
            ]
        );
        // Held flags do not repeat.
        let (events, seen) = derive_events(Some(&seen), &f);
        assert!(events.is_empty(), "{events:?}");
        // Killed: suspended for death, then the death itself.
        f.flags = FrameFlags(suspension_flags(true, false, false));
        let (events, seen) = derive_events(Some(&seen), &f);
        assert_eq!(
            events,
            [
                AnimEvent::PoseSuspended(SuspendReason::Dead),
                AnimEvent::Death
            ]
        );
        f.flags = FrameFlags(0);
        let (events, _) = derive_events(Some(&seen), &f);
        assert_eq!(events, [AnimEvent::PoseResumed]);
    }

    #[test]
    fn combat_counts_become_events() {
        let mut anim = crate::combat::WeaponAnim::default();
        let (events, counts) = combat_events(None, &anim);
        assert!(events.is_empty());
        anim.attacks = 2;
        anim.reloads = 1;
        anim.reload_rate = 2.0;
        anim.timing.reload_len = Some(3.0);
        let (events, counts) = combat_events(Some(counts), &anim);
        assert_eq!(
            events,
            [
                AnimEvent::Fire,
                AnimEvent::Fire,
                AnimEvent::ReloadStart(1.5)
            ]
        );
        // Round by round: the opening clip, then the reload clip each round.
        anim.timing.reload_open_len = Some(1.0);
        anim.reloads = 2;
        let (events, counts) = combat_events(Some(counts), &anim);
        assert_eq!(events, [AnimEvent::ReloadStart(0.5)]);
        anim.reload_rounds = 1;
        let (events, counts) = combat_events(Some(counts), &anim);
        assert_eq!(events, [AnimEvent::ReloadStart(1.5)]);
        anim.attacks = 3;
        anim.swing = Some("attackleft_b".into());
        let (events, _) = combat_events(Some(counts), &anim);
        assert_eq!(events, [AnimEvent::MeleeStart]);
    }

    #[test]
    fn rigs_follow_commands_releases_and_retire() {
        let bridge = Phase4aBridge::new();
        let (a, b) = (owner("mod-a"), owner("mod-b"));
        let tok = |n| HandleToken::new(n).unwrap();
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: a.clone(),
                command: Phase4aCommand::CreateRig {
                    token: tok(1),
                    actor: 7,
                },
            },
            Phase4aAction::Command {
                owner: a.clone(),
                command: Phase4aCommand::CreateRig {
                    token: tok(2),
                    actor: 5,
                },
            },
            Phase4aAction::Command {
                owner: b.clone(),
                command: Phase4aCommand::CreateRig {
                    token: tok(1),
                    actor: 7,
                },
            },
        ]);
        assert_eq!(
            bridge.rig_actors(),
            vec![5, 7],
            "each actor once, ascending"
        );
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: a.clone(),
            command: Phase4aCommand::DestroyRig { token: tok(2) },
        }]);
        assert_eq!(bridge.rig_actors(), vec![7]);
        bridge.apply_actions(&[Phase4aAction::Scope(ScopeEvent::HandlesReleased {
            owner: b.clone(),
            released: vec![(tok(1), OwnedResource::new(HandleKind::PhysicalRig, 7))],
        })]);
        assert_eq!(bridge.rig_actors(), vec![7], "mod-a's rig on 7 stays");
        bridge.apply_actions(&[Phase4aAction::Scope(ScopeEvent::OwnerRetired {
            owner: a.clone(),
            reason: fnv_codemod::RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert!(bridge.rig_actors().is_empty());

        let layout = RigInfo {
            bodies: vec!["Bip01 Pelvis".into()],
            parents: vec![-1],
            masses: vec![12.0],
        };
        bridge.set_rig_layout(7, Some(layout.clone()));
        let state = RigBodyState {
            body: 0,
            pos: [1.0, 2.0, 3.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            lin_vel: [0.0; 3],
            ang_vel: [0.0; 3],
        };
        bridge.set_rig_body_states(7, vec![state]);
        let balance = RigBalance { center: [0.0, 0.0, 40.0], mass: 70.0, ..Default::default() };
        bridge.set_rig_balance(7, balance.clone());
        assert_eq!(bridge.rig_balance(7), Some(balance));
        assert_eq!(bridge.rig_info(7), Some(layout));
        assert_eq!(bridge.rig_body_states(7), Some(vec![state]));
        bridge.set_rig_layout(7, None);
        assert_eq!(bridge.rig_info(7), None);
        assert_eq!(bridge.rig_body_states(7), None, "states go with the layout");
        assert_eq!(bridge.rig_balance(7), None, "so does the balance");
    }

    #[test]
    fn hits_become_events_with_their_shove() {
        use crate::combat::{ActorHit, ActorPush};
        let hit = |form_id, location, crippled, died| ActorHit {
            form_id,
            died,
            knocked_out: false,
            location,
            crippled,
            part_crippled: crippled,
            torso_crippled: false,
            by: None,
            share: 0.1,
            guard_broken: false,
            weapon: None,
        };
        let pushes = [ActorPush {
            form_id: 7,
            point: [1.0, 2.0, 3.0],
            dv: [0.0, 30.0, 40.0],
        }];
        let out = hit_events(
            &[
                hit(7, 7, true, false),
                hit(8, -1, false, false),
                hit(9, 0, false, true),
            ],
            &pushes,
            &HashMap::new(),
        );
        let AnimEvent::HitTaken(info) = &out[&7][0] else {
            panic!("{:?}", out[&7])
        };
        assert_eq!(info.body_part, "Left Leg 1");
        assert_eq!(info.point, [1.0, 2.0, 3.0]);
        assert!((info.force - 50.0).abs() < 1e-4);
        assert!((info.direction[2] - 0.8).abs() < 1e-5);
        assert_eq!(out[&7][1], AnimEvent::LimbCrippled("Left Leg 1".into()));
        let AnimEvent::HitTaken(none) = &out[&8][0] else {
            panic!()
        };
        assert_eq!((none.body_part.as_str(), none.force), ("", 0.0));
        assert_eq!(out[&8].len(), 1);
        assert!(!out.contains_key(&9), "a killing hit is the death event's");
        // Held, its mod plays the death: told the way the killing hit went.
        let held = hit_events(&[hit(9, 0, false, true)], &[], &HashMap::from([(9, 1.5)]));
        assert!(matches!(&held[&9][..], [AnimEvent::HitTaken(h)] if h.body_part == "Torso"), "{held:?}");
    }

    #[test]
    fn the_players_hits_become_events_with_their_way() {
        use crate::combat::PlayerHitAt;
        let out = player_hit_events(&[
            PlayerHitAt { point: [1.0, 2.0, 3.0], direction: [0.0, 1.0, 0.0], location: 7, part_crippled: true },
            PlayerHitAt { point: [0.0; 3], direction: [0.0; 3], location: -1, part_crippled: false },
        ]);
        let AnimEvent::HitTaken(first) = &out[0] else { panic!("{out:?}") };
        assert_eq!((first.body_part.as_str(), first.point, first.direction, first.force), ("Left Leg 1", [1.0, 2.0, 3.0], [0.0, 1.0, 0.0], 0.0));
        assert_eq!(out[1], AnimEvent::LimbCrippled("Left Leg 1".into()));
        let AnimEvent::HitTaken(second) = &out[2] else { panic!("{out:?}") };
        assert_eq!(second.body_part, "");
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn cache_files_need_a_folder() {
        let bridge = Phase4aBridge::new();
        assert!(
            bridge.read_cache_file("my-mod", "a.bin").is_err(),
            "no folder set"
        );
        let tmp = tempfile::tempdir().unwrap();
        bridge.set_cache_root(tmp.path().to_owned());
        bridge.write_cache_file("my-mod", "a.bin", b"xyz").unwrap();
        assert_eq!(
            bridge
                .read_cache_file("my-mod", "a.bin")
                .unwrap()
                .as_deref(),
            Some(&b"xyz"[..])
        );
    }

    #[test]
    fn stunned_actors_are_held_still() {
        let mut root = RootMotionOverride {
            player: Some([50.0, 0.0]),
            player_pass: Some([1.0, 0.0, 2.0]),
            player_view: Some([20.0, 0.2]),
            npcs: HashMap::from([(7, [10.0, 0.0]), (8, [3.0, 3.0])]),
            ..Default::default()
        };
        hold_still(&HashSet::from([PLAYER, 7]), &mut root);
        assert_eq!(root.player, Some([0.0, 0.0]));
        assert_eq!(root.player_pass, None, "a stunned player passes through nothing");
        assert_eq!(root.player_view, None, "nor dips the view");
        assert_eq!(root.npcs[&7], [0.0, 0.0]);
        assert_eq!(root.npcs[&8], [3.0, 3.0], "others walk on");
    }

    #[test]
    fn rig_commands_of_suspended_actors_are_dropped() {
        let mut frame = MotionFrame::default();
        frame.suspended.insert(2);
        let impulse = |actor| RigCommand::Impulse {
            actor,
            body: 0,
            point: [0.0; 3],
            impulse: [0.0, 0.0, 1.0],
        };
        frame.take_rig("m", vec![impulse(1), impulse(2)]);
        assert_eq!(frame.rig, vec![("m".to_owned(), impulse(1))]);
    }

    #[test]
    fn debug_shapes_are_kept_for_the_frame_and_shown_only_in_dev_mode() {
        let bridge = Phase4aBridge::default();
        assert_eq!(bridge.debug_shown(), Some(false));
        bridge.set_debug_shown(true);
        assert_eq!(bridge.debug_shown(), Some(true));
        let mut frame = MotionFrame::default();
        let line = DebugShape::Line { from: [0.0; 3], to: [1.0; 3], color: [1.0; 4] };
        frame.take_debug("m", vec![line.clone()]);
        assert_eq!(frame.debug, [("m".to_owned(), line)]);
    }

    #[test]
    fn keys_of_suspended_actors_are_dropped() {
        let mut frame = MotionFrame::default();
        frame.suspended.insert(2);
        frame.take_keys("m", vec![(1, AnimKey::Land), (2, AnimKey::Land)]);
        assert_eq!(frame.keys, [("m".to_string(), 1, AnimKey::Land)]);
        assert_eq!(frame.stats["m"].keys, 1);
    }

    #[test]
    fn package_reads_stay_in_the_package() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/clip.bin"), [1, 2, 3]).unwrap();
        let bridge = Phase4aBridge::new();
        assert!(bridge.read_package_file("demo", "data/clip.bin").is_err());
        bridge.register_package_root("demo", dir.path().to_path_buf());
        assert_eq!(
            bridge.read_package_file("demo", "data/clip.bin").unwrap(),
            [1, 2, 3]
        );
        assert!(bridge
            .read_package_file("demo", "data/missing.bin")
            .is_err());
    }

    #[test]
    fn skeleton_info_is_sent_once_per_change() {
        let mut frame = MotionFrame::default();
        assert_eq!(frame.skeleton_for("m", PLAYER), (0, None));
        frame.skeletons.insert(
            PLAYER,
            SkeletonInfo {
                skeleton_id: 5,
                ..Default::default()
            },
        );
        assert!(frame.skeleton_for("m", PLAYER).1.is_some());
        assert_eq!(frame.skeleton_for("m", PLAYER), (5, None));
        assert!(frame.skeleton_for("other", PLAYER).1.is_some());
        frame.skeletons.get_mut(&PLAYER).unwrap().skeleton_id = 6;
        assert!(frame.skeleton_for("m", PLAYER).1.is_some());
        frame.forget_mod("m");
        assert!(frame.skeleton_for("m", PLAYER).1.is_some());
    }

    #[test]
    fn forget_all_clears_sent_skeleton_and_states_across_mods() {
        let mut frame = MotionFrame::default();
        frame.skeletons.insert(
            PLAYER,
            SkeletonInfo {
                skeleton_id: 7,
                ..Default::default()
            },
        );
        const NPC: u32 = 0x801;
        frame.skeletons.insert(
            NPC,
            SkeletonInfo {
                skeleton_id: 9,
                ..Default::default()
            },
        );

        assert!(frame.skeleton_for("mod-a", PLAYER).1.is_some());
        assert!(frame.skeleton_for("mod-b", NPC).1.is_some());
        frame.states.insert(("mod-a".into(), PLAYER), vec![1, 2, 3]);
        frame.states.insert(("mod-b".into(), NPC), vec![4, 5, 6]);
        assert_eq!(frame.skeleton_for("mod-a", PLAYER), (7, None));
        assert_eq!(frame.skeleton_for("mod-b", NPC), (9, None));

        frame.forget_all();
        assert!(frame.sent_skeleton.is_empty());
        assert!(frame.states.is_empty());
        assert!(frame.skeleton_for("mod-a", PLAYER).1.is_some());
        assert!(frame.skeleton_for("mod-b", NPC).1.is_some());
    }

    #[test]
    fn player_frame_reads_intent() {
        let intent = MoveIntent {
            forward: 1.0,
            ..Default::default()
        };
        let speeds = MoveSpeeds {
            walk: 80.0,
            run: 300.0,
        };
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 0.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        };
        let phys = PhysState::default();
        let f = player_frame(&intent, speeds, &player, &phys, false, (0.0, 1.0));
        assert_eq!(f.actor, PLAYER);
        assert_eq!(f.intent.speed_class, SpeedClass::Run);
        let v = f.intent.desired_velocity;
        assert!((v[0].hypot(v[1]) - 300.0).abs() < 1e-3, "{v:?}");
        assert!(!f.flags.contains(FrameFlags::FIRST_PERSON));
        // A full sprint: the run's velocity times the sprint's multiple.
        let f = player_frame(&intent, speeds, &player, &phys, false, (1.0, 1.5));
        assert_eq!(f.intent.speed_class, SpeedClass::Sprint);
        let v = f.intent.desired_velocity;
        assert!((v[0].hypot(v[1]) - 450.0).abs() < 1e-3, "{v:?}");
    }

    #[test]
    fn a_stick_reports_its_push_and_the_speeds() {
        let speeds = MoveSpeeds {
            walk: 80.0,
            run: 300.0,
        };
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 0.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        };
        let phys = PhysState::default();
        let frame = |forward: f32, walk: bool, walk_by_push: bool| {
            let intent = MoveIntent {
                forward,
                walk,
                walk_by_push,
                ..Default::default()
            };
            player_frame(&intent, speeds, &player, &phys, false, (0.0, 1.0)).intent
        };
        assert_eq!(frame(1.0, false, false).analog, None, "keys: no push");
        // Pushed 0.4: the engine walks, a full push would run.
        let i = frame(0.4, true, true);
        assert_eq!(i.speed_class, SpeedClass::Walk);
        let a = i.analog.expect("a push");
        assert!((a.push - 0.4).abs() < 1e-6);
        assert!((a.walk_speed - 80.0).abs() < 1e-3 && (a.full_speed - 300.0).abs() < 1e-3);
        // The Run key's walk: a full push walks too.
        let a = frame(0.8, true, false).analog.expect("a push");
        assert!((a.full_speed - 80.0).abs() < 1e-3);
    }
}

