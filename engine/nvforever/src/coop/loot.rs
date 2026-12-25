//! Co-op: shared loot on the game's inventories (`nvf_coop::loot` holds the messages and the
//! host's arbitration; the host's lobby row `shared-loot`, `nvf_play::lobby_settings`, decides
//! whether it runs: the host's own row, and a guest's copy of what the host sent).
//!
//! **The host** keeps no copy of its own: its containers and bodies are the one copy. A guest's
//! open of a container or a dead body, and each request on it, is checked against the host's
//! world first (`checks::loot`: loaded, a container not locked or an actor that is dead, in the
//! guest's space within reach), then decided by `nvf_coop::loot::Shared` against what the
//! container holds right now ([`Inventories`]). What the host's own player (or a script) takes
//! goes to the guests looking at it by a sweep each frame. Switched off, every open and request
//! is ignored and every guest is let go.
//!
//! **A guest** opens its container menu on its own copy at once, and `nvf_coop::loot::Guest`
//! keeps what the host confirmed, what it asked for since and what its copy shows. Each frame
//! the copy of every open container is read, and what changed since the last read is the
//! player's take or put: it goes to the host as a request. The host's words (the contents on
//! open, the answer to a request, what the others did) become fixes of the guest's copies, and
//! the open menu is listed again. A take the host refuses is taken out of the guest's pockets
//! again, as a pickup of a dropped item is (`Loose::Refused`).
//!
//! **A body's worn items.** The host's look of an actor dresses a guest's copy of it
//! (`World::wear_as`, which adds a worn item the copy lacks): that is not a put. A guest's
//! apply of a look to a container it has open first reads what the player did, then dresses,
//! then takes the copy as it is ([`flush`], [`resync`]).
//!
//! Not a game's own business: nothing here runs without a lobby, and a game with the switch
//! off (the host's word for a guest) does nothing. What the original's scripts see of a
//! guest's take (an OnRemove, a theft's crime) is the guest's own game's as before; the host's
//! world applies the move as a plain add and remove (no scripts), so a host with a script on
//! the container is not told of a guest's take.

use super::*;
use fnv_extender::nvse_data::is_clone_alias;
use nvf_coop::loot::{self as wire, Fix, Holder, Loot, Out};
use nvf_play::menu::model::Mode;
use nvf_play::menu::ActiveMenu;
use nvf_play::lobby_settings::LobbySettings;

/// What this game keeps of shared loot (`replication::Repl::loot`).
#[derive(Default)]
pub(super) struct State {
    /// The host's: which guests look at what, and what they were told.
    pub shared: wire::Shared,
    /// A guest's: what the host confirmed and what it asked for.
    pub guest: wire::Guest,
    /// Takes and puts applied by the host, and refused (both whole: a move applied in part
    /// counts in the first).
    applied: u64,
    refused: u64,
}

impl State {
    /// Forget the guests' views (the stream starts again, or the switch went off).
    pub fn reset(&mut self) {
        self.shared = wire::Shared::default();
        self.guest.clear();
    }

    /// A guest's stream to the host starts again (`guest` left or came back): the host forgets
    /// what it looks at (the guest opens again, and is told what the host holds then).
    pub fn stream_restarted(&mut self, guest: u8) {
        self.shared.forget(guest);
    }

    /// A guest's: the host's stream starts again: what was open is asked for anew when the
    /// menu is next up.
    pub fn host_restarted(&mut self) {
        self.guest.clear();
    }

    /// Whether this guest has `reference` open.
    pub fn watching(&self, reference: u32) -> bool {
        self.guest.open_ones().any(|r| r == reference)
    }
}

/// The host's inventories as the arbiter's [`Holder`].
struct Inventories<'a>(&'a mut fnv_sim::World<'static>);

impl Holder for Inventories<'_> {
    fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>> {
        let rf = FormId(reference);
        // A reference nobody has touched has no state yet: made as the plugins place it.
        if self.0.peek(rf).is_none() && self.0.get(rf).is_err() {
            return None;
        }
        let s = self.0.peek(rf).filter(|s| !s.deleted())?;
        s.inventory.as_ref().map(|inv| inv.free_iter().filter(|&(b, n)| n > 0 && !is_clone_alias(b)).map(|(b, n)| (b.0, n)).collect())
    }

    fn take(&mut self, reference: u32, base: u32, n: i32) -> i32 {
        self.0.remove_item(FormId(reference), FormId(base), n).unwrap_or(0)
    }

    fn put(&mut self, reference: u32, base: u32, n: i32) -> i32 {
        self.0.add_item(FormId(reference), FormId(base), n).map_or(0, |added| added.iter().map(|&(_, c)| c).sum())
    }
}

/// What this game's copy of `reference` holds, by item.
fn local_items(world: &mut fnv_sim::World<'static>, reference: u32) -> BTreeMap<u32, i32> {
    Inventories(world).items(reference).unwrap_or_default()
}

/// Whether the shared-loot row is on for this game: the host's own row, and for a guest what
/// the host sent (its defaults before the host's first word: off).
pub(super) fn is_on(lobby: Option<&LobbySettings>) -> bool {
    lobby.is_some_and(|l| l.on(KEY))
}

/// The lobby row (`nvf_play::lobby_settings`).
pub(super) const KEY: &str = "shared-loot";

/// Every frame, after replication: the host decides what the guests asked, a guest follows
/// the host and asks for what its player did (module notes). `picked` is what this game's
/// player picked up this frame ([`nvf_play::RefChanged`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn tick(
    mut coop: ResMut<Coop>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut active: Option<ResMut<ActiveMenu>>,
    lobby: Option<Res<LobbySettings>>,
    mut picked: MessageReader<nvf_play::RefChanged>,
    time: Res<Time>,
) {
    let coop = &mut *coop;
    let on = is_on(lobby.as_deref());
    // The replication reads this for the world's items (`Repl::shared_items`).
    coop.repl.shared_items = on && coop.link.is_some();
    let picks: Vec<u32> = picked.read().filter(|c| c.taker == Some(FormId::PLAYER_REF.0) && !c.restored && !c.bought).map(|c| c.form_id).collect();
    let Some(link) = coop.link.as_ref() else {
        if !coop.repl.loot_in.is_empty() {
            coop.repl.loot_in.clear();
        }
        coop.repl.loot.reset();
        return;
    };
    let Some(mut sim) = sim else { return };
    let inbox = std::mem::take(&mut coop.repl.loot_in);
    if link.is_host() {
        let guests: Vec<(u8, Place, [f32; 3])> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet))).collect();
        let dead = |x: FormId| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(x) || rt.game.starts_dead(x));
        host_tick(link, &mut coop.repl.loot, &mut coop.checks, &guests, &mut sim, active.as_deref_mut(), &dead, on, inbox, time.elapsed_secs());
    } else {
        guest_tick(link, &mut coop.repl.loot, &mut sim, active.as_deref_mut(), on, inbox);
        if on {
            ask_for_pickups(link, &mut coop.repl, &mut sim, &picks, time.elapsed_secs());
        }
    }
}

fn send(link: &Link, to: Option<u8>, l: &Loot) {
    // A full stream refuses it; the stream starts again and the guest opens again.
    let _ = link.send_reliable(to, wire::pack_loot(l));
}

/// A guest, shared loot on: each item of the world its own player picked up this frame is
/// held out of its inventory until the host answers and sent as a request
/// ([`nvf_coop::repl::Loose::Took`]); the host grants it (`Loose::Granted`) and deletes
/// it for everyone, or refuses (`Loose::Refused`) and the held units are dropped. A
/// player's dropped item has its own path (`replication::guest_drops`), and a pickup the
/// host's word caused is not asked twice.
fn take_world_picks(r: &mut replication::Repl, sim: &mut nvf_play::sim::SimState, picks: &[u32], now: f32) -> Vec<u32> {
    let mut ask = Vec::new();
    for &k in picks {
        let rf = FormId(k);
        let Some((base, extra, count, player_drop)) = sim.world.peek(rf).map(|s| (s.base, s.extra, s.count, s.player_drop)) else { continue };
        if player_drop || is_clone_alias(base) || sim.forms.item(base).is_none() || r.shared.contains_key(&k) || r.held.contains_key(&k) {
            continue;
        }
        r.loose += 1;
        if let Some(held) = replication::hold_pickup(sim, base, &extra, count, now) {
            r.held.insert(k, held);
        }
        info!("replication: this player took {} {k:#010X} from the world: asked of the host (shared loot)", sim.ref_name(None, k).as_deref().unwrap_or("?"));
        ask.push(k);
    }
    ask
}

fn ask_for_pickups(link: &Link, r: &mut replication::Repl, sim: &mut nvf_play::sim::SimState, picks: &[u32], now: f32) {
    for k in take_world_picks(r, sim, picks, now) {
        // A full stream refuses it; the stream starts again and resends the whole state.
        let _ = link.send_reliable(None, nvf_coop::repl::pack_loose(&nvf_coop::repl::Loose::Took { reference: k }));
    }
}

/// The host: what the guests asked, and what its own play changed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn host_tick(link: &Link, st: &mut State, checks: &mut checks::HostChecks, guests: &[(u8, Place, [f32; 3])], sim: &mut nvf_play::sim::SimState, active: Option<&mut ActiveMenu>, dead: &dyn Fn(FormId) -> bool, on: bool, inbox: Vec<(u8, Loot)>, now: f32) {
    for (to, l) in host_decide(st, checks, guests, sim, active, dead, on, inbox, now) {
        send(link, Some(to), &l);
    }
}

/// What the host answers and tells the guests, decided against its world (no sending).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn host_decide(st: &mut State, checks: &mut checks::HostChecks, guests: &[(u8, Place, [f32; 3])], sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, dead: &dyn Fn(FormId) -> bool, on: bool, inbox: Vec<(u8, Loot)>, now: f32) -> Vec<Out> {
    if !on {
        // Off: nobody looks at anything, and what a guest asked is not heard.
        if st.shared.watched().next().is_some() {
            st.shared = wire::Shared::default();
        }
        return Vec::new();
    }
    let forms = sim.forms;
    let is_item = |b: u32| !is_clone_alias(FormId(b)) && forms.item(FormId(b)).is_some();
    let mut out: Vec<Out> = Vec::new();
    // The containers a guest's request changed: the host's own open menu lists them again.
    let mut changed: Vec<u32> = Vec::new();
    for (id, l) in inbox {
        let guest = guests.iter().find(|g| g.0 == id).map(|&(_, place, feet)| checks::Guest { space: super::space_of(place), feet });
        match l {
            Loot::Open { reference } => {
                let verdict = match &guest {
                    Some(g) => checks::loot(&checks::SimWorld { sim, combat: None, phys: None }, g, reference, dead(FormId(reference))),
                    None => Err(checks::why::LOOT_TARGET),
                };
                match verdict {
                    Ok(()) => {
                        out.extend(st.shared.open(&mut Inventories(&mut sim.world), id, reference));
                        info!("replication: player {} looks into {} {reference:#010X}: it sees the host's contents", id + 1, sim.ref_name(None, reference).as_deref().unwrap_or("?"));
                    }
                    Err(why) => {
                        super::refused_by(checks, id, why, now);
                        out.extend(st.shared.refuse_open(id, reference));
                    }
                }
            }
            Loot::Close { reference } => st.shared.close(id, reference),
            Loot::Request { reference, moves } => {
                let verdict = match &guest {
                    Some(g) => checks::loot(&checks::SimWorld { sim, combat: None, phys: None }, g, reference, dead(FormId(reference))),
                    None => Err(checks::why::LOOT_TARGET),
                };
                let answer = match verdict {
                    Ok(()) => st.shared.request(&mut Inventories(&mut sim.world), id, reference, &moves, is_item),
                    Err(why) => {
                        super::refused_by(checks, id, why, now);
                        st.shared.refuse(id, reference, &moves)
                    }
                };
                note_moves(st, sim, id, reference, &answer);
                if answer.iter().any(|(_, l)| matches!(l, Loot::Result { moves, .. } if moves.iter().any(|m| m.2 != 0))) && !changed.contains(&reference) {
                    changed.push(reference);
                }
                out.extend(answer);
            }
            // The host's own messages: a guest's are dropped before they get here.
            Loot::Stock { .. } | Loot::Result { .. } | Loot::Delta { .. } | Loot::Refused { .. } => {}
        }
    }
    for reference in changed {
        if let Some(m) = active.as_deref_mut().and_then(|a| a.0.as_mut()).filter(|m| m.mode == Mode::Container(FormId(reference))) {
            if let Err(e) = m.refresh(&mut sim.world) {
                warn!("replication: the open container {reference:#010X} cannot be listed again: {e}");
            }
        }
    }
    // What the host's own play (or a script) took or put since the guests were last told.
    out.extend(st.shared.sweep(&mut Inventories(&mut sim.world)));
    out
}

/// Count and log what a request came to.
fn note_moves(st: &mut State, sim: &nvf_play::sim::SimState, id: u8, reference: u32, answer: &[Out]) {
    for (to, l) in answer {
        let Loot::Result { moves, .. } = l else { continue };
        if *to != id {
            continue;
        }
        for &(base, asked, applied) in moves {
            let what = sim.name(FormId(base));
            let what = what.as_deref().unwrap_or("?");
            let from = sim.ref_name(None, reference);
            let from = from.as_deref().unwrap_or("?");
            let verb = if asked < 0 { "took" } else { "put" };
            if applied == 0 {
                st.refused += 1;
                info!("replication: player {} {verb} {what} x{} {} {from} {reference:#010X}: refused ({})", id + 1, asked.abs(), if asked < 0 { "from" } else { "into" }, if asked < 0 { "gone, or not there" } else { "not accepted" });
            } else {
                st.applied += 1;
                info!("replication: player {} {verb} {what} x{} {} {from} {reference:#010X}{}", id + 1, applied.abs(), if asked < 0 { "from" } else { "into" }, if applied == asked { String::new() } else { format!(" (asked {})", asked.abs()) });
            }
        }
    }
}

/// Apply guest-side container/player fixes to `sim.world` and refresh an open container menu.
fn apply_fixes(st: &mut State, sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, fixes: &[Fix]) {
    if fixes.is_empty() {
        return;
    }
    let mut touched: Vec<u32> = Vec::new();
    for f in fixes {
        match *f {
            Fix::Container { base, .. } | Fix::Player { base, .. } if is_clone_alias(FormId(base)) => continue,
            Fix::Container { reference, base, to } => {
                let (rf, b) = (FormId(reference), FormId(base));
                let have = sim.world.item_count(rf, b).unwrap_or(0);
                if to > have {
                    let _ = sim.world.add_item(rf, b, to - have);
                } else if to < have {
                    let _ = sim.world.remove_item(rf, b, have - to);
                }
                if !touched.contains(&reference) {
                    touched.push(reference);
                }
            }
            Fix::Player { base, delta } => {
                let b = FormId(base);
                if delta > 0 {
                    let _ = sim.world.add_item(FormId::PLAYER_REF, b, delta);
                } else if delta < 0 {
                    let back = sim.world.remove_item(FormId::PLAYER_REF, b, -delta).unwrap_or(0);
                    info!("replication: the host refused a take of {} x{}: {back} given back", sim.name(b).as_deref().unwrap_or("?"), -delta);
                }
            }
        }
    }
    for reference in touched {
        let local = local_items(&mut sim.world, reference);
        st.guest.wrote(reference, &local);
        if let Some(m) = active.as_deref_mut().and_then(|a| a.0.as_mut()).filter(|m| m.mode == Mode::Container(FormId(reference))) {
            if let Err(e) = m.refresh(&mut sim.world) {
                warn!("replication: the open container {reference:#010X} cannot be listed again: {e}");
            }
        }
    }
}

/// A guest: the host's switch and words, what its player did at the containers it has open.
fn guest_tick(link: &Link, st: &mut State, sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, on: bool, inbox: Vec<(u8, Loot)>) {
    let words: Vec<Loot> = inbox.into_iter().map(|(_, l)| l).collect();
    if !on {
        st.guest.clear();
        return;
    }
    // The host's words first: the copies follow them, and the player's moves since the last
    // read are read after.
    for l in &words {
        let fixes = st.guest.hear(l);
        apply_fixes(st, sim, active.as_deref_mut(), &fixes);
    }
    // Any refused open stays intact and read-only: revert local edits before reading/closing.
    for reference in st.guest.open_ones().collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        let revert = st.guest.revert_refused(reference, &local);
        apply_fixes(st, sim, active.as_deref_mut(), &revert);
    }
    // Which container's menu is open.
    let current = active.as_deref().and_then(|a| a.0.as_ref()).and_then(|m| match m.mode {
        Mode::Container(rf) if m.steal.is_none() => Some(rf.0),
        _ => None,
    });
    for l in guest_reads(st, sim, current) {
        send(link, None, &l);
    }
}

/// A guest's words to the host for this frame, in the order they go out: `current` is the
/// container whose menu is open (none: no container menu).
///
/// A container whose menu closed is read once more before its close is said: a Take All
/// takes the items and closes the menu in one frame, and a close said first would leave that
/// last take unread, the items in the guest's pockets and still in the host's container.
/// The host answers a request before it hears the close, and the answer is still heard
/// here after it (`nvf_coop::loot::Guest::close`).
fn guest_reads(st: &mut State, sim: &mut nvf_play::sim::SimState, current: Option<u32>) -> Vec<Loot> {
    let mut out = Vec::new();
    for reference in st.guest.open_ones().filter(|&r| Some(r) != current).collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        out.extend(st.guest.frame(reference, &local));
        out.extend(st.guest.close(reference));
    }
    if let Some(reference) = current.filter(|&r| !st.watching(r)) {
        let local = local_items(&mut sim.world, reference);
        let l = st.guest.open(reference, local);
        info!("replication: this player looks into {} {reference:#010X}: the host's contents are asked for", sim.ref_name(None, reference).as_deref().unwrap_or("?"));
        out.push(l);
    }
    // What the player did since the last read.
    for reference in st.guest.open_ones().collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        out.extend(st.guest.frame(reference, &local));
    }
    out
}

/// A guest, about to dress `reference` as the host has it: what its player did at the
/// container (if it is open) goes to the host first.
pub(super) fn flush(link: &Link, st: &mut State, sim: &mut nvf_play::sim::SimState, reference: u32) {
    if !st.watching(reference) {
        return;
    }
    let local = local_items(&mut sim.world, reference);
    for l in st.guest.frame(reference, &local) {
        send(link, None, &l);
    }
}

/// A guest, having dressed `reference`: the copy is taken as it is (a worn item added to it is
/// no put).
pub(super) fn resync(st: &mut State, sim: &mut nvf_play::sim::SimState, reference: u32) {
    if st.watching(reference) {
        let local = local_items(&mut sim.world, reference);
        st.guest.wrote(reference, &local);
    }
}

/// Counts for the replication readout: moves the host applied and refused.
pub(super) fn counts(st: &State) -> (u64, u64) {
    (st.applied, st.refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_is_off_without_settings_and_by_default() {
        assert!(!is_on(None));
        assert!(!is_on(Some(&LobbySettings::default())), "off until chosen");
        let mut l = LobbySettings::default();
        assert!(l.set_own(KEY, "1"));
        assert!(is_on(Some(&l)), "a host or a game in no session: its own row");
        l.set_host(Some(vec![(KEY.into(), "0".into())]));
        assert!(!is_on(Some(&l)), "a guest follows the host, not its own row");
        l.set_host(Some(vec![(KEY.into(), "1".into())]));
        assert!(is_on(Some(&l)));
        l.set_host(Some(Vec::new()));
        assert!(!is_on(Some(&l)), "before the host's word: its defaults");
    }

    use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Container, Item, ItemKind};

    const CELL: u32 = 0x0010_C000;
    const CAN: u32 = 0x0010_0001;
    const NPC_BODY: u32 = 0x0010_0002;
    const ANIMAL_BODY: u32 = 0x0010_0003;
    const CAPS: u32 = 0x0000_000F;
    const STIMPAK: u32 = 0x0001_5169;

    fn base(id: u32, sig: &[u8; 4], data: BaseData) -> BaseForm {
        BaseForm { id: FormId(id), sig: *sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data }
    }

    fn item() -> BaseData {
        BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None })
    }

    fn placed(id: u32, sig: &[u8; 4], base: u32, pos: [f32; 3]) -> fnv_sim::refs::PlacedRef {
        fnv_sim::refs::PlacedRef {
            id: FormId(id), sig: *sig, edid: None, base: FormId(base), cell: Some(FormId(CELL)), stored_in: None, plugin: 0, flags: 0,
            in_persistent_group: false, pos, rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None, teleport: None, enable_parent: None, linked: None,
            patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        }
    }

    /// The host's world: a container, an NPC's body and an animal's body, each holding some
    /// caps and a stimpak.
    fn host_world() -> nvf_play::sim::SimState {
        let mut forms = fnv_sim::forms::FormStore::default();
        for (id, sig, data) in [
            (CAPS, b"MISC", item()),
            (STIMPAK, b"ALCH", item()),
            (0x0020_0001, b"CONT", BaseData::Container(Container { respawns: false, entries: Vec::new() })),
            (0x0020_0002, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
            (0x0020_0003, b"CREA", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ] {
            forms.bases.insert(FormId(id), base(id, sig, data));
            forms.sigs.insert(FormId(id), *sig);
        }
        let mut refs = fnv_sim::RefTable::default();
        for p in [placed(CAN, b"REFR", 0x0020_0001, [100.0, 0.0, 0.0]), placed(NPC_BODY, b"ACHR", 0x0020_0002, [150.0, 0.0, 0.0]), placed(ANIMAL_BODY, b"ACRE", 0x0020_0003, [200.0, 0.0, 0.0])] {
            refs.refs.insert(p.id, p);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        for r in [CAN, NPC_BODY, ANIMAL_BODY] {
            sim.world.add_item(FormId(r), FormId(CAPS), 100).unwrap();
            sim.world.add_item(FormId(r), FormId(STIMPAK), 2).unwrap();
        }
        sim
    }

    #[test]
    fn shared_loot_leaves_temporary_items_in_their_own_game() {
        let mut sim = host_world();
        let alias = 0x00FE_0018;
        sim.forms.upsert_runtime_base(base(FormId::PLAYER_BASE.0, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })));
        sim.forms.upsert_runtime_base(base(alias, b"MISC", item()));
        sim.world.add_item(FormId(CAN), FormId(alias), 1).unwrap();
        assert!(!local_items(&mut sim.world, CAN).contains_key(&alias));
        apply_fixes(&mut State::default(), &mut sim, None, &[
            Fix::Container { reference: CAN, base: alias, to: 3 },
            Fix::Player { base: alias, delta: 2 },
        ]);
        assert_eq!(sim.world.item_count(FormId(CAN), FormId(alias)).unwrap(), 1);
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(alias)).unwrap(), 0);
    }

    fn held(sim: &mut nvf_play::sim::SimState, r: u32) -> BTreeMap<u32, i32> {
        local_items(&mut sim.world, r)
    }

    /// What the host does with `inbox` (guest id, message) with the guests standing at the origin.
    fn decide(st: &mut State, sim: &mut nvf_play::sim::SimState, on: bool, inbox: Vec<(u8, Loot)>) -> Vec<Out> {
        let place = Place::Interior(CELL);
        let guests = [(0u8, place, [0.0; 3]), (1, place, [0.0; 3])];
        let dead = |x: FormId| x.0 == NPC_BODY || x.0 == ANIMAL_BODY;
        host_decide(st, &mut checks::HostChecks::default(), &guests, sim, None, &dead, on, inbox, 0.0)
    }

    fn results_to(out: &[Out], guest: u8) -> Vec<(u32, i32, i32)> {
        out.iter().filter_map(|(g, l)| match l { Loot::Result { moves, .. } if *g == guest => Some(moves.clone()), _ => None }).flatten().collect()
    }

    fn deltas_to(out: &[Out], guest: u8) -> Vec<(u32, i32)> {
        out.iter().filter_map(|(g, l)| match l { Loot::Delta { moves, .. } if *g == guest => Some(moves.clone()), _ => None }).flatten().collect()
    }

    /// Shared loot on, each kind of holder (a container, an NPC's body, an animal's body): a
    /// guest opening it is told the host's contents, what one takes is gone for the other, what
    /// one puts in is there for the other.
    #[test]
    fn on_a_container_a_body_and_an_animal_are_one_copy_for_every_player() {
        for holder in [CAN, NPC_BODY, ANIMAL_BODY] {
            let mut sim = host_world();
            let mut st = State::default();
            let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: holder }), (1, Loot::Open { reference: holder })]);
            let stock = |g: u8| out.iter().rev().find_map(|(to, l)| match l { Loot::Stock { items, .. } if *to == g => Some(items.clone()), _ => None });
            assert_eq!(stock(0), Some(vec![(CAPS, 100), (STIMPAK, 2)]), "{holder:#x}: the host's contents");
            assert_eq!(stock(1), Some(vec![(CAPS, 100), (STIMPAK, 2)]));
            // Guest 0 takes 60 caps and a stimpak: the host's copy holds the rest, guest 1 is told.
            let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: holder, moves: vec![(CAPS, -60), (STIMPAK, -1)] })]);
            assert_eq!(results_to(&out, 0), vec![(CAPS, -60, -60), (STIMPAK, -1, -1)], "{holder:#x}");
            assert_eq!(held(&mut sim, holder), BTreeMap::from([(CAPS, 40), (STIMPAK, 1)]));
            assert_eq!(deltas_to(&out, 1), vec![(CAPS, -60), (STIMPAK, -1)], "the other player's open menu follows");
            // Guest 1 asks for 60 more caps: only 40 are left, it gets those, and the host's copy is empty of them.
            let out = decide(&mut st, &mut sim, true, vec![(1, Loot::Request { reference: holder, moves: vec![(CAPS, -60)] })]);
            assert_eq!(results_to(&out, 1), vec![(CAPS, -60, -40)], "applied for what was there");
            assert_eq!(held(&mut sim, holder).get(&CAPS), None);
            // Guest 1 puts a stimpak in: it is there for guest 0, and the host's copy has it.
            let out = decide(&mut st, &mut sim, true, vec![(1, Loot::Request { reference: holder, moves: vec![(STIMPAK, 1)] })]);
            assert_eq!(results_to(&out, 1), vec![(STIMPAK, 1, 1)]);
            assert!(deltas_to(&out, 0).contains(&(STIMPAK, 1)), "guest 0 sees the put");
            assert_eq!(held(&mut sim, holder).get(&STIMPAK), Some(&2));
        }
    }

    /// Two players taking the last item: the first request gets it, the second is applied for
    /// nothing (its own game gives the item back).
    #[test]
    fn two_players_taking_the_last_item_one_gets_it() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN }), (1, Loot::Open { reference: CAN })]);
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] }), (1, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -100, -100)]);
        assert_eq!(results_to(&out, 1), vec![(CAPS, -100, 0)], "gone: refused for the second");
        assert_eq!(held(&mut sim, CAN).get(&CAPS), None, "nothing doubled, nothing lost");
    }

    /// Off: nothing of a guest's is heard or answered, and the host's copy is untouched.
    #[test]
    fn off_nothing_is_shared_and_nothing_is_heard() {
        let mut sim = host_world();
        let mut st = State::default();
        let out = decide(&mut st, &mut sim, false, vec![(0, Loot::Open { reference: CAN }), (0, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] })]);
        assert!(out.is_empty(), "no answer: the guest's own copy stays its own");
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&100));
        assert!(st.shared.watched().next().is_none());
        // On, then off again: the views end.
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        assert!(st.shared.watched().next().is_some());
        decide(&mut st, &mut sim, false, vec![]);
        assert!(st.shared.watched().next().is_none());
    }

    /// What the host's world allows: a locked container, a living NPC, a guest out of reach.
    #[test]
    fn the_host_refuses_what_is_not_lootable_or_not_in_reach() {
        let mut sim = host_world();
        sim.world.get(FormId(NPC_BODY)).unwrap();
        let mut st = State::default();
        // A living NPC: the host's world says it is not dead (the `dead` test aid names the two bodies).
        let place = Place::Interior(CELL);
        let mut checks = checks::HostChecks::default();
        let alive = |_: FormId| false;
        let out = host_decide(&mut st, &mut checks, &[(0, place, [0.0; 3])], &mut sim, None, &alive, true, vec![(0, Loot::Request { reference: NPC_BODY, moves: vec![(CAPS, -10)] })], 0.0);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -10, 0)], "a living NPC is not looted");
        assert_eq!(held(&mut sim, NPC_BODY).get(&CAPS), Some(&100));
        // Out of reach.
        let far = [(0u8, place, [5000.0, 0.0, 0.0])];
        let dead = |_: FormId| true;
        let out = host_decide(&mut st, &mut checks, &far, &mut sim, None, &dead, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, -10)] })], 0.0);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -10, 0)], "out of reach");
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&100));
        assert!(!checks.refused.is_empty(), "the refusals are counted");
    }

    /// The host's own player taking from a container reaches the guest looking at it.
    #[test]
    fn what_the_hosts_own_player_takes_reaches_the_guest_looking() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        sim.world.remove_item(FormId(CAN), FormId(CAPS), 30).unwrap();
        let out = decide(&mut st, &mut sim, true, vec![]);
        assert_eq!(deltas_to(&out, 0), vec![(CAPS, -30)]);
    }

    /// What a script added to a host's container whose base lacks the Respawns flag (#9609) is
    /// in a guest's view of it, also after the cell's reset.
    #[test]
    fn a_guest_sees_what_a_script_added_to_the_hosts_container_after_a_cell_reset() {
        let mut sim = host_world();
        sim.world.remove_item(FormId(CAN), FormId(STIMPAK), 2).unwrap();
        // As AddItemHealthPercent adds it (`fnv_game::functions`).
        sim.world.add_item_extra(FormId(CAN), FormId(STIMPAK), 1, fnv_sim::inventory::Extra { condition: Some(0.75), ..Default::default() }).unwrap();
        assert!(sim.world.reset_containers(FormId(CELL)).is_empty(), "no Respawns flag: spared");
        let mut st = State::default();
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        let stock = out.iter().find_map(|(to, l)| match l { Loot::Stock { items, .. } if *to == 0 => Some(items.clone()), _ => None });
        assert_eq!(stock, Some(vec![(CAPS, 100), (STIMPAK, 1)]));
    }

    /// The setting crosses the wire: the host's row goes out with its other lobby rows
    /// (`Effect::Lobby`, as `games::sync_lobby_settings` and the replication send it), and the
    /// guest that hears it follows it, not its own row.
    #[test]
    fn the_hosts_row_crosses_the_wire_and_a_guest_follows_it() {
        use nvf_coop::repl::{pack_effects, unpack_effects, Effect};
        let mut host = LobbySettings::default();
        assert!(host.host_rows().contains(&(KEY.to_string(), "0".to_string())), "sent as off by default");
        assert!(host.set_own(KEY, "1"));
        let rows = host.host_rows();
        assert!(rows.contains(&(KEY.to_string(), "1".to_string())));
        let items = pack_effects(&[Effect::Lobby { rows }], 1100);
        let Some(Effect::Lobby { rows: heard }) = unpack_effects(&items[0]).and_then(|e| e.into_iter().next()) else { panic!("not a lobby effect") };
        let mut guest = LobbySettings::default();
        assert!(!is_on(Some(&guest)));
        guest.set_host(Some(heard));
        assert!(is_on(Some(&guest)), "the guest follows the host's row");
        // The host turns it off again: the guest follows that too, whatever its own row says.
        assert!(guest.set_own(KEY, "1"));
        host.set_own(KEY, "0");
        guest.set_host(Some(host.host_rows()));
        assert!(!is_on(Some(&guest)));
        // The session ends: the guest's own row again.
        guest.set_host(None);
        assert!(is_on(Some(&guest)));
    }

    /// A guest's Take All closes the menu in the frame it takes the items: the take is read
    /// and asked before the close is said, the host applies all of it, and nothing is left
    /// in the host's container to be taken a second time.
    #[test]
    fn a_take_all_that_closes_the_menu_in_the_same_frame_reaches_the_host() {
        for holder in [CAN, NPC_BODY, ANIMAL_BODY] {
            let (mut host, mut guest) = (host_world(), host_world());
            let (mut host_st, mut guest_st) = (State::default(), State::default());
            // The guest opens the menu and hears the host's contents.
            let opened = guest_reads(&mut guest_st, &mut guest, Some(holder));
            assert_eq!(opened, vec![Loot::Open { reference: holder }]);
            let out = decide(&mut host_st, &mut host, true, opened.into_iter().map(|l| (0, l)).collect());
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty(), "the copies already agree");
            }
            // Take All: everything leaves the guest's copy and the menu is closed, in one frame.
            for (item, n) in held(&mut guest, holder) {
                guest.world.remove_item(FormId(holder), FormId(item), n).unwrap();
            }
            let said = guest_reads(&mut guest_st, &mut guest, None);
            assert_eq!(said, vec![Loot::Request { reference: holder, moves: vec![(CAPS, -100), (STIMPAK, -2)] }, Loot::Close { reference: holder }], "{holder:#x}: the take, then the close");
            // The host applies all of it and holds nothing more.
            let out = decide(&mut host_st, &mut host, true, said.into_iter().map(|l| (0, l)).collect());
            assert_eq!(results_to(&out, 0), vec![(CAPS, -100, -100), (STIMPAK, -2, -2)], "{holder:#x}");
            assert!(held(&mut host, holder).is_empty(), "{holder:#x}: nothing left to take twice");
            // The answer comes after the close: nothing is given back, and the view is forgotten.
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty());
            }
            assert!(!guest_st.guest.knows(holder));
            // Opened again: the host says it is empty, and the guest's copy has nothing to take.
            let opened = guest_reads(&mut guest_st, &mut guest, Some(holder));
            let out = decide(&mut host_st, &mut host, true, opened.into_iter().map(|l| (0, l)).collect());
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty());
            }
            assert!(held(&mut guest, holder).is_empty());
        }
    }

    #[test]
    fn a_guests_copy_follows_the_host_and_the_state_resets() {
        let mut st = State::default();
        st.guest.open(0x10, BTreeMap::new());
        assert!(st.watching(0x10) && !st.watching(0x11));
        st.reset();
        assert!(!st.watching(0x10), "a stream that starts again forgets the views");
        assert_eq!(counts(&st), (0, 0));
    }

    /// A refused open (out of reach or living NPC) sends `Loot::Refused`, leaving the guest's
    /// local container intact and read-only rather than wiping it.
    #[test]
    fn a_refused_open_keeps_the_guests_world_container_intact_and_read_only() {
        let (mut host, mut guest) = (host_world(), host_world());
        let (mut host_st, mut guest_st) = (State::default(), State::default());
        let opened = guest_reads(&mut guest_st, &mut guest, Some(CAN));
        assert_eq!(opened, vec![Loot::Open { reference: CAN }]);
        let place = Place::Interior(CELL);
        let far = [(0u8, place, [5000.0, 0.0, 0.0])];
        let mut checks = checks::HostChecks::default();
        let dead = |_: FormId| true;
        let out = host_decide(&mut host_st, &mut checks, &far, &mut host, None, &dead, true, opened.into_iter().map(|l| (0, l)).collect(), 0.0);
        assert_eq!(out, vec![(0, Loot::Refused { reference: CAN })]);
        for (_, l) in &out {
            let fixes = guest_st.guest.hear(l);
            assert!(fixes.is_empty(), "refused open emits no wipe fixes");
            apply_fixes(&mut guest_st, &mut guest, None, &fixes);
        }
        assert_eq!(held(&mut guest, CAN), BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]), "local copy stays intact");
        // Attempting a local take while refused sends nothing and reverts cleanly.
        guest.world.remove_item(FormId(CAN), FormId(CAPS), 40).unwrap();
        let local = local_items(&mut guest.world, CAN);
        let revert = guest_st.guest.revert_refused(CAN, &local);
        assert_eq!(revert, vec![Fix::Player { base: CAPS, delta: -40 }, Fix::Container { reference: CAN, base: CAPS, to: 100 }]);
        apply_fixes(&mut guest_st, &mut guest, None, &revert);
        assert_eq!(held(&mut guest, CAN), BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]), "reverted to read-only local copy");
        assert!(guest_reads(&mut guest_st, &mut guest, Some(CAN)).is_empty(), "no request sent while refused");
    }

    /// Host caps guest puts per request to `PUT_MAX` while accepting puts within bounds.
    #[test]
    fn the_host_caps_guest_puts_per_request_in_the_world() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        // Put within bound is accepted in full.
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, 250)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, 250, 250)]);
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&350));
        // Put above PUT_MAX is capped to PUT_MAX and reports exact asked/applied so the guest
        // returns the excess to its pockets.
        let ask = wire::PUT_MAX + 500;
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, ask)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, ask, wire::PUT_MAX)]);
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&(350 + wire::PUT_MAX)));
    }

    /// Shared loot on: a guest's pickup of a placed world item is held out of its inventory
    /// until the host answers, preserving its extra data and skipping player drops.
    #[test]
    fn world_item_pickups_are_held_until_the_host_answers() {
        const WORLD_CAPS: u32 = 0x0010_0050;
        const PLAYER_DROP: u32 = 0x0010_0051;
        const NPC_BASE: u32 = 0x7;
        let mut forms = fnv_sim::forms::FormStore::default();
        forms.bases.insert(FormId(CAPS), base(CAPS, b"MISC", item()));
        forms.sigs.insert(FormId(CAPS), *b"MISC");
        forms.bases.insert(FormId(NPC_BASE), base(NPC_BASE, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })));
        forms.sigs.insert(FormId(NPC_BASE), *b"NPC_");
        let mut refs = fnv_sim::RefTable::default();
        for id in [WORLD_CAPS, PLAYER_DROP] {
            let p = placed(id, b"REFR", CAPS, [50.0, 0.0, 0.0]);
            refs.refs.insert(p.id, p);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        sim.world.get(FormId::PLAYER_REF).unwrap();
        sim.world.get(FormId(WORLD_CAPS)).unwrap().count = 3;
        sim.world.get(FormId(PLAYER_DROP)).unwrap().player_drop = true;
        sim.world.activate(FormId::PLAYER_REF, FormId(WORLD_CAPS)).unwrap();
        sim.world.activate(FormId::PLAYER_REF, FormId(PLAYER_DROP)).unwrap();
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap_or(0), 4);
        let mut r = replication::Repl::default();
        let asked = take_world_picks(&mut r, &mut sim, &[WORLD_CAPS, PLAYER_DROP], 2.0);
        assert_eq!(asked, vec![WORLD_CAPS], "only the placed world item, not the player drop");
        assert!(r.held.contains_key(&WORLD_CAPS));
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap_or(0), 1, "picked world units held out of pockets");
        // Re-running with the same reference already held is a no-op.
        assert!(take_world_picks(&mut r, &mut sim, &[WORLD_CAPS], 2.0).is_empty());
    }
}
