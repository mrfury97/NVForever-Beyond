//! Code Mods API 0.4 — Cut 4A (Pillars 1–3):
//! - Pillar 1 (`audio.radio`): Zero-ESP Pip-Boy radio stations, transmitter falloff,
//!   DJ commentary queues, and adaptive phase-locked multi-stem music layers.
//! - Pillar 2 (`combat.vats`, `camera.cinematic`): Custom VATS weakpoints on actors,
//!   vehicles, and skinned rigs; declarative multi-track cutscene sequencer with
//!   `Esc` skip and guaranteed state restore.
//! - Pillar 3 (`world.destruct`): Destructible props, fracture stages, bounded
//!   Rapier debris chunks, and collision/navmesh updates on breach.

use crate::modifiers::OwnerScope;
use crate::owned_handles::{HandleToken, OwnedResource};
use crate::phase2b::BodyVisibility;
use std::sync::Mutex;

pub const MAX_RADIO_TRACKS: usize = 128;
pub const MAX_MUSIC_STEMS: usize = 8;
pub const MAX_CAMERA_KEYFRAMES: usize = 256;
pub const MAX_ACTOR_CUES: usize = 256;
pub const MAX_SUBTITLE_CUES: usize = 256;
pub const MAX_FRACTURE_STAGES: usize = 8;
pub const MAX_DEBRIS_CHUNKS_PER_PROP: u32 = 24;
pub const MAX_ACTIVE_DEBRIS_GLOBAL: usize = 128;
pub const MAX_LABEL_BYTES: usize = 128;
pub const MAX_SUBTITLE_BYTES: usize = 512;
pub const MAX_ASSET_PATH_BYTES: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct RadioTrack {
    pub id: String,
    pub asset: String,
    pub title: String,
    pub artist: Option<String>,
    pub duration_secs: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadioTransmitter {
    pub world_id: u32,
    pub position: [f32; 3],
    pub radius: f32,
    pub static_falloff: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadioStationSpec {
    pub key: String,
    pub name: String,
    pub transmitter: Option<RadioTransmitter>,
    pub tracks: Vec<RadioTrack>,
    pub shuffle: bool,
    pub loop_playlist: bool,
    pub initial_enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicStem {
    pub name: String,
    pub asset: String,
    pub weight: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicStemsSpec {
    pub key: String,
    pub stems: Vec<MusicStem>,
    pub crossfade_ms: u32,
    pub volume: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VatsTarget {
    ActorRef(u32),
    Vehicle(HandleToken),
    Rig(HandleToken),
}

#[derive(Clone, Debug, PartialEq)]
pub struct VatsPartSpec {
    pub part_id: String,
    pub display_name: String,
    pub bone_or_node: String,
    pub local_offset: [f32; 3],
    pub hit_radius: f32,
    pub hit_chance_mod: f32,
    pub damage_mult: f32,
    pub max_hp: f32,
    pub destructible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraKeyframe {
    pub time_secs: f32,
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub fov_deg: f32,
    pub roll_deg: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActorCue {
    pub time_secs: f32,
    pub actor: u32,
    pub move_to: Option<[f32; 3]>,
    pub anim_group: Option<String>,
    pub look_at: Option<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub time_secs: f32,
    pub duration_secs: f32,
    pub speaker: String,
    pub text: String,
    pub voice_asset: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CutsceneSpec {
    pub key: String,
    pub duration_secs: f32,
    pub camera_track: Vec<CameraKeyframe>,
    pub actor_cues: Vec<ActorCue>,
    pub subtitles: Vec<SubtitleCue>,
    pub letterbox: bool,
    pub body_visibility: BodyVisibility,
    pub skippable: bool,
    pub lock_movement: bool,
    pub priority: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutsceneState {
    Playing,
    Completed,
    Skipped,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestructTarget {
    WorldRef(u32),
    PropHandle(HandleToken),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FractureStage {
    pub hp_threshold: f32,
    pub replacement_asset: Option<String>,
    pub sound_asset: Option<String>,
    pub vfx_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebrisSpec {
    pub chunk_count: u32,
    pub chunk_asset: Option<String>,
    pub impulse_scale: f32,
    pub lifetime_secs: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DestructibleSpec {
    pub max_hp: f32,
    pub stages: Vec<FractureStage>,
    pub debris: Option<DebrisSpec>,
    pub invalidate_navmesh: bool,
    pub disable_collision_on_breach: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventV04Kind {
    RadioTrackFinished,
    RadioQuestNews,
    VatsPartHit,
    VatsPartDestroyed,
    CutsceneFinished,
    PropStageChanged,
    PropFractured,
    NetHttpResponse,
    NetWsMessage,
    NetWsClosed,
    DialogueChoice,
    DialogueClosed,
}

impl EventV04Kind {
    pub const fn bit(self) -> u32 {
        match self {
            Self::RadioTrackFinished => 1 << 0,
            Self::RadioQuestNews => 1 << 1,
            Self::VatsPartHit => 1 << 2,
            Self::VatsPartDestroyed => 1 << 3,
            Self::CutsceneFinished => 1 << 4,
            Self::PropStageChanged => 1 << 5,
            Self::PropFractured => 1 << 6,
            Self::NetHttpResponse => 1 << 7,
            Self::NetWsMessage => 1 << 8,
            Self::NetWsClosed => 1 << 9,
            Self::DialogueChoice => 1 << 10,
            Self::DialogueClosed => 1 << 11,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogueCloseReason {
    ChoiceClosed,
    ModClosed,
    Escaped,
    OwnerRetired,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetWsPayload {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventV04 {
    RadioTrackFinished {
        owner_mod_id: String,
        station: HandleToken,
        station_key: String,
        track_id: String,
    },
    RadioQuestNews {
        owner_mod_id: String,
        station: HandleToken,
        station_key: String,
        quest: u32,
        stage: u16,
    },
    VatsPartHit {
        owner_mod_id: String,
        part: HandleToken,
        part_id: String,
        damage: f32,
        remaining_hp: f32,
        destroyed: bool,
    },
    VatsPartDestroyed {
        owner_mod_id: String,
        part: HandleToken,
        part_id: String,
        damage: f32,
        remaining_hp: f32,
        destroyed: bool,
    },
    CutsceneFinished {
        owner_mod_id: String,
        cutscene: HandleToken,
        key: String,
        state: CutsceneState,
    },
    PropStageChanged {
        owner_mod_id: String,
        handle: HandleToken,
        stage_index: u32,
        remaining_hp: f32,
        breached: bool,
        impact_point: [f32; 3],
    },
    PropFractured {
        owner_mod_id: String,
        handle: HandleToken,
        stage_index: u32,
        remaining_hp: f32,
        breached: bool,
        impact_point: [f32; 3],
    },
    NetHttpResponse {
        owner_mod_id: String,
        ticket: u64,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        error: Option<String>,
    },
    NetWsMessage {
        owner_mod_id: String,
        handle: HandleToken,
        payload: NetWsPayload,
    },
    NetWsClosed {
        owner_mod_id: String,
        handle: HandleToken,
        code: u16,
        reason: String,
    },
    DialogueChoice {
        owner_mod_id: String,
        scene: HandleToken,
        choice_id: String,
    },
    DialogueClosed {
        owner_mod_id: String,
        scene: HandleToken,
        reason: DialogueCloseReason,
    },
}

impl EventV04 {
    pub const fn kind(&self) -> EventV04Kind {
        match self {
            Self::RadioTrackFinished { .. } => EventV04Kind::RadioTrackFinished,
            Self::RadioQuestNews { .. } => EventV04Kind::RadioQuestNews,
            Self::VatsPartHit { .. } => EventV04Kind::VatsPartHit,
            Self::VatsPartDestroyed { .. } => EventV04Kind::VatsPartDestroyed,
            Self::CutsceneFinished { .. } => EventV04Kind::CutsceneFinished,
            Self::PropStageChanged { .. } => EventV04Kind::PropStageChanged,
            Self::PropFractured { .. } => EventV04Kind::PropFractured,
            Self::NetHttpResponse { .. } => EventV04Kind::NetHttpResponse,
            Self::NetWsMessage { .. } => EventV04Kind::NetWsMessage,
            Self::NetWsClosed { .. } => EventV04Kind::NetWsClosed,
            Self::DialogueChoice { .. } => EventV04Kind::DialogueChoice,
            Self::DialogueClosed { .. } => EventV04Kind::DialogueClosed,
        }
    }

    pub fn owner_mod_id(&self) -> &str {
        match self {
            Self::RadioTrackFinished { owner_mod_id, .. }
            | Self::RadioQuestNews { owner_mod_id, .. }
            | Self::VatsPartHit { owner_mod_id, .. }
            | Self::VatsPartDestroyed { owner_mod_id, .. }
            | Self::CutsceneFinished { owner_mod_id, .. }
            | Self::PropStageChanged { owner_mod_id, .. }
            | Self::PropFractured { owner_mod_id, .. }
            | Self::NetHttpResponse { owner_mod_id, .. }
            | Self::NetWsMessage { owner_mod_id, .. }
            | Self::NetWsClosed { owner_mod_id, .. }
            | Self::DialogueChoice { owner_mod_id, .. }
            | Self::DialogueClosed { owner_mod_id, .. } => owner_mod_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase4bCommand {
    RegisterRadioStation {
        owner: OwnerScope,
        token: HandleToken,
        spec: RadioStationSpec,
    },
    UnregisterRadioStation {
        owner: OwnerScope,
        token: HandleToken,
    },
    QueueRadioDjLine {
        owner: OwnerScope,
        station: HandleToken,
        asset: String,
        subtitle: Option<String>,
        interrupt: bool,
    },
    SetMusicStems {
        owner: OwnerScope,
        token: HandleToken,
        spec: MusicStemsSpec,
    },
    UpdateMusicStemWeights {
        owner: OwnerScope,
        token: HandleToken,
        weights: Vec<(String, f32)>,
        crossfade_ms: u32,
    },
    ClearMusicStems {
        owner: OwnerScope,
        token: HandleToken,
        fade_ms: u32,
    },
    RegisterVatsPart {
        owner: OwnerScope,
        token: HandleToken,
        target: VatsTarget,
        spec: VatsPartSpec,
    },
    UnregisterVatsPart {
        owner: OwnerScope,
        token: HandleToken,
    },
    PlayCutscene {
        owner: OwnerScope,
        token: HandleToken,
        spec: CutsceneSpec,
    },
    StopCutscene {
        owner: OwnerScope,
        token: HandleToken,
    },
    RegisterDestructible {
        owner: OwnerScope,
        token: HandleToken,
        target: DestructTarget,
        spec: DestructibleSpec,
    },
    UnregisterDestructible {
        owner: OwnerScope,
        token: HandleToken,
    },
    FractureProp {
        owner: OwnerScope,
        token: HandleToken,
        impact_point: [f32; 3],
        impulse: [f32; 3],
        damage: f32,
    },
    ReleaseHandles {
        owner: OwnerScope,
        released: Vec<(HandleToken, OwnedResource)>,
    },
    RetireOwner {
        owner: OwnerScope,
    },
}

/// Host boundary for Code Mods 0.4 Cut 4A (radio/stems, VATS/cinematics, destructibles).
pub trait Phase4bHost: Send + Sync {
    fn execute(&self, command: Phase4bCommand) -> Result<(), String>;

    fn get_vats_part_hp(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<f32> {
        None
    }

    fn cutscene_status(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<CutsceneState> {
        None
    }

    fn get_destructible_hp(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<f32> {
        None
    }
}

#[derive(Default)]
pub struct NullPhase4bHost;

impl Phase4bHost for NullPhase4bHost {
    fn execute(&self, _command: Phase4bCommand) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Default)]
pub struct RecordingPhase4bHost {
    commands: Mutex<Vec<Phase4bCommand>>,
    vats_hp: Mutex<std::collections::BTreeMap<HandleToken, f32>>,
    cutscene_states: Mutex<std::collections::BTreeMap<HandleToken, CutsceneState>>,
    destruct_hp: Mutex<std::collections::BTreeMap<HandleToken, f32>>,
}

impl RecordingPhase4bHost {
    pub fn commands(&self) -> Vec<Phase4bCommand> {
        self.commands.lock().unwrap().clone()
    }

    pub fn take_commands(&self) -> Vec<Phase4bCommand> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }

    pub fn set_vats_hp(&self, token: HandleToken, hp: f32) {
        self.vats_hp.lock().unwrap().insert(token, hp);
    }

    pub fn set_cutscene_state(&self, token: HandleToken, state: CutsceneState) {
        self.cutscene_states.lock().unwrap().insert(token, state);
    }

    pub fn set_destructible_hp(&self, token: HandleToken, hp: f32) {
        self.destruct_hp.lock().unwrap().insert(token, hp);
    }
}

impl Phase4bHost for RecordingPhase4bHost {
    fn execute(&self, command: Phase4bCommand) -> Result<(), String> {
        match &command {
            Phase4bCommand::RegisterVatsPart { token, spec, .. } => {
                self.vats_hp.lock().unwrap().insert(*token, spec.max_hp);
            }
            Phase4bCommand::PlayCutscene { token, .. } => {
                self.cutscene_states
                    .lock()
                    .unwrap()
                    .insert(*token, CutsceneState::Playing);
            }
            Phase4bCommand::StopCutscene { token, .. } => {
                self.cutscene_states
                    .lock()
                    .unwrap()
                    .insert(*token, CutsceneState::Cancelled);
            }
            Phase4bCommand::RegisterDestructible { token, spec, .. } => {
                self.destruct_hp.lock().unwrap().insert(*token, spec.max_hp);
            }
            Phase4bCommand::FractureProp { token, damage, .. } => {
                if let Some(hp) = self.destruct_hp.lock().unwrap().get_mut(token) {
                    *hp = (*hp - *damage).max(0.0);
                }
            }
            _ => {}
        }
        self.commands.lock().unwrap().push(command);
        Ok(())
    }

    fn get_vats_part_hp(&self, _owner: &OwnerScope, token: HandleToken) -> Option<f32> {
        self.vats_hp.lock().unwrap().get(&token).copied()
    }

    fn cutscene_status(&self, _owner: &OwnerScope, token: HandleToken) -> Option<CutsceneState> {
        self.cutscene_states.lock().unwrap().get(&token).copied()
    }

    fn get_destructible_hp(&self, _owner: &OwnerScope, token: HandleToken) -> Option<f32> {
        self.destruct_hp.lock().unwrap().get(&token).copied()
    }
}

// ---------------------------------------------------------------------------
// Validators
// ---------------------------------------------------------------------------

fn finite_vec3(v: [f32; 3], field: &str) -> Result<(), String> {
    if !v.iter().all(|c| c.is_finite()) {
        return Err(format!("{field} must have finite coordinates"));
    }
    Ok(())
}

fn validate_label(s: &str, field: &str, max_len: usize) -> Result<(), String> {
    let trimmed = s.trim();
    if trimmed.is_empty() || s.len() > max_len || s.contains('\0') {
        return Err(format!(
            "{field} must be 1..={max_len} non-null bytes"
        ));
    }
    Ok(())
}

pub fn validate_asset_path(path: &str, field: &str) -> Result<(), String> {
    if path.is_empty()
        || path.len() > MAX_ASSET_PATH_BYTES
        || path.contains('\0')
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains("..")
        || path.contains(':')
    {
        return Err(format!(
            "{field} must be a safe relative package path ({path:?})"
        ));
    }
    Ok(())
}

fn validate_audio_asset(path: &str, field: &str) -> Result<(), String> {
    validate_asset_path(path, field)?;
    let lower = path.to_ascii_lowercase();
    if !(lower.ends_with(".ogg") || lower.ends_with(".wav")) {
        return Err(format!("{field} must be a .ogg or .wav package asset"));
    }
    Ok(())
}

pub fn validate_radio_station(spec: &RadioStationSpec) -> Result<(), String> {
    validate_label(&spec.key, "radio station key", MAX_LABEL_BYTES)?;
    validate_label(&spec.name, "radio station name", MAX_LABEL_BYTES)?;
    if spec.tracks.is_empty() || spec.tracks.len() > MAX_RADIO_TRACKS {
        return Err(format!(
            "radio station tracks must have 1..={MAX_RADIO_TRACKS} entries"
        ));
    }
    if let Some(tx) = spec.transmitter {
        finite_vec3(tx.position, "transmitter.position")?;
        if !tx.radius.is_finite() || tx.radius <= 0.0 || tx.radius > 1_000_000.0 {
            return Err("transmitter.radius must be in (0, 1_000_000]".into());
        }
        if !tx.static_falloff.is_finite() || !(0.0..=1.0).contains(&tx.static_falloff) {
            return Err("transmitter.static_falloff must be in 0..=1".into());
        }
    }
    for track in &spec.tracks {
        validate_label(&track.id, "track.id", MAX_LABEL_BYTES)?;
        validate_audio_asset(&track.asset, "track.asset")?;
        validate_label(&track.title, "track.title", MAX_LABEL_BYTES)?;
        if let Some(artist) = &track.artist {
            validate_label(artist, "track.artist", MAX_LABEL_BYTES)?;
        }
        if let Some(dur) = track.duration_secs {
            if !dur.is_finite() || dur <= 0.0 || dur > 7200.0 {
                return Err("track.duration_secs must be in (0, 7200]".into());
            }
        }
    }
    Ok(())
}

pub fn validate_dj_line(asset: &str, subtitle: Option<&str>) -> Result<(), String> {
    validate_audio_asset(asset, "dj asset")?;
    if let Some(sub) = subtitle {
        validate_label(sub, "dj subtitle", MAX_SUBTITLE_BYTES)?;
    }
    Ok(())
}

pub fn validate_music_stems(spec: &MusicStemsSpec) -> Result<(), String> {
    validate_label(&spec.key, "music stems key", MAX_LABEL_BYTES)?;
    if spec.stems.is_empty() || spec.stems.len() > MAX_MUSIC_STEMS {
        return Err(format!(
            "music stems must have 1..={MAX_MUSIC_STEMS} entries"
        ));
    }
    if spec.crossfade_ms > 30_000 {
        return Err("crossfade_ms must be <= 30000".into());
    }
    if !spec.volume.is_finite() || !(0.0..=2.0).contains(&spec.volume) {
        return Err("volume must be in 0..=2".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for stem in &spec.stems {
        validate_label(&stem.name, "stem.name", MAX_LABEL_BYTES)?;
        if !seen.insert(stem.name.as_str()) {
            return Err(format!("duplicate stem name {:?}", stem.name));
        }
        validate_audio_asset(&stem.asset, "stem.asset")?;
        if !stem.weight.is_finite() || !(0.0..=1.0).contains(&stem.weight) {
            return Err("stem.weight must be in 0..=1".into());
        }
    }
    Ok(())
}

pub fn validate_stem_weights(weights: &[(String, f32)], crossfade_ms: u32) -> Result<(), String> {
    if weights.is_empty() || weights.len() > MAX_MUSIC_STEMS {
        return Err(format!(
            "weights must have 1..={MAX_MUSIC_STEMS} entries"
        ));
    }
    if crossfade_ms > 30_000 {
        return Err("crossfade_ms must be <= 30000".into());
    }
    for (name, w) in weights {
        validate_label(name, "stem name", MAX_LABEL_BYTES)?;
        if !w.is_finite() || !(0.0..=1.0).contains(w) {
            return Err("stem weight must be in 0..=1".into());
        }
    }
    Ok(())
}

pub fn validate_vats_part(spec: &VatsPartSpec) -> Result<(), String> {
    validate_label(&spec.part_id, "part_id", MAX_LABEL_BYTES)?;
    validate_label(&spec.display_name, "display_name", MAX_LABEL_BYTES)?;
    validate_label(&spec.bone_or_node, "bone_or_node", MAX_LABEL_BYTES)?;
    finite_vec3(spec.local_offset, "local_offset")?;
    if !spec.hit_radius.is_finite() || !(0.5..=2000.0).contains(&spec.hit_radius) {
        return Err("hit_radius must be in 0.5..=2000".into());
    }
    if !spec.hit_chance_mod.is_finite() || !(-100.0..=100.0).contains(&spec.hit_chance_mod) {
        return Err("hit_chance_mod must be in -100..=100".into());
    }
    if !spec.damage_mult.is_finite() || !(0.0..=10.0).contains(&spec.damage_mult) {
        return Err("damage_mult must be in 0..=10".into());
    }
    if !spec.max_hp.is_finite() || !(1.0..=1_000_000.0).contains(&spec.max_hp) {
        return Err("max_hp must be in 1..=1_000_000".into());
    }
    Ok(())
}

pub fn validate_cutscene(spec: &CutsceneSpec) -> Result<(), String> {
    validate_label(&spec.key, "cutscene key", MAX_LABEL_BYTES)?;
    if !spec.duration_secs.is_finite() || !(0.05..=3600.0).contains(&spec.duration_secs) {
        return Err("duration_secs must be in 0.05..=3600".into());
    }
    if spec.camera_track.is_empty() || spec.camera_track.len() > MAX_CAMERA_KEYFRAMES {
        return Err(format!(
            "camera_track must have 1..={MAX_CAMERA_KEYFRAMES} keyframes"
        ));
    }
    if spec.actor_cues.len() > MAX_ACTOR_CUES {
        return Err(format!("actor_cues cannot exceed {MAX_ACTOR_CUES}"));
    }
    if spec.subtitles.len() > MAX_SUBTITLE_CUES {
        return Err(format!("subtitles cannot exceed {MAX_SUBTITLE_CUES}"));
    }
    let mut prev_t = -1.0_f32;
    for kf in &spec.camera_track {
        if !kf.time_secs.is_finite() || kf.time_secs < 0.0 || kf.time_secs > spec.duration_secs {
            return Err("camera keyframe time_secs must be in 0..=duration_secs".into());
        }
        if kf.time_secs < prev_t {
            return Err("camera_track keyframes must be monotonically non-decreasing".into());
        }
        prev_t = kf.time_secs;
        finite_vec3(kf.position, "camera keyframe position")?;
        finite_vec3(kf.look_at, "camera keyframe look_at")?;
        if !kf.fov_deg.is_finite() || !(15.0..=140.0).contains(&kf.fov_deg) {
            return Err("camera keyframe fov_deg must be in 15..=140".into());
        }
        if !kf.roll_deg.is_finite() || !(-180.0..=180.0).contains(&kf.roll_deg) {
            return Err("camera keyframe roll_deg must be in -180..=180".into());
        }
    }
    for cue in &spec.actor_cues {
        if !cue.time_secs.is_finite() || cue.time_secs < 0.0 || cue.time_secs > spec.duration_secs {
            return Err("actor cue time_secs must be in 0..=duration_secs".into());
        }
        if let Some(pos) = cue.move_to {
            finite_vec3(pos, "actor cue move_to")?;
        }
        if let Some(look) = cue.look_at {
            finite_vec3(look, "actor cue look_at")?;
        }
        if let Some(anim) = &cue.anim_group {
            validate_label(anim, "actor cue anim_group", MAX_LABEL_BYTES)?;
        }
    }
    for sub in &spec.subtitles {
        if !sub.time_secs.is_finite() || sub.time_secs < 0.0 || sub.time_secs > spec.duration_secs {
            return Err("subtitle time_secs must be in 0..=duration_secs".into());
        }
        if !sub.duration_secs.is_finite() || sub.duration_secs <= 0.0 || sub.duration_secs > 120.0 {
            return Err("subtitle duration_secs must be in (0, 120]".into());
        }
        validate_label(&sub.speaker, "subtitle speaker", MAX_LABEL_BYTES)?;
        validate_label(&sub.text, "subtitle text", MAX_SUBTITLE_BYTES)?;
        if let Some(voice) = &sub.voice_asset {
            validate_audio_asset(voice, "subtitle voice_asset")?;
        }
    }
    Ok(())
}

pub fn validate_destructible(spec: &DestructibleSpec) -> Result<(), String> {
    if !spec.max_hp.is_finite() || !(1.0..=1_000_000.0).contains(&spec.max_hp) {
        return Err("max_hp must be in 1..=1_000_000".into());
    }
    if spec.stages.len() > MAX_FRACTURE_STAGES {
        return Err(format!("stages cannot exceed {MAX_FRACTURE_STAGES}"));
    }
    let mut prev_threshold = spec.max_hp;
    for stage in &spec.stages {
        if !stage.hp_threshold.is_finite()
            || stage.hp_threshold < 0.0
            || stage.hp_threshold >= prev_threshold
        {
            return Err(
                "fracture stage hp_threshold must be strictly descending below max_hp and >= 0"
                    .into(),
            );
        }
        prev_threshold = stage.hp_threshold;
        if let Some(asset) = &stage.replacement_asset {
            validate_asset_path(asset, "stage.replacement_asset")?;
        }
        if let Some(sound) = &stage.sound_asset {
            validate_audio_asset(sound, "stage.sound_asset")?;
        }
        if let Some(vfx) = &stage.vfx_id {
            validate_label(vfx, "stage.vfx_id", MAX_LABEL_BYTES)?;
        }
    }
    if let Some(debris) = &spec.debris {
        if debris.chunk_count == 0 || debris.chunk_count > MAX_DEBRIS_CHUNKS_PER_PROP {
            return Err(format!(
                "debris.chunk_count must be in 1..={MAX_DEBRIS_CHUNKS_PER_PROP}"
            ));
        }
        if let Some(asset) = &debris.chunk_asset {
            validate_asset_path(asset, "debris.chunk_asset")?;
        }
        if !debris.impulse_scale.is_finite() || !(0.0..=100.0).contains(&debris.impulse_scale) {
            return Err("debris.impulse_scale must be in 0..=100".into());
        }
        if !debris.lifetime_secs.is_finite() || !(0.25..=60.0).contains(&debris.lifetime_secs) {
            return Err("debris.lifetime_secs must be in 0.25..=60".into());
        }
    }
    Ok(())
}

pub fn validate_fracture_impulse(
    impact_point: [f32; 3],
    impulse: [f32; 3],
    damage: f32,
) -> Result<(), String> {
    finite_vec3(impact_point, "impact_point")?;
    finite_vec3(impulse, "impulse")?;
    if !damage.is_finite() || !(0.0..=1_000_000.0).contains(&damage) {
        return Err("damage must be in 0..=1_000_000".into());
    }
    Ok(())
}
