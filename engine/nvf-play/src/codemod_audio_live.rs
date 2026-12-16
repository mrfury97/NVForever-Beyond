//! Engine bridge and `AudioDecideSet` driver for Code Mods 0.3.1 (`audio-live` / `audio.control`).
//!
//! Runs strictly in `PostUpdate.in_set(AudioDecideSet)` (after `sfx::late_start` +
//! `occlusion::occlude` and before `audio_out::AudioOutSystems`) so batched
//! `on-sounds-start`, `on-sounds-stop`, and `on-audio-tick` updates commit to
//! lock-free `SoundControls` and fresh `RoomSend` assets before sample 0 reaches `AudioOut`.

use crate::audio_decide::{
    apply_start_decision_to_entity, maintain_audio_pipeline, AudioDecideSet, AudioDecision,
    AudioPipeline, CategoryAudioRule, ControlSlot, SoundId,
};
use crate::codemod_p2b::{with_live_phase2b_queries, AudioDecidePhase2bQueries};
use crate::codemod_p3h::Phase3hBridge;
use crate::music::LayeredMusic;
use crate::phys::PhysState;
use crate::radio::RadioSound;
use crate::reverb::{Preset, RoomReverb};
use crate::script::ScriptState;
use crate::sfx::{Panned, PcmSound, Sfx};
use bevy::audio::{AudioPlayer, AudioSource};
use bevy::prelude::*;
use fnv_codemod::phase3h::ReverbPresetParams;
use fnv_codemod::phase3_1_audio::{
    AudioDecision as HostAudioDecision, AudioLiveAction, AudioLiveCommand, AudioLiveHost,
    ListenerInfo as HostListenerInfo, SoundInfo as HostSoundInfo, SoundStartItem,
    MAX_ACTIVE_SOUNDS,
};
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Default)]
struct BridgeInner {
    actions: Vec<AudioLiveAction>,
    active_sounds: Vec<HostSoundInfo>,
    listener: HostListenerInfo,
}

/// Thread-safe engine bridge implementing [`AudioLiveHost`] for Code Mods 0.3.1.
#[derive(Resource, Clone, Default)]
pub struct AudioLiveBridge {
    inner: Arc<Mutex<BridgeInner>>,
}

impl AudioLiveBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BridgeInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn publish_snapshot(&self, active_sounds: Vec<HostSoundInfo>, listener: HostListenerInfo) {
        let mut inner = self.lock();
        inner.active_sounds = active_sounds;
        inner.listener = listener;
    }

    pub fn drain_actions(&self) -> Vec<AudioLiveAction> {
        std::mem::take(&mut self.lock().actions)
    }
}

impl AudioLiveHost for AudioLiveBridge {
    fn apply_actions(&self, actions: &[AudioLiveAction]) {
        self.lock().actions.extend_from_slice(actions);
    }

    fn active_sounds(&self) -> Vec<HostSoundInfo> {
        self.lock()
            .active_sounds
            .iter()
            .take(MAX_ACTIVE_SOUNDS)
            .cloned()
            .collect()
    }

    fn listener(&self) -> HostListenerInfo {
        self.lock().listener
    }

    fn retire_mod(&self, mod_id: &str) {
        self.lock().actions.push(AudioLiveAction::RetireMod {
            mod_id: mod_id.to_owned(),
        });
    }
}

/// Convert engine [`Preset`] to 12-field [`ReverbPresetParams`].
pub fn preset_to_params(p: &Preset) -> ReverbPresetParams {
    ReverbPresetParams {
        room: p.room,
        room_hf: p.room_hf,
        room_rolloff: p.room_rolloff,
        decay_time: p.decay_time,
        decay_hf_ratio: p.decay_hf_ratio,
        reflections: p.reflections,
        reflections_delay: p.reflections_delay,
        reverb: p.reverb,
        reverb_delay: p.reverb_delay,
        diffusion: p.diffusion,
        density: p.density,
        hf_reference: p.hf_reference,
    }
}

/// Convert 12-field [`ReverbPresetParams`] to a strictly clamped owned `Arc<Preset>`.
pub fn params_to_preset(p: ReverbPresetParams) -> Arc<Preset> {
    Preset::custom_clamped(
        p.room,
        p.room_hf,
        p.room_rolloff,
        p.decay_time,
        p.decay_hf_ratio,
        p.reflections,
        p.reflections_delay,
        p.reverb,
        p.reverb_delay,
        p.diffusion,
        p.density,
        p.hf_reference,
    )
}

fn to_host_sound_info(info: &crate::audio_decide::SoundInfo) -> HostSoundInfo {
    HostSoundInfo {
        id: info.id.0,
        form: info.form.map(|f| f.0),
        path: info.path.clone(),
        category: info.category.clone(),
        source: info.source.map(|f| f.0),
        position: info.position,
        looping: info.looping,
        reverb_control: info.reverb_control,
        min_distance: info.min_distance,
        max_distance: info.max_distance,
        distance_gain: info.distance_gain,
    }
}

fn to_host_decision(dec: &AudioDecision) -> HostAudioDecision {
    HostAudioDecision {
        send: dec.send,
        preset: dec.preset.as_deref().map(preset_to_params),
        no_reverb: dec.no_reverb,
        level_db: dec.level_db,
        lift: dec.lift,
        muffle: dec.muffle,
        lowpass_hz: dec.lowpass_hz,
    }
}

fn from_host_decision(dec: HostAudioDecision, input: &AudioDecision) -> AudioDecision {
    AudioDecision {
        send: dec.send,
        preset: if dec.preset == input.preset.as_deref().map(preset_to_params) {
            input.preset.clone()
        } else {
            dec.preset.map(params_to_preset)
        },
        no_reverb: dec.no_reverb,
        level_db: dec.level_db,
        lift: dec.lift,
        muffle: dec.muffle,
        lowpass_hz: dec.lowpass_hz,
    }
}

fn apply_bridge_actions(bridge: &AudioLiveBridge, pipeline: &mut AudioPipeline) {
    for action in bridge.drain_actions() {
        match action {
            AudioLiveAction::Command { owner, command } => match command {
                AudioLiveCommand::SetCategoryRule {
                    load_ordinal,
                    category,
                    rule,
                } => {
                    pipeline.set_category_rule(
                        &owner,
                        load_ordinal,
                        &category,
                        CategoryAudioRule {
                            send_scale: rule.send_scale,
                            muffle_scale: rule.muffle_scale,
                            level_db: rule.level_db,
                            lowpass_hz: rule.lowpass_hz,
                            no_reverb: rule.no_reverb,
                        },
                    );
                }
                AudioLiveCommand::ClearCategoryRule { category } => {
                    pipeline.clear_category_rule(&owner, &category);
                }
                AudioLiveCommand::SetMuffle {
                    load_ordinal,
                    id,
                    k,
                    ease_ms,
                } => {
                    pipeline.set_live_control(
                        &owner,
                        load_ordinal,
                        SoundId(id),
                        ControlSlot::Muffle,
                        k,
                        ease_ms,
                    );
                }
                AudioLiveCommand::SetSend {
                    load_ordinal,
                    id,
                    send,
                    ease_ms,
                } => {
                    pipeline.set_live_control(
                        &owner,
                        load_ordinal,
                        SoundId(id),
                        ControlSlot::Send,
                        send,
                        ease_ms,
                    );
                }
                AudioLiveCommand::SetGain {
                    load_ordinal,
                    id,
                    db,
                    ease_ms,
                } => {
                    pipeline.set_live_control(
                        &owner,
                        load_ordinal,
                        SoundId(id),
                        ControlSlot::Gain,
                        db,
                        ease_ms,
                    );
                }
                AudioLiveCommand::SetLowpass {
                    load_ordinal,
                    id,
                    hz,
                    ease_ms,
                } => {
                    pipeline.set_live_control(
                        &owner,
                        load_ordinal,
                        SoundId(id),
                        ControlSlot::Lowpass,
                        hz,
                        ease_ms,
                    );
                }
                AudioLiveCommand::ClearSound { id } => {
                    pipeline.clear_live_controls(&owner, SoundId(id));
                }
            },
            AudioLiveAction::RetireOwner { owner } => {
                pipeline.retire_owners(|scope| *scope == owner);
            }
            AudioLiveAction::RetireMod { mod_id } => {
                pipeline.retire_owners(|scope| *scope.mod_id == mod_id);
            }
        }
    }
}

/// Plugin registering [`AudioLiveBridge`] and running the `AudioDecideSet` Code Mod pass.
pub struct CodemodAudioLivePlugin;

impl Plugin for CodemodAudioLivePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioLiveBridge>().add_systems(
            PostUpdate,
            drive_audio_decide_system
                .in_set(AudioDecideSet)
                .after(maintain_audio_pipeline),
        );
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drive_audio_decide_system(
    time: Res<Time<Real>>,
    bridge: Res<AudioLiveBridge>,
    mut pipeline: ResMut<AudioPipeline>,
    script: Option<Res<ScriptState>>,
    mut phys: Option<ResMut<PhysState>>,
    phase3h: Option<Res<Phase3hBridge>>,
    mut room: Option<ResMut<RoomReverb>>,
    mut sfx: Option<ResMut<Sfx>>,
    pcm_players: Query<&AudioPlayer<PcmSound>>,
    panned_pcm_players: Query<&AudioPlayer<Panned<PcmSound>>>,
    panned_layered_players: Query<&AudioPlayer<Panned<LayeredMusic>>>,
    (panned_source_players, radio_players, mut radio_assets): (
        Query<&AudioPlayer<Panned<AudioSource>>>,
        Query<&AudioPlayer<Panned<RadioSound>>>,
        ResMut<Assets<Panned<RadioSound>>>,
    ),
    mut pcm_assets: ResMut<Assets<PcmSound>>,
    mut panned_pcm_assets: ResMut<Assets<Panned<PcmSound>>>,
    mut panned_layered_assets: ResMut<Assets<Panned<LayeredMusic>>>,
    mut panned_source_assets: ResMut<Assets<Panned<AudioSource>>>,
) {
    // 1. Always drain any rules/controls emitted during gameplay ticks first.
    apply_bridge_actions(&bridge, &mut pipeline);

    let host = script
        .as_deref()
        .and_then(|s| s.rt.as_ref())
        .and_then(|rt| rt.codemods.as_ref())
        .and_then(|cm| cm.host.clone());

    let Some(host) = host else {
        pipeline.audio_mods_active = false;
        pipeline.started_this_frame.clear();
        pipeline.stopped_this_frame.clear();
        return;
    };

    let Ok(mut guard) = host.try_lock() else {
        return;
    };

    let has_mods = guard.has_audio_control_mods();
    pipeline.audio_mods_active = has_mods;
    if !has_mods {
        pipeline.started_this_frame.clear();
        pipeline.stopped_this_frame.clear();
        return;
    }

    // 2. Publish fresh active-sounds and listener snapshots before calling Wasm.
    let active_snapshot: Vec<HostSoundInfo> = pipeline
        .snapshot_active_sounds()
        .iter()
        .map(to_host_sound_info)
        .collect();
    let l = pipeline.listener;
    bridge.publish_snapshot(
        active_snapshot,
        HostListenerInfo {
            position: l.position,
            forward: l.forward,
            up: l.up,
            cell: l.cell,
            interior: l.interior,
        },
    );

    // 3. Collect batched started / stopped lists for this frame.
    let started_ids = std::mem::take(&mut pipeline.started_this_frame);
    let started_items: Vec<SoundStartItem> = started_ids
        .iter()
        .filter_map(|id| {
            let t = pipeline.active.get(id)?;
            Some(SoundStartItem {
                info: to_host_sound_info(&t.info),
                built_in: to_host_decision(&t.built_in),
            })
        })
        .collect();
    let stopped_ids: Vec<u64> = std::mem::take(&mut pipeline.stopped_this_frame)
        .into_iter()
        .map(|id| id.0)
        .collect();

    // 4. Execute batched on-sounds-start, on-sounds-stop, and on-audio-tick under 2 ms epoch budget.
    //    Lend PhysState queries so `spatial-query.raycast-batch(sound)` works live inside AudioDecideSet!
    let dt = time.delta_secs();
    let decisions = if let Some(ref mut phys_res) = phys {
        let cell = std::cell::RefCell::new(&mut **phys_res);
        let queries = AudioDecidePhase2bQueries::new(&cell);
        with_live_phase2b_queries(&queries, || {
            guard.run_audio_decide(dt, started_items, stopped_ids)
        })
    } else {
        guard.run_audio_decide(dt, started_items, stopped_ids)
    };
    drop(guard);

    // 5. Commit all live control actions emitted during AudioDecideSet atomically.
    apply_bridge_actions(&bridge, &mut pipeline);

    // 6. Apply batched on-sounds-start decisions BEFORE AudioOutSystems creates decoders.
    for (id, dec) in decisions {
        let Some(tracked) = pipeline.active.get(&SoundId(id)) else { continue };
        let engine_dec = from_host_decision(dec, &tracked.built_in);
        apply_start_decision_to_entity(
            &mut pipeline,
            SoundId(id),
            &engine_dec,
            room.as_deref(),
            &pcm_players,
            &panned_pcm_players,
            &panned_layered_players,
            &panned_source_players,
            &radio_players,
            &mut radio_assets,
            &mut pcm_assets,
            &mut panned_pcm_assets,
            &mut panned_layered_assets,
            &mut panned_source_assets,
        );
    }

    // 7. Immediately reflect any `world-sim.set-listener-override` changed during `on-audio-tick`.
    // Pass `dt = 0.0` so the ramp is initialized or cleared at the edge without double-stepping
    // `evaluate_reverb_zones_system`'s `Update` delta time.
    if let (Some(p3h), Some(ref mut room), Some(ref mut sfx)) =
        (phase3h.as_deref(), room.as_deref_mut(), sfx.as_deref_mut())
    {
        let (target, clear_fade_ms) = p3h.active_listener_override_and_clear_fade();
        let target_preset =
            target.map(|(p, fade_ms)| (*params_to_preset(p), fade_ms));
        room.sync_listener_override(sfx, target_preset, clear_fade_ms, 0.0);
    }
}

#[cfg(test)]
mod tests;
