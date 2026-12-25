//! Dismemberment (docs/spec-notes/dismemberment.md): the hits that may sever or explode a
//! body part are queued by combat ([`Check`]); [`resolve`] rolls them by the rules of
//! `fnv_combat::dismember`, records the gone parts in the game (saved, read by IsLimbGone)
//! and tells the renderer ([`Dismembered`]: nvforever `dismember` draws the stumps, cuts
//! the ragdoll and throws the gore).

use bevy::prelude::*;
use fnv_combat::data::BodyPartData;
use fnv_combat::dismember::{self, Blow, Fate, OnHit, Settings};
use fnv_combat::rng::SplitMix;
use fnv_combat::vec::V3;
use fnv_sim::FormId;

use crate::combat::Combat;
use crate::hitvol::ActorParts;
use crate::script::{with_world, Runtime, ScriptState};
use crate::sim::SimState;

/// A hit that may dismember: the killing hit, or a hit on a corpse, on a body part.
#[derive(Clone, Copy, Debug)]
pub struct Check {
    pub target: FormId,
    /// The part's index in the actor's body part data (BPTD).
    pub part: usize,
    pub on_hit: OnHit,
    /// The part's condition is at or below 0 after the hit.
    pub crippled: bool,
    pub corpse: bool,
    pub overkill: f32,
    pub max_health: f32,
    pub by: Option<FormId>,
    /// Where it landed and the way it was going (game space).
    pub point: V3,
    pub dir: V3,
    /// KillActor's limb: this fate, no roll.
    pub scripted: Option<Fate>,
    /// Pre-rolled value in `[0, 1)` from Classic VATS (`crate::vats_mode`), so actual
    /// dismemberment matches the pre-rolled `VatsOutcome::dismember` / `explode`.
    pub roll: Option<f32>,
    /// Asked by an OnLoad block, dressing its place as it loads (`Dismembered::dressing`).
    pub dressing: bool,
}

/// A body part went (docs/spec-notes/dismemberment.md §5).
#[derive(Message, Clone, Copy, Debug)]
pub struct Dismembered {
    pub form_id: u32,
    /// The body part data and the part's index in it.
    pub data: FormId,
    pub part: usize,
    /// GetHitLocation's number of the part.
    pub location: i32,
    pub exploded: bool,
    /// Where the hit landed and the way it was going (game space).
    pub point: V3,
    pub dir: V3,
    /// An OnLoad block's KillActor took it as its place loaded: the renderer lays its pieces
    /// where the part was, with no blast, sound or throw (dismemberment.md §5, #9164).
    pub dressing: bool,
}

/// Whether a dressed part's gore ([`Dismembered::dressing`]) is still being laid: its
/// models read or its pieces dropping to the floor. The renderer (nvforever `dismember`)
/// sets it, and the loading screen's picture waits for it (`crate::loading`).
#[derive(Resource, Default)]
pub struct Dressing {
    pub busy: bool,
}

/// The queue and the rolls (their own generator, so the other rolls keep their sequences).
#[derive(Resource)]
pub struct Dismemberment {
    pub checks: Vec<Check>,
    rng: SplitMix,
    /// The test aid `NVF_PLAY_TEST_DISMEMBER_ROLL` (a number from 0 to 1): every roll comes
    /// out so, for checks about what follows a fate rather than its chance (#7165: which
    /// part goes decides the kill camera's path, and the seeded rolls shift with the
    /// timing of the hits before).
    forced: Option<f32>,
    settings: Option<Settings>,
    /// Parts gone so far (for the run report).
    pub severed: u32,
    pub exploded: u32,
}

impl Default for Dismemberment {
    fn default() -> Dismemberment {
        Dismemberment { checks: Vec::new(), rng: SplitMix(0xD15E), forced: forced_roll(std::env::var("NVF_PLAY_TEST_DISMEMBER_ROLL").ok().as_deref()), settings: None, severed: 0, exploded: 0 }
    }
}

/// The roll the test aid `NVF_PLAY_TEST_DISMEMBER_ROLL` asks for: a number from 0 to 1,
/// else none (and a warning for anything else set).
fn forced_roll(v: Option<&str>) -> Option<f32> {
    let v = v?.trim();
    match v.parse::<f32>() {
        Ok(r) if (0.0..=1.0).contains(&r) => {
            info!("dismember: every roll is {r} (NVF_PLAY_TEST_DISMEMBER_ROLL)");
            Some(r)
        }
        _ => {
            warn!("dismember: NVF_PLAY_TEST_DISMEMBER_ROLL={v}: not a number from 0 to 1, rolls are rolled");
            None
        }
    }
}

/// Roll the queued checks; record and announce what went.
pub fn resolve(
    c: Res<Combat>,
    mut d: ResMut<Dismemberment>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    parts: Res<ActorParts>,
    mut out: MessageWriter<Dismembered>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        d.checks.clear();
        return;
    };
    roll(&c, &mut d, &mut sim, rt, &parts, &mut out);
    // The OnDeath blocks of the frame's killing hits, now that IsLimbGone sees what they
    // took (#7230).
    with_world(rt, &mut sim, |rt| rt.game.run_held_deaths());
}

/// [`resolve`]'s rolls.
fn roll(c: &Combat, d: &mut Dismemberment, sim: &mut SimState, rt: &mut Runtime, parts: &ActorParts, out: &mut MessageWriter<Dismembered>) {
    for kill in std::mem::take(&mut rt.game.pending_scripted_kills) {
        let eligible = (|| {
            let k = scripted_check(c, parts, sim, kill.actor, kill.location, kill.by, None)?;
            let id = parts.data_of(k.target.0)?;
            let data = c.forms.body_parts.get(&id)?;
            let fate = k.scripted?;
            limb_available(rt, sim, kill.actor, kill.location).then_some((id, data, k, fate))
        })();
        let Some((id, data, k, fate)) = eligible else {
            with_world(rt, sim, |rt| rt.game.finish_vetoed_scripted_kill(kill, &[]));
            continue;
        };
        let gone = dismember::parts_gone(data, k.part, fate);
        let locations = locations_gone(data, &gone);
        let new = with_world(rt, sim, |rt| rt.game.finish_vetoed_scripted_kill(kill, &locations));
        let name = sim.ref_name(Some(&rt.game), k.target.0);
        announce(d, out, &k, (id, data), gone, &new, (name.as_deref(), "KillActor"));
    }
    if d.checks.is_empty() {
        return;
    }
    let settings = *d.settings.get_or_insert_with(|| Settings::from_forms(&c.forms));
    for k in std::mem::take(&mut d.checks) {
        let Some(data_id) = parts.data_of(k.target.0) else {
            debug!("dismember: {} has no body parts drawn", k.target);
            continue;
        };
        let Some(data) = c.forms.body_parts.get(&data_id) else { continue };
        let Some(part) = data.parts.get(k.part) else { continue };
        // A creature shot dead whose destruction stage explodes blows up whole instead
        // (`combat::turret_death`, #8149, #9129).
        if rt.game.blast_replaces_dismemberment(k.target) {
            debug!("dismember: {} blew up on death: its parts are not rolled", k.target);
            continue;
        }
        if !limb_available(rt, sim, k.target, part.location()) {
            continue;
        }
        let (fate, why) = match k.scripted {
            Some(f) => (Some(f), "KillActor".to_string()),
            None => {
                let bloody_mess = k.by.is_some_and(|a| with_world(rt, sim, |rt| rt.game.has_bloody_mess(a)));
                let sole_part = data.parts.len() == 1;
                let blow = Blow { on_hit: k.on_hit, corpse: k.corpse, crippled: k.crippled, overkill: k.overkill, max_health: k.max_health, bloody_mess, sole_part };
                let (pe, ps) = dismember::chances(part, &blow, &settings);
                let fate = dismember::decide(part, &blow, &settings, k.roll.or(d.forced).unwrap_or_else(|| d.rng.next_f32()));
                let absolute = if sole_part && !part.severable() && part.explodable() && part.location() == 0 && part.explodable_absolute() { ", sole Absolute torso" } else { "" };
                (fate, format!("overkill {:.0} of limb share {:.0}, explode {pe:.0} %, sever {ps:.0} %{absolute}{}", k.overkill, dismember::limb_health(part, k.max_health), if bloody_mess { ", Bloody Mess" } else { "" }))
            }
        };
        let Some(fate) = fate else {
            debug!("dismember: {} {}: stays ({why})", k.target, part.name.as_deref().unwrap_or("part"));
            continue;
        };
        let gone = dismember::parts_gone(data, k.part, fate);
        let locations = locations_gone(data, &gone);
        let new = with_world(rt, sim, |rt| rt.game.dismember(k.target, &locations, k.by));
        let name = sim.ref_name(Some(&rt.game), k.target.0);
        announce(d, out, &k, (data_id, data), gone, &new, (name.as_deref(), &why));
    }
}

fn limb_available(rt: &Runtime, sim: &SimState, target: FormId, location: i32) -> bool {
    // A creature flagged No Head, No Left Arm or No Right Arm has no such part
    // (actor-fields.md §1).
    !rt.game.limb_gone(target, location) && !sim.base_of(target.0).is_some_and(|base| {
        let (seed, at) = sim.pick(&rt.game, target);
        rt.game.runtime_minor_flags(base, seed, at).lacks(location)
    })
}

fn locations_gone(data: &BodyPartData, gone: &[(usize, Fate)]) -> Vec<(i32, bool)> {
    gone.iter().filter_map(|&(i, fate)| Some((data.parts.get(i)?.location(), fate == Fate::Explode))).collect()
}

fn announce(
    d: &mut Dismemberment,
    out: &mut MessageWriter<Dismembered>,
    k: &Check,
    (data_id, data): (FormId, &BodyPartData),
    gone: Vec<(usize, Fate)>,
    new: &[(i32, bool)],
    (name, why): (Option<&str>, &str),
) {
    // An exploded torso takes the whole body (`dismember::parts_gone`, #7231): the others
    // are logged as taken with it, and the renderer throws only the torso's gore.
    let whole = gone.first().filter(|&&(i, f)| dismember::takes_whole_body(data, i, f)).map(|g| g.0);
    for (i, fate) in gone {
        let Some(part) = data.parts.get(i) else { continue };
        let why = if whole.is_some_and(|t| t != i) { "with the torso" } else { why };
        let exploded = fate == Fate::Explode;
        if !new.contains(&(part.location(), exploded)) {
            continue;
        }
        if exploded {
            d.exploded += 1;
        } else {
            d.severed += 1;
        }
        let name = name.map_or_else(|| k.target.to_string(), str::to_string);
        info!("dismember: {name} {}: {} {} ({why})", k.target, part.name.as_deref().unwrap_or("part"), if exploded { "exploded" } else { "severed" });
        out.write(Dismembered { form_id: k.target.0, data: data_id, part: i, location: part.location(), exploded, point: k.point, dir: k.dir, dressing: k.dressing });
    }
}

#[cfg(test)]
mod itr_predeath_tests;
#[cfg(test)]
mod ondeath_order_tests;

/// KillActor's limb (`CombatRequest::Dismember`): the part at that location that can go,
/// its fate by its flags.
pub fn scripted_check(c: &Combat, parts: &ActorParts, sim: &SimState, actor: FormId, location: i32, by: Option<FormId>, explode: Option<bool>) -> Option<Check> {
    let data = c.forms.body_parts.get(&parts.data_of(actor.0)?)?;
    let (part, fate) = dismember::scripted(data, location)?;
    // DismemberLimb's choice (`fnv_extender::nvse_jip14`): severed, or exploded.
    let fate = match explode {
        Some(true) => dismember::Fate::Explode,
        Some(false) => dismember::Fate::Sever,
        None => fate,
    };
    let point = sim.world.peek(actor).map_or([0.0; 3], |s| [s.pos[0], s.pos[1], s.pos[2] + 40.0]);
    Some(Check { target: actor, part, on_hit: OnHit::Normal, crippled: true, corpse: true, overkill: 0.0, max_health: 0.0, by, point, dir: [0.0, 0.0, 1.0], scripted: Some(fate), roll: None, dressing: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hitvol::PosedParts;
    use fnv_combat::data::{BodyPart, BodyPartData};
    use fnv_sim::{SimConfig, World as SimWorld};

    /// The test aid `NVF_PLAY_TEST_DISMEMBER_ROLL` takes a number from 0 to 1, else rolls
    /// are rolled (#7165).
    #[test]
    fn the_forced_dismember_roll_is_a_number_from_0_to_1() {
        assert_eq!(forced_roll(Some("0.5")), Some(0.5));
        assert_eq!(forced_roll(Some(" 0 ")), Some(0.0));
        assert_eq!(forced_roll(Some("1")), Some(1.0));
        for other in ["1.5", "-0.1", "sever", "", "NaN"] {
            assert_eq!(forced_roll(Some(other)), None, "{other}");
        }
        assert_eq!(forced_roll(None), None);
    }

    fn resolve_check(parts_list: Vec<BodyPart>, on_hit: OnHit, target: FormId) -> (Vec<Dismembered>, Vec<(i32, bool)>, u32, u32) {
        resolve_check_with_roll(parts_list, on_hit, target, None)
    }

    fn resolve_check_with_roll(parts_list: Vec<BodyPart>, on_hit: OnHit, target: FormId, roll: Option<f32>) -> (Vec<Dismembered>, Vec<(i32, bool)>, u32, u32) {
        resolve_check_with(parts_list, on_hit, target, roll, None)
    }

    fn resolve_check_with(parts_list: Vec<BodyPart>, on_hit: OnHit, target: FormId, roll: Option<f32>, scripted: Option<dismember::Fate>) -> (Vec<Dismembered>, Vec<(i32, bool)>, u32, u32) {
        let script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut combat_forms = fnv_combat::CombatForms::default();
        let bptd = FormId(0x900);
        combat_forms.body_parts.insert(bptd, BodyPartData { edid: None, model: None, parts: parts_list, ragdoll: None });
        let combat = Combat::from_forms(combat_forms);
        let mut parts = ActorParts::default();
        parts.by_ref.insert(target.0, PosedParts { data: bptd, segments: Vec::new(), weapon: None });
        let mut dm = Dismemberment::default();
        dm.checks.push(Check {
            target,
            part: 0,
            on_hit,
            crippled: true,
            corpse: false,
            overkill: 12.0,
            max_health: 6.0,
            by: None,
            point: [0.0, 0.0, 10.0],
            dir: [1.0, 0.0, 0.0],
            scripted,
            roll,
            dressing: false,
        });

        let mut app = App::new();
        app.add_message::<Dismembered>()
            .insert_resource(combat)
            .insert_resource(dm)
            .insert_resource(SimState { forms, refs, world: SimWorld::new(forms, refs, SimConfig::default()) })
            .insert_resource(script)
            .insert_resource(parts)
            .add_systems(Update, resolve);
        app.update();

        let events: Vec<Dismembered> = app.world_mut().resource_mut::<Messages<Dismembered>>().drain().collect();
        let gone = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.limbs_gone(target);
        let dm = app.world().resource::<Dismemberment>();
        (events, gone, dm.exploded, dm.severed)
    }

    /// #3435: a single-part crow-style BPTD (non-severable torso with `Explodable` + `To
    /// Hit Chance - Absolute` at 100 %) explodes through `dismember::resolve` without
    /// Bloody Mess on Normal / Explode Only hits, while honoring `No Dismember/Explode` and
    /// `Dismember Only`, and leaving multi-part creatures, single-part non-torsos, ordinary
    /// torsos, and non-`Explodable` parts unchanged.
    #[test]
    fn resolve_explodes_crow_sole_absolute_torso_without_bloody_mess() {
        let crow_part = BodyPart {
            part_type: Some("Torso".into()),
            flags: vec!["Explodable".into(), "To Hit Chance - Absolute".into()],
            health_percent: 5,
            actor_value: Some("Perception Condition".into()),
            explodable_chance_percent: 100,
            ..BodyPart::default()
        };
        for on_hit in [OnHit::Normal, OnHit::ExplodeOnly] {
            let (events, gone, exploded, severed) = resolve_check(vec![crow_part.clone()], on_hit, FormId(0x1001));
            assert_eq!(gone, vec![(0, true)], "{on_hit:?}");
            assert_eq!((exploded, severed), (1, 0), "{on_hit:?}");
            assert_eq!(events.len(), 1, "{on_hit:?}");
            assert_eq!((events[0].form_id, events[0].part, events[0].location, events[0].exploded), (0x1001, 0, 0, true));
        }
        // Weapon On Hit restrictions stay enforced without Bloody Mess.
        for on_hit in [OnHit::Neither, OnHit::DismemberOnly] {
            let (events, gone, exploded, severed) = resolve_check(vec![crow_part.clone()], on_hit, FormId(0x1001));
            assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0, "{on_hit:?}");
        }

        // Control: multi-part Explodable + Absolute torso (e.g. Eyebot / ceiling turret) stays gated.
        let secondary = BodyPart { part_type: Some("Brain".into()), health_percent: 20, ..BodyPart::default() };
        let (events, gone, exploded, severed) = resolve_check(vec![crow_part.clone(), secondary], OnHit::Normal, FormId(0x1004));
        assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0);

        // Control: single-part non-severable Head 1 with Explodable + Absolute (Mr. House) stays gated.
        let house_head = BodyPart { part_type: Some("Head 1".into()), ..crow_part };
        let (events, gone, exploded, severed) = resolve_check(vec![house_head], OnHit::Normal, FormId(0x1005));
        assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0);

        // Control: ordinary non-severable torso without Absolute does not explode without Bloody Mess.
        let human_torso = BodyPart {
            part_type: Some("Torso".into()),
            flags: vec!["Explodable".into()],
            health_percent: 60,
            actor_value: Some("Endurance Condition".into()),
            explodable_chance_percent: 50,
            ..BodyPart::default()
        };
        let (events, gone, exploded, severed) = resolve_check(vec![human_torso], OnHit::Normal, FormId(0x1002));
        assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0);

        // Control: Absolute without Explodable does not explode.
        let no_explode = BodyPart {
            part_type: Some("Torso".into()),
            flags: vec!["To Hit Chance - Absolute".into()],
            health_percent: 100,
            actor_value: Some("Endurance Condition".into()),
            explodable_chance_percent: 100,
            ..BodyPart::default()
        };
        let (events, gone, exploded, severed) = resolve_check(vec![no_explode], OnHit::Normal, FormId(0x1003));
        assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0);
    }

    /// #7231: a torso that explodes takes the whole body, which the renderer draws none of:
    /// the head and the limbs are recorded exploded with it, so IsLimbGone 1 reads 1 (the
    /// bounty Fiends' OnDeath then gives the mangled head) and a later KillActor on the head
    /// finds it gone. Each part gone is announced (co-op guests record it from the message);
    /// the renderer throws only the torso's gore.
    #[test]
    fn an_exploded_torso_takes_the_head_and_limbs_with_it() {
        let part = |kind: &str, flags: &[&str], av: &str| BodyPart {
            part_type: Some(kind.into()),
            flags: flags.iter().map(|f| f.to_string()).collect(),
            health_percent: 20,
            explodable_chance_percent: 50,
            actor_value: Some(av.into()),
            ..BodyPart::default()
        };
        let body = vec![
            part("Torso", &["Explodable"], "Endurance Condition"),
            part("Head 1", &["Severable", "Explodable"], "Perception Condition"),
            part("Left Arm 1", &["Severable", "Explodable"], "Left Attack Condition"),
            part("Right Leg 1", &["Severable"], "Right Mobility Condition"),
            part("Weapon", &[], "Endurance Condition"),
        ];
        let target = FormId(0x1020);
        let (events, gone, exploded, severed) = resolve_check_with(body, OnHit::Normal, target, None, Some(dismember::Fate::Explode));
        let mut gone = gone;
        gone.sort();
        assert_eq!(gone, vec![(0, true), (1, true), (3, true), (10, true)]);
        assert_eq!((exploded, severed), (4, 0));
        assert_eq!(events.iter().map(|e| (e.location, e.exploded)).collect::<Vec<_>>(), vec![(0, true), (1, true), (3, true), (10, true)]);
        assert_eq!(events[0].location, 0, "the torso's message comes first: its gore is the one thrown");
    }

    #[test]
    fn resolve_honors_prerolled_dismember_roll() {
        let head = BodyPart {
            part_type: Some("Head 1".into()),
            flags: vec!["Severable".into(), "Explodable".into()],
            health_percent: 25,
            actor_value: Some("Perception Condition".into()),
            explodable_chance_percent: 50,
            ..BodyPart::default()
        };
        // Default severable+explodable head: 52.5% explode, 22.5% sever, 25% intact.
        let (events, gone, exploded, severed) = resolve_check_with_roll(vec![head.clone()], OnHit::Normal, FormId(0x1010), Some(0.0));
        assert_eq!(gone, vec![(1, true)]);
        assert_eq!((exploded, severed, events.len()), (1, 0, 1));

        let (events, gone, exploded, severed) = resolve_check_with_roll(vec![head.clone()], OnHit::Normal, FormId(0x1012), Some(0.6));
        assert_eq!(gone, vec![(1, false)]);
        assert_eq!((exploded, severed, events.len()), (0, 1, 1));

        let (events, gone, exploded, severed) = resolve_check_with_roll(vec![head], OnHit::Normal, FormId(0x1011), Some(0.99));
        assert!(events.is_empty() && gone.is_empty() && exploded == 0 && severed == 0);
    }
}
