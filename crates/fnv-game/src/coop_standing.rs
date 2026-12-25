//! Co-op: shared faction standing (the host's lobby row "Shared faction standing",
//! nvf-play `lobby_settings`, required co-op feature 7447).
//!
//! **What the host's world already does.** Every other player is a created actor in the
//! host's world that the world's actors attack whenever they would attack the host's player
//! (`Game::hostility`, [design: the players are one side]). The host's reputation and the
//! factions it is an enemy of are the world's view of the whole party. One gap: a faction
//! disguise is the host's alone. The outfit scripts run for the player only (`OnEquip
//! Player`), so the host's Legion armour made the Legion leave an undisguised guest alone,
//! and a guest's own Legion armour fooled nobody.
//!
//! **With the row on** [owner 2026-12-11: "locks guests to be the same faction relations as
//! host - except for disguises. all players are required to wear disguises"]:
//! - **Disguises are each player's own.** A faction's people treat a player through a
//!   disguise only while that player wears it; a player who does not is judged by the
//!   shared standing. So a party passes the Legion only while every player wears Legion
//!   gear, and the one who takes it off is attacked.
//! - **Reputation is the host's.** A guest's talk reads the host's fame and infamy, not the
//!   ones its own save told (`Game::party_set_traits`), and its Pip-Boy shows the host's
//!   reputations ([`SharedStanding::host_reputation`], the host's `Effect::Standing`).
//! - **A guest's own save is untouched.** Nothing here is written into the guest's
//!   `PlayerState`: its solo game keeps the standing it had, so a faction it made peace
//!   with on its own stays at peace there (no soft lock).
//!
//! With the row off, the host's world is as before.
//!
//! **The disguises** [observed: FalloutNV.esm; docs/spec-notes/disguises.md §1-§2]. Each
//! faction's outfit script (`…FactionOutfitWarningScript`, OnEquip Player) makes
//! PlayerFaction and the faction's armour faction friends both ways (SetAlly, flags 1 1) and
//! puts the player in the armour faction's `…Enemy` faction, so the faction's foes take the
//! player for one of them; OnUnequip, once no piece of the faction's gear list is worn, makes
//! them neutral again (SetEnemy, flags 1 1) and takes the player out of the `…Enemy`
//! faction. A player here wears a disguise while it wears any piece of the gear list, as the
//! scripts' own test reads it. The White Glove Society's outfit is the mask with formal wear
//! or the society's armour, and has no `…Enemy` faction. Those six are known by name; the
//! disguises a mod adds are read from its outfit scripts (`crate::coop_disguises`,
//! [`Game::coop_disguises`]). The pulse that lets a
//! sniffer see through a disguise is cast by the host's player only, as before.

use crate::coop_disguises::Disguise;
use crate::game::Game;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// PlayerFaction [observed: FalloutNV.esm FACT 0x0001B2A4].
pub const PLAYER_FACTION: FormId = FormId(0x0001_B2A4);

/// Which of [`Game::coop_disguises`] a player wears: bit `i` for the `i`th.
pub type Worn = u64;

/// Each disguise with its bit in a [`Worn`] (a load order with more than 64: the first).
fn bits<'a>(g: &'a Game<'_>) -> impl Iterator<Item = (Worn, &'a Disguise)> {
    g.coop_disguises().iter().take(Worn::BITS as usize).enumerate().map(|(i, d)| (1 << i, d))
}

/// The session's shared standing (module notes). Not saved: the co-op layer sets it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedStanding {
    /// A co-op host: the lobby row is on.
    pub on: bool,
    /// A co-op host: what each other player's actor wears (ARMO FormIDs), as its player
    /// last told it. The actor's own inventory in this world does not hold it.
    pub worn: BTreeMap<FormId, Vec<FormId>>,
    /// A co-op guest: the host's real reputations (infamy, fame), while its row is on;
    /// `None`: this game's own. Shown, never written into this game's player.
    pub host_reputation: Option<BTreeMap<FormId, [f64; 2]>>,
}

/// The disguises `items` make: what each asks for (`crate::coop_disguises::Gear`).
pub fn worn_of(g: &Game, items: &[FormId]) -> Worn {
    let has = |f: FormId| items.iter().any(|&it| it == f || crate::functions::refs::list_members_contains(g, f, it));
    bits(g).filter(|(_, d)| d.gear.iter().any(|gear| gear.worn(&has))).fold(0, |m, (bit, _)| m | bit)
}

/// The reaction between factions `a` and `b` for a player wearing `worn`: the outfit
/// scripts' reactions between PlayerFaction and each armour faction, else the world's.
pub fn reaction_wearing(g: &Game, worn: Worn, a: FormId, b: FormId) -> i64 {
    if (a == PLAYER_FACTION) != (b == PLAYER_FACTION) {
        let (side, other) = if a == PLAYER_FACTION { (0, b) } else { (1, a) };
        if let Some((bit, d)) = bits(g).find(|(_, d)| d.armor == other) {
            return if worn & bit != 0 { d.on } else { d.off }[side];
        }
    }
    crate::functions::actor::reaction(g, a, b)
}

/// The player's factions (`base`, the host's player's) for a player wearing `worn`: the
/// disguises' `…Enemy` factions as `worn` has them.
pub fn player_factions_wearing(g: &Game, base: Vec<FormId>, worn: Worn) -> Vec<FormId> {
    let mut out: Vec<FormId> = base.into_iter().filter(|f| !bits(g).any(|(_, d)| d.enemy == Some(*f))).collect();
    for f in bits(g).filter(|(bit, _)| worn & bit != 0).filter_map(|(_, d)| d.enemy) {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// How an actor in factions `mine` stands towards the player as a player wearing `worn`
/// stands (`player`: the host's player's factions), as `functions::actor::factions_between`
/// reads it (1 enemy, 2 ally, 3 friend, 0 neutral).
pub fn relation_wearing(g: &Game, mine: &[FormId], player: Vec<FormId>, worn: Worn) -> i64 {
    let theirs = player_factions_wearing(g, player, worn);
    crate::functions::actor::factions_between_by(g, mine, FormId::PLAYER_REF, &theirs, &|x, y| reaction_wearing(g, worn, x, y))
}

impl Game<'_> {
    /// This load order's faction disguises (`crate::coop_disguises::all`), read on first
    /// use and kept.
    pub fn coop_disguises(&self) -> &[Disguise] {
        self.coop_disguises_cache.get_or_init(|| {
            let all = crate::coop_disguises::all(self.data);
            tracing::info!("co-op: {} faction disguises in this load order: {}", all.len(), all.iter().map(|d| self.data.name(d.armor)).collect::<Vec<_>>().join(", "));
            all
        })
    }

    /// The disguises the host's player wears now, as its outfit scripts left the world:
    /// PlayerFaction a friend or ally of the armour faction.
    pub fn host_disguises(&self) -> Worn {
        bits(self).filter(|(_, d)| matches!(crate::functions::actor::reaction(self, PLAYER_FACTION, d.armor), 2 | 3)).fold(0, |m, (bit, _)| m | bit)
    }

    /// For another player's actor `guest` while shared standing is on and it does not wear
    /// the host's disguises: what it wears, for the world's actors to judge it by
    /// ([`reaction_wearing`]). `None`: it is judged as the host's player is.
    pub fn standing_lens(&self, guest: FormId) -> Option<Worn> {
        if !self.coop_standing.on || !self.is_coop_actor(guest) {
            return None;
        }
        let worn = self.coop_standing.worn.get(&guest).map_or(0, |items| worn_of(self, items));
        (worn != self.host_disguises()).then_some(worn)
    }

    /// `Game::crime_enemy` for the player as a player wearing `worn` stands: a faction's
    /// crime flag yields to that player's own disguise, not the host's.
    pub fn crime_enemy_wearing(&self, actor: FormId, worn: Worn) -> bool {
        if self.extra.get(&actor).is_some_and(|e| e.ignore_crime) {
            return false;
        }
        if self.player.crime_enemies.contains(&actor) {
            return true;
        }
        if self.player.enemy_of.is_empty() {
            return false;
        }
        let theirs = player_factions_wearing(self, crate::functions::actor::factions_of(self, FormId::PLAYER_REF), worn);
        crate::functions::actor::player_enemy_of_factions_by(self, &crate::functions::actor::factions_of(self, actor), &theirs, &|x, y| reaction_wearing(self, worn, x, y))
    }

    /// The reputations this game's Pip-Boy shows: the host's while it shares them, else
    /// this player's own.
    pub fn shown_reputation(&self) -> &BTreeMap<FormId, [f64; 2]> {
        self.coop_standing.host_reputation.as_ref().unwrap_or(&self.player.reputation)
    }

    /// A co-op host: its player's real reputations (what a disguise hid added back), for
    /// the guests' `Effect::Standing`.
    pub fn standing_to_share(&self) -> Vec<(FormId, [f64; 2])> {
        let held: std::collections::BTreeSet<FormId> = self.player.reputation.keys().chain(self.player.reputation_hidden.keys()).copied().collect();
        held.into_iter().take(crate::coop_party::REPS_MAX).map(|r| (r, crate::functions::reputation_real(self, r))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop_disguises::FACTION_OUTFITS;
    use crate::data::GameData;
    use crate::game::GameConfig;
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    /// The Legion (its own faction, hating the player's), its armour faction, a Legion
    /// helmet in its gear list, and another player's actor.
    const LEGION: FormId = FormId(0x0000_0900);
    const HELMET: FormId = FormId(0x0000_0850);
    const GUEST: FormId = FormId(0xFF00_0801);
    const ENEMY: i64 = 1;
    const FRIEND: i64 = 3;

    fn empty() -> (GameData, FormStore, RefTable) {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        let (gear, armor, _) = FACTION_OUTFITS[0];
        data.faction_reactions.insert(LEGION, vec![(PLAYER_FACTION, ENEMY)]);
        data.faction_reactions.insert(armor, vec![(armor, FRIEND)]);
        data.form_lists.insert(gear, vec![HELMET]);
        (data, forms, refs)
    }

    /// What the Legion's outfit script does on the host's player (OnEquip Player).
    fn host_puts_on_legion_gear(g: &mut Game) {
        let armor = FACTION_OUTFITS[0].1;
        g.forms.faction_reactions.entry(PLAYER_FACTION).or_default().insert(armor, FRIEND);
        g.forms.faction_reactions.entry(armor).or_default().insert(PLAYER_FACTION, FRIEND);
    }

    fn legionary() -> Vec<FormId> {
        vec![LEGION, FACTION_OUTFITS[0].1]
    }

    #[test]
    fn a_piece_of_a_gear_list_is_its_disguise() {
        let (data, forms, refs) = empty();
        let g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        assert_eq!(worn_of(&g, &[HELMET]), 1);
        assert_eq!(worn_of(&g, &[FormId(0x0000_0851)]), 0, "armour in no gear list");
        assert_eq!(worn_of(&g, &[]), 0);
    }

    #[test]
    fn a_legionary_is_fooled_only_by_the_disguise_the_player_wears() {
        let (data, forms, refs) = empty();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let player = vec![PLAYER_FACTION];
        assert_eq!(relation_wearing(&g, &legionary(), player.clone(), 0), ENEMY, "undisguised: the shared standing");
        assert_eq!(relation_wearing(&g, &legionary(), player.clone(), 1), FRIEND, "in Legion gear: taken for one of theirs");
        // The host's own disguise does not cover a player without one.
        host_puts_on_legion_gear(&mut g);
        assert_eq!(g.host_disguises(), 1);
        assert_eq!(relation_wearing(&g, &legionary(), player.clone(), 0), ENEMY);
        assert_eq!(relation_wearing(&g, &legionary(), player, 1), FRIEND);
    }

    #[test]
    fn a_disguise_marks_its_wearer_for_the_factions_foes() {
        let (data, forms, refs) = empty();
        let g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let (legion, ncr) = (FACTION_OUTFITS[0].2, FACTION_OUTFITS[1].2);
        let base = vec![PLAYER_FACTION, ncr];
        assert_eq!(player_factions_wearing(&g, base.clone(), 0), vec![PLAYER_FACTION], "the host's NCR mark is not the guest's");
        assert_eq!(player_factions_wearing(&g, base, 1), vec![PLAYER_FACTION, legion]);
    }

    #[test]
    fn another_player_is_judged_through_its_own_disguise_only_with_the_row_on() {
        let (data, forms, refs) = empty();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        g.coop_actors.insert(GUEST, "P2".into());
        g.coop_standing.worn.insert(GUEST, vec![HELMET]);
        assert_eq!(g.standing_lens(GUEST), None, "row off: as the host's player, as before");
        g.coop_standing.on = true;
        assert_eq!(g.standing_lens(GUEST), Some(1), "the guest wears Legion gear, the host does not");
        assert_eq!(g.standing_lens(FormId::PLAYER_REF), None, "the host's player is itself");
        host_puts_on_legion_gear(&mut g);
        assert_eq!(g.standing_lens(GUEST), None, "both disguised: the host's view is the guest's");
        g.coop_standing.worn.insert(GUEST, Vec::new());
        assert_eq!(g.standing_lens(GUEST), Some(0), "the guest took it off: the shared standing, not the host's disguise");
    }

    #[test]
    fn a_guest_shows_the_hosts_reputation_without_taking_it() {
        let (data, forms, refs) = empty();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let rep = FormId(0x0000_0920);
        g.player.reputation.insert(rep, [0.0, 10.0]);
        assert_eq!(g.shown_reputation()[&rep], [0.0, 10.0]);
        g.coop_standing.host_reputation = Some(BTreeMap::from([(rep, [80.0, 0.0])]));
        assert_eq!(g.shown_reputation()[&rep], [80.0, 0.0]);
        assert_eq!(g.player.reputation[&rep], [0.0, 10.0], "the guest's own standing, for its own save, is untouched");
    }

    #[test]
    fn the_host_shares_its_real_reputation_not_the_disguised_one() {
        let (data, forms, refs) = empty();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let rep = FormId(0x0000_0920);
        // A disguise moved the host's infamy out of sight.
        g.player.reputation.insert(rep, [0.0, 0.0]);
        g.player.reputation_hidden.insert(rep, [90.0, 5.0]);
        assert_eq!(g.standing_to_share(), vec![(rep, [90.0, 5.0])]);
    }
}
