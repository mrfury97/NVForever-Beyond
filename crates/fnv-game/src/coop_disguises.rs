//! The faction disguises of a load order, read from its outfit scripts
//! (docs/spec-notes/disguises.md §6), for a co-op game's shared faction standing
//! (`crate::coop_standing`).
//!
//! **What makes a script an outfit's** [observed: the five faction outfit scripts of
//! FalloutNV.esm, disguises.md §2 and §6; design: as a rule for any load order]. It is
//! carried by some item, and:
//! - its `OnEquip Player` block makes PlayerFaction and an armour faction allies or
//!   friends (`SetAlly`), and
//! - its `OnUnequip Player` block undoes that (`SetEnemy` on the same two).
//!
//! What each call leaves between the two factions is what its flags say. The faction the
//! player joins in the first block (`player.AddToFaction`) and leaves in the second is the
//! one that marks the wearer to the faction's foes; an outfit may have none (the White
//! Glove Society's). An outfit that befriends more than one faction (the NCR's, once the
//! player has sided the Brotherhood or the Khans with it) is the disguise of the one
//! under the fewest conditions, the first of those [design].
//!
//! **What must be worn** ([`Gear`]) [design]: what the blocks ask with
//! `player.GetEquipped`, on the way to those calls:
//! - the first block asks for what is on (a mask and a coat): that is the disguise;
//! - else the second asks that nothing of the faction's gear is left on: any piece of it;
//! - else the item that carries the script.
//!
//! Whatever else a condition asks (a variable, a quest) is not known here and decides
//! nothing.
//!
//! **What the rule cannot see**: a disguise made by a quest's or an effect's script, a
//! faction or an item held in a `ref` variable, and extended expressions (`if eval`).
//!
//! **The known ones** ([`known`]) come first and are counted whatever the rule finds, so
//! a reading that misses one of the original's scripts loses no disguise.

use crate::coop_standing::PLAYER_FACTION;
use crate::data::{Compiled, GameData};
use crate::game::event;
use fnv_script::ir::{Arg, Call, Expr, Op, Stmt, Token};
use fnv_script::unit::RefSlot;
use fnv_sim::FormId;

/// A step of a condition, postfix as the script's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Num(f64),
    /// `player.GetEquipped <form>`: an item, or any member of a form list.
    Worn(FormId),
    /// Something this reading does not follow.
    Unknown,
    Op(Op),
}

/// A condition a script asks, and the answer it needs to go on.
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    steps: Vec<Step>,
    want: bool,
}

impl Test {
    /// Whether the condition gives the answer wanted, `worn` saying what is on; `None`:
    /// it hangs on something not known.
    fn holds(&self, worn: &dyn Fn(FormId) -> bool) -> Option<bool> {
        let num = |b: bool| Some(f64::from(u8::from(b)));
        let mut stack: Vec<Option<f64>> = Vec::new();
        for s in &self.steps {
            let v = match *s {
                Step::Num(n) => Some(n),
                Step::Worn(f) => num(worn(f)),
                Step::Unknown => None,
                Step::Op(Op::Neg) => stack.pop()?.map(|v| -v),
                Step::Op(op) => {
                    let (r, l) = (stack.pop()?, stack.pop()?);
                    match (op, l, r) {
                        (Op::And, Some(v), _) | (Op::And, _, Some(v)) if v == 0.0 => Some(0.0),
                        (Op::Or, Some(v), _) | (Op::Or, _, Some(v)) if v != 0.0 => Some(1.0),
                        (_, Some(l), Some(r)) => match op {
                            Op::Eq => num(l == r),
                            Op::Ne => num(l != r),
                            Op::Lt => num(l < r),
                            Op::Le => num(l <= r),
                            Op::Gt => num(l > r),
                            Op::Ge => num(l >= r),
                            Op::And => num(true),
                            Op::Or => num(false),
                            Op::Add => Some(l + r),
                            Op::Sub => Some(l - r),
                            Op::Mul => Some(l * r),
                            Op::Div if r != 0.0 => Some(l / r),
                            _ => None,
                        },
                        _ => None,
                    }
                }
            };
            stack.push(v);
        }
        stack.pop()?.map(|v| (v != 0.0) == self.want)
    }

    fn asks_gear(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Worn(_)))
    }
}

/// Whether every test holds: one that fails decides, else one not known leaves it open.
fn all_hold(tests: &[Test], worn: &dyn Fn(FormId) -> bool) -> Option<bool> {
    let mut all = Some(true);
    for t in tests {
        match t.holds(worn) {
            Some(false) => return Some(false),
            None => all = None,
            Some(true) => {}
        }
    }
    all
}

/// What a player must wear to be in a disguise.
#[derive(Clone, Debug, PartialEq)]
pub enum Gear {
    /// Any of these (an item, or a member of a form list).
    Any(Vec<FormId>),
    /// What the outfit's `OnEquip` asks: worn unless one of these fails.
    Asked(Vec<Test>),
    /// What the outfit's `OnUnequip` asks before it ends the disguise: worn while one of
    /// these fails.
    UntilOff(Vec<Test>),
    /// One piece of each of these together.
    Together(Vec<Vec<FormId>>),
}

impl Gear {
    pub fn worn(&self, worn: &dyn Fn(FormId) -> bool) -> bool {
        match self {
            Gear::Any(of) => of.iter().any(|f| worn(*f)),
            Gear::Asked(tests) => all_hold(tests, worn) != Some(false),
            Gear::UntilOff(tests) => all_hold(tests, worn) == Some(false),
            Gear::Together(sets) => sets.iter().all(|of| of.iter().any(|f| worn(*f))),
        }
    }
}

/// One faction disguise.
#[derive(Clone, Debug, PartialEq)]
pub struct Disguise {
    /// The faction whose people the wearer is taken for.
    pub armor: FormId,
    /// The faction that marks the wearer as one of them to their foes.
    pub enemy: Option<FormId>,
    /// What makes it, any one of these.
    pub gear: Vec<Gear>,
    /// The reactions while worn: PlayerFaction towards `armor`, and back.
    pub on: [i64; 2],
    /// The reactions once it is off.
    pub off: [i64; 2],
}

/// Friend both ways while worn, Neutral both ways after, as the original's outfits set
/// them [observed: `SetAlly` and `SetEnemy` with the flags 1 1, disguises.md §2].
const FRIENDS: [i64; 2] = [3, 3];
const NEUTRAL: [i64; 2] = [0, 0];

/// The five disguises of FalloutNV.esm with an `…Enemy` faction, as (gear list, armour
/// faction, `…Enemy` faction) [observed: FLST and FACT records, by Editor ID].
pub const FACTION_OUTFITS: [(FormId, FormId, FormId); 5] = [
    // FactionGearNVCaesar, ArmorVCaesarsLegionFaction, ArmorVCaesarsLegionFactionEnemy
    (FormId(0x000E_E48D), FormId(0x0013_4B6E), FormId(0x0013_4B49)),
    // FactionGearNVNCR, ArmorNCRFactionNV, ArmorNCRFactionNVEnemy
    (FormId(0x000E_E69A), FormId(0x0013_4B6C), FormId(0x0013_4B47)),
    // FactionGearNVBrotherhood, ArmorBrotherhoodSteelFaction, ArmorBrotherhoodSteelFactionEnemy
    (FormId(0x000E_E9F9), FormId(0x0013_4B6A), FormId(0x0013_4B4A)),
    // FactionGearNVGreatKhans, ArmorGreatKhansFactionNV, ArmorGreatKhansFactionNVEnemy
    (FormId(0x000E_E699), FormId(0x0013_4B6B), FormId(0x0013_4B48)),
    // FactionGearNVPowder, ArmorPowderGangerFactionNV, ArmorPowderGangerFactionNVEnemy
    (FormId(0x000E_EA67), FormId(0x0013_4B6D), FormId(0x0013_4B4B)),
];

/// ArmorVWhiteGloveSocietyFaction, and the pieces its outfit script asks for: the mask
/// with formal wear or the society's armour [observed: FalloutNV.esm FACT 0x00163115 and
/// VMS18WhiteGloveSocietyFactionOutfitWarningScript 0x00163116].
pub const WHITE_GLOVE_FACTION: FormId = FormId(0x0016_3115);
pub const WHITE_GLOVE_MASK: &str = "VMS18WhiteGloveMask";
pub const WHITE_GLOVE_SUITS: [&str; 2] = ["OutfitFormalWear", "ArmorWhiteGloveSociety"];

/// The original's disguises: [`FACTION_OUTFITS`], and the White Glove Society's where the
/// load order has its pieces.
pub fn known(data: &GameData) -> Vec<Disguise> {
    let mut out: Vec<Disguise> = FACTION_OUTFITS
        .iter()
        .map(|&(gear, armor, enemy)| Disguise { armor, enemy: Some(enemy), gear: vec![Gear::Any(vec![gear])], on: FRIENDS, off: NEUTRAL })
        .collect();
    let suits: Vec<FormId> = WHITE_GLOVE_SUITS.iter().filter_map(|e| data.by_edid(e)).collect();
    if let (Some(mask), false) = (data.by_edid(WHITE_GLOVE_MASK), suits.is_empty()) {
        // Its script sets the others' flags, 1 1 on and 1 1 off [observed: the script read by
        // `by_scripts`, `tests/coop_disguises_data.rs` run on the game data, 2026-12-24].
        out.push(Disguise { armor: WHITE_GLOVE_FACTION, enemy: None, gear: vec![Gear::Together(vec![vec![mask], suits])], on: FRIENDS, off: NEUTRAL });
    }
    out
}

/// The calls the rule reads.
struct Calls {
    set_ally: Option<u16>,
    set_enemy: Option<u16>,
    join: Option<u16>,
    leave: Option<u16>,
    equipped: Option<u16>,
}

/// What an outfit's block does, each with the conditions on the way to it.
#[derive(Default)]
struct Acts {
    /// `SetAlly` / `SetEnemy` of PlayerFaction and another: the other, the two flags (from
    /// PlayerFaction's side first).
    ally: Vec<(FormId, [bool; 2], Vec<Test>)>,
    enemy: Vec<(FormId, [bool; 2], Vec<Test>)>,
    joins: Vec<FormId>,
    leaves: Vec<FormId>,
}

struct Reader<'a> {
    unit: &'a Compiled,
    calls: &'a Calls,
    acts: Acts,
}

impl Reader<'_> {
    fn form(&self, a: Option<&Arg>) -> Option<FormId> {
        let Some(Arg::Ref(r)) = a else { return None };
        self.slot(*r)
    }

    fn slot(&self, r: fnv_script::ir::RefIndex) -> Option<FormId> {
        match self.unit.unit.slot(r) {
            Some(RefSlot::Form(f)) => Some(FormId(f)),
            _ => None,
        }
    }

    fn on_player(&self, c: &Call) -> bool {
        c.on.and_then(|r| self.slot(r)) == Some(FormId::PLAYER_REF)
    }

    fn call(&mut self, c: &Call, path: &[Test]) {
        let op = Some(c.opcode);
        let flag = |i: usize| match c.args.get(i) {
            Some(Arg::Int(n)) => *n != 0,
            Some(Arg::Float(n)) => *n != 0.0,
            _ => false,
        };
        if op == self.calls.set_ally || op == self.calls.set_enemy {
            let (Some(a), Some(b)) = (self.form(c.args.first()), self.form(c.args.get(1))) else { return };
            let act = match (a == PLAYER_FACTION, b == PLAYER_FACTION) {
                (true, false) => (b, [flag(2), flag(3)], path.to_vec()),
                (false, true) => (a, [flag(3), flag(2)], path.to_vec()),
                _ => return,
            };
            if op == self.calls.set_ally { &mut self.acts.ally } else { &mut self.acts.enemy }.push(act);
        } else if (op == self.calls.join || op == self.calls.leave) && self.on_player(c) {
            let Some(f) = self.form(c.args.first()) else { return };
            if op == self.calls.join { &mut self.acts.joins } else { &mut self.acts.leaves }.push(f);
        }
    }

    fn test(&self, cond: &Expr, want: bool) -> Test {
        let steps = cond
            .0
            .iter()
            .map(|t| match t {
                Token::Num { value, .. } => Step::Num(*value),
                Token::Op { op } => Step::Op(*op),
                Token::Call { call } if Some(call.opcode) == self.calls.equipped && self.on_player(call) => self.form(call.args.first()).map_or(Step::Unknown, Step::Worn),
                _ => Step::Unknown,
            })
            .collect();
        Test { steps, want }
    }

    /// Read `body`, reached when `path` holds. Whether it always returns.
    fn body(&mut self, body: &[Stmt], path: &mut Vec<Test>) -> bool {
        let depth = path.len();
        for s in body {
            match s {
                Stmt::Call { call } => self.call(call, path),
                Stmt::Return => {
                    path.truncate(depth);
                    return true;
                }
                Stmt::If { arms, otherwise } => {
                    let outside = path.len();
                    // The arms that return: what comes after the If runs only when they
                    // were not taken (told for the first ones, which depend on no other).
                    let mut after = Vec::new();
                    let mut first = true;
                    for a in arms {
                        path.push(self.test(&a.cond, true));
                        let returns = self.body(&a.body, path);
                        path.pop();
                        let not = self.test(&a.cond, false);
                        first &= returns;
                        if first {
                            after.push(not.clone());
                        }
                        path.push(not);
                    }
                    if let Some(o) = otherwise {
                        self.body(o, path);
                    }
                    path.truncate(outside);
                    path.extend(after);
                }
                _ => {}
            }
        }
        path.truncate(depth);
        false
    }
}

/// What `c`'s blocks for `ev` do when the player puts the item on or takes it off.
fn acts(c: &Compiled, calls: &Calls, ev: u16) -> Acts {
    let mut r = Reader { unit: c, calls, acts: Acts::default() };
    for b in &c.program.blocks {
        // `OnEquip Player`, or `OnEquip` by anyone.
        let who = b.params.as_ref().and_then(|p| p.first());
        if b.event == ev && (who.is_none() || r.form(who) == Some(FormId::PLAYER_REF)) {
            r.body(&b.body, &mut Vec::new());
        }
    }
    r.acts
}

/// The disguise the script `c` makes for the items `carriers`, if it is an outfit's.
fn read(c: &Compiled, calls: &Calls, carriers: &[FormId]) -> Option<Disguise> {
    let on = acts(c, calls, event::ON_EQUIP);
    if on.ally.is_empty() {
        return None;
    }
    let off = acts(c, calls, event::ON_UNEQUIP);
    let (armor, on_flags, on_path, off_flags, off_path) = on
        .ally
        .iter()
        .filter_map(|(f, flags, path)| off.enemy.iter().find(|(g, ..)| g == f).map(|(_, off_flags, off_path)| (*f, *flags, path, *off_flags, off_path)))
        .min_by_key(|(_, _, path, ..)| path.len())?;
    let bare = |_: FormId| false;
    let asks = |path: &[Test]| -> Vec<Test> { path.iter().filter(|t| t.asks_gear()).cloned().collect() };
    let (asked, until) = (asks(on_path), asks(off_path));
    let gear = if all_hold(&asked, &bare) == Some(false) {
        Gear::Asked(asked)
    } else if !until.is_empty() && all_hold(&until, &bare) != Some(false) {
        Gear::UntilOff(until)
    } else {
        Gear::Any(carriers.to_vec())
    };
    Some(Disguise {
        armor,
        enemy: on.joins.iter().copied().find(|f| *f != armor && off.leaves.contains(f)),
        gear: vec![gear],
        // SetAlly: 0 ally, 1 friend; SetEnemy: 0 enemy, 1 neutral (`functions::actor`).
        on: on_flags.map(|f| if f { 3 } else { 2 }),
        off: off_flags.map(|f| i64::from(!f)),
    })
}

/// The disguises the load order's outfit scripts make (module notes), without [`known`],
/// by the scripts' FormIDs: one for each armour faction, with every outfit of it.
pub fn by_scripts(data: &GameData) -> Vec<Disguise> {
    let op = |name: &str| data.table.by_name(name);
    let calls = Calls { set_ally: op("SetAlly"), set_enemy: op("SetEnemy"), join: op("AddToFaction"), leave: op("RemoveFromFaction"), equipped: op("GetEquipped") };
    let mut carriers: std::collections::BTreeMap<FormId, Vec<FormId>> = Default::default();
    for (form, script) in &data.form_script {
        carriers.entry(*script).or_default().push(*form);
    }
    let mut out = Vec::new();
    for (script, mut items) in carriers {
        let Some(c) = data.enabled_script(script).filter(|c| c.program.blocks.iter().any(|b| b.event == event::ON_EQUIP)) else { continue };
        items.sort();
        if let Some(d) = read(c, &calls, &items) {
            merge(&mut out, d);
        }
    }
    out
}

/// Add `d` to `out`: the gear of a faction already there joins its entry.
fn merge(out: &mut Vec<Disguise>, d: Disguise) {
    match out.iter_mut().find(|k| k.armor == d.armor) {
        Some(k) => {
            for g in d.gear {
                if !k.gear.contains(&g) {
                    k.gear.push(g);
                }
            }
        }
        None => out.push(d),
    }
}

/// Every disguise of the load order: the [`known`] ones, then what [`by_scripts`] finds.
pub fn all(data: &GameData) -> Vec<Disguise> {
    let mut out = known(data);
    for d in by_scripts(data) {
        merge(&mut out, d);
    }
    out
}
