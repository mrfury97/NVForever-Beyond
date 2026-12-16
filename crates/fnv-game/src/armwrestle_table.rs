//! The arm-wrestling table of the Prospector Saloon: where it stands and
//! who comes to sit across from the player. NVForever's own addition [design; the original game has no arm wrestling]; the bout itself is
//! `crate::armwrestle`.
//!
//! - **The furniture** ([`ensure`]): a table and two chairs, references the game creates
//!   (`fnv_sim::World::place`), not ones moved from the plugins, laid out as the game
//!   seats two people facing each other at a table: the Fort's plank workbench
//!   `NVGrinderWorkbench` (STAT, a top 19 from its centre across and 40 along, on X legs
//!   at its two ends), at scale 1.1, with a `Chair01TableR` and a `Chair01TableL` (FURN)
//!   across its narrow side, 26 above the floor it stands on, each facing it [observed:
//!   `fnvtool world refs --interiors` of FalloutNV.esm for the placed Chair01TableR and
//!   Chair01TableL FURN references beside diner tables, and `fnvtool esm decode --edid
//!   dinertable01NV`, 2026-11-11: the game's own pairs of chairs at a table, e.g. a
//!   Chair01TableR at (24, -57) of a dinertable01NV facing it and a Chair01TableL at
//!   (23, 60) turned 175 degrees, both 27 higher than the table]. The table is the
//!   narrowest vanilla table with room for the knees under it, so that the wrestlers'
//!   forearms stand upright [design: the grip over the diner table, whose top
//!   reaches 28.3 across its narrow side, looked bad; this one was picked of five tried
//!   in the saloon]. Every STAT, FURN, MSTT, ACTI and CONT record of FalloutNV.esm
//!   was measured by its model's vertices, and every mesh of the base and DLC archives
//!   [observed: `fnvtool esm inventory` for the records' MODL paths, `fnvtool bsa list` and
//!   `fnvtool nif decode` for the meshes' vertices]:
//!   the only narrower tops at that height, SlotMachineTable01 to 03 (18.3 from the
//!   centre, 49.5 high), are closed cabinets the knees would go into, and so are the
//!   barrels (NVWoodBarrel, top 22.3, bulging to 28.4 at knee height) [observed:
//!   `fnvtool nif decode` of the meshes from Fallout - Meshes.bsa, 2026-11-11]. The
//!   chairs are entered from the side, each enabling one side marker (the chair records' MNAM:
//!   one marker for the right chair, another for the left [observed: `fnvtool esm decode --edid
//!   Chair01TableR` and `--edid Chair01TableL`, FURN, 2026-11-11]); R on one side and L on the other, as
//!   the game pairs them, are both entered from the same side of the table, here the open
//!   hall to its south. The seated body lands on the chair's origin facing the table
//!   (docs/spec-notes/furniture.md section 4). The chairs stand nearer the table than the
//!   game sets them, 35 from its centre instead of 55 to 68, so that the wrestlers'
//!   arms can meet over it ([`SEAT_OFFSET`]). A first try, Table02 at scale 1.2 with a Stool01L at either long end, sat
//!   the wrestlers too far apart to reach across, and the stool's sitting pose leans
//!   into the table's edge (test run, 2026-11-11). They are made when the saloon
//!   loads and they are not there; a save keeps them like any created reference. They
//!   are made under fixed numbers ([`REFS`]), the same in every game, so that in co-op
//!   the host's and each guest's table are one reference: the furniture a player or the
//!   opponent sits on is named alike on every screen (`fnv_sim` numbers a guest's own
//!   created references apart from the host's) [design].
//! - **The spot** ([`TABLE_POS`]): the east end of the back hall to the restrooms, the
//!   spot chosen, the table turned so that the chairs sit west and east of it,
//!   its north end against the hall's north wall [design]. That wall has a
//!   wooden ledge from 52 to 110 above the floor standing out to y 361, and under it the
//!   wall is at y 382.5 [observed: `fnvtool phys cell`, rays north at x 300 to 410 and
//!   down at x 350, 2026-11-11]; the table's top (51.7 at scale 1.1) goes under the ledge
//!   and its end stands half a unit from the wall below it. The footprint of table,
//!   chairs and their entry points (x 267 to 433, y 236 to 358, checked with the diner
//!   table and the chairs at 59; the chairs at 35 and their entry points stand inside it,
//!   the table's north half reaches the wall, where no path goes)
//!   is clear: rays along its edges, diagonals and midlines at 10, 44 and 84 units above
//!   the floor hit nothing, the floor under the table and both chairs is at 3456, and the
//!   navmesh paths between the saloon's doors, its stools, bar, idle markers and the
//!   settler keep at least 27 units from it, besides the 24 units the paths keep from
//!   walls [observed: `fnvtool phys cell` and `fnvtool nav path`, 2026-11-11; the back
//!   door has no path]. The table does not cut the navmesh: the hall's east
//!   end is four large triangles, which a cut under its
//!   bounds takes whole, the floor at both seats with them, so the opponent could not
//!   reach his seat [observed: a test run, "the goal cannot be reached (0
//!   triangles searched)"]; no path crosses the spot.
//! - **The gate**: the table is one of the Extra co-op games (`nvf_play::extra_games`, which
//!   writes [`Game::extra_games`] each frame). With them off it is not made, one a save kept
//!   is disabled (so it is not drawn, not solid, not offered), and [`find`] does not see it;
//!   turned on, it is enabled again, or made, where the saloon is loaded [design].
//! - **The opponent** ([`opponent`]): the Goodsprings Settler (GSSettlerCM), whose package
//!   GoodspringsSettlerSaloonPackage (Travel, near a bar stool) keeps him on
//!   a stool at the bar all day; he sleeps from 22:00 for 8 hours
//!   (GSSettler04SleepPackage22x8) [observed: `fnvtool esm decode --edid GSSettlerCM` (NPC_) and
//!   `--edid` of the two PACK records, 2026-11-11]. He has no
//!   quest of his own, so a minute at the table takes nothing from the game [design]. The
//!   offer is the table's stools: a player who sits on one with nobody across is joined
//!   by him, when he is about ([`opponent_available`]) [design: lighter than a dialogue
//!   topic]. He walks there on the navmesh and sits through his AI
//!   ([`call_opponent`]: `RefExtra::seat_override`, read by `fnv_ai`), and gets up and
//!   goes back to his package after the bout ([`release_opponent`]).

use crate::game::Game;
use fnv_sim::FormId;

/// The saloon's cell [observed: `fnvtool esm decode --edid GSProspectorSaloonInterior`, the CELL record].
pub const SALOON_EDID: &str = "GSProspectorSaloonInterior";
/// The Fort's plank workbench [observed: `fnvtool esm decode --edid NVGrinderWorkbench`, the
/// STAT record, whose MODL is architecture/TheFort/NV_Grinder-Workbench.NIF: a top 40 by 19
/// from its centre and 47 above its origin on the floor; five references in FalloutNV.esm
/// by `fnvtool world refs --interiors`].
pub const TABLE_EDID: &str = "NVGrinderWorkbench";
/// The two chairs, seat 0 and seat 1: the game's pair of diner chairs [observed:
/// `fnvtool esm decode --edid Chair01TableR` and `--edid Chair01TableL`, the FURN records],
/// kept from the diner-table layout
/// [design: the saloon's own kind of chair].
pub const SEAT_EDIDS: [&str; 2] = ["Chair01TableR", "Chair01TableL"];

/// The floor at the spot [observed: `fnvtool phys cell`, rays down at the table and both
/// chairs hit 3456].
pub const FLOOR_Z: f32 = 3456.0;
/// The table's centre (game units, the cell's frame; its origin is on the floor), heading
/// and scale [design: the spot; heading pi/2 turns its narrow side (the
/// mesh's y) to face west and east]. At scale 1 the battens under its top (37 to 42 above
/// the floor, 8 to 14 from the centre across [observed: nv_grinder-workbench.nif]) are
/// at the height of a seated body's thighs (the chair's seat about 32 above the floor,
/// chair01.nif, and a thigh about 10 thick [hypothesis]); at 1.1 they are 40.7 to 46.2,
/// the top 51.7 (under the ledge of the wall behind it, at 52) and 20.9 from the centre
/// across, 44.3 along. The centre is 44.8 from the wall [observed: the wall at y 382.5].
pub const TABLE_POS: [f32; 3] = [350.0, 337.7, FLOOR_Z];
pub const TABLE_HEADING: f32 = std::f32::consts::FRAC_PI_2;
pub const TABLE_SCALE: f32 = 1.1;
/// How high the table's top is above its origin, at scale 1 [observed:
/// nv_grinder-workbench.nif, the top's vertices at 42 to 47].
pub const TABLE_TOP: f32 = 47.0;
/// The game z of the table's top surface (the clasped hands go above it, over the table's
/// x and y) [observed: the floor by `fnvtool phys cell` and the mesh by `fnvtool nif decode`,
/// times the scale].
pub const TABLE_TOP_Z: f32 = FLOOR_Z + TABLE_TOP * TABLE_SCALE;
/// The chairs' distance from the table's centre across its narrow side: as near as the
/// seated body allows [design]. The game sets Chair01 at 57 to 60 from this table's
/// centre [observed: `fnvtool world refs --interiors`, the placed Chair01TableR and
/// Chair01TableL beside NVGrinderWorkbench, 2026-11-11], where the wrestlers' shoulders are about 130 apart and their arms,
/// about 35 long each, cannot meet [observed: the shoulders at x 286
/// and 415, the run of 2026-11-11 14:10, about 5 units behind each chair's origin].
/// The workbench's top, at scale 1.1, reaches 20.9 from its centre across and is 46.2
/// to 51.7 above the floor; its legs cross at its two ends, 39 and more along it from the
/// centre, out of the knees' way [observed: nv_grinder-workbench.nif, times 1.1]. At 35
/// the seated chest (taken as about 8 in front of the chair's origin [hypothesis], as
/// measured against the diner table at 42) stays about 6 clear of the edge, the chair's
/// seat front (20 in front of its origin, chair01.nif) goes 6 under the top, and the
/// knees (about 30 in front of the chair's origin [hypothesis: a seated body]) come to
/// about 5 from the centre, short of the other wrestler's; the shoulders (about 5 behind
/// the chair's origin [observed: the run of 2026-11-11 against `fnvtool nif decode` of
/// chair01.nif]) are about 60 apart.
pub const SEAT_OFFSET: f32 = 35.0;
/// The chairs' height [observed: 26 and 27 over the table's origin for Chair01 at diner
/// tables; the chair's markers are 26 under its origin].
pub const SEAT_Z: f32 = FLOOR_Z + 26.0;
/// The numbers the table and its two seats are made under, in every game [design: in
/// the dynamic range, below a co-op guest's own (from 0xFF800000) and far above any count
/// the host's game reaches]. One already taken (never seen) falls back to
/// the next free number.
pub const REFS: [FormId; 3] = [FormId(0xFF7F_A000), FormId(0xFF7F_A001), FormId(0xFF7F_A002)];

/// How near its spot a created reference must be to be the table's (or a seat's) [design].
const SAME_SPOT: f32 = 6.0;

/// The Goodsprings Settler's base [observed: `fnvtool esm decode --edid GSSettlerCM`, the NPC_
/// record, with Strength 5 from its Stats template GSSettlerAAM (`--formid 0x00104F02`), and
/// `fnvtool world refs --cell GSProspectorSaloonInterior` for its one placement in the
/// saloon]. His reference is found in the saloon's cell by this editor ID
/// ([`opponent`]), not by number.
pub const OPPONENT_EDID: &str = "GSSettlerCM";
/// How far from the table the opponent may be to be called over (the saloon is about 1000
/// across) [design].
pub const OPPONENT_REACH: f32 = 1600.0;

/// The table and its two seats, as created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmTable {
    pub table: FormId,
    /// The seats (chairs; the field keeps its first name): seat 0 to the table's west
    /// (facing east), seat 1 to its east (facing west).
    pub stools: [FormId; 2],
}

/// Where seat `seat` stands and its heading (radians, the game's: 0 faces +y, pi/2 +x):
/// across the table's narrow side (its local y axis), each facing the table [observed:
/// the game's pairs, the chair at local -y turned as the table, the one at +y half
/// round].
pub fn stool_spot(seat: u8) -> ([f32; 3], f32) {
    let side = if seat == 0 { -1.0 } else { 1.0 };
    let (s, c) = TABLE_HEADING.sin_cos();
    // The table's local y axis in the cell's frame: heading h turns +y to (sin h, cos h).
    let (ax, ay) = (s, c);
    let pos = [TABLE_POS[0] + side * SEAT_OFFSET * ax, TABLE_POS[1] + side * SEAT_OFFSET * ay, SEAT_Z];
    let face = if seat == 0 { 0.0 } else { std::f32::consts::PI };
    (pos, wrap(TABLE_HEADING + face))
}

fn wrap(a: f32) -> f32 {
    a.rem_euclid(std::f32::consts::TAU)
}

/// The saloon's cell, by its editor ID ([`SALOON_EDID`]); the key arm wrestling matches
/// go under in co-op is its number, the same in every game (the table's own reference
/// is not necessarily).
pub fn saloon(g: &Game) -> Option<FormId> {
    g.data.by_edid(SALOON_EDID)
}

/// The Settler's reference: the one placed in the saloon whose base is [`OPPONENT_EDID`],
/// found once in the load order and kept (`Game::arm_opponent`; a lookup that finds
/// nothing is tried again). `None` without the saloon or him.
pub fn opponent(g: &Game) -> Option<FormId> {
    if let Some(r) = g.arm_opponent.get() {
        return Some(*r);
    }
    let r = find_placed(g, saloon(g)?, g.data.by_edid(OPPONENT_EDID)?)?;
    Some(*g.arm_opponent.get_or_init(|| r))
}

/// The first reference placed in `cell` whose base is `base`.
fn find_placed(g: &Game, cell: FormId, base: FormId) -> Option<FormId> {
    let placed = &g.world.placed;
    first_of_base(placed.by_cell.get(&cell)?.iter().filter_map(|r| placed.get(*r).map(|p| (*r, p.base))), base)
}

/// The first of `refs` (reference, base) made from `base`.
fn first_of_base(refs: impl Iterator<Item = (FormId, FormId)>, base: FormId) -> Option<FormId> {
    refs.into_iter().find(|(_, b)| *b == base).map(|(r, _)| r)
}

/// The created reference of `base` in `cell` standing at `pos`, if there is one.
fn created_at(g: &Game, base: FormId, cell: FormId, pos: [f32; 3]) -> Option<FormId> {
    g.world
        .created()
        .find(|(_, s)| s.base == base && s.cell == Some(cell) && !s.deleted() && (0..3).all(|i| (s.pos[i] - pos[i]).abs() <= SAME_SPOT))
        .map(|(id, _)| id)
}

/// The test aid naming another table base to make in the table's place, for comparison
/// shots (`NVF_PLAY_TEST_ARMWRESTLE_TABLE=<editor ID>[:<yaw in degrees>]`, the yaw
/// added to [`TABLE_HEADING`]): only how it looks; the arms still take [`TABLE_TOP_Z`]
/// and the chairs stay where they are [design].
pub const TABLE_AID: &str = "NVF_PLAY_TEST_ARMWRESTLE_TABLE";

/// The table's base: [`TABLE_EDID`], or the one [`TABLE_AID`] names.
fn table_base(g: &Game) -> Option<FormId> {
    match std::env::var(TABLE_AID) {
        Ok(e) if !e.trim().is_empty() => g.data.by_edid(e.split(':').next().unwrap_or("").trim()),
        _ => g.data.by_edid(TABLE_EDID),
    }
}

/// The table's heading: [`TABLE_HEADING`], turned by the yaw [`TABLE_AID`] gives.
fn table_heading() -> f32 {
    let turn = std::env::var(TABLE_AID).ok().and_then(|e| e.split(':').nth(1).and_then(|y| y.trim().parse::<f32>().ok())).unwrap_or(0.0);
    wrap(TABLE_HEADING + turn.to_radians())
}

/// The created table and stool references in the saloon, whether enabled or disabled.
fn existing_refs(g: &Game) -> [Option<FormId>; 3] {
    let Some(cell) = saloon(g) else { return [None; 3] };
    let table = table_base(g).and_then(|b| created_at(g, b, cell, TABLE_POS));
    let s0 = g.data.by_edid(SEAT_EDIDS[0]).and_then(|b| created_at(g, b, cell, stool_spot(0).0));
    let s1 = g.data.by_edid(SEAT_EDIDS[1]).and_then(|b| created_at(g, b, cell, stool_spot(1).0));
    [table, s0, s1]
}

/// The table and stools, when they are made and enabled (the Extra co-op games are on).
pub fn find(g: &Game) -> Option<ArmTable> {
    if !g.extra_games {
        return None;
    }
    let [Some(table), Some(s0), Some(s1)] = existing_refs(g) else { return None };
    let on = |r: FormId| g.world.peek(r).is_some_and(|s| s.enabled());
    (on(table) && on(s0) && on(s1)).then_some(ArmTable { table, stools: [s0, s1] })
}

/// Which seat of the table `stool` is.
pub fn seat_of(g: &Game, stool: FormId) -> Option<u8> {
    let t = find(g)?;
    t.stools.iter().position(|&s| s == stool).map(|i| i as u8)
}

/// With the Extra co-op games on: make the table and stools when the saloon is loaded and
/// they are not there (any one missing is made again, one disabled is enabled), under
/// [`REFS`]: a co-op guest makes its own under the same numbers as the host's. With them
/// off: disable the ones that exist and make nothing. Nothing with a load order lacking the
/// cell or the bases. Returns what was made.
pub fn ensure(g: &mut Game) -> Vec<FormId> {
    let mut made = Vec::new();
    let (Some(cell), Some(table), Some(seat0), Some(seat1)) = (saloon(g), table_base(g), g.data.by_edid(SEAT_EDIDS[0]), g.data.by_edid(SEAT_EDIDS[1])) else {
        return made;
    };
    let on = g.extra_games;
    if !on {
        for (base, pos) in [(table, TABLE_POS), (seat0, stool_spot(0).0), (seat1, stool_spot(1).0)] {
            if let Some(r) = created_at(g, base, cell, pos) {
                if g.world.peek(r).is_some_and(|s| s.enabled()) && g.world.set_enabled(r, false).is_ok() {
                    tracing::info!("armwrestle: {r} disabled, the extra co-op games are off");
                }
            }
        }
        return made;
    }
    if !g.loaded_cells.contains(&cell) {
        return made;
    }
    let mut want = vec![(table, TABLE_POS, table_heading())];
    for (seat, base) in [(0, seat0), (1, seat1)] {
        let (p, h) = stool_spot(seat);
        want.push((base, p, h));
    }
    for ((base, pos, heading), id) in want.into_iter().zip(REFS) {
        if let Some(r) = created_at(g, base, cell, pos) {
            if g.world.peek(r).is_some_and(|s| !s.enabled()) && g.world.set_enabled(r, true).is_ok() {
                tracing::info!("armwrestle: {r} enabled again");
            }
            continue;
        }
        let at = [0.0, 0.0, heading];
        match g.world.place_as(id, base, Some(cell), pos, at).or_else(|_| g.world.place(base, Some(cell), pos, at, 1)) {
            Ok(r) => {
                if base == table && TABLE_SCALE != 1.0 {
                    if let Ok(s) = g.world.get(r) {
                        s.scale = Some(TABLE_SCALE);
                    }
                }
                tracing::info!("armwrestle: made {} {r} at ({:.0}, {:.0}, {:.0})", g.data.name(base), pos[0], pos[1], pos[2]);
                made.push(r);
            }
            Err(e) => tracing::warn!("armwrestle: {} not made: {e}", g.data.name(base)),
        }
    }
    made
}

/// The opponent, when he can come to the table now: present, alive, conscious, not in
/// combat, in the saloon within [`OPPONENT_REACH`] of the table, and not already sent to
/// a seat elsewhere.
pub fn opponent_available(g: &Game) -> Option<FormId> {
    let cell = saloon(g)?;
    let a = opponent(g)?;
    if !g.present(a) || g.cell_of(a) != Some(cell) {
        return None;
    }
    if g.extra.get(&a).is_some_and(|e| e.dead || e.out_cold()) || g.awareness.state(a).in_combat() {
        return None;
    }
    let p = g.world.peek(a).map(|s| s.pos).or_else(|| g.world.placed.get(a).map(|p| p.pos))?;
    if (p[0] - TABLE_POS[0]).hypot(p[1] - TABLE_POS[1]) > OPPONENT_REACH {
        return None;
    }
    Some(a)
}

/// The opponent's Strength now (1..=10), for his tapping (`crate::armwrestle::NpcTapper`).
pub fn opponent_strength(g: &mut Game, actor: FormId) -> f32 {
    crate::functions::actor_value(g, actor, crate::actor_values::STRENGTH).unwrap_or(5.0).clamp(1.0, 10.0) as f32
}

/// Send `actor` to sit on the table's stool `seat`: its AI walks it there on the navmesh
/// and sits it down (`fnv_ai`, which reads `RefExtra::seat_override`). False when the
/// table is not made.
pub fn call_opponent(g: &mut Game, actor: FormId, seat: u8) -> bool {
    let Some(t) = find(g) else { return false };
    let stool = t.stools[usize::from(seat.min(1))];
    g.extra.entry(actor).or_default().seat_override = Some(stool);
    tracing::info!("armwrestle: {} is called to seat {seat} ({stool})", g.data.name(crate::functions::base_of(g, actor).unwrap_or(actor)));
    true
}

/// The stool `actor` was sent to, if it was.
pub fn called_to(g: &Game, actor: FormId) -> Option<FormId> {
    g.extra.get(&actor).and_then(|e| e.seat_override)
}

/// Let `actor` go: it gets up and takes up its own package again.
pub fn release_opponent(g: &mut Game, actor: FormId) {
    if let Some(e) = g.extra.get_mut(&actor) {
        if e.seat_override.take().is_some() {
            tracing::info!("armwrestle: {actor} goes back to its package");
        }
    }
}

/// Whether `actor` sits on the stool it was called to (GetSitting 3 on it).
pub fn opponent_seated(g: &Game, actor: FormId) -> bool {
    let Some(stool) = called_to(g, actor) else { return false };
    g.extra.get(&actor).and_then(|e| e.furniture).is_some_and(|f| f.reference == stool && f.state == 3)
}

/// The seat of the table a player sits on (getting on or on it), when one does: the local
/// player, or another the game made (a co-op player's body).
fn player_seat(g: &Game, t: &ArmTable) -> Option<(FormId, u8)> {
    let npc = opponent(g);
    g.extra.iter().find_map(|(who, e)| {
        let u = e.furniture?;
        let seat = t.stools.iter().position(|&s| s == u.reference)? as u8;
        // A co-op player's body is a created reference [design].
        let player = *who == FormId::PLAYER_REF || (who.is_dynamic() && Some(*who) != npc);
        (player && matches!(u.state, 2 | 3)).then_some((*who, seat))
    })
}

/// Whether [`ensure`] has something to do: the switch and the table disagree (a table to
/// make only where the saloon is loaded).
fn needs_work(extra: bool, standing: bool, loaded: bool) -> bool {
    extra != standing && (!extra || loaded)
}

/// Whether the table and stools in simulation count as standing for [`needs_work`]: when
/// Extra co-op games are on all three must be enabled; when off, any still-enabled ref
/// needs disabling.
fn standing_for(g: &Game) -> bool {
    let refs = existing_refs(g);
    let on = |r: Option<FormId>| r.is_some_and(|r| g.world.peek(r).is_some_and(|s| s.enabled()));
    if g.extra_games {
        refs.into_iter().all(on)
    } else {
        refs.into_iter().any(on)
    }
}

/// Once a frame: a player sitting at the table with nobody on the other stool has the
/// opponent called to it, when he is about; when no player sits there any more, he is let
/// go [design].
pub fn tick(g: &mut Game) {
    // The gate: the table follows the Extra co-op games, made or unmade when they change.
    let loaded = saloon(g).is_some_and(|c| g.loaded_cells.contains(&c));
    if needs_work(g.extra_games, standing_for(g), loaded) {
        ensure(g);
    }
    // A co-op guest's NPCs follow the host's game, which calls him.
    if g.coop_guest {
        return;
    }
    let Some(npc) = opponent(g) else { return };
    let called = called_to(g, npc);
    let Some(t) = find(g) else {
        if called.is_some() {
            release_opponent(g, npc);
        }
        return;
    };
    match (player_seat(g, &t), called) {
        (Some((who, seat)), None) => {
            let other = t.stools[usize::from(1 - seat)];
            if !g.furniture_used_by_other(who, other) && opponent_available(g).is_some() {
                call_opponent(g, npc, 1 - seat);
            }
        }
        (None, Some(_)) => release_opponent(g, npc),
        // Someone else took the other stool first (another player, or the stranger
        // nvf-play seats there): he goes back.
        (Some((who, seat)), Some(_)) => {
            let other = t.stools[usize::from(1 - seat)];
            if g.extra.iter().any(|(a, e)| *a != who && *a != npc && e.furniture.is_some_and(|u| u.reference == other)) {
                release_opponent(g, npc);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chairs_face_the_table_across_its_narrow_side() {
        let ((p0, h0), (p1, h1)) = (stool_spot(0), stool_spot(1));
        assert!((p0[0] - (TABLE_POS[0] - SEAT_OFFSET)).abs() < 1e-3 && (p0[1] - TABLE_POS[1]).abs() < 1e-3);
        assert!((p1[0] - (TABLE_POS[0] + SEAT_OFFSET)).abs() < 1e-3 && (p1[1] - TABLE_POS[1]).abs() < 1e-3);
        // Heading h faces (sin h, cos h): seat 0 faces +x, seat 1 faces −x, both to the table.
        let towards = |p: [f32; 3], h: f32| (TABLE_POS[0] - p[0]) * h.sin() + (TABLE_POS[1] - p[1]) * h.cos();
        assert!(towards(p0, h0) > 30.0);
        assert!(towards(p1, h1) > 30.0);
        assert_eq!(p0[2], SEAT_Z);
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    #[test]
    fn the_table_follows_the_extra_games() {
        // Off and nothing there: nothing to do, whether or not the saloon is loaded.
        assert!(!needs_work(false, false, false) && !needs_work(false, false, true));
        // Off and a table still enabled: take it away, loaded or not.
        assert!(needs_work(false, true, false) && needs_work(false, true, true));
        // On: made when the saloon is loaded, not before; nothing once it stands.
        assert!(needs_work(true, false, true));
        assert!(!needs_work(true, false, false));
        assert!(!needs_work(true, true, true));
    }

    #[test]
    fn the_opponent_is_the_first_reference_of_his_base() {
        let refs = [(FormId(0x10), FormId(0x1)), (FormId(0x11), FormId(0x2)), (FormId(0x12), FormId(0x2))];
        assert_eq!(first_of_base(refs.into_iter(), FormId(0x2)), Some(FormId(0x11)));
        assert_eq!(first_of_base(refs.into_iter(), FormId(0x3)), None);
        assert_eq!(first_of_base(std::iter::empty(), FormId(0x2)), None);
    }

    #[test]
    fn toggling_extra_games_off_disables_all_three_refs_without_cell_reload_and_re_enables_same_ids() {
        use crate::common::{record, sub, tes4, top, z};
        use crate::data::GameData;
        use crate::game::GameConfig;
        use fnv_esm::{LoadOrder, Plugin, Schema};
        use fnv_script::FunctionTable;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        let bytes = [
            tes4(),
            top(b"STAT", &record(b"STAT", 0, 0x801, &[sub(b"EDID", z(TABLE_EDID))])),
            top(
                b"FURN",
                &[
                    record(b"FURN", 0, 0x802, &[sub(b"EDID", z(SEAT_EDIDS[0]))]),
                    record(b"FURN", 0, 0x803, &[sub(b"EDID", z(SEAT_EDIDS[1]))]),
                ]
                .concat(),
            ),
            top(b"CELL", &record(b"CELL", 0, 0x804, &[sub(b"EDID", z(SALOON_EDID)), sub(b"DATA", vec![1])])),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "ArmTableGate.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let cell = saloon(&g).unwrap();
        g.loaded_cells.insert(cell);
        g.extra_games = true;
        tick(&mut g);

        let initial = find(&g).expect("table and stools are made when extra games are on");
        let ids = [initial.table, initial.stools[0], initial.stools[1]];
        assert!(ids.iter().all(|&r| g.world.peek(r).is_some_and(|s| s.enabled() && !s.deleted())));
        assert_eq!(g.world.created().count(), 3);

        // Toggle Extra co-op games OFF and tick while the saloon remains loaded (no cell transition).
        g.extra_games = false;
        tick(&mut g);
        assert!(find(&g).is_none());
        for &r in &ids {
            let state = g.world.peek(r).expect("ref stays created while disabled");
            assert!(!state.enabled(), "ref {r} must be disabled in simulation when extra games turn off");
            assert!(!state.deleted(), "ref {r} must not be deleted");
        }
        assert_eq!(g.world.created().count(), 3);

        // Even if only one ref was left enabled while extra games are off, tick still disables it.
        g.world.set_enabled(ids[1], true).unwrap();
        tick(&mut g);
        assert!(!g.world.peek(ids[1]).unwrap().enabled());

        // Toggle Extra co-op games back ON: re-enables the exact same 3 ref IDs without duplicates.
        g.extra_games = true;
        tick(&mut g);
        let restored = find(&g).expect("table and stools are re-enabled when extra games turn back on");
        assert_eq!([restored.table, restored.stools[0], restored.stools[1]], ids);
        assert!(ids.iter().all(|&r| g.world.peek(r).is_some_and(|s| s.enabled())));
        assert_eq!(g.world.created().count(), 3);
    }
}
