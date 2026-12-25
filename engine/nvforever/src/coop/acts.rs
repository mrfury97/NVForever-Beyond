//! What an attack or a reload was, for the copies on the other screens (#6398;
//! docs/design/coop-anim-sync.md). The host tells its NPCs' on the optional lane
//! `nvf_coop::acts`, beside the attack count their poses carry; every player tells its own
//! swing's attack group and form, beside its state's count.
//!
//! - The host notes each attack and reload `npc_combat` asked for ([`NpcActs::note`]) a
//!   frame after it was asked for: by then `attack_anims` has started it and says which of
//!   its clips in turn a creature began with (`AttackTimes::begun`) [design].
//! - A guest's copy ([`CopyActs`]) plays what it was told in order, each once, as soon as it
//!   has the weapon for it out. A count its pose brings that nothing was told of (a host
//!   without the lane, a lost packet) plays a plain attack.
//! - Whether an NPC swims or is in the air (#6407) is a state, told when it changes and again
//!   while it lasts ([`StateSent`]); a guest's copy takes it when it is drawn at that moment
//!   ([`CopyMoves`]), as its pose is drawn a little behind.
//! - Whether an actor limps (#6408) is told the same way: the host's NPCs' by the host, a
//!   player's by its own game. A hit reaction is told once, by the host, for its NPCs and for
//!   the players' stand-ins ([`reactions_out`], [`reactions_in`]).

use super::*;
use crate::attack_anims::{Power, SwingPick};
use fnv_combat::melee::NextAttack;
use nvf_coop::acts::{Act, Attack, Swing, What, Who};

/// The attacks and reloads one of the host's NPCs began, counted (wrapping).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NpcActs {
    pub attacks: u16,
    reloads: u16,
    /// Whether it swims and whether it is in the air, and how often that changed.
    moves: (bool, bool),
    moved: u16,
    /// Whether it limps, and how often that changed.
    limps: bool,
    limped: u16,
    /// Its hit reactions.
    reacted: u16,
}

impl NpcActs {
    /// Count what `a` begins, and say it as the guests are told. `turn`: which of its clips
    /// in turn a creature's attack began with. A block's reactions are neither attack nor
    /// reload (the pose counts them, `net::npc_block`).
    pub fn note(&mut self, a: &PlayAttack, turn: Option<u8>) -> Option<Act> {
        let (count, what) = match a.kind {
            Move::Attack => (&mut self.attacks, What::Attack(attack_of(a, turn))),
            Move::Reload | Move::ReloadRound => (&mut self.reloads, What::Reload { round: a.kind == Move::ReloadRound }),
            Move::BlockHit | Move::Recoil => return None,
        };
        *count = count.wrapping_add(1);
        Some(Act { who: Who::Npc(a.actor), count: *count, what })
    }

    /// Whether it swims or is in the air now. A swimmer is not in the air.
    pub fn moves(&mut self, swimming: bool, in_air: bool) {
        let now = (swimming, in_air && !swimming);
        if self.moves != now {
            (self.moves, self.moved) = (now, self.moved.wrapping_add(1));
        }
    }

    /// Whether it limps on a crippled leg now.
    pub fn limps(&mut self, on: bool) {
        if self.limps != on {
            (self.limps, self.limped) = (on, self.limped.wrapping_add(1));
        }
    }

    /// [`Self::moves`] and [`Self::limps`] as the guests are told them; nothing for one that
    /// only ever walked.
    pub fn states(&self, actor: u32) -> impl Iterator<Item = Act> {
        let (swimming, in_air) = self.moves;
        let act = |count, what| Act { who: Who::Npc(actor), count, what };
        let moves = (self.moved != 0 || swimming || in_air).then(|| act(self.moved, What::Moves { swimming, in_air }));
        let limps = (self.limped != 0 || self.limps).then(|| act(self.limped, What::Limps { on: self.limps }));
        moves.into_iter().chain(limps)
    }
}

/// An attack as `npc_combat` asked for it, as the guests are told it. A blank `a:` key's
/// roll between right and left is taken here, so every game plays the one.
fn attack_of(a: &PlayAttack, turn: Option<u8>) -> Attack {
    let turn = turn.unwrap_or(0);
    if !a.melee {
        return Attack { kind: attack::SHOT, turn, ..Attack::default() };
    }
    if let Some(p) = a.power {
        let kind = match p {
            Power::Normal => attack::POWER,
            Power::Forward => attack::POWER_FORWARD,
            Power::Back => attack::POWER_BACK,
            Power::Left => attack::POWER_LEFT,
            Power::Right => attack::POWER_RIGHT,
        };
        return Attack { kind, turn, ..Attack::default() };
    }
    let pick = a.swing.unwrap_or_default();
    let group = match pick.next {
        Some(NextAttack::Right) => Swing::RIGHT,
        Some(NextAttack::Left) => Swing::LEFT,
        // `NextAttack::stem`'s roll.
        Some(NextAttack::Any) => {
            if pick.rolls[1] < 0.5 {
                Swing::RIGHT
            } else {
                Swing::LEFT
            }
        }
        Some(NextAttack::Numbered(n)) if (Swing::FIRST..=Swing::LAST).contains(&n) => n,
        // A number no attack group has falls back on AttackRight's clips
        // (`fnv_actor::player_clips::attack_clips`).
        Some(NextAttack::Numbered(_)) => Swing::RIGHT,
        None => Swing::OWN,
    };
    // `fnv_combat::melee::swing_stem`'s roll.
    Attack { kind: attack::SWING, swing: Swing { group, form_b: pick.rolls[0] >= 0.5 }, turn }
}

/// The attack a copy of another game's actor plays for `told`; `None`: only that there was
/// one, so a plain one at its own turn. `turn`: whether its clips start at the turn told (the
/// host's NPC).
pub(super) fn copied_attack(actor: u32, weapon: Option<FormId>, melee: bool, sights: bool, told: Option<Attack>, turn: bool) -> PlayAttack {
    let turn = told.filter(|_| turn).map(|k| k.turn);
    let told = told.unwrap_or_default();
    let power = match told.kind {
        attack::POWER => Some(Power::Normal),
        attack::POWER_FORWARD => Some(Power::Forward),
        attack::POWER_BACK => Some(Power::Back),
        attack::POWER_LEFT => Some(Power::Left),
        attack::POWER_RIGHT => Some(Power::Right),
        _ => None,
    }
    .filter(|_| melee);
    // A power attack takes the turn too: a creature without the clip plays one of the others.
    let swing = (melee && (power.is_none() || turn.is_some())).then_some(SwingPick {
        next: match told.swing.group {
            Swing::RIGHT => Some(NextAttack::Right),
            Swing::LEFT => Some(NextAttack::Left),
            Swing::OWN => None,
            n => Some(NextAttack::Numbered(n)),
        },
        // The form's roll on the side the other game's fell.
        rolls: [if told.swing.form_b { 0.75 } else { 0.25 }, 0.0],
        turn,
    });
    PlayAttack { actor, weapon, melee, sights: sights && !melee, kind: Move::Attack, power, swing }
}

/// The reload a copy of the host's NPC plays.
pub(super) fn copied_reload(actor: u32, weapon: Option<FormId>, round: bool) -> PlayAttack {
    PlayAttack { actor, weapon, melee: false, sights: false, kind: if round { Move::ReloadRound } else { Move::Reload }, power: None, swing: None }
}

/// Which swing a player's is, from its clip's stem (`attackleft_b`, `attack7_a`): the
/// others' copies of the player play that one. A stem that names neither AttackRight,
/// AttackLeft nor a numbered group is the weapon's own.
pub(super) fn swing_of(stem: &str) -> Swing {
    let stem = stem.to_ascii_lowercase();
    let (group, form_b) = match stem.strip_suffix("_b") {
        Some(g) => (g, true),
        None => (stem.strip_suffix("_a").unwrap_or(&stem), false),
    };
    let group = match group.strip_prefix("attack") {
        Some("right") => Swing::RIGHT,
        Some("left") => Swing::LEFT,
        Some(n) => n.parse().ok().filter(|n| (Swing::FIRST..=Swing::LAST).contains(n)).unwrap_or(Swing::OWN),
        None => Swing::OWN,
    };
    Swing { group, form_b }
}

/// What a copy of one of the host's NPCs does now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Did {
    /// An attack; `None`: counted and not told, a plain one.
    Attack(Option<Attack>),
    /// A reload; whether it is one more round.
    Reload(bool),
}

/// One thing to play: an attack's count as the pose carries it (0 for a reload), when it was
/// heard (seconds of `Time`), and what.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    count: u8,
    since: f32,
    did: Did,
}

/// What a guest heard that one of the host's NPCs did, and what its copy has still to play.
#[derive(Debug, Default)]
pub(super) struct CopyActs {
    /// The newest pose's attack count (None until the first pose: the attacks before it are
    /// not played).
    seen: Option<u8>,
    /// The attacks told whose count no pose came to yet: a pose that does counts them.
    ahead: Vec<u8>,
    /// The host tells this one's acts, so one only counted may still be told.
    lane: bool,
    waiting: VecDeque<Waiting>,
}

/// Whether count `a` is past `b` on the wrapping count.
fn past(a: u8, b: u8) -> bool {
    (1..128).contains(&a.wrapping_sub(b))
}

impl CopyActs {
    /// Told by the host.
    pub fn told(&mut self, a: &Act, now: f32) {
        self.lane = true;
        match a.what {
            What::Attack(k) => {
                let count = a.count as u8;
                if self.seen.is_some_and(|seen| !past(count, seen)) {
                    // Its pose came first: the plain attack waiting for it is this one.
                    if let Some(w) = self.waiting.iter_mut().find(|w| w.count == count && w.did == Did::Attack(None)) {
                        w.did = Did::Attack(Some(k));
                    }
                    return;
                }
                self.ahead.push(count);
                self.waiting.push_back(Waiting { count, since: now, did: Did::Attack(Some(k)) });
            }
            What::Reload { round } => self.waiting.push_back(Waiting { count: 0, since: now, did: Did::Reload(round) }),
            // States ([`CopyMoves`], [`remote_limps`]), and what is not its combat's to play.
            What::Moves { .. } | What::Limps { .. } | What::Reacts { .. } => {}
        }
    }

    /// A pose came with this attack count: one or more attacks, and a plain one is played for
    /// them if none was told.
    pub fn counted(&mut self, count: u8, now: f32) {
        let seen = self.seen.replace(count);
        let told = self.ahead.len();
        self.ahead.retain(|&a| past(a, count));
        if told != self.ahead.len() || seen.is_none_or(|seen| seen == count) {
            return;
        }
        // Before the later ones told ahead of it.
        let at = self.waiting.iter().position(|w| matches!(w.did, Did::Attack(_)) && past(w.count, count)).unwrap_or(self.waiting.len());
        self.waiting.insert(at, Waiting { count, since: now, did: Did::Attack(None) });
    }

    /// What its copy begins now, in the order the host's NPC did it. `drawn`, `melee`: its
    /// weapon is out, and is a melee one, by its newest state. What was told ahead of the
    /// state it needs waits for that, and is not played with another kind of weapon.
    pub fn next(&mut self, now: f32, drawn: bool, melee: bool) -> Option<Did> {
        self.waiting.retain(|w| now - w.since < WAIT);
        if !drawn {
            // Without the lane nothing says it is on its way out: not played, as before it.
            if !self.lane {
                self.waiting.clear();
            }
            return None;
        }
        let shot = |w: &Waiting| matches!(w.did, Did::Attack(k) if k.map_or(!melee, |k| k.kind == attack::SHOT));
        let fits = |w: &Waiting| match w.did {
            Did::Reload(_) => !melee,
            Did::Attack(k) => k.is_none_or(|k| (k.kind == attack::SHOT) != melee),
        };
        // Shots faster than this game's frames are one, and what the weapon before did is
        // over once the next one is used.
        while let (Some(a), Some(b)) = (self.waiting.front(), self.waiting.get(1)) {
            if !(shot(a) && shot(b) || !fits(a) && fits(b)) {
                break;
            }
            self.waiting.pop_front();
        }
        self.waiting.front().is_some_and(fits).then(|| self.waiting.pop_front()).flatten().map(|w| w.did)
    }
}

/// How long something told waits for its weapon to be out, or a hit reaction for its body,
/// seconds [design: an attack shown later than this answers nothing on the screen].
pub(super) const WAIT: f32 = 1.0;

/// What was told of a state of an actor ([`What::Moves`], [`What::Limps`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct StateSent {
    count: u16,
    /// When it was told last, and when it was first told this (seconds of `Time`).
    at: f32,
    since: f32,
}

impl StateSent {
    /// Whether `a` is told now: when it changed, and every [`STATE_AGAIN`] while it lasts
    /// (swimming, in the air, limping) and for [`STATE_SETTLE`] after it ended. `sent`: what
    /// was told before.
    pub fn due(sent: &mut Option<Self>, a: &Act, now: f32) -> bool {
        let walks = matches!(a.what, What::Moves { swimming: false, in_air: false } | What::Limps { on: false });
        let since = match sent {
            // It takes one it was told nothing of for a walker.
            None if walks => return false,
            Some(s) if s.count == a.count => {
                if now - s.at < STATE_AGAIN || (walks && now - s.since > STATE_SETTLE) {
                    return false;
                }
                s.since
            }
            _ => now,
        };
        *sent = Some(Self { count: a.count, at: now, since });
        true
    }
}

/// How often a state is told again, and for how long after its actor is back on its feet
/// (seconds) [design: a guest that lost all copies of a packet is put right within about a
/// second].
const STATE_AGAIN: f32 = 1.0;
const STATE_SETTLE: f32 = 3.0;
/// How long a copy keeps on with what it was told and is told no more (seconds) [design:
/// three of those lost in a row].
const STATE_LOST: f32 = 4.0;

/// Whether this player limps, and what the others were told of it.
#[derive(Default)]
pub(super) struct OwnLimp {
    on: bool,
    count: u16,
    sent: Option<StateSent>,
}

impl OwnLimp {
    /// What the others are told now, if anything. `limbs`: this player's; it limps as its own
    /// body does (`limping.rs`: a crippled leg, not under Ignore Crippled Limbs).
    pub fn due(&mut self, limbs: Option<&nvf_play::combat::PlayerLimbs>, now: f32) -> Option<(u16, What)> {
        let on = limbs.is_some_and(|l| !l.ignore_crippled && crate::limping::LEGS.iter().any(|&c| l.crippled(c)));
        if self.on != on {
            (self.on, self.count) = (on, self.count.wrapping_add(1));
        }
        let what = What::Limps { on };
        StateSent::due(&mut self.sent, &Act { who: Who::Player(0), count: self.count, what }, now).then_some((self.count, what))
    }
}

/// The host's: each hit reaction begun here goes to the guests, its NPCs' and those of the
/// stand-ins of the players, which every player but its own sees.
pub(super) fn reactions_out(mut coop: ResMut<Coop>, mut began: MessageReader<crate::deaths::HitReacted>) {
    if !coop.is_host() || coop.peers.is_empty() {
        began.clear();
        return;
    }
    for h in began.read() {
        let coop = &mut *coop;
        let player = coop.peers.iter().find(|(_, p)| p.actor.is_some_and(|a| a.0 == h.form_id)).map(|(&id, _)| id);
        // Another place a hit reaction has (-1: none told) is the torso's, as the clip is.
        let location = u8::try_from(h.location).ok().filter(|l| *l <= nvf_coop::acts::LOCATION_LAST).unwrap_or(0);
        let n = coop.npc_attacks.entry(h.form_id).or_default();
        n.reacted = n.reacted.wrapping_add(1);
        let who = player.map_or(Who::Npc(h.form_id), Who::Player);
        coop.repl.npc_acts.push(Act { who, count: n.reacted, what: What::Reacts { location } });
    }
}

/// A guest's: the hit reactions the host told, played on the copies here. One whose body is
/// not here yet (still loading) waits for it, [`WAIT`] at most.
pub(super) fn reactions_in(time: Res<Time>, mut coop: ResMut<Coop>, bodies: Query<&nvf_play::RefVisual, With<crate::locomotion::Locomotion>>, mut out: MessageWriter<nvf_play::combat::ForcedHitReaction>) {
    if coop.reactions.is_empty() {
        return;
    }
    let here: HashSet<u32> = bodies.iter().map(|b| b.0).collect();
    for (form_id, location) in reactions_due(&mut coop, time.elapsed_secs(), |r| here.contains(&r)) {
        out.write(nvf_play::combat::ForcedHitReaction { form_id, location: i32::from(location), by: "the host's hit" });
    }
}

/// The reactions to play now, by reference and hit location; what waits for its body stays.
fn reactions_due(coop: &mut Coop, now: f32, here: impl Fn(u32) -> bool) -> Vec<(u32, u8)> {
    let Coop { reactions, peers, .. } = coop;
    let mut due = Vec::new();
    reactions.retain(|&(who, location, heard)| {
        let was = due.len();
        match who {
            Who::Npc(r) => due.extend(here(r).then_some((r, location))),
            Who::Player(id) => due.extend(peers.get(&id).into_iter().flat_map(|p| p.references(id)).filter(|&r| here(r)).map(|r| (r, location))),
        }
        due.len() == was && now - heard < WAIT
    });
    due
}

/// Who limps here by another game's word (`limping.rs`): on a guest the host's NPCs it told
/// of, and the other players' bodies.
pub(super) fn remote_limps(time: Res<Time>, coop: Res<Coop>, limps: Option<ResMut<crate::limping::RemoteLimps>>) {
    let Some(mut limps) = limps else { return };
    // One told no more does not limp on ([`STATE_LOST`]).
    let t = time.elapsed_secs();
    let on = |(on, at): (bool, f32)| on && t - at <= STATE_LOST;
    let npcs = coop.npc_limps.iter().filter(|(r, _)| coop.npcs.contains_key(r)).map(|(&r, &told)| (r, on(told)));
    let players = coop.peers.iter().filter_map(|(&id, p)| Some((id, p, on(p.limps?)))).flat_map(|(id, p, on)| p.references(id).map(move |r| (r, on)));
    let now: HashMap<u32, bool> = npcs.chain(players).collect();
    if limps.0 != now {
        limps.0 = now;
    }
}

/// How one of the host's NPCs moves, on a guest.
#[derive(Debug, Default)]
pub(super) struct CopyMoves {
    /// Whether it swims and whether it is in the air at the moment it is drawn at.
    pub swimming: bool,
    pub in_air: bool,
    /// What was told after that moment, and when it was heard.
    ahead: VecDeque<(f32, bool, bool)>,
    /// When it was last told.
    heard: f32,
}

impl CopyMoves {
    pub fn told(&mut self, now: f32, swimming: bool, in_air: bool) {
        self.heard = now;
        let last = self.ahead.back().map_or((self.swimming, self.in_air), |&(_, s, a)| (s, a));
        if last != (swimming, in_air) {
            self.ahead.push_back((now, swimming, in_air));
        }
    }

    /// Its copy is drawn as it was at `at`.
    pub fn drawn_at(&mut self, at: f32) {
        while let Some(&(_, swimming, in_air)) = self.ahead.front().filter(|(heard, ..)| *heard <= at) {
            (self.swimming, self.in_air) = (swimming, in_air);
            self.ahead.pop_front();
        }
    }

    /// Not told for longer than it is told again: its host started again, or the news that it
    /// ended was lost. It walks.
    pub fn lost(&self, now: f32) -> bool {
        now - self.heard > STATE_LOST
    }

    /// It walks and nothing else was told: the same as nothing kept.
    pub fn walks(&self) -> bool {
        !self.swimming && !self.in_air && self.ahead.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(melee: bool, kind: Move, power: Option<Power>, swing: Option<SwingPick>) -> PlayAttack {
        PlayAttack { actor: 7, weapon: None, melee, sights: false, kind, power, swing }
    }

    fn told(a: Option<Act>) -> Attack {
        let Some(Act { who: Who::Npc(7), what: What::Attack(k), .. }) = a else { panic!("{a:?}") };
        assert!(k.valid(), "{k:?}");
        k
    }

    /// Each power attack goes to the guests as itself; a plain swing was played for it before.
    #[test]
    fn a_power_attack_keeps_its_direction() {
        let mut n = NpcActs::default();
        for (i, p) in Power::ALL.into_iter().enumerate() {
            let k = told(n.note(&asked(true, Move::Attack, Some(p), None), None));
            assert_eq!(n.attacks as usize, i + 1);
            let copy = copied_attack(7, None, true, false, Some(k), true);
            // The turn is for a creature without the clip.
            assert_eq!((copy.power, copy.swing.and_then(|s| s.turn)), (Some(p), Some(0)));
            assert_eq!(copied_attack(7, None, true, false, Some(k), false).swing, None);
        }
    }

    /// A combo's swing goes over with its attack group, its form and the turn its clip took;
    /// the clips' own names come out the same on both sides.
    #[test]
    fn a_swing_of_a_combo_is_the_same_clip_on_the_copy() {
        use fnv_combat::melee::swing_stem;
        let stem = |p: SwingPick| swing_stem(&p.next.map_or("own".into(), |n| n.stem(p.rolls[1])), p.rolls[0]);
        for next in [None, Some(NextAttack::Right), Some(NextAttack::Left), Some(NextAttack::Any), Some(NextAttack::Numbered(3)), Some(NextAttack::Numbered(9))] {
            for rolls in [[0.1, 0.1], [0.9, 0.1], [0.1, 0.9], [0.5, 0.5]] {
                let pick = SwingPick { next, rolls, turn: None };
                let k = told(NpcActs::default().note(&asked(true, Move::Attack, None, Some(pick)), Some(2)));
                let copy = copied_attack(7, None, true, false, Some(k), true);
                let p = copy.swing.expect("a swing");
                assert_eq!((stem(p), p.turn, copy.power), (stem(pick), Some(2), None), "{pick:?}");
                // A player's own clips do not go in turn.
                assert_eq!(copied_attack(7, None, true, false, Some(k), false).swing.unwrap().turn, None);
            }
        }
        // Only counted: plain, at the copy's own turn.
        assert_eq!(copied_attack(7, None, true, false, None, true).swing, Some(SwingPick { rolls: [0.25, 0.0], ..SwingPick::default() }));
        // A number no group has falls back on AttackRight, whatever the weapon's own is.
        for n in [0, 1, 2, 10, u8::MAX] {
            let pick = SwingPick { next: Some(NextAttack::Numbered(n)), ..SwingPick::default() };
            assert_eq!(told(NpcActs::default().note(&asked(true, Move::Attack, None, Some(pick)), None)).swing.group, Swing::RIGHT);
        }
    }

    #[test]
    fn a_shot_is_a_shot_whatever_else_it_was_asked_with() {
        let k = told(NpcActs::default().note(&asked(false, Move::Attack, Some(Power::Left), Some(SwingPick::default())), None));
        assert_eq!(k, Attack::default());
        let copy = copied_attack(7, Some(FormId(0x0E37)), false, true, Some(k), true);
        assert_eq!((copy.power, copy.swing, copy.sights), (None, None, true));
    }

    /// Reloads are counted apart from the attacks, and a block's reactions are neither.
    #[test]
    fn a_reload_is_told_and_no_attack() {
        let mut n = NpcActs::default();
        n.note(&asked(true, Move::Attack, None, None), None);
        assert_eq!(n.note(&asked(false, Move::Reload, None, None), None), Some(Act { who: Who::Npc(7), count: 1, what: What::Reload { round: false } }));
        assert_eq!(n.note(&asked(false, Move::ReloadRound, None, None), None), Some(Act { who: Who::Npc(7), count: 2, what: What::Reload { round: true } }));
        assert_eq!((n.note(&asked(true, Move::BlockHit, None, None), None), n.note(&asked(true, Move::Recoil, None, None), None)), (None, None));
        assert_eq!(n, NpcActs { attacks: 1, reloads: 2, ..NpcActs::default() });
        assert_eq!((copied_reload(7, None, false).kind, copied_reload(7, None, true).kind), (Move::Reload, Move::ReloadRound));
    }

    #[test]
    fn a_players_swing_is_read_from_its_clip() {
        assert_eq!(swing_of("AttackLeft_b"), Swing { group: Swing::LEFT, form_b: true });
        assert_eq!(swing_of("attackright_a"), Swing { group: Swing::RIGHT, form_b: false });
        assert_eq!(swing_of("attack7"), Swing { group: 7, form_b: false });
        for own in ["attackthrow", "attack12_a", "attack2", "", "attack"] {
            assert_eq!(swing_of(own), Swing::default(), "{own}");
        }
    }

    fn act(count: u16, kind: u8) -> Act {
        Act { who: Who::Npc(7), count, what: What::Attack(Attack { kind, ..Attack::default() }) }
    }

    fn reload(round: bool) -> Act {
        Act { who: Who::Npc(7), count: 1, what: What::Reload { round } }
    }

    /// All that is played now, a frame each, with a melee weapon out or a gun.
    fn plays(c: &mut CopyActs, now: f32, melee: bool) -> Vec<Did> {
        std::iter::from_fn(|| c.next(now, true, melee)).collect()
    }

    const POWER: Did = Did::Attack(Some(Attack { kind: attack::POWER, swing: Swing { group: 0, form_b: false }, turn: 0 }));
    const SHOT: Did = Did::Attack(Some(Attack { kind: attack::SHOT, swing: Swing { group: 0, form_b: false }, turn: 0 }));
    const PLAIN: Did = Did::Attack(None);

    /// Told before, with or after the pose that counts it, an attack plays once.
    #[test]
    fn an_attack_told_plays_once_whichever_comes_first() {
        let mut c = CopyActs::default();
        // What went before its first pose is not played.
        c.counted(255, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
        // Told first (the count wraps), then counted.
        c.told(&act(256, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(255, 0.0);
        c.counted(0, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
        // With its pose, either way round.
        c.told(&act(257, attack::POWER), 0.0);
        c.counted(1, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(2, 0.0);
        c.told(&act(258, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        // Counted, told late: it was played plain already.
        c.counted(3, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN]);
        c.told(&act(259, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
    }

    /// The host is told ahead of its poses for as long as those are lost: nothing plays again
    /// when they come, and one after them that nothing was told of still plays.
    #[test]
    fn poses_far_behind_what_was_told_play_nothing_again() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        for n in 1..=40 {
            c.told(&act(n, attack::POWER), 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        }
        for n in [0, 17, 39, 40] {
            c.counted(n, 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [], "at {n}");
        }
        c.counted(41, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN]);
    }

    /// A host without the lane: every new count is a plain attack, as before, whichever way
    /// it went; one while its weapon is away is not played later.
    #[test]
    fn counts_alone_play_plain_attacks() {
        let mut c = CopyActs::default();
        c.counted(200, 0.0);
        for n in [201, 203, 0, 5, 0] {
            c.counted(n, 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [PLAIN], "at {n}");
        }
        c.counted(1, 0.0);
        assert_eq!((c.next(0.0, false, true), c.next(0.0, true, true)), (None, None));
    }

    /// What was told ahead of the state it needs waits for it, and not for long.
    #[test]
    fn what_is_told_waits_for_its_weapon() {
        let mut c = CopyActs::default();
        c.counted(2, 0.0);
        c.told(&act(3, attack::POWER), 0.0);
        c.counted(3, 0.0);
        assert_eq!(c.next(0.1, false, true), None, "its weapon is not out");
        assert_eq!(plays(&mut c, 0.2, true), [POWER]);
        // A power attack told while the last state has a gun in its hand.
        c.told(&act(4, attack::POWER), 1.0);
        assert_eq!(c.next(1.1, true, false), None);
        assert_eq!(plays(&mut c, 1.1, true), [POWER]);
        c.told(&act(5, attack::POWER), 2.0);
        assert_eq!((c.next(2.9, true, false), c.next(3.0, true, true)), (None, None), "no such weapon came: never with another");
        // A reload before the gun is out, and one too old.
        c.told(&reload(false), 3.0);
        assert_eq!(c.next(3.1, false, false), None);
        assert_eq!(plays(&mut c, 3.2, false), [Did::Reload(false)]);
        c.told(&reload(false), 4.0);
        assert_eq!(plays(&mut c, 4.0 + WAIT, false), []);
    }

    /// Its pose came first, with its weapon still away: what it was may be on its way.
    #[test]
    fn an_attack_counted_while_undrawn_waits_to_be_told() {
        let mut c = CopyActs::default();
        c.counted(1, 0.0);
        c.told(&act(2, attack::POWER), 0.0);
        c.counted(2, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(3, 0.1);
        assert_eq!(c.next(0.1, false, true), None);
        c.told(&act(3, attack::POWER), 0.2);
        assert_eq!(plays(&mut c, 0.3, true), [POWER]);
    }

    /// One told of was lost: it still plays, plain, before the one after it.
    #[test]
    fn an_attack_lost_is_not_covered_by_the_next() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        c.told(&act(2, attack::POWER), 0.0);
        c.counted(1, 0.0);
        c.counted(2, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN, POWER]);
    }

    /// What the weapon before did does not hold up the one there is now.
    #[test]
    fn a_reload_of_the_gun_put_away_is_dropped() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        c.told(&reload(false), 0.0);
        c.told(&act(1, attack::POWER), 0.05);
        assert_eq!(plays(&mut c, 0.1, true), [POWER]);
    }

    /// Heard in one frame, they play in the host's order, a frame each; a burst faster than
    /// the frames is one shot.
    #[test]
    fn what_was_told_plays_in_order() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        for n in 1..=5 {
            c.told(&act(n, attack::SHOT), 0.0);
        }
        c.told(&reload(false), 0.0);
        c.told(&reload(true), 0.0);
        c.told(&act(6, attack::SHOT), 0.0);
        assert_eq!(plays(&mut c, 0.0, false), [SHOT, Did::Reload(false), Did::Reload(true), SHOT]);
    }

    /// The host's stream started again: counted from its first new pose, whatever the counts
    /// were before; what was told since is kept.
    #[test]
    fn a_host_started_again_is_counted_from_its_first_pose() {
        let mut c = CopyActs::default();
        c.told(&act(1, attack::POWER), 0.0);
        c.counted(1, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.told(&act(2, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
    }

    /// #6407: swimming and in the air are told when they change, a swimmer is not in the
    /// air, and an NPC that only walks is told nothing of.
    #[test]
    fn how_an_npc_moves_is_told_when_it_changes() {
        let mut n = NpcActs::default();
        n.moves(false, false);
        assert_eq!(n.states(7).count(), 0);
        let mut say = |swimming, in_air| {
            n.moves(swimming, in_air);
            n.states(7).next().map(|a| (a.count, a.what))
        };
        assert_eq!(say(true, true), Some((1, What::Moves { swimming: true, in_air: false })));
        assert_eq!(say(true, false), Some((1, What::Moves { swimming: true, in_air: false })));
        assert_eq!(say(false, true), Some((2, What::Moves { swimming: false, in_air: true })));
        assert_eq!(say(false, false), Some((3, What::Moves { swimming: false, in_air: false })));
    }

    #[test]
    fn how_an_npc_moves_is_told_again_while_it_lasts() {
        let act = |count, swimming| Act { who: Who::Npc(7), count, what: What::Moves { swimming, in_air: false } };
        let mut sent = None;
        assert!(!StateSent::due(&mut sent, &act(4, false), 0.0), "a walker is what the guest takes it for");
        assert!(StateSent::due(&mut sent, &act(5, true), 0.0));
        assert!(!StateSent::due(&mut sent, &act(5, true), 0.5));
        for t in 1..20 {
            assert!(StateSent::due(&mut sent, &act(5, true), t as f32), "still swimming at {t}");
        }
        assert!(StateSent::due(&mut sent, &act(6, false), 19.1), "out of the water, at once");
        assert!(StateSent::due(&mut sent, &act(6, false), 20.2));
        assert!(!StateSent::due(&mut sent, &act(6, false), 30.0), "told often enough");
    }

    /// A copy is drawn a little behind: it leaves the ground when its pose does.
    #[test]
    fn a_copy_moves_as_it_did_when_it_is_drawn() {
        let mut c = CopyMoves::default();
        c.told(1.0, false, true);
        c.told(1.2, false, true);
        c.told(1.5, false, false);
        for (at, in_air) in [(0.9, false), (1.0, true), (1.4, true), (1.5, false)] {
            c.drawn_at(at);
            assert_eq!((c.in_air, c.swimming), (in_air, false), "at {at}");
        }
        assert!(c.walks());
        // Two changes between two frames: the newest.
        c.told(2.0, false, true);
        c.told(2.1, true, false);
        assert!(!c.walks());
        c.drawn_at(3.0);
        assert!(c.swimming && !c.in_air);
    }

    /// Its host started again, or the news that it ended was lost: it does not swim on.
    #[test]
    fn a_copy_told_no_more_walks_again() {
        let mut m = CopyMoves::default();
        m.told(1.0, true, false);
        m.drawn_at(1.0);
        m.told(1.0 + STATE_AGAIN, true, false);
        assert!(m.swimming && !m.lost(1.0 + STATE_LOST) && !m.lost(2.0 + STATE_LOST));
        assert!(m.lost(2.1 + STATE_LOST));
    }

    /// #6408: a limp is told when it begins and ends, beside how the NPC moves.
    #[test]
    fn a_limp_is_told_when_it_begins_and_ends() {
        let mut n = NpcActs::default();
        n.limps(false);
        assert_eq!(n.states(7).count(), 0);
        n.limps(true);
        n.limps(true);
        n.moves(true, false);
        let told: Vec<_> = n.states(7).map(|a| (a.count, a.what)).collect();
        assert_eq!(told, [(1, What::Moves { swimming: true, in_air: false }), (1, What::Limps { on: true })]);
        n.limps(false);
        assert_eq!(n.states(7).last().map(|a| (a.count, a.what)), Some((2, What::Limps { on: false })));
        let mut sent = None;
        let act = |on: bool| Act { who: Who::Npc(7), count: u16::from(!on) + 1, what: What::Limps { on } };
        assert!(StateSent::due(&mut sent, &act(true), 0.0) && StateSent::due(&mut sent, &act(true), 1.0) && StateSent::due(&mut sent, &act(false), 1.1));
        assert!(!StateSent::due(&mut sent, &act(false), 9.0));
    }

    #[test]
    fn a_player_tells_its_limp_unless_it_ignores_it() {
        let mut limbs = nvf_play::combat::PlayerLimbs::default();
        let mut own = OwnLimp::default();
        assert_eq!(own.due(Some(&limbs), 0.0), None);
        // The left leg: Left Mobility Condition, 29.
        limbs.condition[4] = 0.0;
        assert_eq!(own.due(Some(&limbs), 0.1), Some((1, What::Limps { on: true })));
        assert_eq!(own.due(Some(&limbs), 0.2), None);
        limbs.ignore_crippled = true;
        assert_eq!(own.due(Some(&limbs), 0.3), Some((2, What::Limps { on: false })));
        // An arm does not limp.
        assert_eq!(OwnLimp::default().due(Some(&nvf_play::combat::PlayerLimbs { condition: [100.0, 100.0, 0.0, 0.0, 100.0, 100.0, 100.0], ..Default::default() }), 0.0), None);
    }

    /// The host tells the reactions of its NPCs and of the players' stand-ins, these by the
    /// player; a guest's game tells none.
    #[test]
    fn the_hosts_hit_reactions_go_out_a_stand_ins_by_its_player() {
        use crate::deaths::HitReacted;
        let mut app = App::new();
        app.add_message::<HitReacted>().add_systems(Update, reactions_out);
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer { actor: Some(FormId(0x00AB_0001)), ..Default::default() });
        app.insert_resource(coop);
        for (form_id, location) in [(0x0010_4C16, 3), (0x00AB_0001, 0), (0x0010_4C16, -1)] {
            app.world_mut().write_message(HitReacted { form_id, location });
        }
        app.update();
        let told: Vec<_> = app.world().resource::<Coop>().repl.npc_acts.iter().map(|a| (a.who, a.count, a.what)).collect();
        let at = |location| What::Reacts { location };
        assert_eq!(told, [(Who::Npc(0x0010_4C16), 1, at(3)), (Who::Player(2), 1, at(0)), (Who::Npc(0x0010_4C16), 2, at(0))]);
    }

    #[test]
    fn a_guest_plays_the_reactions_it_was_told_once_the_body_is_here() {
        let mut coop = Coop::new("Guest".into());
        coop.peers.insert(3, Peer::default());
        coop.reactions = vec![(Who::Npc(7), 5, 0.0), (Who::Npc(8), 1, 0.0), (Who::Player(3), 2, 0.0), (Who::Player(4), 2, 0.0)];
        assert_eq!(reactions_due(&mut coop, 0.0, |r| r != 8), [(7, 5), (PUPPET_REF + 3, 2)], "8's body is not here, nor is player 4");
        assert!(reactions_due(&mut coop, 0.5, |_| false).is_empty());
        assert_eq!(reactions_due(&mut coop, 0.6, |_| true), [(8, 1)], "it came in time, and what played does not play again");
        coop.reactions = vec![(Who::Npc(8), 1, 0.0)];
        assert!(reactions_due(&mut coop, WAIT, |_| false).is_empty());
        assert!(coop.reactions.is_empty(), "let go: a stagger this late answers nothing");
    }

    /// A limp told before its NPC's first pose is kept, so one that came near or a guest that
    /// joined late has it as soon as the NPC is here.
    #[test]
    fn a_limp_told_before_its_npc_is_here_is_kept() {
        use crate::limping::RemoteLimps;
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<RemoteLimps>().add_systems(Update, remote_limps);
        let mut coop = Coop::new("Guest".into());
        coop.npc_limps = [(9, (true, 0.0))].into();
        app.insert_resource(coop);
        app.update();
        assert!(app.world().resource::<RemoteLimps>().0.is_empty());
        app.world_mut().resource_mut::<Coop>().npcs.insert(9, NpcTrack::default());
        app.update();
        assert_eq!(app.world().resource::<RemoteLimps>().0, HashMap::from([(9, true)]));
    }

    /// A guest that joins while an NPC limps is told at once: what the others were told is
    /// kept for each of them.
    #[test]
    fn a_guest_that_joins_late_is_told_of_a_limp_that_lasts() {
        let mut npc = NpcActs::default();
        npc.limps(true);
        let limp = npc.states(9).find(|a| matches!(a.what, What::Limps { .. })).expect("told while it lasts");
        let (mut first, mut late) = (None, None);
        assert!(StateSent::due(&mut first, &limp, 0.0));
        assert!(!StateSent::due(&mut first, &limp, 0.5));
        assert!(StateSent::due(&mut late, &limp, 0.5));
    }

    #[test]
    fn a_guest_has_the_limps_it_was_told() {
        use crate::limping::RemoteLimps;
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<RemoteLimps>().add_systems(Update, remote_limps);
        let mut coop = Coop::new("Guest".into());
        coop.peers.insert(3, Peer { limps: Some((true, 0.0)), ..Default::default() });
        coop.peers.insert(1, Peer::default());
        coop.npcs.insert(9, NpcTrack::default());
        coop.npcs.insert(11, NpcTrack::default());
        coop.npc_limps = [(9, (true, 0.0)), (10, (true, 0.0)), (11, (true, -5.0))].into();
        app.insert_resource(coop);
        app.update();
        // One that said nothing is left to this game's own limbs.
        assert_eq!(app.world().resource::<RemoteLimps>().0, HashMap::from([(9, true), (11, false), (PUPPET_REF + 3, true)]), "9 was told just now, 11 too long ago");
    }
}
