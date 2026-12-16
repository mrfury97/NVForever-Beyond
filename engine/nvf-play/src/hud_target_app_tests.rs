//! The enemy health bar's choice through whole frames of the `aim` system (#7550): who
//! gets it and why ([`SelectionTrace`]), before, during and after a menu, under both
//! menu-pause modes and across a load; and the work of building the candidate list when
//! its first entry already gets the bar.
//!
//! The menu-pause modes are stood in for by the clock [design]: under
//! `--menu-pause living` the virtual clock runs on in a conversation, so its frames carry
//! their time; under `--menu-pause original` it stops (`crate::pause::picture_held`), so
//! they carry none. The test app has no `TimePlugin`; each frame's `dt` is advanced by hand.

use super::*;
use crate::combat::ActorHit;
use crate::script::ScriptState;
use fnv_game::game::RunCtx;
use fnv_sim::{SimConfig, World};
use std::time::Duration;

const CELL: u32 = 0x0000_0D40;
const BASE: u32 = 0x0000_0D51;
/// The actor the player hits.
const VICTIM: u32 = 0x0000_0D50;
/// The crowd: placed actors that fight the player in the crowded scenes.
const CROWD: std::ops::Range<u32> = 0x0000_0D60..0x0000_0D70;
const FRAME: f32 = 0.1;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [sig.to_vec(), (data.len() as u16).to_le_bytes().to_vec(), data.to_vec()].concat()
}

fn rec(sig: &[u8; 4], id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    [sig.to_vec(), (body.len() as u32).to_le_bytes().to_vec(), 0u32.to_le_bytes().to_vec(), id.to_le_bytes().to_vec(), vec![0; 8], body].concat()
}

fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [b"GRUP".to_vec(), ((24 + body.len()) as u32).to_le_bytes().to_vec(), label.to_vec(), kind.to_le_bytes().to_vec(), vec![0; 8], body.to_vec()].concat()
}

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

/// A cell holding the player, the victim and the crowd, all of one NPC base.
fn plugin() -> fnv_esm::Plugin {
    let tes4 = rec(b"TES4", 0, &[sub(b"HEDR", &[0, 0, 0x80, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0])]);
    let acbs = [vec![0u8; 20], 0i16.to_le_bytes().to_vec(), 0u16.to_le_bytes().to_vec()].concat();
    let data = [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    let npcs = [
        rec(b"NPC_", 0x7, &[sub(b"EDID", &z("Player")), sub(b"ACBS", &acbs), sub(b"DATA", &data)]),
        rec(b"NPC_", BASE, &[sub(b"EDID", &z("HudTargetVictim")), sub(b"FULL", &z("Victim")), sub(b"ACBS", &acbs), sub(b"DATA", &data)]),
    ]
    .concat();
    let at = |x: f32| -> Vec<u8> { [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect() };
    let mut placed = rec(b"ACHR", FormId::PLAYER_REF.0, &[sub(b"EDID", &z("PlayerREF")), sub(b"NAME", &0x7u32.to_le_bytes()), sub(b"DATA", &at(0.0))]);
    for id in std::iter::once(VICTIM).chain(CROWD) {
        placed.extend(rec(b"ACHR", id, &[sub(b"NAME", &BASE.to_le_bytes()), sub(b"DATA", &at(300.0))]));
    }
    let cell = [rec(b"CELL", CELL, &[sub(b"EDID", &z("HudTargetCell"))]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed))].concat();
    let bytes = [tes4, group(*b"NPC_", 0, &npcs), group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell)))].concat();
    fnv_esm::Plugin::parse(&bytes, "HudTargetClock.esm".into()).unwrap()
}

/// An app running `aim` alone over the cell, loaded, in `Playing`.
fn app() -> App {
    let plugins = Box::leak(vec![plugin()].into_boxed_slice());
    let mut script = ScriptState::over_plugins(plugins);
    let rt = script.rt.as_mut().unwrap();
    rt.game.loaded_cells.insert(FormId(CELL));
    let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) })
        .insert_resource(State::new(PlayState::Playing))
        .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
        .init_resource::<Time>()
        .init_resource::<HudTarget>()
        .init_resource::<AimHostile>()
        .init_resource::<SelectionTrace>()
        .add_message::<ActorHit>()
        .add_systems(Update, aim);
    app
}

/// Runs `body` in the game with `actor` as its self (`DamageAV`, `RestoreAV`).
fn query(app: &mut App, actor: u32, body: &str) {
    app.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx { self_ref: Some(FormId(actor)), ..Default::default() }).unwrap_or_else(|e| panic!("`{body}`: {e}"));
        })
    });
}

fn hurt(app: &mut App, actor: u32) {
    query(app, actor, "DamageAV Health 30");
}

fn heal(app: &mut App, actor: u32) {
    query(app, actor, "RestoreAV Health 30");
}

/// `actor` fights the player from `distance` away.
fn fight(app: &mut App, actor: u32, distance: f32) {
    let mut script = app.world_mut().resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.start_combat(FormId(actor), FormId::PLAYER_REF);
    game.awareness.actors.get_mut(&FormId(actor)).unwrap().at = Some([distance, 0.0, 0.0]);
}

/// The player hits `actor` (the hit lands with the next frame).
fn hit(app: &mut App, actor: u32) {
    app.world_mut().write_message(ActorHit {
        form_id: actor,
        died: false,
        knocked_out: false,
        location: 0,
        crippled: false,
        part_crippled: false,
        torso_crippled: false,
        by: Some(FormId::PLAYER_REF),
        share: 0.3,
        guard_broken: false,
        weapon: None,
    });
}

/// One frame of `dt` seconds in `state`; the bar's choice after it.
fn frame(app: &mut App, state: PlayState, dt: f32) -> Option<Selected> {
    *app.world_mut().resource_mut::<State<PlayState>>() = State::new(state);
    app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(dt));
    app.update();
    app.world().resource::<SelectionTrace>().last
}

fn trace(app: &App) -> SelectionTrace {
    app.world().resource::<SelectionTrace>().clone()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Living,
    Original,
}

/// The issue's case: a hurt, present actor hit, 1 s played, six seconds in a
/// conversation, then the game resumed with no aim, combat or linger to show it. Returns
/// the choice on the first frame back.
fn six_seconds_in_dialogue(mode: Mode) -> Option<Selected> {
    let mut app = app();
    hurt(&mut app, VICTIM);
    frame(&mut app, PlayState::Playing, FRAME);
    assert_eq!(trace(&app).last, None, "hurt, not hit, not aimed at: no bar");
    hit(&mut app, VICTIM);
    let on = frame(&mut app, PlayState::Playing, FRAME).expect("the hit gives it the bar");
    assert_eq!((on.form_id, on.why, on.since_hit), (VICTIM, Why::Hit, Some(0.0)));
    for _ in 0..10 {
        frame(&mut app, PlayState::Playing, FRAME);
    }
    let before = trace(&app);
    let menu_dt = match mode {
        Mode::Living => FRAME,
        Mode::Original => 0.0,
    };
    for _ in 0..60 {
        frame(&mut app, PlayState::Dialogue, menu_dt);
    }
    assert_eq!(trace(&app), before, "{mode:?}: a conversation leaves the choice as it was");
    frame(&mut app, PlayState::Playing, FRAME)
}

#[test]
fn a_hit_outlives_six_seconds_of_dialogue_in_both_modes() {
    for mode in [Mode::Living, Mode::Original] {
        let back = six_seconds_in_dialogue(mode).unwrap_or_else(|| panic!("{mode:?}: the hit ran out in the conversation"));
        assert_eq!((back.form_id, back.why), (VICTIM, Why::Hit), "{mode:?}");
        // 1.1 s played since the hit (10 frames after it, and this one); the menu's six
        // seconds not counted.
        let age = back.since_hit.unwrap();
        assert!((age - 1.1).abs() < 1e-3, "{mode:?}: hit {age} s ago");
    }
}

#[test]
fn the_hit_still_runs_out_once_played() {
    let mut app = app();
    hurt(&mut app, VICTIM);
    hit(&mut app, VICTIM);
    let mut shown = 0;
    while frame(&mut app, PlayState::Playing, FRAME).is_some_and(|s| s.why == Why::Hit) {
        shown += 1;
        // A conversation midway does not count.
        if shown == 20 {
            for _ in 0..60 {
                frame(&mut app, PlayState::Dialogue, FRAME);
            }
        }
        assert!(shown < 100, "never ran out");
    }
    // Shown on the frames 0 to about 4.9 s after the hit, its own frame counted as 0
    // (a frame either way for the sum of the frames' f32 seconds).
    let want = (HIT_SECONDS / FRAME).round() as i32;
    assert!((shown - want).abs() <= 1, "shown on {shown} played frames, about {want} expected");
    assert_eq!(trace(&app).last, None);
}

#[test]
fn a_load_forgets_the_hit() {
    let mut app = app();
    hurt(&mut app, VICTIM);
    hit(&mut app, VICTIM);
    assert_eq!(frame(&mut app, PlayState::Playing, FRAME).map(|s| s.why), Some(Why::Hit));
    frame(&mut app, PlayState::Loading, FRAME);
    assert_eq!(frame(&mut app, PlayState::Playing, FRAME), None, "the hit of the area left does not carry over");
}

#[test]
fn a_hit_landing_in_a_menu_counts_from_the_return() {
    // A hit read while the game is not played (a projectile landing as the Pip-Boy opens)
    // starts its clock at once, and the menu's time does not run it down.
    let mut app = app();
    hurt(&mut app, VICTIM);
    hit(&mut app, VICTIM);
    frame(&mut app, PlayState::Menu, FRAME);
    for _ in 0..60 {
        frame(&mut app, PlayState::Menu, FRAME);
    }
    let back = frame(&mut app, PlayState::Playing, FRAME).expect("the hit gives it the bar");
    assert_eq!((back.form_id, back.why), (VICTIM, Why::Hit));
    assert!((back.since_hit.unwrap() - FRAME).abs() < 1e-3, "{back:?}");
}

#[test]
fn the_hit_clock_counts_only_played_frames() {
    let mut m = Memory { hit_ago: HashMap::from([(7, 1.0)]), ..Memory::default() };
    for s in [PlayState::Menu, PlayState::Dialogue, PlayState::Loading] {
        m.age_hits(s, 10.0);
        assert_eq!(m.hit_ago.get(&7), Some(&1.0), "{s:?}");
    }
    m.age_hits(PlayState::Playing, 1.0);
    assert_eq!(m.hit_ago.get(&7), Some(&2.0));
    m.age_hits(PlayState::Playing, HIT_SECONDS);
    assert!(m.hit_ago.is_empty());
}

/// The crowded scene of the measure: the cell's 17 actors (the victim and the crowd of 16)
/// in every run, `fighters` of the crowd fighting the player (hurt, at 200 + 10 i units),
/// and the victim, hit, hurt on `valid` of every 4 frames (so the first candidate gets the
/// bar on those). Returns the trace after `frames` frames, the choices made, and the time
/// the frames took.
fn crowded(fighters: u32, valid: u32, frames: u32) -> (SelectionTrace, Vec<Option<(u32, Why)>>, Duration) {
    let mut app = app();
    for (i, id) in CROWD.take(fighters as usize).enumerate() {
        hurt(&mut app, id);
        fight(&mut app, id, 200.0 + 10.0 * i as f32);
    }
    let mut picks = Vec::new();
    let mut took = Duration::ZERO;
    let mut victim_hurt = false;
    for n in 0..frames {
        // Hit again every second so the hit never runs out.
        if n % 10 == 0 {
            hit(&mut app, VICTIM);
        }
        let want = n % 4 < valid;
        if want != victim_hurt {
            if want { hurt(&mut app, VICTIM) } else { heal(&mut app, VICTIM) }
            victim_hurt = want;
        }
        let t = std::time::Instant::now();
        let s = frame(&mut app, PlayState::Playing, FRAME);
        took += t.elapsed();
        picks.push(s.map(|s| (s.form_id, s.why)));
    }
    (trace(&app), picks, took)
}

#[test]
fn fallback_work_when_the_first_candidate_is_valid() {
    // The measure (#7550): the candidate list, with its fighters sorted, is built every
    // frame, whether or not its first entry gets the bar. Run with `--nocapture` for the
    // table.
    const FRAMES: u32 = 200;
    eprintln!("fighters  valid-first  frames  builds  first-won  fighters-sorted  us/frame");
    for fighters in [0, 4, 16] {
        for valid in [0, 2, 4] {
            let (t, picks, took) = crowded(fighters, valid, FRAMES);
            eprintln!("{fighters:>8}  {:>10}%  {:>6}  {:>6}  {:>9}  {:>15}  {:>8.1}", valid * 25, t.frames, t.builds, t.builds_first_won, t.fighters_sorted, took.as_secs_f64() * 1e6 / FRAMES as f64);
            assert_eq!(t.frames, FRAMES);
            assert!(t.builds <= t.frames && t.builds_first_won <= t.builds, "{t:?}");
            // Built every frame today: the work this measures.
            assert_eq!(t.builds, FRAMES);
            assert_eq!(t.fighters_sorted, u64::from(fighters * FRAMES));
            // Every frame the victim is hurt, it is first (the hit) and gets the bar; else
            // the nearest fighter does, or no one.
            for (n, p) in picks.iter().enumerate() {
                let want = if (n as u32) % 4 < valid {
                    Some((VICTIM, Why::Hit))
                } else if fighters > 0 {
                    Some((CROWD.start, Why::Fighting))
                } else {
                    None
                };
                assert_eq!(*p, want, "fighters {fighters}, valid {valid}, frame {n}");
            }
            assert_eq!(t.builds_first_won, picks.iter().filter(|p| p.is_some_and(|p| p.0 == VICTIM)).count() as u32);
        }
    }
}

#[test]
fn the_order_holds_for_ties_missing_and_held_targets() {
    // Ties: fighters at one distance go in the order the awareness table lists them (by
    // reference), and the one the bar holds before them.
    assert_eq!(candidates(None, None, &[(3, 500.0), (4, 500.0), (5, 500.0)], None), vec![3, 4, 5]);
    assert_eq!(candidates(None, None, &[(3, 500.0), (4, 500.0), (5, 500.0)], Some(5)), vec![5, 3, 4]);
    // Missing: no aim, no hit, out-of-range fighters only, the held one alone.
    assert_eq!(candidates(None, None, &[(3, f32::INFINITY)], Some(9)), vec![9]);

    // The same in whole frames: three fighters at one distance; the first by reference
    // gets the bar, and keeps it once a nearer one joins (held).
    let mut app = app();
    let [a, b, c, d] = [CROWD.start, CROWD.start + 1, CROWD.start + 2, CROWD.start + 3];
    for id in [c, a, b] {
        hurt(&mut app, id);
        fight(&mut app, id, 500.0);
    }
    assert_eq!(frame(&mut app, PlayState::Playing, FRAME).map(|s| (s.form_id, s.why)), Some((a, Why::Fighting)));
    hurt(&mut app, d);
    fight(&mut app, d, 100.0);
    assert_eq!(frame(&mut app, PlayState::Playing, FRAME).map(|s| s.form_id), Some(a), "held before the nearer");
    // Missing: the held one disabled; the nearest of the rest takes it.
    query(&mut app, a, "Disable");
    assert_eq!(frame(&mut app, PlayState::Playing, FRAME).map(|s| s.form_id), Some(d));
}
