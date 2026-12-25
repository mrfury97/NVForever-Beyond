//! Animation groups scripts play on placed objects: `PlayGroup` (fnv-game `anims`;
//! docs/spec-notes/activators.md §5).
//!
//! - **Which objects.** Every drawn object whose model has a named sequence that animates
//!   it gets a [`GroupRig`] (world.rs): those that play an idle or open like a door, and
//!   those with a sequence only scripts play (Forward, Backward, Left, Right, …), which
//!   are drawn with their own node hierarchy for this [design: any reference can be
//!   named by a script, `Ref.PlayGroup`, so the rig does not wait for the first call;
//!   the cost is a node hierarchy per such reference].
//! - **A request** names a group; the sequence of the same name is played
//!   [hypothesis: the names match, activators.md §5]. Its cycle type decides how: a
//!   clamped sequence plays once and holds its end, a looping one loops until another
//!   group replaces it [hypothesis: as the NIF cycle types]. The start flag
//!   [documented: GECK wiki PlayGroup]: 1 and 2 start at once from the beginning (no
//!   activator sequence marks a loop start, so 2 is as 1 [observed: activators.md §5]);
//!   0 starts at once too, over a loop and over a group played once, that same group
//!   included, which starts over [observed: original game, 2026-12-24, #8288: flag 0 did
//!   as flag 1 on every activator tried, against the wiki's "finishes its full cycle";
//!   hypothesis: the object's own idle loop is taken the same way]. A loop asked for again
//!   while it plays goes on [design].
//! - **Several groups in one script pass**: only the last one plays, from its start; the
//!   others leave no trace, no pose, sound or material [observed: original game,
//!   2026-12-24, capture p52h_playgroup_same_pass_9534, with either flag]. Here a pass is a
//!   frame, and a group the model lacks does not take the place of one it has [design].
//! - **What the rules see**: the engine tells `fnv_game` (`ObjectAnims::set_playing`)
//!   when a group cannot be played (no such sequence, the object not drawn) and when one
//!   played once ends; `IsAnimPlaying` answers from that.
//! - **Not drawn**: the request is kept and shown when the object is drawn: a group
//!   played once at its end, a loop from its start [design]. An object a script enabled
//!   at run time (drawn by `nvf_play::script_draw`, which takes a frame or more after
//!   the Enable) shows a group played once where it would be by now, from its start if
//!   it was asked for in the same moment, and the sound keys passed meanwhile play when
//!   it is drawn [design: the request comes with the Enable, and the player watches the
//!   object appear; VMS15's bomber rises out of the lake, `Forward`].
//! - **A conversation through a talking activator** holds the groups played once that
//!   are under way when it opens, and lets them go on when it closes ([`hold_for_talk`],
//!   #9466) [design: activators.md §5].
//! - **Drawn again** (after a load, or streamed back in): an object no request waits for
//!   shows the last group a script asked of it (`fnv_game::anims::ObjectAnims::asked`,
//!   saved with the game): a group played once at its end, a loop from its start
//!   [design: a gate a script opened stays open; issue #1396].
//! - **Collision**: the clip each rig plays and its time are published every frame
//!   ([`publish_poses`], `nvf_play::phys::ObjectPoses`); physics poses the keyframed
//!   bodies the sequence moves from it, so the drawn model and its collision cannot
//!   drift (issue #1396).
//! - **Sounds**: the `Sound: <editor ID>` text keys the playing group passes are played
//!   where the object is (anim_sounds.rs, [`ObjectSound`]), keys at the group's very
//!   start included (a tripwire's sound key is 0.00001 s into its Forward). A 2D one is as
//!   loud from anywhere (`nvf_play::sfx::no_radii`, #3444). Log: `sfx: sound key …`.
//! - **Shown and hidden nodes**: the visibility tracks (`NiVisController`) of the clip
//!   playing show and hide the rig's nodes, as on every playing clip
//!   (`nvf_assets::anim_play::Playing::show`); its alpha tracks fade its shapes
//!   (`nvf_assets::material_anim`) [activators.md §6].
//! - **Actors**: a request for an actor (a reference to an NPC or a creature) is handed
//!   to `actor_groups.rs`.
//! - **Sequence frequencies**: `SetAnimSequenceFrequency` overrides
//!   (`fnv_game::Game::anim_frequency`, `docs/spec-notes/jip-last-14.md`) apply to drawn
//!   object sequences both on sequence start and live mid-sequence; when no overrides
//!   are active, unmodded vanilla playback is unchanged.
//!
//! A node track on the rig's root is not applied: the root carries the placement
//! [design]. Log: `playgroup: <ref> plays <group> (once|loop, <s> s, flag n)`, and at
//! exit `playgroup summary: …`.

use fnv_extender::traits::*;
use crate::actor_groups::ActorGroups;
use crate::limbs::ActorRig;
use bevy::prelude::*;
use fnv_game::anims::AnimRequest;
use fnv_sim::FormId;
use nvf_assets::anim_play::{Clip, Playing};
use nvf_assets::material_anim::RigMaterials;
use nvf_assets::model::PreparedModel;
use nvf_assets::model::ModelCtx;
use nvf_play::script::ScriptState;
use nvf_play::script_draw::ScriptDrawnRig;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// NIF cycle type "clamp": played once [documented: nif.xml CycleType].
const CLAMP: i64 = 2;

/// Maximum playback frequency applied to [`Playing::frequency`] from
/// `SetAnimSequenceFrequency`, matching `nvf_assets::anim_play::MAX_FREQUENCY` so
/// `Playing::time` stays finite [design].
const MAX_PLAYBACK_FREQUENCY: f32 = 1e3;

/// On the root of a drawn object whose model has named sequences.
#[derive(Component)]
pub struct GroupRig {
    pub form_id: u32,
    model: Arc<PreparedModel>,
    source: String,
    nodes: HashMap<String, Entity>,
    /// The group playing: its code and the index of its clip in the rig's groups.
    current: Option<(u16, usize)>,
    /// The selected clip also stays selected when its final pose is held.
    selected: Option<usize>,
    /// Sequence time and cycle count last seen, to find passed keys and cycle ends.
    last: Option<(f32, i64)>,
    /// Drawn by `nvf_play::script_draw` (enabled at run time), not render streaming.
    run_time: bool,
    /// Whether [`Playing::frequency`] on this rig was overridden by
    /// `SetAnimSequenceFrequency`, so clearing overrides restores the clip's own
    /// frequency while unmodded vanilla frames do zero per-rig work [design].
    freq_overridden: bool,
    /// Its group stands still for a conversation ([`hold_for_talk`]).
    talk_held: bool,
}

impl GroupRig {
    pub fn new(form_id: u32, model: Arc<PreparedModel>, source: &str, nodes: HashMap<String, Entity>) -> GroupRig {
        GroupRig {
            form_id,
            model,
            source: source.to_string(),
            nodes,
            current: None,
            selected: None,
            last: None,
            run_time: false,
            freq_overridden: false,
            talk_held: false,
        }
    }

    /// The model file it was drawn from.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The entity of its node named `name` (a node its sequences may move).
    pub fn node(&self, name: &str) -> Option<Entity> {
        self.nodes.get(name).copied()
    }

    /// The model drawn (its rig's nodes and shapes).
    pub fn model(&self) -> &PreparedModel {
        &self.model
    }

    /// The sequence whose pose is shown, independent of playback time and requests.
    pub(crate) fn selected_clip(&self) -> Option<usize> {
        self.selected
    }

    fn clip(&self, i: usize) -> Option<&Clip> {
        self.model.rig.as_ref()?.groups.get(i)
    }

    /// The NIF clip's own base frequency for `name`, if present in the model's rig.
    fn base_frequency(&self, name: &str) -> Option<f32> {
        let rig = self.model.rig.as_ref()?;
        rig.group(name)
            .or_else(|| rig.idle.as_ref().filter(|c| c.name.eq_ignore_ascii_case(name)))
            .map(|c| c.frequency)
    }

    /// Its model's sequence names.
    pub fn sequence_names(&self) -> Vec<String> {
        self.model.rig.as_ref().map(|r| r.groups.iter().map(|c| c.name.clone()).collect()).unwrap_or_default()
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.model.rig.as_ref()?.groups.iter().position(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// Resolve the effective playback frequency for `form_id`'s sequence `seq_name`:
/// `(frequency, overridden)`. Returns `(base_frequency, false)` when no override is
/// active so unmodded vanilla playback is bit-for-bit unchanged; otherwise returns the
/// sanitized override clamped to `0.0..=MAX_PLAYBACK_FREQUENCY` [documented: GECK wiki
/// SetAnimSequenceFrequency; hypothesis: replaces `NiControllerSequence`'s frequency
/// and exact sequence overrides `"*"`; design: non-finite rejected, `< 0` clamped to
/// `0.0`, capped at `MAX_PLAYBACK_FREQUENCY`].
fn resolve_frequency(game: &fnv_game::Game<'_>, form_id: u32, seq_name: &str, base_frequency: f32) -> (f32, bool) {
    match game.anim_frequency(FormId(form_id), seq_name) {
        Some(f) if f.is_finite() => (f.clamp(0.0, MAX_PLAYBACK_FREQUENCY), true),
        _ => (base_frequency, false),
    }
}

/// Whether a clamped sequence has reached and holds its end. A paused zero-length
/// sequence (`frequency == 0` at `start`) does not spuriously complete [design].
fn clamped_ended(p: &Playing) -> bool {
    p.cycle_type == CLAMP && p.time >= p.stop && (p.frequency > 0.0 || p.time > p.start)
}

/// A sound key a playing group passed: SOUN editor ID, where (game units).
#[derive(Message, Clone, Debug)]
pub struct ObjectSound {
    pub at: [f32; 3],
    pub key: String,
}

#[derive(Resource, Default)]
pub struct ObjectAnims {
    /// Requests for objects not drawn, shown when they are, with the time they were made
    /// (`Time::elapsed_secs`).
    waiting: HashMap<u32, (AnimRequest, f32)>,
    /// The last request logged per reference (a script repeating it is not logged again).
    logged: HashMap<u32, (u16, i32)>,
    /// A conversation through a talking activator was open last frame.
    talk: bool,
    stats: Stats,
}

#[derive(Default)]
struct Stats {
    asked: u32,
    started: u32,
    overtaken: u32,
    already: u32,
    ended: u32,
    not_drawn: u32,
    shown_when_drawn: u32,
    restored: u32,
    no_sequence: u32,
    sounds: u32,
    to_actors: u32,
    resets: u32,
    by_group: BTreeMap<String, u32>,
}

/// How far into a clip [`start`] puts it.
#[derive(Clone, Copy, PartialEq)]
enum StartAt {
    /// Its start.
    Start,
    /// Its end, no sound keys.
    End,
    /// `s` seconds after its start (at most its end); the keys it passed play.
    After(f32),
}

/// Start clip `i` of `rig` on its root (replacing what played there).
#[allow(clippy::too_many_arguments)]
fn start(
    commands: &mut Commands,
    root: Entity,
    rig: &mut GroupRig,
    group: u16,
    i: usize,
    from: StartAt,
    mats: Option<&mut RigMaterials>,
    game: &fnv_game::Game<'_>,
) {
    let Some(clip) = rig.clip(i) else { return };
    let root_name = rig.model.rig.as_ref().and_then(|r| r.nodes.first()).and_then(|n| n.name.clone());
    let mut p = Playing::new(&rig.source, clip, |n| if Some(n) == root_name.as_deref() { None } else { rig.nodes.get(n).copied() });
    let (freq, overridden) = resolve_frequency(game, rig.form_id, &clip.name, clip.frequency);
    if overridden {
        p.frequency = freq;
    }
    match from {
        StartAt::Start => {}
        StartAt::End => p.time = clip.stop,
        StartAt::After(s) => {
            let elapsed = if overridden { s.max(0.0) * freq } else { s.max(0.0) };
            p.time = (clip.start + elapsed).min(clip.stop);
        }
    }
    let at_end = from == StartAt::End;
    if let Some(m) = mats {
        m.idle = Arc::new(clip.materials.clone());
        m.dark = false;
    }
    let clip_start = clip.start;
    // `try_insert`: a travel's dropped cell (or a despawned script rig) can take the root
    // in the same frame; the clip then has nothing to play on (#6178: leaving Freeside by
    // its east gate logged a stray `anim_play::Playing` insert) [design].
    commands.entity(root).try_insert(p);
    rig.freq_overridden = overridden;
    // The new clip is not held: the conversation's end has nothing to let go here.
    rig.talk_held = false;
    rig.current = Some((group, i));
    rig.selected = Some(i);
    // From its start, keys at the start time included; shown at its end, none.
    rig.last = (!at_end).then_some((clip_start - 1.0, 0));
}

fn describe(clip: &Clip) -> String {
    format!("{} ({}, {:.2} s)", clip.name, if clip.cycle_type == CLAMP { "once" } else { "loop" }, clip.length())
}

/// A conversation through a talking activator opened (`open`) or closed: the groups played
/// once that are under way stand still, or go on. Scripts time such a conversation to a
/// moment of an object's group: Dead Money's vault screen shows Elijah for a moment of
/// its `Left`, and the terminal's script opens the talk within them (#9466).
fn hold_for_talk<'a>(open: bool, rigs: impl Iterator<Item = (Mut<'a, GroupRig>, Mut<'a, Playing>)>) -> u32 {
    let mut n = 0;
    for (mut rig, mut p) in rigs {
        if open && rig.current.is_some() && p.cycle_type == CLAMP && !p.held && !clamped_ended(&p) {
            (p.held, rig.talk_held) = (true, true);
            n += 1;
        } else if !open && rig.talk_held {
            (p.held, rig.talk_held) = (false, false);
            n += 1;
        }
    }
    n
}

/// Take the game's requests and play them; follow each playing group's end and its sound
/// keys. The sound keys of an object in the place staged behind a
/// seamless door are not sent: nobody hears that place, whose coordinates the listener's
/// can share (`world::in_staged_place`) [design, #5771].
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn drive(
    mut commands: Commands,
    mut st: ResMut<ObjectAnims>,
    mut script: Option<ResMut<ScriptState>>,
    mut rigs: Query<(Entity, &mut GroupRig, Option<&mut Playing>, Option<&mut RigMaterials>, &GlobalTransform)>,
    (mut sounds, staged): (MessageWriter<ObjectSound>, crate::world::StagedHold),
    actors: Query<&ActorRig>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut for_actors: ResMut<ActorGroups>,
    time: Res<Time>,
    mut seen: Local<std::collections::HashSet<Entity>>,
) {
    let st = &mut *st;
    let now = time.elapsed_secs();
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let game = &mut rt.game;
    game.anims.driven = true;
    let talk = game.dialogue.as_ref().is_some_and(|c| c.through.is_some());
    if st.talk != talk {
        st.talk = talk;
        let n = hold_for_talk(talk, rigs.iter_mut().filter_map(|(_, r, p, ..)| Some((r, p?))));
        if n > 0 {
            info!("playgroup: {n} group(s) {} the conversation through a talking activator", if talk { "stand still for" } else { "go on after" });
        }
    }
    let requests = std::mem::take(&mut game.anims.requests);
    // The rigs by reference and the drawn actors are needed only for a script's requests
    // and resets, so most frames build neither (#1994: they were built every frame over
    // every rig).
    let busy = !requests.is_empty() || !game.anims.resets.is_empty();
    let by_ref: HashMap<u32, Entity> = if busy { rigs.iter().map(|(e, r, ..)| (r.form_id, e)).collect() } else { HashMap::new() };
    let drawn_actors: std::collections::HashSet<u32> = if requests.is_empty() { Default::default() } else { actors.iter().map(|a| a.reference).collect() };
    let is_actor = |r: FormId| {
        drawn_actors.contains(&r.0)
            || sim.as_deref().and_then(|s| s.refs.refs.get(&r).and_then(|p| s.forms.sig(p.base))).is_some_and(|b| &b == b"NPC_" || &b == b"CREA")
    };
    // Rigs started this frame: their new clip is on them from the next frame.
    let mut started: std::collections::HashSet<Entity> = std::collections::HashSet::new();

    // Objects drawn since they were last looked at here that a script asked for while
    // they were not, or asked of before (drawn again after a load or streaming). Not
    // `is_added`: rigs drawn before the scripts run (the first frames of a load) were
    // added while this returned early above.
    if seen.len() > rigs.iter().count() {
        seen.retain(|e| rigs.contains(*e));
    }
    for (root, mut rig, _, mats, _) in &mut rigs {
        if !seen.insert(root) {
            continue;
        }
        let Some((r, asked)) = st.waiting.remove(&rig.form_id) else {
            let Some((group, name)) = game.anims.asked(FormId(rig.form_id)).map(|(g, n)| (g, n.to_string())) else { continue };
            let Some(i) = rig.find(&name) else {
                // A group its model lacks (an older save's): not what it shows (#2420).
                game.anims.not_in_model(FormId(rig.form_id), &name);
                continue;
            };
            let once = rig.clip(i).is_some_and(|c| c.cycle_type == CLAMP);
            let from = if once { StartAt::End } else { StartAt::Start };
            start(&mut commands, root, &mut rig, group, i, from, mats.map(|m| m.into_inner()), game);
            started.insert(root);
            st.stats.restored += 1;
            if !once {
                game.anims.set_playing(FormId(rig.form_id), Some(group));
            }
            info!("playgroup: {} drawn again, shows {name} {}", game.data.name(FormId(rig.form_id)), if once { "at its end" } else { "from its start" });
            continue;
        };
        let Some(name) = r.name.as_deref() else { continue };
        let Some(i) = rig.find(name) else { continue };
        let once = rig.clip(i).is_some_and(|c| c.cycle_type == CLAMP);
        let from = match (once, rig.run_time) {
            (false, _) => StartAt::Start,
            (true, false) => StartAt::End,
            (true, true) => StartAt::After(now - asked),
        };
        start(&mut commands, root, &mut rig, r.group, i, from, mats.map(|m| m.into_inner()), game);
        started.insert(root);
        st.stats.shown_when_drawn += 1;
        if from == StartAt::End {
            game.anims.set_playing(r.on, None);
        } else {
            game.anims.set_playing(r.on, Some(r.group));
        }
        match from {
            StartAt::After(s) => info!("playgroup: {} drawn (enabled at run time), plays {name} from {s:.2} s as asked while it was not", game.data.name(r.on)),
            _ => info!("playgroup: {} drawn, shows {name} as asked while it was not", game.data.name(r.on)),
        }
    }

    // Reset3DState: the group stops where it is and nothing waits to be shown (a request
    // made after the reset, in the same frame, still plays below).
    for on in std::mem::take(&mut game.anims.resets) {
        st.waiting.remove(&on.0);
        st.logged.remove(&on.0);
        st.stats.resets += 1;
        let drawn = by_ref.get(&on.0).and_then(|&e| rigs.get_mut(e).ok());
        if let Some((root, mut rig, ..)) = drawn {
            rig.current = None;
            rig.selected = None;
            rig.last = None;
            rig.talk_held = false;
            commands.entity(root).remove::<Playing>();
        }
        info!("playgroup: {} reset (Reset3DState)", game.data.name(on));
    }

    // What each object plays: the last group its model has of those asked this frame.
    let mut plays: Vec<(Entity, AnimRequest, usize, bool)> = Vec::new();
    for r in requests {
        if is_actor(r.on) && !by_ref.contains_key(&r.on.0) {
            st.stats.to_actors += 1;
            for_actors.queue.push(r);
            continue;
        }
        st.stats.asked += 1;
        let who = game.data.name(r.on);
        let group = r.name.clone().unwrap_or_else(|| format!("code {}", r.group));
        *st.stats.by_group.entry(group.clone()).or_default() += 1;
        let fresh = st.logged.insert(r.on.0, (r.group, r.start.flag())) != Some((r.group, r.start.flag()));
        let Some(&e) = by_ref.get(&r.on.0) else {
            st.stats.not_drawn += 1;
            if fresh {
                info!("playgroup: {who} plays {group} (flag {}): not drawn, shown when it is", r.start.flag());
            }
            game.anims.set_playing(r.on, None);
            st.waiting.insert(r.on.0, (r, now));
            continue;
        };
        let Ok((_, rig, ..)) = rigs.get(e) else { continue };
        let Some(i) = r.name.as_deref().and_then(|n| rig.find(n)) else {
            st.stats.no_sequence += 1;
            if fresh {
                info!("playgroup: {who} plays {group}: its model has no sequence of that name");
            }
            game.anims.set_playing(r.on, None);
            // Not what it shows when drawn again (#2420).
            if let Some(n) = r.name.as_deref() {
                game.anims.not_in_model(r.on, n);
            }
            continue;
        };
        if let Some(k) = plays.iter().position(|p| p.0 == e) {
            let (_, before, _, fresh) = plays.remove(k);
            st.stats.overtaken += 1;
            if fresh {
                info!("playgroup: {who} does not play {}: {group} was asked for after it in the same frame", before.name.as_deref().unwrap_or("-"));
            }
        }
        plays.push((e, r, i, fresh));
    }
    for (root, r, i, fresh) in plays {
        let Ok((_, mut rig, _, mats, _)) = rigs.get_mut(root) else { continue };
        let who = game.data.name(r.on);
        let desc = rig.clip(i).map(describe).unwrap_or_default();
        // The loop asked for already plays (a script asking every frame until it sees
        // it play): left as it is [design].
        let looping = rig.clip(i).is_some_and(|c| c.cycle_type != CLAMP);
        if looping && rig.current == Some((r.group, i)) {
            st.stats.already += 1;
            continue;
        }
        start(&mut commands, root, &mut rig, r.group, i, StartAt::Start, mats.map(|m| m.into_inner()), game);
        started.insert(root);
        st.stats.started += 1;
        if fresh {
            info!("playgroup: {who} plays {desc}, flag {}", r.start.flag());
        }
    }

    let has_freq_overrides = game.has_anim_frequencies();

    // Ends, live frequency overrides, and sound keys.
    for (root, mut rig, playing, _, at) in &mut rigs {
        if started.contains(&root) {
            continue;
        }
        let Some(p_ref) = playing.as_deref() else { continue };
        let cycles = cycle_count(p_ref.time, p_ref.start, p_ref.stop, p_ref.cycle_type);
        let t = p_ref.sequence_time();
        let p_start = p_ref.start;
        let ended = clamped_ended(p_ref);
        // Sound keys of the group playing, passed since last frame.
        if let (Some((_, i)), Some((t0, c0)), false) = (rig.current, rig.last, crate::world::in_staged_place(&staged, root)) {
            if let Some(clip) = rig.clip(i) {
                for (kt, k) in &clip.text_keys {
                    if passed(*kt, (t0, c0), (t, cycles), p_start) {
                        if let Some(key) = fnv_collide::anim::AnimSequence::sound_of(k) {
                            st.stats.sounds += 1;
                            let w = crate::world::bevy_to_game(at.translation()).to_array();
                            info!("playgroup: {} passes the sound key {key} of {} at {kt:.3} s", game.data.name(FormId(rig.form_id)), clip.name);
                            sounds.write(ObjectSound { at: w, key: key.to_string() });
                        }
                    }
                }
            }
        }
        rig.last = Some((t, cycles));
        if ended {
            if let Some((g, _)) = rig.current.take() {
                st.stats.ended += 1;
                let id = FormId(rig.form_id);
                if game.anims.playing(id) == Some(g) {
                    game.anims.set_playing(id, None);
                }
                debug!("playgroup: {} holds the end of its group", game.data.name(id));
            }
        }
        if has_freq_overrides || rig.freq_overridden {
            let base = rig.base_frequency(&p_ref.name).unwrap_or(p_ref.frequency);
            let (freq, overridden) = resolve_frequency(game, rig.form_id, &p_ref.name, base);
            let needs_write = p_ref.frequency.to_bits() != freq.to_bits();
            if needs_write {
                if let Some(mut p) = playing {
                    p.frequency = freq;
                }
            }
            if rig.freq_overridden != overridden {
                rig.freq_overridden = overridden;
            }
        }
    }
}

/// How many cycles a group has begun since its start: a clamped one holds its end and
/// begins no other (its keys are not passed again).
fn cycle_count(time: f32, start: f32, stop: f32, cycle_type: i64) -> i64 {
    if cycle_type == CLAMP {
        return 0;
    }
    ((time - start) / (stop - start).max(1e-6)).floor() as i64
}

/// Whether a key at sequence time `kt` was passed between the last frame's (time, cycle)
/// and this one's; a group just started has `(start - 1, 0)` as its last frame, so a key
/// at its start time counts.
fn passed(kt: f32, (t0, c0): (f32, i64), (t, c): (f32, i64), start: f32) -> bool {
    let from = if c0 != c { start - 1.0 } else { t0 };
    kt > from && kt <= t
}

/// `playgroup summary: …` at exit.
pub fn report(mut exit: MessageReader<AppExit>, st: Res<ObjectAnims>) {
    if exit.read().last().is_none() {
        return;
    }
    let s = &st.stats;
    let groups: Vec<String> = s.by_group.iter().map(|(g, n)| format!("{g} {n}")).collect();
    info!(
        "playgroup summary: {} asked ({}); {} started, {} overtaken in the same frame, {} loops already playing, {} played once and ended, {} for objects not drawn ({} shown when drawn), {} shown again when drawn again, {} without a sequence of that name; {} sound keys; {} for actors (actor group summary); {} resets (Reset3DState)",
        s.asked,
        if groups.is_empty() { "-".to_string() } else { groups.join(", ") },
        s.started,
        s.overtaken,
        s.already,
        s.ended,
        s.not_drawn,
        s.shown_when_drawn,
        s.restored,
        s.no_sequence,
        s.sounds,
        s.to_actors,
        s.resets
    );
}

/// A rig [`publish_poses`] reads: its clip, and the reference or scripted group it moves.
type PosedRig = (&'static Playing, AnyOf<(&'static nvf_play::RefVisual, &'static GroupRig)>);

/// The clip every drawn object plays and how far into it (seconds after its start), for
/// the collision that follows it (`nvf_play::phys::ObjectPoses`, issue #1396): the rigs
/// of scripted groups, idles, activators and containers alike.
/// The full-detail ring's draw-only rigs (`nvf_play::DrawOnly`) are not the game's: their
/// poses are not published.
pub fn publish_poses(poses: Option<ResMut<nvf_play::phys::ObjectPoses>>, rigs: Query<PosedRig, Without<nvf_play::DrawOnly>>) {
    let Some(mut poses) = poses else { return };
    let poses = &mut poses.playing;
    let started = crate::anim_probe::on().then(std::time::Instant::now);
    poses.clear();
    let mut bytes = 0u64;
    for (p, (visual, group)) in &rigs {
        let Some(r) = group.map(|g| g.form_id).or(visual.map(|v| v.0)) else { continue };
        bytes += p.name.len() as u64;
        poses.insert(r, (p.name.clone(), p.sequence_time() - p.start));
    }
    if let Some(t) = started {
        use crate::anim_probe::{add, K};
        add(K::PoseNs, t.elapsed().as_nanos() as u64);
        add(K::PosePublishes, 1);
        add(K::PoseRigs, poses.len() as u64);
        add(K::PoseNameBytes, bytes);
    }
}

/// A model a script enabled at run time (`nvf_play::script_draw`) whose rig has named
/// sequences gets a [`GroupRig`] as render streaming's do (world.rs).
fn script_drawn(mut commands: Commands, mut models: ModelCtx, added: Query<(Entity, &ScriptDrawnRig), Added<ScriptDrawnRig>>) {
    for (e, d) in &added {
        let Some(model) = models.model(&d.path) else { continue };
        let mut rig = GroupRig::new(d.reference, model, &d.path, d.nodes.clone());
        rig.run_time = true;
        commands.entity(e).insert(rig);
    }
}

/// Tells the game which sequences each drawn object's model has, for
/// GetAnimSequenceFrequency (`fnv_extender::nvse_jip14`), and forgets it when it is no
/// longer drawn.
fn publish_sequences(
    mut script: Option<ResMut<ScriptState>>,
    added: Query<(Entity, &GroupRig), Added<GroupRig>>,
    mut gone: RemovedComponents<GroupRig>,
    mut told: Local<HashMap<Entity, u32>>,
) {
    let Some(game) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) else { return };
    for e in gone.read() {
        if let Some(r) = told.remove(&e) {
            if !told.values().any(|&o| o == r) {
                game.set_sequences(FormId(r), None);
            }
        }
    }
    for (e, rig) in &added {
        told.insert(e, rig.form_id);
        game.set_sequences(FormId(rig.form_id), Some(rig.sequence_names()));
    }
}

/// Added by nvforever with `--play`.
pub struct ObjectAnimsPlugin;

impl Plugin for ObjectAnimsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ObjectAnims>()
            .init_resource::<ActorGroups>()
            .add_message::<ObjectSound>()
            .add_systems(Update, (script_drawn, drive).chain().after(nvf_play::PlaySet::Scripts).before(crate::advance_animations))
            // Before physics poses the collision from it (`nvf_play::phys::pose_groups`):
            // what was drawn last frame.
            .add_systems(Update, publish_poses.before(nvf_play::PlaySet::Physics))
            .add_systems(Update, publish_sequences.before(nvf_play::PlaySet::Scripts))
            // Actors' groups (actor_groups.rs): before their idles advance and they are posed.
            .add_systems(Update, crate::actor_groups::drive.after(drive).before(crate::idles::drive).before(crate::locomotion::walk_test))
            .add_systems(Last, (report, crate::actor_groups::report));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::anims::Start;

    #[test]
    fn sound_keys_are_passed_once() {
        // The tripwire's Forward: its sound key 0.00001 s in, the clip 0.5 s, clamped.
        let (start, stop) = (0.0, 0.5);
        let first = (start - 1.0, 0);
        let t1 = 0.016;
        assert!(passed(0.00001, first, (t1, cycle_count(t1, start, stop, CLAMP)), start));
        // The bear trap's Forward (0.1 s, key at 0.033): passed on the frame that ends it,
        // and not again while its end is held.
        let (k, stop) = (0.0333, 0.1);
        assert!(passed(k, (0.025, 0), (0.05, cycle_count(0.05, start, stop, CLAMP)), start));
        assert!(!passed(k, (0.05, 0), (0.1, cycle_count(0.12, start, stop, CLAMP)), start));
        // A loop passes its keys again in its next cycle.
        assert_eq!(cycle_count(0.12, start, stop, 0), 1);
        assert!(passed(k, (0.09, 0), (0.04, 1), start));
    }

    fn make_clip(name: &str, start: f32, stop: f32, frequency: f32, cycle_type: i64) -> Clip {
        let mut c = Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
        c.name = name.to_string();
        c.start = start;
        c.stop = stop;
        c.frequency = frequency;
        c.cycle_type = cycle_type;
        c
    }

    fn make_model(groups: Vec<Clip>, idle: Option<Clip>) -> Arc<PreparedModel> {
        Arc::new(PreparedModel {
            rig: Some(nvf_assets::model::Rig {
                nodes: Vec::new(),
                shapes: Vec::new(),
                idle,
                door: None,
                groups,
                effect: None,
            }),
            ..Default::default()
        })
    }

    fn advance_test_animations(
        time: Res<Time>,
        playing: Query<&mut Playing>,
        transforms: Query<&mut Transform>,
        visibility: Query<&mut Visibility>,
    ) {
        nvf_assets::anim_play::advance_instances(time, playing, transforms, visibility);
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<ObjectAnims>()
            .init_resource::<ActorGroups>()
            .add_message::<ObjectSound>()
            .insert_resource(ScriptState::over_plugins(&[]))
            .add_systems(Update, (drive, advance_test_animations).chain());
        app
    }

    fn step_app(app: &mut App, dt_secs: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(dt_secs));
        app.update();
    }

    fn run_script_on(app: &mut App, form_id: u32, body: &str) {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        let ctx = fnv_game::game::RunCtx { self_ref: Some(FormId(form_id)), ..Default::default() };
        game.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), ctx)
            .unwrap_or_else(|e| panic!("{body}: {e}"));
    }

    fn queue_play_group(app: &mut App, form_id: u32, group: u16, name: &str) {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.anims.set_playing(FormId(form_id), Some(group));
        game.anims.requests.push(AnimRequest {
            on: FormId(form_id),
            group,
            name: Some(name.to_string()),
            start: Start::Immediate,
        });
    }

    #[test]
    fn vanilla_without_override_keeps_clip_frequency_and_advances_normally() {
        let mut app = test_app();
        let ref_id = 0x0001_0001;
        let forward = make_clip("Forward", 0.0, 1.0, 1.25, CLAMP);
        let model = make_model(vec![forward], None);
        let root = app
            .world_mut()
            .spawn((GroupRig::new(ref_id, model, "test.nif", HashMap::new()), GlobalTransform::default()))
            .id();

        queue_play_group(&mut app, ref_id, 2, "Forward");
        step_app(&mut app, 0.4);
        let p = app.world().get::<Playing>(root).expect("playing started");
        assert_eq!(p.frequency, 1.25);
        assert!((p.time - 0.5).abs() < 1e-4, "expected 0.5, got {}", p.time);
        assert!(!app.world().get::<GroupRig>(root).unwrap().freq_overridden);
        assert_eq!(app.world().get::<GroupRig>(root).unwrap().selected_clip(), Some(0));

        // Completes normally on next step and clears game.anims.playing.
        step_app(&mut app, 0.5);
        assert!(app.world().get::<Playing>(root).unwrap().time >= 1.0);
        step_app(&mut app, 0.1);
        let playing = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.anims.playing(FormId(ref_id));
        assert_eq!(playing, None);
        let rig = app.world().get::<GroupRig>(root).unwrap();
        assert!(rig.current.is_none());
        assert_eq!(rig.selected_clip(), Some(0), "the final pose still belongs to Forward");
    }

    /// An object with a loop (Forward, 25 s) and two groups played once (Backward 7 s with
    /// a sound key at its start, Left 2 s), and the app it is in.
    fn field_app() -> (App, Entity) {
        let mut app = test_app();
        let open = make_clip("Forward", 0.0, 25.0, 1.0, 0);
        let mut close = make_clip("Backward", 0.0, 7.0, 1.0, CLAMP);
        close.text_keys.push((0.0, "Sound: TestClose".to_string()));
        let left = make_clip("Left", 0.0, 2.0, 1.0, CLAMP);
        let rig = GroupRig::new(FIELD, make_model(vec![open, close, left], None), "test.nif", HashMap::new());
        let root = app.world_mut().spawn((rig, GlobalTransform::default())).id();
        (app, root)
    }

    const FIELD: u32 = 0x0001_0005;

    /// Ask the field for groups in one frame, and go on by `dt`.
    fn ask_field(app: &mut App, groups: &[&str], start: Start, dt: f32) {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        for name in groups {
            let group = match *name {
                "Forward" => 3,
                "Backward" => 4,
                "Left" => 5,
                _ => 6,
            };
            game.anims.requests.push(AnimRequest { on: FormId(FIELD), group, name: Some(name.to_string()), start });
        }
        step_app(app, dt);
    }

    #[track_caller]
    fn field_shows(app: &App, root: Entity, name: &str, time: f32) {
        let p = app.world().get::<Playing>(root).unwrap();
        assert!(p.name == name && (p.time - time).abs() < 1e-3, "expected {name} at {time}, shows {} at {}", p.name, p.time);
    }

    /// Either flag starts a group at once, over a loop and over another played once, which
    /// does not resume [observed: original game, 2026-12-24, #8288].
    #[test]
    fn a_group_cuts_in_at_once_and_what_it_cut_does_not_resume() {
        for flag in [Start::Normal, Start::Immediate] {
            let (mut app, root) = field_app();
            ask_field(&mut app, &["Forward"], flag, 6.0);
            ask_field(&mut app, &["Backward"], flag, 2.0);
            field_shows(&app, root, "Backward", 2.0);
            ask_field(&mut app, &["Left"], flag, 0.5);
            field_shows(&app, root, "Left", 0.5);
            for _ in 0..4 {
                step_app(&mut app, 1.0);
            }
            assert_eq!(app.world().get::<Playing>(root).unwrap().name, "Left", "its end is held");
            assert!(app.world().get::<GroupRig>(root).unwrap().current.is_none());
        }
    }

    /// Of two groups asked for in one pass only the last plays, from its start, whichever
    /// loops; the first leaves no sound key [observed: original game, 2026-12-24, capture
    /// p52h_playgroup_same_pass_9534]. One the model lacks takes nothing's place [design].
    #[test]
    fn of_two_groups_in_one_pass_only_the_last_plays() {
        for flag in [Start::Normal, Start::Immediate] {
            for (asked, plays) in [
                (["Backward", "Left"], "Left"),
                (["Left", "Backward"], "Backward"),
                (["Backward", "Forward"], "Forward"),
                (["Forward", "Backward"], "Backward"),
                (["Backward", "Right"], "Backward"),
            ] {
                let (mut app, root) = field_app();
                ask_field(&mut app, &asked, flag, 0.5);
                field_shows(&app, root, plays, 0.5);
                step_app(&mut app, 0.5);
                field_shows(&app, root, plays, 1.0);
                let sounds = app.world().resource::<Messages<ObjectSound>>().len();
                assert_eq!(sounds, usize::from(plays == "Backward"), "{asked:?}: only what plays is heard");
            }
        }
    }

    /// A group played once asked for again while it runs starts over [observed: original
    /// game, 2026-12-24, #8288]; a loop goes on [design].
    #[test]
    fn a_group_played_once_asked_for_again_starts_over() {
        for flag in [Start::Normal, Start::Immediate] {
            let (mut app, root) = field_app();
            ask_field(&mut app, &["Backward"], flag, 1.0);
            ask_field(&mut app, &["Backward"], flag, 0.5);
            field_shows(&app, root, "Backward", 0.5);
            ask_field(&mut app, &["Forward"], flag, 1.0);
            ask_field(&mut app, &["Forward"], flag, 0.5);
            field_shows(&app, root, "Forward", 1.5);
        }
    }

    #[test]
    fn a_conversation_through_a_talking_activator_holds_a_group_played_once() {
        let mut app = test_app();
        let (once, looped, ended) = (0x0001_0011, 0x0001_0012, 0x0001_0013);
        let mut roots = Vec::new();
        for (id, clip) in [(once, make_clip("Left", 0.0, 2.0, 1.0, CLAMP)), (looped, make_clip("Left", 0.0, 9.0, 1.0, 0)), (ended, make_clip("Left", 0.0, 0.5, 1.0, CLAMP))] {
            let rig = GroupRig::new(id, make_model(vec![clip], None), "test.nif", HashMap::new());
            roots.push(app.world_mut().spawn((rig, GlobalTransform::default())).id());
            queue_play_group(&mut app, id, 5, "Left");
        }
        let time = |app: &App, i: usize| app.world().get::<Playing>(roots[i]).unwrap().time;
        let talk = |app: &mut App, through: Option<u32>| {
            let mut script = app.world_mut().resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().game.dialogue = through.map(|t| fnv_game::dialogue::Conversation {
                actor: FormId(0x99),
                through: (t != 0).then_some(FormId(t)),
                line: None,
                choices: Vec::new(),
                topic_list: false,
                lines: 0,
                then: None,
                ending: false,
            });
        };
        step_app(&mut app, 1.0);
        // Face to face: everything plays on.
        talk(&mut app, Some(0));
        step_app(&mut app, 0.25);
        assert!((time(&app, 0) - 1.25).abs() < 1e-4);
        talk(&mut app, None);
        step_app(&mut app, 0.0);
        // Through an intercom: the one under way stands still, the loop goes on.
        talk(&mut app, Some(0x77));
        step_app(&mut app, 3.0);
        step_app(&mut app, 3.0);
        assert!((time(&app, 0) - 1.25).abs() < 1e-4, "{}", time(&app, 0));
        assert!(!app.world().get::<Playing>(roots[1]).unwrap().held);
        assert!(!app.world().get::<GroupRig>(roots[2]).unwrap().talk_held);
        let playing = |app: &App| app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.anims.playing(FormId(once));
        assert_eq!(playing(&app), Some(5), "scripts still see it play");
        // Over: it plays to its end.
        talk(&mut app, None);
        step_app(&mut app, 0.5);
        assert!((time(&app, 0) - 1.75).abs() < 1e-4, "{}", time(&app, 0));
        step_app(&mut app, 0.5);
        step_app(&mut app, 0.1);
        assert_eq!(playing(&app), None);
    }

    /// While a group stands still for the talk, a request replaces it, with flag 0 as with
    /// flag 1, and is not held or let go [observed: original game, 2026-12-24, #8288, that
    /// flag 0 does not wait; hypothesis: that a talk makes no difference to it].
    #[test]
    fn requests_during_the_talk_replace_the_group_standing_still() {
        for start in [Start::Normal, Start::Immediate] {
            let mut app = test_app();
            let id = 0x0001_0021;
            let groups = vec![make_clip("Left", 0.0, 2.0, 1.0, CLAMP), make_clip("Right", 0.0, 2.0, 1.0, CLAMP)];
            let rig = GroupRig::new(id, make_model(groups, None), "test.nif", HashMap::new());
            let root = app.world_mut().spawn((rig, GlobalTransform::default())).id();
            let talk = |app: &mut App, on: bool| {
                app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.dialogue = on.then(|| fnv_game::dialogue::Conversation {
                    actor: FormId(0x99),
                    through: Some(FormId(0x77)),
                    line: None,
                    choices: Vec::new(),
                    topic_list: false,
                    lines: 0,
                    then: None,
                    ending: false,
                });
            };
            queue_play_group(&mut app, id, 5, "Left");
            step_app(&mut app, 1.0);
            talk(&mut app, true);
            step_app(&mut app, 0.5);
            queue_play_group(&mut app, id, 6, "Right");
            app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.anims.requests[0].start = start;
            step_app(&mut app, 0.5);
            let at = |app: &App| app.world().get::<Playing>(root).map(|p| (p.name.clone(), p.time, p.held)).unwrap();
            assert_eq!(at(&app), ("Right".to_string(), 0.5, false));
            assert!(!app.world().get::<GroupRig>(root).unwrap().talk_held);
            // Held for another reason: the talk's end leaves it.
            app.world_mut().get_mut::<Playing>(root).unwrap().held = true;
            talk(&mut app, false);
            step_app(&mut app, 0.5);
            assert_eq!(at(&app), ("Right".to_string(), 0.5, true));
        }
    }

    #[test]
    fn exact_case_insensitive_and_wildcard_precedence_play_at_override_speeds() {
        let mut app = test_app();
        let ref_id = 0x0001_0002;
        let idle = make_clip("Idle", 0.0, 4.0, 1.0, 0);
        let forward = make_clip("Forward", 0.0, 4.0, 1.0, CLAMP);
        let model = make_model(vec![idle.clone(), forward], Some(idle.clone()));
        let idle_playing = Playing::new("test.nif", &idle, |_| None);
        let root = app
            .world_mut()
            .spawn((GroupRig::new(ref_id, model, "test.nif", HashMap::new()), idle_playing, GlobalTransform::default()))
            .id();

        // "*" at 1.5 speeds up Idle; exact "fOrWaRd" at 2.0 overrides "*" for Forward.
        run_script_on(&mut app, ref_id, "SetAnimSequenceFrequency \"*\" 1.5\nSetAnimSequenceFrequency \"fOrWaRd\" 2.0");

        step_app(&mut app, 0.5);
        let p = app.world().get::<Playing>(root).unwrap();
        assert_eq!(p.name, "Idle");
        assert_eq!(p.frequency, 1.5);
        assert!((p.time - 0.75).abs() < 1e-4, "Idle should advance at 1.5x, got {}", p.time);

        // Start Forward: exact match (2.0) beats wildcard (1.5).
        queue_play_group(&mut app, ref_id, 2, "Forward");
        step_app(&mut app, 0.5);
        let p = app.world().get::<Playing>(root).unwrap();
        assert_eq!(p.name, "Forward");
        assert_eq!(p.frequency, 2.0);
        assert!((p.time - 1.0).abs() < 1e-4, "Forward should advance at 2.0x, got {}", p.time);
    }

    #[test]
    fn zero_frequency_pauses_without_prematurely_completing() {
        let mut app = test_app();
        let ref_a = 0x0001_0003;
        let ref_b = 0x0001_0004;
        let normal = make_clip("Forward", 0.0, 1.0, 1.0, CLAMP);
        let zero_len = make_clip("Forward", 0.0, 0.0, 1.0, CLAMP);
        let root_a = app
            .world_mut()
            .spawn((GroupRig::new(ref_a, make_model(vec![normal], None), "a.nif", HashMap::new()), GlobalTransform::default()))
            .id();
        let root_b = app
            .world_mut()
            .spawn((GroupRig::new(ref_b, make_model(vec![zero_len], None), "b.nif", HashMap::new()), GlobalTransform::default()))
            .id();

        run_script_on(&mut app, ref_a, "SetAnimSequenceFrequency \"Forward\" 0.0");
        run_script_on(&mut app, ref_b, "SetAnimSequenceFrequency \"Forward\" 0.0");
        queue_play_group(&mut app, ref_a, 2, "Forward");
        queue_play_group(&mut app, ref_b, 2, "Forward");

        for _ in 0..4 {
            step_app(&mut app, 0.5);
            assert_eq!(app.world().get::<Playing>(root_a).unwrap().time, 0.0);
            assert_eq!(app.world().get::<Playing>(root_b).unwrap().time, 0.0);
            let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(game.anims.playing(FormId(ref_a)), Some(2), "paused normal clip must not complete");
            assert_eq!(game.anims.playing(FormId(ref_b)), Some(2), "paused zero-length clip must not complete");
        }

        // Unpausing at 2.0x resumes and finishes both cleanly.
        run_script_on(&mut app, ref_a, "SetAnimSequenceFrequency \"Forward\" 2.0");
        run_script_on(&mut app, ref_b, "SetAnimSequenceFrequency \"Forward\" 2.0");
        step_app(&mut app, 0.6); // ref_a advances 1.2 >= 1.0, ref_b has frequency 2.0 > 0
        step_app(&mut app, 0.1);
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!(game.anims.playing(FormId(ref_a)), None);
        assert_eq!(game.anims.playing(FormId(ref_b)), None);
    }

    #[test]
    fn live_mid_sequence_frequency_update_and_clear_restores_base() {
        let mut app = test_app();
        let ref_id = 0x0001_0005;
        let forward = make_clip("Forward", 0.0, 10.0, 1.5, CLAMP);
        let root = app
            .world_mut()
            .spawn((GroupRig::new(ref_id, make_model(vec![forward], None), "test.nif", HashMap::new()), GlobalTransform::default()))
            .id();

        // Start at base NIF frequency 1.5.
        queue_play_group(&mut app, ref_id, 2, "Forward");
        step_app(&mut app, 0.4);
        assert!((app.world().get::<Playing>(root).unwrap().time - 0.6).abs() < 1e-4);

        // Live mid-sequence bump to 2.0x.
        run_script_on(&mut app, ref_id, "SetAnimSequenceFrequency \"Forward\" 2.0");
        step_app(&mut app, 0.5);
        assert_eq!(app.world().get::<Playing>(root).unwrap().frequency, 2.0);
        assert!((app.world().get::<Playing>(root).unwrap().time - 1.6).abs() < 1e-4);

        // Live mid-sequence pause at 0.0.
        run_script_on(&mut app, ref_id, "SetAnimSequenceFrequency \"Forward\" 0.0");
        step_app(&mut app, 0.5);
        assert_eq!(app.world().get::<Playing>(root).unwrap().frequency, 0.0);
        assert!((app.world().get::<Playing>(root).unwrap().time - 1.6).abs() < 1e-4);

        // Clearing overrides restores the clip's own base frequency (1.5).
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.other.jip14.anim_freq.clear();
        step_app(&mut app, 0.4);
        let p = app.world().get::<Playing>(root).unwrap();
        assert_eq!(p.frequency, 1.5);
        assert!((p.time - 2.2).abs() < 1e-4);
        assert!(!app.world().get::<GroupRig>(root).unwrap().freq_overridden);
    }

    #[test]
    fn non_finite_negative_and_extreme_frequencies_are_sanitized() {
        let mut app = test_app();
        let ref_id = 0x0001_0006;
        let forward = make_clip("Forward", 0.0, 100.0, 1.0, CLAMP);
        let root = app
            .world_mut()
            .spawn((GroupRig::new(ref_id, make_model(vec![forward], None), "test.nif", HashMap::new()), GlobalTransform::default()))
            .id();

        queue_play_group(&mut app, ref_id, 2, "Forward");
        // Negative frequency clamps to 0.0 (paused).
        run_script_on(&mut app, ref_id, "SetAnimSequenceFrequency \"Forward\" -5.0");
        step_app(&mut app, 0.5);
        assert_eq!(app.world().get::<Playing>(root).unwrap().frequency, 0.0);
        assert_eq!(app.world().get::<Playing>(root).unwrap().time, 0.0);

        // Direct non-finite map entries are ignored, falling back to base frequency (1.0).
        {
            let mut script = app.world_mut().resource_mut::<ScriptState>();
            let anim_freq = &mut script.rt.as_mut().unwrap().game.other.jip14.anim_freq;
            anim_freq.insert((FormId(ref_id), "forward".to_string()), f32::NAN);
        }
        step_app(&mut app, 0.25);
        assert_eq!(app.world().get::<Playing>(root).unwrap().frequency, 1.0);
        assert!((app.world().get::<Playing>(root).unwrap().time - 0.25).abs() < 1e-4);

        // Extreme finite frequency is clamped to MAX_PLAYBACK_FREQUENCY so time stays finite.
        run_script_on(&mut app, ref_id, "SetAnimSequenceFrequency \"Forward\" 999999");
        step_app(&mut app, 0.01);
        let p = app.world().get::<Playing>(root).unwrap();
        assert_eq!(p.frequency, MAX_PLAYBACK_FREQUENCY);
        assert!(p.time.is_finite());
    }
}
