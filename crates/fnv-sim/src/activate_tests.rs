use super::*;
use crate::forms::{BaseForm, Door};
use crate::refs::Teleport;

const DOOR: FormId = FormId(0x100);

/// A load door of base [`DOOR`] placed in `cell`, leading to `to` (arrivals at `pos`,
/// turned `rot`).
fn load_door(id: FormId, cell: FormId, to: FormId, pos: [f32; 3], rot: [f32; 3]) -> PlacedRef {
    PlacedRef {
        id, sig: *b"REFR", edid: None, base: DOOR, cell: Some(cell), stored_in: Some(cell),
        plugin: 0, flags: 0, in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
        health: None, owner: None, lock: None,
        teleport: Some(Teleport { door: to, pos, rot, no_alarm: false }),
        enable_parent: None, linked: None, patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
        open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false, prompt: None, radiation: None,
        radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
    }
}

/// #5771: a deferred teleport (seamless doors) reports where the door leads and leaves the
/// actor where it was, for the engine to move; the same door without deferral moves it.
#[test]
fn a_deferred_teleport_leaves_the_actor_where_it_was() {
    let mut forms = FormStore::default();
    forms.sigs.insert(DOOR, *b"DOOR");
    forms.bases.insert(
        DOOR,
        BaseForm { id: DOOR, sig: *b"DOOR", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Door(Door { automatic: false, minimal_use: false }) },
    );
    let (a, b, cell_a, cell_b) = (FormId(0x10), FormId(0x11), FormId(0x20), FormId(0x21));
    let mut placed = RefTable::default();
    for r in [load_door(a, cell_a, b, [100.0, 0.0, 0.0], [0.0, 0.0, 1.5]), load_door(b, cell_b, a, [-100.0, 0.0, 0.0], [0.0; 3])] {
        placed.refs.insert(r.id, r);
    }
    let mut w = World::new(&forms, &placed, SimConfig::default());
    let p = FormId::PLAYER_REF;
    let here = (Some(cell_a), [1.0, 2.0, 3.0], [0.0, 0.0, 0.5]);
    {
        let s = w.get(p).unwrap();
        (s.cell, s.pos, s.rot) = here;
    }
    let pose = |w: &World<'_>| w.peek(p).map(|s| (s.cell, s.pos, s.rot)).unwrap();
    let through = Outcome::Teleported { to_door: b, cell: Some(cell_b), pos: [100.0, 0.0, 0.0], rot: [0.0, 0.0, 1.5] };
    let deferred = w.activate_with(p, a, ActivateOpts { scripted: false, defer_teleport: true }).unwrap();
    assert_eq!(deferred.outcome, through);
    assert_eq!(pose(&w), here, "deferred: the actor stays where it was");
    assert_eq!(w.activate(p, a).unwrap().outcome, through);
    assert_eq!(pose(&w), (Some(cell_b), [100.0, 0.0, 0.0], [0.0, 0.0, 1.5]), "not deferred: the door moves the actor");
}
