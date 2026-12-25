//! Mines in play (docs/spec-notes/combat-rules.md §11a): the plugins' placed mines (PGRE)
//! and those the player puts down, live in the loaded cells. The rules are
//! `fnv_combat::mine`'s; this module applies them to the world.
//!
//! - **Which.** A reference whose base is a mine PROJ (`fnv_combat::mine::is_mine`): the
//!   plugins' PGRE (about 300, listed once), and references created at run time when a
//!   thrown mine comes to rest (`crate::combat`'s `SettledMine`): put in the world at once
//!   where it lies, owned by whoever put it down, armed from then on [owner 2026-10-19:
//!   "your own mines arm immediately after leaving the player hand"]. A C-4 charge at
//!   rest is placed the same way (a reference, saved, of its cell), but is no mine: it
//!   waits for `DetonatePlacedExplosives` (`crate::combat`, #1986). A mine counts while
//!   its cell is loaded (it has collision: `PhysState::ref_cell`, `PhysState::created`).
//! - **Set off.** A live actor (not dead) within the trigger radius that the mine does not
//!   spare (`fnv_game::functions::mine_spares`: its owner, the owner's faction and
//!   allies) starts its fuse, as long as that actor's Explosives skill makes it, on the
//!   curve of who it is ([`setter_of`], `MineRules::fuse_by`, #6156): the player's and a
//!   guest's stand-in's [design, #1659], an NPC's [documented], a creature's with
//!   Explosives 0 [documented: GECK wiki, Projectile, "creatures have no skill score for
//!   this"]; the fuse burns on whoever stays. Distance is from the mine to
//!   the nearest point of the actor's upright body (feet to head) [design].
//! - **Goes off.** At the fuse's end the mine is disabled (the capture saw a mine disabled
//!   after it went off, simulation.md §1) and its PROJ's explosion goes off
//!   [`DESTRUCTION_BLAST_HEIGHT`] above it, the blast being the hits of whoever put it
//!   down (the player for the player's own) and nobody's for the plugins' mines [design].
//! - **Shot or caught in a blast.** The mine PROJs are destructible (DEST: 5 health, a
//!   stage that disables and destroys it with an explosion, `MediumExplosion` for the frag
//!   mine) [observed: the PROJ records], so a shot or another explosion sets one off
//!   through `crate::combat`'s destructibles, as any destructible [owner 2026-10-19: "you
//!   can shoot a mine to blow it up"].
//! - **Disarmed.** The player's activation makes it a loose item (`fnv_sim::World::
//!   activate`), even while the fuse burns; the PROJ's disable sound plays where it lay.
//! - **Tick and light.** A burning fuse plays the PROJ's countdown sound at each tick; the
//!   model's `##LightOn` part (its red glow) shows on a live mine and blinks while the fuse
//!   burns, its `##LightOff` part shows on a loose or disarmed one ([`show_lights`];
//!   the drawing code marks those meshes, [`MineLight::of`])
//!   [observed: the frag mine model's nodes; owner 2026-10-19: live mines show the light,
//!   it blinks once set off; hypothesis: which part shows when].
//! - **DisableAllMines** (Fallout 3's): the live mines of the player's cell are disabled
//!   at once, a burning fuse with them (`fnv_game::functions::fo3`).
//! - **Co-op** [design: the host's world holds the one set of mines]. Only the host's game
//!   sets mines off and burns their fuses: its own player's body, its NPCs' and every
//!   guest's stand-in count, with the Explosives and Light Step the guest
//!   told it ([`CoopSkills`]), and a player's mine spares every player when Friendly Fire
//!   is off ([`player_mine_spares`]). A guest's game only draws them: a mine it threw goes
//!   to the host (`MineLay`) to be made there and reach every game as any made reference
//!   does, its fuse is the one the host started ([`Mines::fuse_in`]; the host's explosion
//!   and its damage reach the guest as a blast and a hit). A guest requests a disarm.
//!   Only the host can grant the item and confirm the action. A disarmed mine's item
//!   lies where the mine was, owned as the mine was, one copy every player sees and takes
//!   like any dropped item (with the Pick Up Disarmed tweak it goes into the disarmer's own
//!   inventory).
//! - Not built: NPCs putting mines down, NPCs seeing and avoiding mines, the HUD's mine
//!   marker, mines owned by an actor base (XOWN naming an NPC_).

use crate::activate::drawn;
use crate::combat::{actor_av, Combat, DESTRUCTION_BLAST_HEIGHT};
use crate::phys::cells::Space;
use crate::phys::PhysState;
use crate::player::Player;
use crate::script::{with_world, ScriptState};
use crate::sfx::{PlaySound, Sfx};
use crate::sim::SimState;
use crate::{PlaySet, RefChanged, RefVisual};
use bevy::prelude::*;
use fnv_combat::mine::{is_mine, Fuse, FuseStep, MineRules, Setter};
use fnv_combat::vec::{self, V3};
use fnv_sim::forms::BaseData;
use fnv_sim::FormId;
use std::collections::{HashMap, HashSet};

pub struct MinesPlugin;

impl Plugin for MinesPlugin {
    fn build(&self, app: &mut App) {
        // `tick` runs in `crate::combat`'s chain, after the projectiles fly.
        app.init_resource::<Mines>().add_systems(Update, show_lights.in_set(PlaySet::Sync).after(crate::activate::sync_visuals));
    }
}

/// A mine a co-op guest threw, at rest, for the host to make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MineLay {
    pub proj: FormId,
    pub cell: Option<FormId>,
    pub pos: V3,
    /// Compass heading, radians.
    pub heading: f32,
}

/// What a co-op guest's own character brings to a mine, as it told the host (clamped to
/// what a character can have): the host's stand-in for the guest has none of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoopSkills {
    /// For the fuse a mine it sets off burns at.
    pub explosives: f32,
    /// Its perks keep mines from going off for it (Light Step).
    pub light_step: bool,
}

impl CoopSkills {
    /// From what a guest sent: Explosives within 0 to 100.
    pub fn clamped(explosives: u8, light_step: bool) -> CoopSkills {
        CoopSkills { explosives: f32::from(explosives.min(100)), light_step }
    }
}

/// Whether a mine put down by a player spares `actor`: the player themselves, the
/// player's teammates and, with Friendly Fire off, every other player (and so their
/// companions are theirs to spare), as the owner's rule spares an owner's allies. With it
/// on, another player is anyone [design].
pub fn player_mine_spares(actor_is_owner: bool, actor_is_teammate: bool, actor_is_player: bool, friendly_fire_off: bool) -> bool {
    actor_is_owner || actor_is_teammate || (friendly_fire_off && actor_is_player)
}

/// Whose curve a mine's fuse takes when `a` sets it off (#6156): the player's for the
/// player and a co-op player's stand-in (`player`), a creature's for a creature (a placed
/// ACRE or a created CREA/LVLC, `SimState::is_creature`), an NPC's otherwise.
pub(crate) fn setter_of(sim: &SimState, a: FormId, player: bool) -> Setter {
    if player {
        Setter::Player
    } else if sim.is_creature(a.0) {
        Setter::Creature
    } else {
        Setter::Npc
    }
}

/// A guest's mine that could not be made: its item goes back to it.
fn give_back(m: &mut Mines, sim: &SimState, peer: u8, proj: FormId) {
    if let Some(item) = mine_item(sim, proj) {
        m.returned_out.push((peer, item));
    }
}

/// The item a mine projectile gives when disarmed (and a thrown one is made of).
pub fn mine_item(sim: &SimState, proj: FormId) -> Option<FormId> {
    match sim.forms.get(proj)?.data {
        BaseData::Projectile { item, .. } => item,
        _ => None,
    }
}

/// Whether `owner`'s mine spares `actor` in a game with other players: a player's mine by
/// [`player_mine_spares`], any other by the owner's rule with every player counted as the
/// player [design: the players are one side].
fn spares(g: &fnv_game::Game, owner: Option<FormId>, actor: FormId, friendly_fire_off: bool) -> bool {
    let is_player = |r: FormId| r == FormId::PLAYER_REF || g.is_coop_actor(r);
    match owner.filter(|&o| is_player(o)) {
        Some(o) => player_mine_spares(actor == o, g.is_teammate(actor), is_player(actor), friendly_fire_off),
        None => fnv_game::functions::mine_spares(g, owner, g.as_player(actor)),
    }
}

/// The mines' state.
#[derive(Resource, Default)]
pub struct Mines {
    /// The mine PROJs and the plugins' placed mines, read on the first frame.
    kinds: Option<HashSet<FormId>>,
    /// The weapons that are mines (their projectile is one).
    items: HashSet<FormId>,
    placed: Vec<FormId>,
    /// Mines to set off at once (a failed disarm under the player's Disarm Requires
    /// Skill tweak) [design: docs/design/tweaks.md].
    pub set_off: Vec<FormId>,
    /// Co-op (`nvforever::coop`): this game is a host with players in its world. Set by the
    /// co-op side each frame; nothing below is kept without it.
    pub coop_host: bool,
    /// Co-op: the players' Friendly Fire is off (their mines spare each other).
    pub friendly_fire_off: bool,
    /// A guest's: thrown mines at rest, for the host to make.
    pub lay_out: Vec<MineLay>,
    /// The host's: mines the guests threw (checked), with the stand-in that owns each and
    /// the guest (peer) that threw it, who is answered if the mine cannot be made.
    pub lay_in: Vec<(MineLay, FormId, u8)>,
    /// The host's: thrown mines' items to give back, by guest, for the co-op side to send.
    pub returned_out: Vec<(u8, FormId)>,
    /// A guest's: thrown mines' items the host gave back.
    pub returned_in: Vec<FormId>,
    /// The host's: mines whose fuse began, with its length in seconds, for the guests.
    pub fuse_out: Vec<(FormId, f32)>,
    /// A guest's: the fuses the host started.
    pub fuse_in: Vec<(FormId, f32)>,
    /// The host's: each guest's stand-in with what its character brings.
    pub coop_skills: HashMap<FormId, CoopSkills>,
    rules: MineRules,
    /// Mines whose fuse burns.
    burning: HashMap<FormId, Burning>,
    /// The live mines of the loaded cells at the last frame, where they lay.
    live: HashMap<FormId, V3>,
    /// Whether each live mine's light is lit now (by FormID).
    lit: HashMap<u32, bool>,
    /// (mine, actor) pairs whose perks or whose side kept the mine from going off, logged
    /// once.
    spared: HashSet<(FormId, FormId)>,
    /// The game's DisableAllMines count last acted on.
    disabled_count: u64,
}

struct Burning {
    fuse: Fuse,
    /// Who set it off, when someone did.
    by: Option<FormId>,
}

impl Mines {
    /// Live mines in the loaded cells now.
    pub fn live(&self) -> usize {
        self.live.len()
    }

    /// Whether `mine` is a live mine of the loaded cells.
    pub fn is_live(&self, mine: FormId) -> bool {
        self.live.contains_key(&mine)
    }

    /// Whether `proj` is a mine projectile; `None` before the first frame reads them.
    pub fn is_mine_projectile(&self, proj: FormId) -> Option<bool> {
        self.kinds.as_ref().map(|k| k.contains(&proj))
    }

    /// How many live mines `owner` has put down.
    pub fn owned_by(&self, sim: &SimState, owner: FormId) -> usize {
        self.live.keys().filter(|&&id| sim.world.peek(id).and_then(|r| r.extra.owner) == Some(owner)).count()
    }

    /// The mines `owner`'s guest threw that are accepted and queued to be made, not yet in
    /// the world: they count toward its cap with those lying about.
    pub fn queued_by(&self, owner: FormId) -> usize {
        self.lay_in.iter().filter(|(_, o, _)| *o == owner).count()
    }

    /// How many mines `owner` has put down that are in the world, loaded or not (a mine
    /// of a cell nobody is in lies there all the same, and is saved).
    pub fn laid_by(&self, sim: &SimState, owner: FormId) -> usize {
        let Some(kinds) = self.kinds.as_ref() else { return 0 };
        sim.world.non_actor_created().filter(|(_, r)| !r.deleted() && r.enabled() && kinds.contains(&r.base) && r.extra.owner == Some(owner)).count()
    }

    /// Live armed mines in the loaded cells and their positions (game space).
    pub fn live_entries(&self) -> impl Iterator<Item = (FormId, V3)> + '_ {
        self.live.iter().map(|(&id, &pos)| (id, pos))
    }

    /// Where live mine `mine` lies now (game space).
    pub fn pos(&self, mine: FormId) -> Option<V3> {
        self.live.get(&mine).copied()
    }

    #[cfg(test)]
    pub(crate) fn insert_test_live(&mut self, id: FormId, pos: V3) {
        self.live.insert(id, pos);
    }

    #[cfg(test)]
    pub(crate) fn remove_test_live(&mut self, id: FormId) {
        self.live.remove(&id);
    }
}

/// A point's distance from an actor's upright body, feet to head.
/// The Contact Mines tweak: a mine this close to an actor's upright axis (game units)
/// is stood on, and goes off with no fuse [design: docs/design/tweaks.md]; about a body's half width, our choice.
const CONTACT_DISTANCE: f32 = 24.0;

/// The height of a guest's stand-in with no hit volume of its own (game units): a man
/// standing [design].
const STAND_IN_HEIGHT: f32 = 120.0;

/// The sound level of a mine's blast as a detection event (the Mine Blasts Are Heard
/// tweak): the detection settings' loud sound [design: docs/design/tweaks.md].
const MINE_BLAST_LEVEL: f64 = 100.0;

fn body_distance(p: V3, feet: V3, height: f32) -> f32 {
    let z = p[2].clamp(feet[2], feet[2] + height.max(0.0));
    vec::len(vec::sub(p, [feet[0], feet[1], z]))
}

/// The compass heading of a horizontal direction (0 north, +y; clockwise), radians.
fn heading(dir: V3) -> f32 {
    if dir[0].abs() + dir[1].abs() < 1e-4 {
        0.0
    } else {
        dir[0].atan2(dir[1])
    }
}

/// Disable a mine that went off (or DisableAllMines turned off) for good: its own flag
/// counts from now on, not its enable parent's state. A placed mine with an enable parent
/// (XESP) otherwise stays enabled whatever its own flag says (`World::is_enabled`), so it
/// stayed live and went off again every couple of seconds [observed: player report
/// R-P9A6CD42, bottlecap mine 0x0008424C (enable parent 0x00126F4E, FalloutNV.esm) going
/// off 26 times in a minute, #3881]. This is the engine taking the mine away, not a
/// script's Disable, which a reference with an enable parent ignores [documented: GECK
/// wiki Enable and Disable].
fn put_out(world: &mut fnv_sim::World, id: FormId) -> Result<(), fnv_sim::world::SimError> {
    world.keep_own_enable(id);
    world.set_enabled(id, false)
}

/// Place thrown mines, set off, burn and explode mines (module notes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct MinesIdleKey {
    epoch: u64,
    presence_serial: u64,
    non_actor_gen: u64,
    phys_rev: u64,
    disabled_count: Option<u64>,
    /// Mines a co-op host holds in its guests' areas (no physics there).
    away: usize,
}

pub(crate) fn mines_idle_key(sim: &SimState, phys: &PhysState, disabled_count: Option<u64>, away: usize) -> MinesIdleKey {
    MinesIdleKey {
        epoch: sim.world.created_epoch(),
        presence_serial: sim.world.presence_serial(),
        non_actor_gen: sim.world.non_actor_created_gen(),
        phys_rev: phys.ref_cell_or_created_rev(),
        disabled_count,
        away,
    }
}

/// Collect live mines in loaded cells (and the `away` mines of a co-op host's guests' areas,
/// where its physics has none) and consume any `DisableAllMines` request before
/// caching an idle-empty result, so invoking `DisableAllMines` in a mine-free cell never
/// leaks into a later cell [design].
#[allow(clippy::too_many_arguments)]
fn scan_and_apply_disable_all_mines(
    m: &mut Mines,
    sim: &mut SimState,
    phys: &PhysState,
    asked: Option<u64>,
    had_settled: bool,
    away: &[FormId],
    idle_key: &mut Option<MinesIdleKey>,
    mut emit_changed: impl FnMut(RefChanged),
) -> Option<HashMap<FormId, V3>> {
    let cur_idle_key = mines_idle_key(sim, phys, asked, away.len());
    if !had_settled && m.live.is_empty() && m.burning.is_empty() && *idle_key == Some(cur_idle_key) {
        return None;
    }

    let kinds = m.kinds.as_ref().expect("initialized before scan");
    // The live mines of the loaded cells: iterate loaded dynamic physics bodies directly
    // instead of scanning every created reference in `sim.world` [design].
    let created = phys.created.keys().filter_map(|&raw| {
        let id = FormId(raw);
        let r = sim.world.peek(id)?;
        (!r.deleted() && kinds.contains(&r.base)).then_some(id)
    });
    let mut live: HashMap<FormId, V3> = HashMap::new();
    for id in m.placed.iter().copied().filter(|id| phys.ref_cell.contains_key(&id.0)).chain(created).chain(away.iter().copied()) {
        if !sim.present(id.0) {
            continue;
        }
        let pos = sim.world.peek(id).map(|r| r.pos).or_else(|| sim.refs.get(id).map(|p| p.pos));
        if let Some(pos) = pos {
            live.insert(id, pos);
        }
    }
    // Fallout 3's DisableAllMines (`fnv_game::functions::fo3`): the live mines of the
    // player's cell are disabled, fuses and all. Consume the request before any empty-cell
    // early return so it cannot retroactively disable mines in a later cell.
    if let Some(n) = asked.filter(|&n| n != m.disabled_count) {
        m.disabled_count = n;
        let here = sim.world.peek(FormId::PLAYER_REF).and_then(|a| a.cell);
        let cell_of = |id: FormId| sim.world.peek(id).and_then(|r| r.cell).or_else(|| sim.refs.get(id).and_then(|p| p.cell));
        let off: Vec<FormId> = live.keys().copied().filter(|&id| here.is_some() && cell_of(id) == here).collect();
        for &id in &off {
            if let Err(e) = put_out(&mut sim.world, id) {
                warn!("mines: mine {id} could not be disabled: {e}");
            }
            emit_changed(RefChanged::new(id.0));
            live.remove(&id);
            m.burning.remove(&id);
        }
        info!("mines: {} mine(s) of the player's cell disabled (DisableAllMines)", off.len());
    }
    if live.is_empty() && m.live.is_empty() && m.burning.is_empty() {
        *idle_key = Some(cur_idle_key);
        return None;
    }
    *idle_key = None;
    Some(live)
}

/// The mines (plugin-placed and created, thrown or laid) in the cells loaded for a co-op
/// host's guests, found in `sim.world` where created references live [design].
fn away_mines(m: &Mines, sim: &SimState, loaded: &std::collections::BTreeSet<FormId>) -> Vec<FormId> {
    let kinds = m.kinds.as_ref();
    let made = sim.world.non_actor_created().filter(|(_, r)| !r.deleted() && kinds.is_some_and(|k| k.contains(&r.base))).map(|(id, _)| id);
    let cell_of = |id: FormId| sim.world.peek(id).map(|r| r.cell).unwrap_or_else(|| sim.refs.get(id).and_then(|p| p.cell));
    m.placed.iter().copied().chain(made).filter(|&id| cell_of(id).is_some_and(|c| loaded.contains(&c)) && sim.present(id.0)).collect()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick(
    time: Res<Time>,
    mut mines: ResMut<Mines>,
    mut c: ResMut<Combat>,
    mut sim: ResMut<SimState>,
    phys: Res<PhysState>,
    player: Option<Res<Player>>,
    mut script: Option<ResMut<ScriptState>>,
    sfx: Option<Res<Sfx>>,
    mut sounds: MessageWriter<PlaySound>,
    mut changed: MessageWriter<RefChanged>,
    mut idle_key: Local<Option<MinesIdleKey>>,
) {
    let dt = time.delta_secs();
    let m = &mut *mines;
    // A co-op guest's game only draws the host's mines (module notes).
    let guest = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.coop_guest);
    if m.kinds.is_none() {
        let kinds: HashSet<FormId> = c.forms.projectiles.iter().filter(|(_, p)| is_mine(p)).map(|(&id, _)| id).collect();
        m.placed = sim.refs.refs.values().filter(|r| &r.sig == b"PGRE" && kinds.contains(&r.base)).map(|r| r.id).collect();
        m.items = c.forms.weapons.iter().filter(|(_, w)| w.projectile.is_some_and(|p| kinds.contains(&p))).map(|(&id, _)| id).collect();
        m.rules = MineRules::from_forms(&c.forms);
        info!("mines: {} mine projectile(s), {} placed mine(s)", kinds.len(), m.placed.len());
        m.kinds = Some(kinds);
    }
    for id in std::mem::take(&mut m.set_off) {
        if guest {
            continue;
        }
        info!("mines: mine {id} set off by a failed disarm (tweak)");
        m.burning.insert(id, Burning { fuse: Fuse::new(0.0), by: Some(FormId::PLAYER_REF) });
        if m.coop_host {
            m.fuse_out.push((id, 0.0));
        }
    }
    // The fuses the host started, burning here for the light and the ticks only.
    for (id, secs) in std::mem::take(&mut m.fuse_in) {
        if guest {
            m.burning.insert(id, Burning { fuse: Fuse::new(secs), by: None });
        }
    }

    // Mines the guests threw, made in the host's world, owned by their stand-ins.
    for (lay, owner, peer) in std::mem::take(&mut m.lay_in) {
        // The guest has lost its mine unless it is answered: it gets it back.
        if guest || !m.kinds.as_ref().is_some_and(|k| k.contains(&lay.proj)) {
            warn!("mines: a mine of {} from {owner} is none here", lay.proj);
            if !guest {
                give_back(m, &sim, peer, lay.proj);
            }
            continue;
        }
        let cell = lay.cell.or_else(|| sim.world.peek(owner).and_then(|a| a.cell));
        match sim.world.place(lay.proj, cell, lay.pos, [0.0, 0.0, lay.heading], 1) {
            Ok(id) => {
                if let Ok(r) = sim.world.get(id) {
                    r.extra.owner = Some(owner);
                }
                changed.write(RefChanged::new(id.0));
                info!("mines: {owner}, a guest's actor, put down mine {id} ({}) at ({:.0}, {:.0}, {:.0}), armed", lay.proj, lay.pos[0], lay.pos[1], lay.pos[2]);
            }
            Err(e) => {
                warn!("mines: a guest's thrown mine could not be placed: {e}");
                give_back(m, &sim, peer, lay.proj);
            }
        }
    }

    // Thrown mines that came to rest: in the world, owned by who put them down. A guest's
    // go to the host's world instead and come back as its made references do.
    let settled = c.take_settled();
    let had_settled = !settled.is_empty();
    for s in settled {
        let cell = sim.world.peek(s.actor).and_then(|a| a.cell).or_else(|| sim.world.peek(FormId::PLAYER_REF).and_then(|a| a.cell));
        if guest && m.kinds.as_ref().is_some_and(|k| k.contains(&s.proj)) {
            m.lay_out.push(MineLay { proj: s.proj, cell, pos: s.point, heading: heading(s.dir) });
            info!("mines: {} put down mine {} at ({:.0}, {:.0}, {:.0}): it goes to the host's world", s.actor, s.proj, s.point[0], s.point[1], s.point[2]);
            continue;
        }
        match sim.world.place(s.proj, cell, s.point, [0.0, 0.0, heading(s.dir)], 1) {
            Ok(id) => {
                if let Ok(r) = sim.world.get(id) {
                    r.extra.owner = Some(s.actor);
                }
                changed.write(RefChanged::new(id.0));
                // A charge that waits for its detonator (C-4, #1986): a reference too, so
                // it is saved and stays in its cell; `crate::combat` sets it off.
                if c.forms.projectiles.get(&s.proj).is_some_and(|p| p.has("Detonates")) {
                    info!("explosives: {} put down charge {id} ({}) at ({:.0}, {:.0}, {:.0}), waiting for its detonator", s.actor, s.proj, s.point[0], s.point[1], s.point[2]);
                    continue;
                }
                info!("mines: {} put down mine {id} ({}) at ({:.0}, {:.0}, {:.0}), armed", s.actor, s.proj, s.point[0], s.point[1], s.point[2]);
            }
            Err(e) => warn!("mines: a thrown mine could not be placed: {e}"),
        }
    }

    // A guest: thrown mines the host could not make, back in its inventory.
    for item in std::mem::take(&mut m.returned_in) {
        let added = match script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            Some(rt) => with_world(rt, &mut sim, |rt| rt.game.world.add_item(FormId::PLAYER_REF, item, 1)),
            None => sim.world.add_item(FormId::PLAYER_REF, item, 1),
        };
        match added {
            Ok(_) => info!("mines: the host gave back the thrown {}", sim.name(item).map_or_else(|| item.to_string(), |n| n.to_string())),
            Err(e) => warn!("mines: the {item} could not be added: {e}"),
        }
    }

    // A co-op host's guests' areas have no physics there (`nvforever::coop::areas`): the
    // mines of their loaded cells count all the same [design].
    // The cells come from `sim.world`: the script's `rt.game.world` is a stand-in with no
    // created references, so a thrown mine would never be found there.
    let away: Vec<FormId> = match script.as_deref().and_then(|s| s.rt.as_ref()) {
        Some(rt) if m.coop_host && !guest && !rt.game.coop_actors.is_empty() => away_mines(m, &sim, &rt.game.loaded_cells),
        _ => Vec::new(),
    };
    // DisableAllMines is a script's, the host's world's: a guest's game does not act on it.
    let asked = if guest { None } else { script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.ui.mines_disabled) };
    let Some(live) = scan_and_apply_disable_all_mines(m, &mut sim, &phys, asked, had_settled, &away, &mut idle_key, |ev| {
        changed.write(ev);
    }) else {
        return;
    };
    // Gone since the last frame: taken by the player's activation (disarmed), or
    // disabled (it went off, or a blast or a shot destroyed it).
    for (&id, &pos) in &m.live {
        if live.contains_key(&id) {
            continue;
        }
        m.burning.remove(&id);
        if sim.world.peek(id).is_some_and(|r| r.deleted()) {
            let sound = sim.base_of(id.0).and_then(|b| sfx.as_deref()?.forms.projectiles.get(&b)?.sound_disable);
            if let Some(sound) = sound {
                sounds.write(PlaySound { sound, at: Some(pos) });
            }
            info!("mines: mine {id} disarmed");
        }
    }
    m.burning.retain(|id, _| live.contains_key(id));

    // Who is near: the actors' bodies (not the dead) and the player's.
    let mut bodies: Vec<(FormId, V3, f32)> = phys
        .world
        .actor_volumes()
        .filter_map(|id| phys.world.actor_volume(id).filter(|v| !v.dead).map(|v| (FormId(id), v.feet, v.height)))
        .collect();
    if let Some(p) = player.as_deref() {
        bodies.push((FormId::PLAYER_REF, p.feet, p.eye_height));
    }
    // A co-op host's guests' stand-ins stand where the guests are, with or without a hit
    // volume (none in an area the host's physics does not cover).
    if let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()).filter(|_| !guest) {
        for &a in rt.game.coop_actors.keys() {
            if !bodies.iter().any(|b| b.0 == a) && sim.present(a.0) {
                if let Some(r) = sim.world.peek(a) {
                    bodies.push((a, r.pos, STAND_IN_HEIGHT));
                }
            }
        }
    }
    let exterior_here = phys.space == Space::Exterior;
    let mut lit: HashMap<u32, bool> = HashMap::new();
    for (&id, &pos) in &live {
        let Some(base) = sim.base_of(id.0) else { continue };
        let Some(p) = c.forms.projectiles.get(&base).cloned() else { continue };
        if !guest && !m.burning.contains_key(&id) {
            let owner = sim.world.peek(id).and_then(|r| r.extra.owner).or_else(|| sim.refs.get(id).and_then(|r| r.owner));
            // Out of doors by the mine's own cell, for a mine in a guest's area.
            let exterior = if m.coop_host { sim.world.peek(id).and_then(|r| r.cell).or_else(|| sim.refs.get(id).and_then(|r| r.cell)).map_or(exterior_here, |c| sim.world.placed.world_of(c).is_some()) } else { exterior_here };
            let radius = m.rules.trigger_radius(&p, exterior);
            let rt = script.as_deref().and_then(|s| s.rt.as_ref());
            // Those on it whom its owner's side spares, logged below (#9146).
            let mut owners_side: Vec<(FormId, f32)> = Vec::new();
            let near: Vec<(FormId, f32)> = bodies
                .iter()
                .map(|&(a, feet, h)| (a, body_distance(pos, feet, h)))
                .filter(|&(_, d)| d <= radius)
                .filter(|&(a, d)| match rt {
                    // Not the dead, flying creatures (#7360) or the owner's side.
                    Some(rt) => {
                        if rt.game.is_dead(a) || rt.game.flies(a) {
                            return false;
                        }
                        let sets_off = fnv_game::functions::sets_off_mine(&rt.game, owner, a) && !spares(&rt.game, owner, a, m.friendly_fire_off);
                        if !sets_off {
                            owners_side.push((a, d));
                        }
                        sets_off
                    }
                    None => owner != Some(a),
                })
                .collect();
            for (a, d) in owners_side {
                if m.spared.insert((id, a)) {
                    let whose = match owner {
                        Some(o) if o == a => "it is its own mine".to_string(),
                        Some(o) => format!("its owner {o} spares its side"),
                        None => "its owner's side".to_string(),
                    };
                    info!("mines: {a} does not set off mine {id} at {d:.0} units: {whose}");
                }
            }
            // Light Step's Calculate Mine Explode Chance: an actor whose chance is 0 does
            // not set it off (the player, and teammates with ED-E's Light Step;
            // docs/spec-notes/perk-entry-points.md §8) [design: the masters' entries all
            // Set 0, so no part chance is rolled]. A guest's stand-in has the perks its
            // player told the host of (`CoopSkills::light_step`).
            let mut by = None;
            for (a, d) in near {
                // The player's tweak: a teammate is spared when the player would be [design: docs/design/tweaks.md].
                let told = m.coop_skills.get(&a).copied();
                let chance = match told {
                    Some(k) => if k.light_step { 0.0 } else { 1.0 },
                    None => script.as_deref_mut().and_then(|s| s.rt.as_mut()).map_or(1.0, |rt| {
                        with_world(rt, &mut sim, |rt| {
                            let who = if rt.game.tweaks.light_step_companions && rt.game.is_teammate(a) { FormId::PLAYER_REF } else { a };
                            rt.game.entry_point(who, fnv_game::perks::CALCULATE_MINE_EXPLODE_CHANCE, 1.0).0
                        })
                    }),
                };
                if chance <= 0.0 {
                    if m.spared.insert((id, a)) {
                        info!("mines: {a} does not set off mine {id} at {d:.0} units (Calculate Mine Explode Chance {chance}: Light Step)");
                    }
                    continue;
                }
                by = Some((a, d));
                break;
            }
            if let Some((a, d)) = by {
                // Without scripts there are no actor values: a middling skill [design].
                // A guest's stand-in has the Explosives its player told the host of.
                let skill = match m.coop_skills.get(&a) {
                    Some(k) => k.explosives,
                    None => actor_av(script.as_deref_mut(), &mut sim, a, fnv_game::actor_values::EXPLOSIVES).unwrap_or(50.0),
                };
                let a_player = a == FormId::PLAYER_REF || m.coop_skills.contains_key(&a) || script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_coop_actor(a));
                // The player's tweak: a mine stood on goes off at once [design: docs/design/tweaks.md].
                let contact = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| if a_player { rt.game.tweaks.contact_mines_player } else { rt.game.tweaks.contact_mines_npcs });
                let (fuse, skill) = m.rules.fuse_by(&p, setter_of(&sim, a, a_player), skill);
                let secs = if contact && d <= CONTACT_DISTANCE { 0.0 } else { fuse };
                info!("mines: {a} sets off mine {id} at {d:.0} units (trigger radius {radius:.0}): fuse {secs:.2} s at Explosives {skill:.0}");
                m.burning.insert(id, Burning { fuse: Fuse::new(secs), by: Some(a) });
                if m.coop_host {
                    m.fuse_out.push((id, secs));
                }
            }
        }
        let Some(b) = m.burning.get_mut(&id) else {
            lit.insert(id.0, true);
            continue;
        };
        match b.fuse.step(dt) {
            FuseStep::Burning => {}
            FuseStep::Tick => {
                if let Some(sound) = sfx.as_deref().and_then(|s| s.forms.projectiles.get(&base)).and_then(|f| f.sound_countdown) {
                    sounds.write(PlaySound { sound, at: Some(pos) });
                }
            }
            FuseStep::Done if guest => {
                // The blast is the host's: the mine stays as it is drawn until the host's
                // world takes it away.
                m.burning.remove(&id);
                lit.insert(id.0, false);
                continue;
            }
            FuseStep::Done => {
                let by = m.burning.remove(&id).and_then(|b| b.by);
                if let Err(e) = put_out(&mut sim.world, id) {
                    warn!("mines: mine {id} could not be disabled: {e}");
                }
                changed.write(RefChanged::new(id.0));
                // The blast is the hits of whoever put it down (an actor reference).
                let owner = sim.world.peek(id).and_then(|r| r.extra.owner).filter(|o| sim.world.peek(*o).is_some() && (sim.is_actor(o.0) || *o == FormId::PLAYER_REF));
                let weapon = p.default_weapon;
                match p.explodes() {
                    Some(e) => {
                        c.mine_goes_off(e, [pos[0], pos[1], pos[2] + DESTRUCTION_BLAST_HEIGHT], owner.zip(weapon));
                        info!("mines: mine {id} goes off");
                        // The player's tweak: the blast is an explosion event the actors
                        // near measure as any other, its owner whoever put the mine down,
                        // else whoever set it off [design: docs/design/tweaks.md].
                        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.tweaks.mine_blasts_heard) {
                            if let Some(by) = owner.or(by) {
                                rt.game.queue_detection_event(fnv_game::awareness::DetectionEvent { owner: by, at: pos, level: MINE_BLAST_LEVEL, kind: fnv_game::awareness::EventType::Explosion });
                            }
                        }
                    }
                    None => warn!("mines: mine {id} has no explosion"),
                }
                continue;
            }
        }
        lit.insert(id.0, b.fuse.lit);
    }
    if live.len() != m.live.len() {
        info!("mines: {} live mine(s) in the loaded cells", live.len());
    }
    // Scripts' GetMineArmed (`fnv_extender::nvse_gaps`): live mines not going off and not
    // the player's.
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        // GetMineArmedEx (`fnv_extender::nvse_jg6`): the player's live mines too.
        rt.game.other.jg6.armed_mines_all = live.keys().filter(|id| !m.burning.contains_key(id)).copied().collect();
        rt.game.gaps.armed_mines = live
            .keys()
            .filter(|id| !m.burning.contains_key(id) && sim.world.peek(**id).and_then(|r| r.extra.owner) != Some(FormId::PLAYER_REF))
            .copied()
            .collect();
    }
    m.live = live;
    m.lit = lit;
}

/// A mesh of a mine model's light: part of its `##LightOn` group (lit), else of its
/// `##LightOff` group. The drawing code puts it on such meshes as they are spawned
/// ([`MineLight::of`]); [`show_lights`] shows the one or the other.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MineLight {
    on: bool,
}

impl MineLight {
    /// The light group of a model shape, by its name and its parents' (nearest first).
    pub fn of(name: Option<&str>, ancestors: &[String]) -> Option<MineLight> {
        name.into_iter().chain(ancestors.iter().map(String::as_str)).find_map(light_group).map(|on| MineLight { on })
    }
}

/// Whether a model shape is part of a mine's lit light (`##LightOn`: the glow and the lit
/// lens), by its name and its parents' names. A mine in the hand shows its dark lens only
/// [observed: the game's first-person frames of the frag mine, owner 2026-10-23].
pub fn lit_part(name: Option<&str>, ancestors: &[String]) -> bool {
    MineLight::of(name, ancestors).is_some_and(|l| l.on)
}

/// The light group a node name opens: `##LightOn…` lit, `##LightOff…` dark.
fn light_group(name: &str) -> Option<bool> {
    let n = name.to_ascii_lowercase();
    if n.starts_with("##lightoff") {
        Some(false)
    } else if n.starts_with("##lighton") {
        Some(true)
    } else {
        None
    }
}

/// Show a live mine's lit part (blinking while its fuse burns) and a loose or disarmed
/// one's dark part. Only on mines and the weapons they are: other models' parts of these
/// names are left alone.
fn show_lights(mines: Res<Mines>, sim: Res<SimState>, script: Option<Res<ScriptState>>, mut lights: Query<(&RefVisual, &MineLight, &mut Visibility)>, mut told: Local<HashSet<u32>>) {
    let Some(kinds) = mines.kinds.as_ref() else { return };
    let script = script.as_deref();
    for (r, l, mut v) in &mut lights {
        let Some(base) = sim.base_of(r.0) else { continue };
        let lit = if kinds.contains(&base) {
            mines.lit.get(&r.0).copied().unwrap_or(true)
        } else if mines.items.contains(&base) {
            false
        } else {
            continue;
        };
        if told.insert(r.0) {
            info!("mines: 0x{:08X} drawn with its light parts", r.0);
        }
        if !drawn(&sim, script, r.0) {
            continue;
        }
        v.set_if_neq(if l.on == lit { Visibility::Inherited } else { Visibility::Hidden });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_players_mine_spares_the_player_the_teammates_and_other_players_only_with_friendly_fire_off() {
        // The owner and a teammate, either way.
        assert!(player_mine_spares(true, false, true, false));
        assert!(player_mine_spares(false, true, false, false));
        // Another player: spared with Friendly Fire off, a target with it on.
        assert!(player_mine_spares(false, false, true, true));
        assert!(!player_mine_spares(false, false, true, false));
        // Anyone else is not spared, with it off too.
        assert!(!player_mine_spares(false, false, false, true));
        assert!(!player_mine_spares(false, false, false, false));
    }

    /// #6156: a placed creature takes the creature's curve (no Explosives, `fMinesDelayMin`
    /// alone), a placed NPC the documented one, the player and a co-op player's stand-in
    /// #1659's. A creature's Combat Skill still stands for its Explosives elsewhere
    /// (`fnv_game::actor_values`); only the fuse reads it as 0.
    #[test]
    fn a_creature_sets_a_mine_off_at_once_an_npc_by_its_skill() {
        let at = |id, sig: &[u8; 4]| fnv_sim::refs::PlacedRef { sig: *sig, ..crate::sim::placed_ref(id) };
        let sim = SimState::over_placed([at(0x500, b"ACRE"), at(0x501, b"ACHR")]);
        assert_eq!(setter_of(&sim, FormId(0x500), false), Setter::Creature);
        assert_eq!(setter_of(&sim, FormId(0x501), false), Setter::Npc);
        assert_eq!(setter_of(&sim, FormId::PLAYER_REF, true), Setter::Player);
        assert_eq!(setter_of(&sim, FormId(0x501), true), Setter::Player, "a co-op player's stand-in");
        let frag = fnv_combat::data::ProjectileStats { kind: Some("Lobber".into()), flags: vec!["Explosion".into(), "Alt. Trigger".into()], alt_trigger_timer: 3.0, alt_trigger_proximity: 100.0, ..Default::default() };
        let rules = MineRules::default();
        // A creature's Combat Skill of 50 would have been its Explosives: the fuse ignores it.
        let (secs, skill) = rules.fuse_by(&frag, setter_of(&sim, FormId(0x500), false), 50.0);
        assert!((secs - 0.2).abs() < 1e-5 && skill == 0.0, "{secs} at {skill}");
        let (secs, _) = rules.fuse_by(&frag, setter_of(&sim, FormId(0x501), false), 50.0);
        assert!((secs - 1.7).abs() < 1e-5, "an NPC at Explosives 50: {secs}");
        let (secs, _) = rules.fuse_by(&frag, setter_of(&sim, FormId::PLAYER_REF, true), 20.0);
        assert!((secs - 1.44).abs() < 1e-5, "the player keeps #1659's curve: {secs}");
    }

    /// A world with a mine projectile (`PROJ`) of one item, and one actor to stand in.
    fn world_with_a_mine() -> SimState {
        use crate::activate::tests::{base, item, placed};
        use fnv_sim::forms::{ActorBase, ItemKind};
        let mut forms = fnv_sim::FormStore::default();
        for b in [
            base(0x433C, Some("Frag Mine"), item(ItemKind::Weapon)),
            base(0x4300, None, BaseData::Projectile { item: Some(FormId(0x433C)), can_be_disabled: true }),
            base(0x171, Some("Stand-in"), BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ] {
            forms.sigs.insert(b.id, b.sig);
            forms.bases.insert(b.id, b);
        }
        let mut refs = fnv_sim::RefTable::default();
        refs.refs.insert(FormId(0x30C), placed(0x30C, 0x171, 0x200));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(refs));
        SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    fn lay_a_mine(w: &mut fnv_sim::World<'static>, owner: FormId) -> FormId {
        let id = w.place(FormId(0x4300), Some(FormId(0x200)), [10.0, 20.0, 30.0], [0.0; 3], 1).unwrap();
        w.get(id).unwrap().extra.owner = Some(owner);
        id
    }

    #[test]
    fn a_thrown_mine_in_a_guests_loaded_cell_counts_as_away() {
        let mut sim = world_with_a_mine();
        let m = Mines { kinds: Some([FormId(0x4300)].into_iter().collect()), ..Mines::default() };
        // Thrown (created) into cell 0x200; the host's physics has nothing there.
        let mine = lay_a_mine(&mut sim.world, FormId(0x30C));
        let loaded = |c: u32| [FormId(c)].into_iter().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(away_mines(&m, &sim, &loaded(0x200)), vec![mine]);
        assert!(away_mines(&m, &sim, &loaded(0x201)).is_empty(), "another cell");
        sim.world.set_deleted(mine, true).unwrap();
        assert!(away_mines(&m, &sim, &loaded(0x200)).is_empty(), "gone");
    }

    #[test]
    fn a_guests_queued_lays_count_toward_its_cap_with_the_ones_lying_about() {
        let mut m = Mines::default();
        let lay = MineLay { proj: FormId(0x4300), cell: None, pos: [0.0; 3], heading: 0.0 };
        let (a, b) = (FormId(0x30C), FormId(0x30D));
        assert_eq!(m.queued_by(a), 0);
        m.lay_in.extend([(lay, a, 1), (lay, a, 1), (lay, b, 2)]);
        assert_eq!((m.queued_by(a), m.queued_by(b)), (2, 1));
    }

    #[test]
    fn every_mine_a_guest_laid_counts_toward_its_cap_loaded_or_not() {
        let mut sim = world_with_a_mine();
        let mut m = Mines::default();
        let (a, b) = (FormId(0x30C), FormId(0x30D));
        assert_eq!(m.laid_by(&sim, a), 0, "mine kinds not known yet");
        m.kinds = Some([FormId(0x4300)].into_iter().collect());
        let w = &mut sim.world;
        // Two of a's lie in a cell nobody is in (none of them live), one of b's; a's third
        // is taken away and a fourth is disabled.
        let (mine1, mine2, _b_mine, gone, off) = (lay_a_mine(w, a), lay_a_mine(w, a), lay_a_mine(w, b), lay_a_mine(w, a), lay_a_mine(w, a));
        w.set_deleted(gone, true).unwrap();
        w.set_enabled(off, false).unwrap();
        assert!(m.live.is_empty());
        assert_eq!((m.laid_by(&sim, a), m.laid_by(&sim, b)), (2, 1));
        let _ = (mine1, mine2);
    }

    #[test]
    fn a_mine_a_guest_threw_that_cannot_be_made_goes_back_to_it() {
        let sim = world_with_a_mine();
        let mut m = Mines::default();
        give_back(&mut m, &sim, 3, FormId(0x4300));
        assert_eq!(m.returned_out, vec![(3, FormId(0x433C))]);
        give_back(&mut m, &sim, 3, FormId(0x433C));
        assert_eq!(m.returned_out.len(), 1, "not a mine projectile: nothing to give");
    }

    #[test]
    fn a_mine_projectiles_item_is_what_a_thrown_mine_gives_back() {
        let sim = world_with_a_mine();
        assert_eq!(mine_item(&sim, FormId(0x4300)), Some(FormId(0x433C)));
        assert_eq!(mine_item(&sim, FormId(0x433C)), None, "not a projectile");
    }

    #[test]
    fn a_guests_word_of_its_skills_is_held_to_what_a_character_can_have() {
        let k = CoopSkills::clamped(255, true);
        assert_eq!((k.explosives, k.light_step), (100.0, true));
        let k = CoopSkills::clamped(35, false);
        assert_eq!((k.explosives, k.light_step), (35.0, false));
    }

    /// #3881: a placed mine with an enable parent is gone once it went off; the parent and
    /// what else hangs on it are not touched.
    #[test]
    fn a_mine_with_an_enable_parent_stays_off_after_it_goes_off() {
        use fnv_sim::refs::EnableParent;
        const PARENT: u32 = 0x0012_6F4E;
        const MINE: u32 = 0x0008_424C;
        const SIBLING: u32 = 0x0008_4250;
        let child = |id| fnv_sim::refs::PlacedRef { enable_parent: Some(EnableParent { reference: FormId(PARENT), opposite: false, pop_in: false }), ..crate::sim::placed_ref(id) };
        let mut sim = SimState::over_placed([crate::sim::placed_ref(PARENT), child(MINE), child(SIBLING)]);
        // The plain disable has no effect: the parent decides.
        sim.world.set_enabled(FormId(MINE), false).unwrap();
        assert!(sim.present(MINE), "the bug: the mine stayed live");
        put_out(&mut sim.world, FormId(MINE)).unwrap();
        assert!(!sim.present(MINE));
        assert!(sim.present(PARENT) && sim.present(SIBLING));
    }

    #[test]
    fn distance_is_to_the_upright_body() {
        // A mine on the floor 50 units in front of a standing man: 50 units.
        assert!((body_distance([50.0, 0.0, 0.0], [0.0, 0.0, 0.0], 120.0) - 50.0).abs() < 1e-4);
        // Under a man's feet from 10 units below.
        assert!((body_distance([0.0, 0.0, -10.0], [0.0, 0.0, 0.0], 120.0) - 10.0).abs() < 1e-4);
        // Level with his head.
        assert!((body_distance([30.0, 40.0, 100.0], [0.0, 0.0, 0.0], 120.0) - 50.0).abs() < 1e-4);
    }

    #[test]
    fn light_parts_by_name() {
        // The frag mine's: the glow is under ##LightOn, the dark lens is ##LightOff:0.
        let on = Some(MineLight { on: true });
        assert_eq!(MineLight::of(Some("##Glow:0"), &["##LightOn".into(), "##FMine".into()]), on);
        assert_eq!(MineLight::of(Some("##LightOn:0"), &["##LightOn".into(), "##FMine".into()]), on);
        assert_eq!(MineLight::of(Some("##LightOff:0"), &["##FMine".into()]), Some(MineLight { on: false }));
        assert_eq!(MineLight::of(Some("##FMine:0"), &["##FMine".into()]), None);
    }

    #[test]
    fn heading_is_compass() {
        assert!(heading([0.0, 1.0, 0.0]).abs() < 1e-5);
        assert!((heading([1.0, 0.0, 0.0]) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn disable_all_mines_in_empty_cell_is_consumed_and_does_not_disable_mines_in_later_cell() {
        const CELL_EMPTY: u32 = 0x0001_0001;
        const CELL_MINED: u32 = 0x0001_0002;
        const MINE: u32 = 0x0008_424C;
        const MINE_PROJ: u32 = 0x0008_0001;

        let mine_ref = fnv_sim::refs::PlacedRef {
            base: FormId(MINE_PROJ),
            sig: *b"PGRE",
            cell: Some(FormId(CELL_MINED)),
            ..crate::sim::placed_ref(MINE)
        };
        let mut sim = SimState::over_placed([mine_ref]);
        sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL_EMPTY));

        let mut mines = Mines {
            kinds: Some(HashSet::from([FormId(MINE_PROJ)])),
            placed: vec![FormId(MINE)],
            ..Default::default()
        };
        let mut phys = PhysState::default();
        let mut idle_key = None;
        let mut changed = Vec::new();

        // 1) Invoke DisableAllMines (asked = 1) while in a mine-free cell: must consume
        //    disabled_count = 1 even though live is empty.
        let res1 = scan_and_apply_disable_all_mines(&mut mines, &mut sim, &phys, Some(1), false, &[], &mut idle_key, |ev| changed.push(ev.form_id));
        assert!(res1.is_none());
        assert_eq!(mines.disabled_count, 1);
        assert!(changed.is_empty());

        // 2) Enter a cell containing a live mine with asked still 1: the mine must stay
        //    armed and must NOT be retroactively disabled.
        sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL_MINED));
        phys.insert_ref_cell_for_test(MINE, crate::phys::cells::PhysCell::Interior(CELL_MINED));
        let res2 = scan_and_apply_disable_all_mines(&mut mines, &mut sim, &phys, Some(1), false, &[], &mut idle_key, |ev| changed.push(ev.form_id));
        let live2 = res2.expect("live mine should be detected in mined cell");
        assert!(live2.contains_key(&FormId(MINE)));
        assert!(sim.present(MINE), "prior empty-cell DisableAllMines must not disable later cell's mines");
        assert!(changed.is_empty());

        // 3) A fresh DisableAllMines (asked = 2) in the mined cell disables the live mine.
        let res3 = scan_and_apply_disable_all_mines(&mut mines, &mut sim, &phys, Some(2), false, &[], &mut idle_key, |ev| changed.push(ev.form_id));
        assert!(res3.is_none());
        assert_eq!(mines.disabled_count, 2);
        assert!(!sim.present(MINE));
        assert_eq!(changed, vec![MINE]);
    }

    #[test]
    fn away_mine_idle_cache_does_not_skip_live_mine_after_disabled_placed_mine_in_previous_cell() {
        const CELL_A: u32 = 0x0001_0010;
        const CELL_B: u32 = 0x0001_0011;
        const MINE_A: u32 = 0x0008_4251;
        const MINE_B: u32 = 0x0008_4252;
        const MINE_PROJ: u32 = 0x0008_0001;

        let placed_mine = |id: u32, cell: u32| fnv_sim::refs::PlacedRef {
            base: FormId(MINE_PROJ),
            sig: *b"PGRE",
            cell: Some(FormId(cell)),
            ..crate::sim::placed_ref(id)
        };
        let mut sim = SimState::over_placed([placed_mine(MINE_A, CELL_A), placed_mine(MINE_B, CELL_B)]);
        // Cell A's plugin-placed mine was already disabled (detonated or disarmed).
        put_out(&mut sim.world, FormId(MINE_A)).unwrap();
        assert!(!sim.present(MINE_A));
        assert!(sim.present(MINE_B));

        let mut mines = Mines {
            kinds: Some(HashSet::from([FormId(MINE_PROJ)])),
            placed: vec![FormId(MINE_A), FormId(MINE_B)],
            ..Default::default()
        };
        let phys = PhysState::default();
        let mut idle_key = None;
        let loaded = |c: u32| std::collections::BTreeSet::from([FormId(c)]);

        // 1) Guest is in Cell A (only the disabled mine): away_mines must exclude it and
        //    cache an idle key with away == 0.
        let away_a = away_mines(&mines, &sim, &loaded(CELL_A));
        assert!(away_a.is_empty(), "disabled placed mine must not be counted as an away mine");
        let res_a = scan_and_apply_disable_all_mines(&mut mines, &mut sim, &phys, None, false, &away_a, &mut idle_key, |_| {});
        assert!(res_a.is_none());
        assert!(idle_key.is_some());

        // 2) Guest moves to Cell B (1 live placed mine), with host physics and world
        //    counters unchanged: away_mines returns [MINE_B], missing the idle cache.
        let away_b = away_mines(&mines, &sim, &loaded(CELL_B));
        assert_eq!(away_b, vec![FormId(MINE_B)]);
        let res_b = scan_and_apply_disable_all_mines(&mut mines, &mut sim, &phys, None, false, &away_b, &mut idle_key, |_| {});
        let live_b = res_b.expect("live away mine in Cell B must not be skipped by idle cache");
        assert!(live_b.contains_key(&FormId(MINE_B)));
        assert!(idle_key.is_none());
    }
}
