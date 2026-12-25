//! Furniture an actor can use (docs/spec-notes/furniture.md): the entry points a
//! furniture model carries (`BSFurnitureMarker`), the FURN records that name the models,
//! and which clips an actor plays to get on, stay on and get off.

use fnv_esm::{LoadOrder, Schema};
use fnv_nif::file::NifFile;
use fnv_nif::scene::Decoded;
use fnv_nif::value::Value as NifValue;
use fnv_sim::extract::{self, first, text, Issues};
use fnv_sim::FormId;
use serde::Serialize;

/// One position of a model's furniture marker [documented: nif.xml `FurniturePosition`,
/// the layout for Fallout 3 / New Vegas files; `schemas/nif/scene.json`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Marker {
    /// In the model's own space, game units.
    pub offset: [f32; 3],
    pub orientation: u16,
    pub ref_1: u8,
    pub ref_2: u8,
}

impl Marker {
    /// The orientation as an angle in radians [hypothesis: the field counts
    /// thousandths of a radian; observed values are 0, 1570, 3141 and 4712, a quarter
    /// turn apart, furniture.md §2].
    pub fn angle(&self) -> f32 {
        self.orientation as f32 / 1000.0
    }
}

/// Every position of every `BSFurnitureMarker` block of a model, in file order.
pub fn markers(file: &NifFile, dec: &Decoded) -> Vec<Marker> {
    let mut out = Vec::new();
    for (i, b) in file.blocks.iter().enumerate() {
        if b.type_name != "BSFurnitureMarker" {
            continue;
        }
        let Some(s) = dec.get(i as i32) else { continue };
        for p in s.list("positions").unwrap_or_default() {
            let NifValue::Struct(p) = p else { continue };
            let Some(&[x, y, z]) = p.floats("offset").and_then(|f| <&[f32; 3]>::try_from(f).ok()) else { continue };
            out.push(Marker {
                offset: [x, y, z],
                orientation: p.int("orientation").unwrap_or(0) as u16,
                ref_1: p.int("position_ref_1").unwrap_or(0) as u8,
                ref_2: p.int("position_ref_2").unwrap_or(0) as u8,
            });
        }
    }
    out
}

/// A furniture base (FURN) [documented: xEdit wbDefinitionsFNV.pas FURN record;
/// `schemas/fnv/objects.json`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Furniture {
    pub id: FormId,
    pub edid: Option<String>,
    pub name: Option<String>,
    /// `MODL` as a VFS path.
    pub model: Option<String>,
    /// `MNAM` ("Marker Flags") as a little-endian number; `None` when absent or not
    /// four bytes long.
    pub marker_flags: Option<u32>,
    pub has_script: bool,
}

impl Furniture {
    /// Whether the model's marker `index` (file order) may be used: its bit of the
    /// marker flags is set [observed: `Chair01L`, `Chair01R` and `Chair01F` share one
    /// model with left, right and front markers and carry bits 0, 1 and 2,
    /// furniture.md §1]. Without flags every marker counts.
    pub fn marker_enabled(&self, index: usize) -> bool {
        match self.marker_flags {
            Some(f) => index < 30 && f & (1 << index) != 0,
            None => true,
        }
    }

    /// Bit 30: furniture to sit on [observed: set on every base whose markers are 10–20,
    /// and on a few with marker 22, furniture.md §1].
    pub fn sit(&self) -> bool {
        self.marker_flags.is_some_and(|f| f & 0x4000_0000 != 0)
    }

    /// Bit 31: furniture to sleep on [observed: set on every base whose markers are
    /// 1–6].
    pub fn sleep(&self) -> bool {
        self.marker_flags.is_some_and(|f| f & 0x8000_0000 != 0)
    }
}

/// The members of form list `list` (its FLST's LNAM entries, as load-order FormIDs);
/// empty when it is not a form list.
pub(crate) fn list_members(lo: &LoadOrder, list: FormId) -> Vec<FormId> {
    let Some(d) = lo.index.get(&list.0).and_then(|d| d.last()) else { return Vec::new() };
    let r = lo.records[d.plugin as usize][d.ordinal as usize];
    if &r.header.sig != b"FLST" {
        return Vec::new();
    }
    let subs = r.subrecords().unwrap_or_default();
    subs.iter()
        .filter(|s| &s.sig == b"LNAM")
        .filter_map(|s| extract::global(lo, d.plugin as usize, u32::from_le_bytes(s.data.get(..4)?.try_into().ok()?)).ok().flatten())
        .collect()
}

/// Every winning, non-deleted FURN.
pub fn furniture(lo: &LoadOrder, schema: &Schema, issues: &mut Issues) -> Vec<Furniture> {
    let mut out = Vec::new();
    for (&g, defs) in &lo.index {
        let Some(d) = defs.last() else { continue };
        let r = lo.records[d.plugin as usize][d.ordinal as usize];
        if &r.header.sig != b"FURN" || r.header.flags & 0x20 != 0 {
            continue;
        }
        let dec = match extract::decode(r, schema) {
            Ok(d) => d,
            Err(e) => {
                issues.note("furniture does not decode", || format!("{}: {e}", FormId(g)));
                continue;
            }
        };
        let mnam = r.subrecords().ok().and_then(|subs| subs.into_iter().find(|s| &s.sig == b"MNAM")).map(|s| s.data);
        let marker_flags = match mnam.as_deref() {
            Some(&[a, b, c, d]) => Some(u32::from_le_bytes([a, b, c, d])),
            Some(other) => {
                issues.note("furniture marker flags are not 4 bytes", || format!("{}: {} bytes", FormId(g), other.len()));
                None
            }
            None => None,
        };
        out.push(Furniture {
            id: FormId(g),
            edid: first(&dec, b"EDID").and_then(text),
            name: first(&dec, b"FULL").and_then(text),
            model: first(&dec, b"MODL").and_then(text).map(|m| crate::idle::meshes_path(m.trim())).filter(|m| m != "meshes\\"),
            marker_flags,
            has_script: first(&dec, b"SCRI").is_some(),
        });
    }
    out.sort_by_key(|f| f.id);
    out
}

// ---- which clip: the furniture part of the IDLE tree --------------------------------

/// Condition functions the furniture idles test, as CTDA function indices (script opcode
/// − 0x1000) [observed opcodes: `schemas/script/functions.json`; `GET_ATTACKED` and
/// `IS_CHILD` are xEdit's indices, not seen in a compiled script].
pub mod func {
    pub const GET_SLEEPING: u16 = 0x31;
    pub const GET_STAGE: u16 = 0x3A;
    pub const GET_ATTACKED: u16 = 0x3F;
    pub const GET_IS_SEX: u16 = 0x46;
    /// Answered by the game for the actor (`World`): The Honest Hearts cross-legged sit.
    pub const GET_IN_FACTION: u16 = 0x47;
    pub const GET_IS_ID: u16 = 0x48;
    pub const GET_RANDOM_PERCENT: u16 = 0x4D;
    pub const GET_IS_ALERTED: u16 = 0x5B;
    /// Answered by the game for the actor (`World`): The Pitt's work-spot loop.
    pub const GET_CURRENT_AI_PROCEDURE: u16 = 0x8F;
    pub const GET_SITTING: u16 = 0x9F;
    pub const GET_FURNITURE_MARKER_ID: u16 = 0xA0;
    pub const IS_CURRENT_FURNITURE_REF: u16 = 0xA2;
    pub const IS_CURRENT_FURNITURE_OBJ: u16 = 0xA3;
    pub const IS_CHILD: u16 = 0x16D;
    pub const IS_PC_1ST_PERSON: u16 = 0x188;
}

/// The values `GetSitting` and `GetSleeping` take [observed: the IDLE tree picks the
/// loop played on the furniture at 1, the getting-on clip at 2, fidgets at 3 and the
/// getting-off clip at 4, furniture.md §3; ai-observer.md §7 saw 3 on seated actors and
/// 4 on actors getting up].
pub mod state {
    pub const NONE: u8 = 0;
    /// The loop played while on the furniture is looked up.
    pub const LOOP: u8 = 1;
    pub const GETTING_ON: u8 = 2;
    pub const ON: u8 = 3;
    pub const GETTING_OFF: u8 = 4;
}

/// Whether a marker ID is a bed's (the actor sleeps) rather than a seat's [documented:
/// catalogue notes for GetFurnitureMarkerID: 1 to 10 beds, 11 to 20 chairs; observed:
/// the IDLE tree tests GetSleeping only under IDs 1–4]. The one model with marker ID 10, the crucifix
/// (NVCrucifixFurniture, MNAM bit 30 "sit"), is sat on: its IDLE group NVCrucifixIdles
/// gets on, stays and gets off by GetSitting 2, 3 and 4 [observed: the IDLE records;
/// owner's playtest list 7 item 34: the crucified got off their crosses, as the picker
/// found no getting-on clip for a "bed"]. So beds are 1 to 9 here.
pub fn is_bed(marker_id: u8) -> bool {
    (1..=9).contains(&marker_id)
}

/// How far into a bed the getting-in clip carries a sleeper from its marker, along the
/// marker's heading: `bedleft_enter` moves `Bip01` 68.4 units forward (and 10.5 to the
/// side, left out here) [observed: furniture.md §4].
pub const BED_REACH: f32 = 68.4;

/// Two bed markers whose lying spots ([`lying_spot`]) are closer than this lead to one
/// sleeping place: a twin bed entered from either side. Farther apart, each is a place
/// of its own: a queen bed's two halves (#9016) [design: about a body's width lying on
/// its side; an engineering number, not a measurement].
pub const SLEEPER_WIDTH: f32 = 40.0;

/// Where a sleeper getting in by the bed marker `p` lies, in the plane: `BED_REACH`
/// ahead of the marker [design, from the clip's travel; the loop has no root track].
pub fn lying_spot(p: &EntryPoint) -> [f32; 2] {
    let (s, c) = p.heading.sin_cos();
    [p.pos[0] + s * BED_REACH, p.pos[1] + c * BED_REACH]
}

/// Whether the bed markers `a` and `b` lead to the same sleeping place: the same marker,
/// lying spots closer than [`SLEEPER_WIDTH`], or lying spots that crossed, each carried
/// past the other (their order from `a` to `b` the reverse of the markers'): a twin bed
/// whose sides are nearer each other than [`BED_REACH`] leads both to its middle all the
/// same (peer review on #9063) [design, #9016].
pub fn one_sleeping_place(a: &EntryPoint, b: &EntryPoint) -> bool {
    let ([ax, ay], [bx, by]) = (lying_spot(a), lying_spot(b));
    let crossed = (bx - ax) * (b.pos[0] - a.pos[0]) + (by - ay) * (b.pos[1] - a.pos[1]) < 0.0;
    a.index == b.index || (ax - bx).hypot(ay - by) < SLEEPER_WIDTH || crossed
}

/// Whether furniture with these markers takes one user per marker rather than one in
/// all: every marker a seat of its own (14, 15: benches, tables of stools) or every
/// marker a bed's, where the users still need sleeping places apart
/// ([`one_sleeping_place`]) [design: furniture.md §5 question 3; #9016].
pub fn one_per_marker(marker_ids: &[u8]) -> bool {
    marker_ids.len() > 1 && (marker_ids.iter().all(|id| matches!(id, 14 | 15)) || marker_ids.iter().all(|id| is_bed(*id)))
}

/// Whether the marker `p` of furniture whose markers lead to `points` is taken while the
/// markers `taken` (indices) are in use: the same marker, or on a bed another marker
/// leading to the same sleeping place ([`one_sleeping_place`]) [design, #9016].
pub fn place_taken(points: &[EntryPoint], taken: &[usize], p: &EntryPoint) -> bool {
    let bed = points.iter().all(|q| is_bed(q.marker_id));
    taken.iter().any(|i| *i == p.index || (bed && points.iter().find(|q| q.index == *i).is_some_and(|q| one_sleeping_place(q, p))))
}

/// How many can sleep at once on a bed whose usable markers lead to `points`: the
/// sleeping places apart among them ([`one_sleeping_place`]), at least one [design,
/// #9016].
pub fn sleeping_places(points: &[EntryPoint]) -> usize {
    let mut places: Vec<&EntryPoint> = Vec::new();
    for p in points {
        if !places.iter().any(|q| one_sleeping_place(q, p)) {
            places.push(p);
        }
    }
    places.len().max(1)
}

/// The marker ID of a standing work spot: a bar, a stove, a workbench, a terminal
/// [observed: 30 bases, 526 placed references; the IDLE tree's `NonSitFurniture` group is
/// under `GetFurnitureMarkerID == 22`, furniture.md §2-3].
pub const WORK_SPOT_MARKER: u8 = 22;

/// Whether a marker ID is a standing work spot's ([`WORK_SPOT_MARKER`]).
pub fn is_work_spot(marker_id: u8) -> bool {
    marker_id == WORK_SPOT_MARKER
}

/// How an actor gets onto furniture.
#[derive(Debug, Clone, PartialEq)]
pub enum GetOn {
    /// By playing this clip.
    Clip(Pick),
    /// By stepping onto the entry point: no clip, the actor's own standing pose, on at
    /// once (a work spot with no clip at all).
    Step,
}

/// How an actor gets onto furniture with marker `marker_id`, given the tree's getting-on
/// pick `on` and its loop `stay` (furniture.md §7, Work spots, #5550):
/// - the getting-on clip when the tree names one (a BarKeep's leaf, which has no
///   `GetSitting` condition, names one for every phase) [observed: the tree];
/// - a work spot with only a loop is got onto by the loop, as the BarKeep's one clip
///   does both ways [design: The Pitt's `DLCPittSlaveDynamicIdle`, `GetSitting == 1`];
/// - a work spot with neither is stepped onto [design: the original keeps its bartenders
///   on their spots for hours, npc-behaviour-compare.md §15.8; how it gets them there is
///   observer check 5550-work-spot-step-on];
/// - anything else with no getting-on clip: `None`, refused.
pub fn get_on_by(marker_id: u8, on: Option<Pick>, stay: Option<&Pick>) -> Option<GetOn> {
    match (on, stay) {
        (Some(p), _) => Some(GetOn::Clip(p)),
        (None, _) if !is_work_spot(marker_id) => None,
        (None, Some(stay)) => Some(GetOn::Clip(stay.clone())),
        (None, None) => Some(GetOn::Step),
    }
}

/// An actor using furniture, as the IDLE conditions see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct User {
    /// [`state`] value for `GetSitting` (seats) or `GetSleeping` (beds).
    pub state: u8,
    /// The marker's `ref_1`.
    pub marker_id: u8,
    pub furniture_ref: FormId,
    pub furniture_base: FormId,
    /// The actor's base form (`GetIsID`).
    pub actor_base: FormId,
    /// The player seen through the first-person camera.
    pub first_person: bool,
    pub female: bool,
    pub child: bool,
    pub alerted: bool,
    pub attacked: bool,
    /// 0–99.
    pub random_percent: u8,
}

impl User {
    fn value(&self, c: &Cond) -> Option<f32> {
        let yes = |b: bool| Some(b as u8 as f32);
        let bed = is_bed(self.marker_id);
        match c.function {
            func::GET_SITTING => Some(if bed { 0.0 } else { self.state as f32 }),
            func::GET_SLEEPING => Some(if bed { self.state as f32 } else { 0.0 }),
            func::GET_FURNITURE_MARKER_ID => Some(self.marker_id as f32),
            // The parameter can be a form list of furniture: NVDance asks it of
            // DanceMarkerObjects (furniture.md §3).
            func::IS_CURRENT_FURNITURE_OBJ => yes(c.param1 == Some(self.furniture_base) || c.param1_list.contains(&self.furniture_base)),
            func::IS_CURRENT_FURNITURE_REF => yes(c.param1 == Some(self.furniture_ref) || c.param1_list.contains(&self.furniture_ref)),
            func::GET_IS_ID => yes(c.param1 == Some(self.actor_base)),
            func::IS_PC_1ST_PERSON => yes(self.first_person),
            // The parameter is the sex asked about: 0 male, 1 female [documented: GECK
            // wiki GetIsSex, catalogue notes].
            func::GET_IS_SEX => yes((c.param1_raw == 1) == self.female),
            func::IS_CHILD => yes(self.child),
            func::GET_IS_ALERTED => yes(self.alerted),
            func::GET_ATTACKED => yes(self.attacked),
            func::GET_RANDOM_PERCENT => Some(self.random_percent as f32),
            _ => None,
        }
    }
}

/// What the game's state answers for a condition function the user of the furniture
/// does not decide: the function's index and its first parameter as a form; `None` when
/// it is not known [observed: Doc Mitchell's own way of getting up from a chair is
/// chosen by `GetStage` of the opening quest, idles.md §6]. A game answers it for the
/// one actor it picks for, so it covers the actor's own state too: its factions
/// (`GetInFaction`, Honest Hearts' cross-legged sit) and what it is doing
/// (`GetCurrentAIProcedure`, The Pitt's work-spot loop) [observed: furniture.md §3, #5844].
pub type World<'a> = &'a dyn Fn(u16, Option<FormId>) -> Option<f32>;

/// A condition with its form parameter resolved against the load order.
#[derive(Debug, Clone, PartialEq)]
struct Cond {
    function: u16,
    /// Operator code (the top three bits of the type byte).
    op: u8,
    or: bool,
    /// None: compared with a global, which is not read here.
    value: Option<f32>,
    param1_raw: u32,
    /// The first parameter as a FormID of the load order, when it maps to one.
    param1: Option<FormId>,
    /// The members of the first parameter when it is a form list (FLST).
    param1_list: Vec<FormId>,
}

impl Cond {
    /// Whether the condition holds; false when its function or value is not known here
    /// [design: an idle that cannot be judged is not chosen]. A function that is not
    /// about the user (a quest's stage) is asked of `world`.
    fn holds(&self, user: &User, world: World) -> bool {
        let (Some(a), Some(b)) = (user.value(self).or_else(|| world(self.function, self.param1)), self.value) else { return false };
        match self.op {
            0 => a == b,
            1 => a != b,
            2 => a > b,
            3 => a >= b,
            4 => a < b,
            5 => a <= b,
            _ => false,
        }
    }
}

/// All conditions hold, where a run of conditions joined by "Or" counts as one that
/// holds when any of the run does [documented: GECK wiki condition rules as summarised in
/// docs/spec-notes/quests-dialogue.md §3]. An "Or" on the last condition joins nothing.
fn all_hold(conds: &[Cond], user: &User, world: World) -> bool {
    runs_hold(conds, |c| c.holds(user, world))
}

fn runs_hold(conds: &[Cond], holds: impl Fn(&Cond) -> bool) -> bool {
    let mut i = 0;
    while i < conds.len() {
        let mut any = false;
        loop {
            any |= holds(&conds[i]);
            i += 1;
            if !conds[i - 1].or || i == conds.len() {
                break;
            }
        }
        if !any {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, PartialEq)]
struct Node {
    id: FormId,
    edid: Option<String>,
    /// The `.kf` it names, as a VFS path.
    clip: Option<String>,
    conds: Vec<Cond>,
    children: Vec<usize>,
    /// "Must Return a File" checked ([`crate::idle::Idle::must_return_file`]).
    must_return_file: bool,
}

/// What [`UseIdles`]'s walk below a node found.
enum Walk {
    Found(Pick),
    /// The idle picked names no clip and its "Must Return a File" is not checked:
    /// nothing is played and no further sibling is tried [documented: GECK wiki Idle
    /// Animations].
    Stop,
    /// The node's conditions failed, or it was picked with no clip and the flag checked:
    /// its next sibling is tried.
    Miss,
}

/// The clip an IDLE names for a user.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pick {
    pub idle: FormId,
    pub edid: Option<String>,
    /// VFS path of the `.kf`.
    pub clip: String,
}

/// The part of the IDLE tree that serves actors on furniture: the roots that ask for
/// `GetSitting > 0` or `GetSleeping > 0` and everything below them [observed: one such
/// root, `FurnitureIdles`, furniture.md §3].
#[derive(Debug, Default, Clone)]
pub struct UseIdles {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

impl UseIdles {
    pub fn build(idles: &crate::idle::Idles, lo: &LoadOrder) -> UseIdles {
        let mut out = UseIdles::default();
        for root in idles.children(None) {
            let asks = idles.idles.get(&root).is_some_and(|i| {
                i.conditions.iter().any(|c| {
                    matches!(c.function, func::GET_SITTING | func::GET_SLEEPING) && c.operator() == Some(">") && c.comparison_f32() == Some(0.0)
                })
            });
            if asks {
                let mut path = Vec::new();
                if let Some(n) = out.add(idles, lo, root, &mut path) {
                    out.roots.push(n);
                }
            }
        }
        out
    }

    fn add(&mut self, idles: &crate::idle::Idles, lo: &LoadOrder, id: FormId, path: &mut Vec<FormId>) -> Option<usize> {
        let idle = idles.idles.get(&id)?;
        if path.contains(&id) {
            return None; // a parent cycle
        }
        path.push(id);
        let conds = idle
            .conditions
            .iter()
            .map(|c| {
                let param1 = extract::global(lo, idle.plugin, c.param1_raw).ok().flatten();
                Cond {
                    function: c.function,
                    op: c.type_raw >> 5,
                    or: c.or(),
                    value: c.comparison_f32(),
                    param1_raw: c.param1_raw,
                    param1,
                    param1_list: param1.map(|l| list_members(lo, l)).unwrap_or_default(),
                }
            })
            .collect();
        let clip = (idle.model_kind() == crate::idle::ModelKind::Kf).then(|| idle.model_path()).flatten();
        let children = idles.children(Some(id)).into_iter().filter_map(|c| self.add(idles, lo, c, path)).collect();
        path.pop();
        self.nodes.push(Node { id, edid: idle.edid.clone(), clip, conds, children, must_return_file: idle.must_return_file() });
        Some(self.nodes.len() - 1)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Every clip this part of the tree names, as VFS paths.
    pub fn clips(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|n| n.clip.as_deref())
    }

    /// Every clip the tree can give for getting onto a marker ID of a furniture base,
    /// whoever gets on and whatever the game's state: only the conditions about the piece
    /// and the phase are asked, the others may hold.
    pub fn clips_for_getting_on(&self, marker_id: u8, base: FormId) -> Vec<&str> {
        let user = User {
            state: state::GETTING_ON,
            marker_id,
            furniture_ref: FormId(0),
            furniture_base: base,
            actor_base: FormId(0),
            first_person: false,
            female: false,
            child: false,
            alerted: false,
            attacked: false,
            random_percent: 0,
        };
        let mut out = Vec::new();
        for &r in &self.roots {
            self.gather(r, &user, &mut out);
        }
        out
    }

    fn gather<'a>(&'a self, n: usize, user: &User, out: &mut Vec<&'a str>) {
        let node = &self.nodes[n];
        let about_the_piece = |c: &Cond| matches!(c.function, func::GET_SITTING | func::GET_SLEEPING | func::GET_FURNITURE_MARKER_ID | func::IS_CURRENT_FURNITURE_OBJ);
        if !runs_hold(&node.conds, |c| !about_the_piece(c) || c.holds(user, &|_, _| None)) {
            return;
        }
        out.extend(node.clip.as_deref());
        for &c in &node.children {
            self.gather(c, user, out);
        }
    }

    /// The clip for a user: siblings are tried in their stored order and the first whose
    /// conditions hold is entered; inside it the same again; an idle that names a clip
    /// and has no passing child with one is the answer; a passing idle that leads to no
    /// clip is passed over for its next sibling while its "Must Return a File" is
    /// checked, and ends the walk with no clip when it is not [documented: GECK wiki Idle
    /// Animations, #7378; hypothesis: the order rule is the
    /// owner's "first eligible from the top" for stored lists; the tree puts special
    /// cases before the general one throughout, furniture.md §3].
    pub fn pick(&self, user: &User) -> Option<Pick> {
        self.pick_in(user, &|_, _| None)
    }

    /// [`UseIdles::pick`] in a game: `world` answers the conditions that are about the
    /// game's state, not the user.
    pub fn pick_in(&self, user: &User, world: World) -> Option<Pick> {
        for &r in &self.roots {
            match self.walk(r, user, world) {
                Walk::Found(pick) => return Some(pick),
                Walk::Stop => return None,
                Walk::Miss => {}
            }
        }
        None
    }

    fn walk(&self, n: usize, user: &User, world: World) -> Walk {
        let node = &self.nodes[n];
        if !all_hold(&node.conds, user, world) {
            return Walk::Miss;
        }
        for &c in &node.children {
            match self.walk(c, user, world) {
                Walk::Miss => {}
                w => return w,
            }
        }
        match node.clip.clone() {
            Some(clip) => Walk::Found(Pick { idle: node.id, edid: node.edid.clone(), clip }),
            None if node.must_return_file => Walk::Miss,
            None => Walk::Stop,
        }
    }
}

// ---- where: entry points in the world ----------------------------------------------

/// A marker of a placed piece of furniture, in world space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct EntryPoint {
    /// Index into the model's markers.
    pub index: usize,
    pub marker_id: u8,
    pub pos: [f32; 3],
    /// The heading an actor has there, radians, clockwise from north (+Y) seen from
    /// above, as placed references' Z rotation is [hypothesis: the marker's angle added
    /// to the reference's heading, furniture.md §2].
    pub heading: f32,
}

/// The entry points of a reference placed at `pos` with heading `heading` (its Z
/// rotation; furniture tilted about X or Y is treated as upright) and scale `scale`.
/// A point that comes out non-finite (a NaN marker offset in a broken model, or a NaN
/// placement) is left out, so it never becomes a walk target; the others keep their
/// marker index, which the marker flags are read by.
pub fn entry_points(markers: &[Marker], pos: [f32; 3], heading: f32, scale: f32) -> Vec<EntryPoint> {
    // A heading of h turns model +Y towards +X (clockwise seen from above).
    let (s, c) = heading.sin_cos();
    markers
        .iter()
        .enumerate()
        .map(|(index, m)| {
            let [x, y, z] = m.offset.map(|v| v * scale);
            EntryPoint {
                index,
                marker_id: m.ref_1,
                pos: [pos[0] + x * c + y * s, pos[1] - x * s + y * c, pos[2] + z],
                heading: (heading + m.angle()).rem_euclid(std::f32::consts::TAU),
            }
        })
        .filter(|p| p.pos.iter().all(|v| v.is_finite()) && p.heading.is_finite())
        .collect()
}

/// The entry point an actor at `from` takes: the nearest in the plane among those
/// `usable` allows [design: how the game chooses is not known, furniture.md §5].
pub fn nearest_entry(points: &[EntryPoint], from: [f32; 3], usable: impl Fn(&EntryPoint) -> bool) -> Option<EntryPoint> {
    let d2 = |p: &EntryPoint| (p.pos[0] - from[0]).powi(2) + (p.pos[1] - from[1]).powi(2);
    points.iter().filter(|p| usable(p)).min_by(|a, b| d2(a).total_cmp(&d2(b))).copied()
}

/// Where an actor's root stands and which way it faces (heading as [`EntryPoint`]'s).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Frame {
    pub pos: [f32; 3],
    pub heading: f32,
}

impl Frame {
    /// A point of the actor's own space (X right, Y forward) in the world.
    pub fn point(&self, local: [f32; 3]) -> [f32; 3] {
        let (s, c) = self.heading.sin_cos();
        [self.pos[0] + local[0] * c + local[1] * s, self.pos[1] - local[0] * s + local[1] * c, self.pos[2] + local[2]]
    }
}

/// Where a clip puts the body at one end: the translation of `Bip01` and the turn of
/// `Bip01 NonAccum` about Z (radians, counter-clockwise seen from above).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct BodyAt {
    pub bip01: [f32; 3],
    pub yaw: f32,
}

/// The two ends of a getting-on or getting-off clip.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct ClipEnds {
    pub start: BodyAt,
    pub stop: BodyAt,
}

impl BodyAt {
    /// The body at time `t` of a sequence; a node without a track counts as unmoved.
    pub fn of(seq: &fnv_nif::anim::Sequence, t: f32) -> BodyAt {
        let track = |node: &str| {
            seq.tracks.iter().find_map(|tr| match (&tr.node_name, &tr.data) {
                (Some(n), fnv_nif::anim::TrackData::Transform(tt)) if n == node => Some(tt),
                _ => None,
            })
        };
        let yaw = |node: &str| track(node).and_then(|tt| tt.rotation_at(t)).map_or(0.0, crate::locomotion::yaw_of);
        BodyAt {
            bip01: track("Bip01").and_then(|tt| tt.translation.sample(t)).unwrap_or([0.0; 3]),
            yaw: yaw("Bip01") + yaw("Bip01 NonAccum"),
        }
    }
}

impl ClipEnds {
    pub fn of(seq: &fnv_nif::anim::Sequence) -> ClipEnds {
        ClipEnds { start: BodyAt::of(seq, seq.start_time), stop: BodyAt::of(seq, seq.stop_time) }
    }
}

/// The frames an actor's root takes while using furniture [observed in the clips,
/// furniture.md §4: a getting-on clip carries the body from the entry point onto the
/// furniture in the `Bip01` track and turns it in `Bip01 NonAccum`; the loop played on
/// the furniture has no `Bip01` track and the standing turn in `Bip01 NonAccum`; the
/// getting-off clip starts where the getting-on clip stops. Hypothesis: the game moves
/// the actor between these frames as done here].
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct UseFrames {
    /// While getting on and getting off: placed so that the getting-on clip's first
    /// `Bip01` position is the entry point, facing along the entry heading.
    pub clip: Frame,
    /// While on the furniture: where the getting-on clip leaves the body, turned so
    /// that the loop's own turn matches the clip's last one.
    pub on: Frame,
}

impl UseFrames {
    /// `loop_yaw`: the `Bip01 NonAccum` turn of the loop played on the furniture (the
    /// standing turn when there is no loop).
    pub fn new(entry: &EntryPoint, get_on: &ClipEnds, loop_yaw: f32) -> UseFrames {
        let at_entry = Frame { pos: entry.pos, heading: entry.heading };
        let s = get_on.start.bip01;
        let clip = Frame { pos: at_entry.point([-s[0], -s[1], 0.0]), heading: entry.heading };
        let e = get_on.stop.bip01;
        let on = Frame { pos: clip.point([e[0], e[1], 0.0]), heading: turned(entry.heading, get_on.stop.yaw - loop_yaw) };
        UseFrames { clip, on }
    }

    /// Where the actor stands once a getting-off clip has ended. `standing_yaw`: the
    /// `Bip01 NonAccum` turn of a standing actor (the getting-on clip's first).
    pub fn after(&self, get_off: &ClipEnds, standing_yaw: f32) -> Frame {
        let e = get_off.stop.bip01;
        Frame { pos: self.clip.point([e[0], e[1], 0.0]), heading: turned(self.clip.heading, get_off.stop.yaw - standing_yaw) }
    }
}

/// A heading (clockwise) after the body turned by `yaw` (counter-clockwise).
fn turned(heading: f32, yaw: f32) -> f32 {
    (heading - yaw).rem_euclid(std::f32::consts::TAU)
}

// ---- when: getting on, staying, getting off ----------------------------------------

/// What an actor on furniture is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Playing the clip that takes it onto the furniture.
    GettingOn,
    On,
    /// Playing the clip that takes it off.
    GettingOff,
}

/// One actor's use of one piece of furniture, from the moment it stands at the entry
/// point until it is back there. The caller plays the clips; this keeps the phase, tells
/// when each ends, and answers the script functions.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Use {
    pub furniture_ref: FormId,
    pub furniture_base: FormId,
    pub entry: EntryPoint,
    pub phase: Phase,
    /// Seconds into the current phase.
    pub t: f32,
    /// Length of the clip of the current phase (getting on or off), seconds.
    pub clip_len: f32,
    /// Asked to leave while still getting on: it leaves once on.
    pub leave_wanted: bool,
}

/// What [`Use::advance`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseEvent {
    /// The getting-on clip ended: the actor is on the furniture.
    GotOn,
    /// The getting-off clip ended: the actor is free again, at the entry point.
    GotOff,
}

impl Use {
    /// Start getting on, with the length of the clip that does it (0 when there is
    /// none: the actor is on at the next [`Use::advance`]).
    pub fn begin(furniture_ref: FormId, furniture_base: FormId, entry: EntryPoint, clip_len: f32) -> Use {
        Use { furniture_ref, furniture_base, entry, phase: Phase::GettingOn, t: 0.0, clip_len: clip_len.max(0.0), leave_wanted: false }
    }

    /// The `GetSitting` / `GetSleeping` value of the phase.
    pub fn state(&self) -> u8 {
        match self.phase {
            Phase::GettingOn => state::GETTING_ON,
            Phase::On => state::ON,
            Phase::GettingOff => state::GETTING_OFF,
        }
    }

    pub fn is_bed(&self) -> bool {
        is_bed(self.entry.marker_id)
    }

    /// Ask the actor to get off. Returns true when the getting-off clip should start
    /// now (the caller then calls [`Use::begin_leaving`] with its length); while the
    /// actor is still getting on, the wish is kept until it is on [design].
    pub fn leave(&mut self) -> bool {
        match self.phase {
            Phase::On => true,
            Phase::GettingOn => {
                self.leave_wanted = true;
                false
            }
            Phase::GettingOff => false,
        }
    }

    pub fn begin_leaving(&mut self, clip_len: f32) {
        self.phase = Phase::GettingOff;
        self.t = 0.0;
        self.clip_len = clip_len.max(0.0);
        self.leave_wanted = false;
    }

    /// Advance by `dt` seconds.
    pub fn advance(&mut self, dt: f32) -> Option<UseEvent> {
        self.t += dt.max(0.0);
        match self.phase {
            Phase::GettingOn if self.t >= self.clip_len => {
                self.phase = Phase::On;
                self.t = 0.0;
                Some(UseEvent::GotOn)
            }
            Phase::GettingOff if self.t >= self.clip_len => Some(UseEvent::GotOff),
            _ => None,
        }
    }
}

/// Where in its loop (0-1) an actor's stay clip starts when it is put on its furniture
/// at once, with no getting-on clip to end on the loop's first pose (a cell drawn with
/// the actor already on it): its own place, from its reference, so that two actors put
/// on like furniture in the same frame do not play the same loop in step [design: #7148,
/// the Atomic Wrangler's two barkeepers, both put back on their BarKeep in one frame, leaned
/// on the bar in lockstep for minutes; whether the original offsets them is observer check
/// `observer-checks/7148-barkeeper-idles.md`]. The same reference always gets the same
/// place (a reload looks the same).
pub fn stay_offset(actor_ref: u32) -> f32 {
    // A 32-bit mix (every input bit reaches every output bit), so neighbouring
    // references (0x0010D8E6 and 0x0010D8E8) land far apart.
    let mut x = actor_ref.wrapping_add(0x9E37_79B9);
    x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Where an actor's first pass of its furniture loop starts: the place (0-1) its
/// getting-on clip starts at, and the place its stay loop starts at once on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopStart {
    pub get_on_from: f32,
    pub stay_offset: f32,
}

/// [`LoopStart`] for actor `actor_ref`: put on at once, the stay loop starts at
/// [`stay_offset`]; walked up to furniture whose getting-on clip is the loop itself (the
/// BarKeep's `SpecialIdle_barkeeper03` both ways), the getting-on clip starts there
/// instead and ends at the loop's beginning, so the loop goes on without a jump; any
/// other getting-on clip plays whole and the loop starts at its beginning, where that
/// clip ends [design: #7148, the Garrets walked onto their BarKeep a quarter of a second
/// apart on a fresh cell load, as near in step as when put back on].
pub fn loop_start(actor_ref: u32, at_once: bool, get_on_is_loop: bool) -> LoopStart {
    let o = stay_offset(actor_ref);
    match (at_once, get_on_is_loop) {
        (true, _) => LoopStart { get_on_from: 0.0, stay_offset: o },
        (false, true) => LoopStart { get_on_from: o, stay_offset: 0.0 },
        (false, false) => LoopStart { get_on_from: 0.0, stay_offset: 0.0 },
    }
}

/// The place (0-1) in a stay loop of `len` seconds, `t` seconds after the actor got on,
/// for a loop started `offset` ([`stay_offset`]) of the way in.
pub fn stay_phase(t: f32, len: f32, offset: f32) -> f32 {
    let p = (t.max(0.0) / len.max(1e-3) + offset).fract();
    if p.is_finite() { p } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic bed with a marker on each long side, `half` units out from its middle
    /// on X, each facing in: left (ID 1) facing +X, right (ID 2) facing −X.
    fn two_sided_bed(half: f32) -> Vec<Marker> {
        vec![
            Marker { offset: [-half, 0.0, 0.0], orientation: 1571, ref_1: 1, ref_2: 1 },
            Marker { offset: [half, 0.0, 0.0], orientation: 4712, ref_1: 2, ref_2: 2 },
        ]
    }

    #[test]
    fn a_wide_two_sided_bed_sleeps_two_and_a_narrow_one_one() {
        // A twin bed: either side's clip ends in its middle (68.6 out, 68.4 in).
        let twin = entry_points(&two_sided_bed(68.6), [0.0; 3], 0.0, 1.0);
        assert!(one_sleeping_place(&twin[0], &twin[1]));
        assert_eq!(sleeping_places(&twin), 1);
        // A queen bed (#9016, BedQueenBothSides): each side ends on its own half, ~53
        // units apart.
        let queen = entry_points(&two_sided_bed(95.0), [100.0, 200.0, 0.0], 1.2, 1.0);
        let [a, b] = [lying_spot(&queen[0]), lying_spot(&queen[1])];
        assert!(((a[0] - b[0]).hypot(a[1] - b[1]) - 53.2).abs() < 0.5, "{a:?} {b:?}");
        assert!(!one_sleeping_place(&queen[0], &queen[1]));
        assert!(one_sleeping_place(&queen[0], &queen[0]));
        assert_eq!(sleeping_places(&queen), 2);
        // The second sleeper finds the queen's other side free, the twin's not.
        assert!(!place_taken(&queen, &[0], &queen[1]));
        assert!(place_taken(&queen, &[0], &queen[0]));
        assert!(place_taken(&twin, &[0], &twin[1]));
        assert!(!place_taken(&twin, &[], &twin[1]));
        // One side alone, or none: one place.
        assert_eq!(sleeping_places(&queen[..1]), 1);
        assert_eq!(sleeping_places(&[]), 1);
    }

    /// Peer review on #9063: a narrow twin bed whose sides are nearer each other than the
    /// clip's reach (±30 here) carries each sleeper past the middle: the spots cross, 76.8
    /// apart, and are still one place. Two markers side by side on one edge, facing the
    /// same way, do not cross.
    #[test]
    fn crossed_lying_spots_are_one_sleeping_place() {
        let narrow = entry_points(&two_sided_bed(30.0), [10.0, -20.0, 0.0], 0.7, 1.0);
        let [a, b] = [lying_spot(&narrow[0]), lying_spot(&narrow[1])];
        assert!(((a[0] - b[0]).hypot(a[1] - b[1]) - 76.8).abs() < 0.5, "{a:?} {b:?}");
        assert!(one_sleeping_place(&narrow[0], &narrow[1]));
        assert!(one_sleeping_place(&narrow[1], &narrow[0]));
        assert_eq!(sleeping_places(&narrow), 1);
        assert!(place_taken(&narrow, &[1], &narrow[0]));
        let side_by_side = entry_points(
            &[Marker { offset: [-50.0, 0.0, 0.0], orientation: 0, ref_1: 1, ref_2: 1 }, Marker { offset: [50.0, 0.0, 0.0], orientation: 0, ref_1: 2, ref_2: 2 }],
            [0.0; 3],
            0.0,
            1.0,
        );
        assert!(!one_sleeping_place(&side_by_side[0], &side_by_side[1]));
        assert_eq!(sleeping_places(&side_by_side), 2);
    }

    #[test]
    fn benches_and_beds_take_a_user_per_marker_chairs_do_not() {
        assert!(one_per_marker(&[14, 15, 14]));
        assert!(one_per_marker(&[1, 2]));
        assert!(one_per_marker(&[3, 4]));
        // A chair's three sides are one seat; a lone marker is one user; a mix is one.
        assert!(!one_per_marker(&[11, 12, 14]));
        assert!(!one_per_marker(&[1]));
        assert!(!one_per_marker(&[1, 14]));
        // The cross (10) is sat on, not slept in.
        assert!(!one_per_marker(&[10, 10]));
    }

    #[test]
    fn two_actors_put_on_at_once_start_their_loops_apart() {
        // The Atomic Wrangler's barkeepers (#7148): neighbouring references.
        let (a, b) = (stay_offset(0x0010_D8E6), stay_offset(0x0010_D8E8));
        let apart = (a - b).abs().min(1.0 - (a - b).abs());
        assert!(apart >= 0.1, "{a} {b}");
        // The same actor, the same place; always within the loop.
        assert_eq!(stay_offset(0x0010_D8E6), a);
        let mut seen = std::collections::BTreeSet::new();
        for r in 0x0010_D800..0x0010_D900u32 {
            let o = stay_offset(r);
            assert!((0.0..1.0).contains(&o));
            seen.insert((o * 10.0) as u32);
        }
        // Spread over the loop, not bunched.
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn the_first_pass_starts_at_the_actors_place() {
        let r = 0x0010_D8E6;
        let o = stay_offset(r);
        assert_eq!(loop_start(r, true, true), LoopStart { get_on_from: 0.0, stay_offset: o });
        assert_eq!(loop_start(r, true, false), LoopStart { get_on_from: 0.0, stay_offset: o });
        // Walked up, the loop as its own getting-on clip: that clip starts at the place.
        assert_eq!(loop_start(r, false, true), LoopStart { get_on_from: o, stay_offset: 0.0 });
        // A getting-on clip of its own plays whole.
        assert_eq!(loop_start(r, false, false), LoopStart { get_on_from: 0.0, stay_offset: 0.0 });
    }

    #[test]
    fn the_stay_phase_loops_from_the_offset() {
        assert_eq!(stay_phase(0.0, 4.0, 0.0), 0.0);
        assert!((stay_phase(1.0, 4.0, 0.0) - 0.25).abs() < 1e-6);
        assert!((stay_phase(1.0, 4.0, 0.5) - 0.75).abs() < 1e-6);
        assert!((stay_phase(3.0, 4.0, 0.5) - 0.25).abs() < 1e-6);
        // Two actors on the same clip at the same time stay the offset apart.
        let (a, b) = (stay_phase(7.3, 4.0, 0.1), stay_phase(7.3, 4.0, 0.6));
        assert!(((a - b).abs() - 0.5).abs() < 1e-5);
        assert_eq!(stay_phase(1.0, 0.0, f32::NAN), 0.0);
    }

    fn user(state: u8, marker_id: u8) -> User {
        User {
            state,
            marker_id,
            furniture_ref: FormId(0x200),
            furniture_base: FormId(0x100),
            actor_base: FormId(0x300),
            first_person: false,
            female: false,
            child: false,
            alerted: false,
            attacked: false,
            random_percent: 50,
        }
    }

    fn cond(function: u16, op: u8, value: f32) -> Cond {
        Cond { function, op, or: false, value: Some(value), param1_raw: 0, param1: None, param1_list: Vec::new() }
    }

    fn node(id: u32, clip: Option<&str>, conds: Vec<Cond>, children: Vec<usize>) -> Node {
        Node { id: FormId(id), edid: None, clip: clip.map(str::to_string), conds, children, must_return_file: true }
    }

    /// A tree shaped like the game's chair idles: fast exits before the plain ones, a
    /// group that passes but leads nowhere, and a marker test on each clip.
    /// Own structure, for this test: two markers and a furniture of its own under the
    /// phase, the clips of another phase and of beds, and a clip behind a condition about
    /// who gets on, which may hold.
    #[test]
    fn the_clips_the_tree_can_give_are_asked_of_the_piece_and_the_phase_only() {
        let obj = |id: u32| Cond { param1: Some(FormId(id)), ..cond(func::IS_CURRENT_FURNITURE_OBJ, 0, 1.0) };
        let nodes = vec![
            node(1, Some("on_eleven"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 11.0)], vec![]),
            node(2, Some("on_eleven_a_woman"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 11.0), cond(func::GET_IS_SEX, 0, 1.0)], vec![]),
            node(3, Some("on_nine_hundred"), vec![obj(0x900)], vec![]),
            node(4, None, vec![cond(func::GET_SITTING, 0, 2.0)], vec![0, 1, 2]),
            node(5, Some("off_eleven"), vec![cond(func::GET_SITTING, 0, 4.0), cond(func::GET_FURNITURE_MARKER_ID, 0, 11.0)], vec![]),
            node(6, Some("on_a_bed"), vec![cond(func::GET_SLEEPING, 0, 2.0)], vec![]),
            node(7, None, vec![], vec![3, 4, 5]),
        ];
        let t = UseIdles { nodes, roots: vec![6] };
        let base = FormId(0x901);
        assert_eq!(t.clips_for_getting_on(11, base), ["on_eleven", "on_eleven_a_woman"]);
        assert!(t.clips_for_getting_on(14, base).is_empty());
        assert_eq!(t.clips_for_getting_on(14, FormId(0x900)), ["on_nine_hundred"]);
        assert_eq!(t.clips_for_getting_on(1, base), ["on_a_bed"]);
    }

    fn tree() -> UseIdles {
        let nodes = vec![
            node(1, Some("left_enter"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 11.0)], vec![]),
            node(2, Some("front_enter"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 14.0)], vec![]),
            node(3, None, vec![cond(func::GET_SITTING, 0, 2.0)], vec![0, 1]),
            node(4, Some("front_exit_fast"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 14.0)], vec![]),
            node(5, None, vec![Cond { or: true, ..cond(func::GET_IS_ALERTED, 0, 1.0) }, cond(func::GET_ATTACKED, 0, 1.0)], vec![3]),
            node(6, Some("front_exit"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 14.0)], vec![]),
            node(7, Some("left_exit"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 11.0)], vec![]),
            node(8, None, vec![cond(func::GET_SITTING, 0, 4.0)], vec![4, 5, 6]),
            node(9, Some("first_person_loop"), vec![cond(func::IS_PC_1ST_PERSON, 0, 1.0)], vec![]),
            node(10, Some("loop"), vec![], vec![]),
            node(11, None, vec![cond(func::GET_SITTING, 0, 1.0)], vec![8, 9]),
            // An idle whose function is not known here: never chosen.
            node(12, Some("unknown"), vec![cond(0x7FF, 0, 1.0)], vec![]),
            node(13, None, vec![Cond { or: true, ..cond(func::GET_SITTING, 2, 0.0) }, cond(func::GET_SLEEPING, 2, 0.0)], vec![11, 7, 2, 10]),
        ];
        UseIdles { nodes, roots: vec![12] }
    }

    fn clip(t: &UseIdles, u: &User) -> Option<String> {
        t.pick(u).map(|p| p.clip)
    }

    /// No game: nothing but the user is known.
    const NO_WORLD: World = &|_, _| None;

    #[test]
    fn a_quest_stage_chooses_a_special_way_of_getting_up() {
        // The shape of Doc Mitchell's chair exit: before the plain exit, for the stages
        // 10 to 50 of one quest.
        let quest = FormId(0x900);
        let staged = |op, v| Cond { param1: Some(quest), ..cond(func::GET_STAGE, op, v) };
        let nodes = vec![
            node(1, Some("help_up"), vec![staged(3, 10.0), staged(5, 50.0), cond(func::GET_FURNITURE_MARKER_ID, 0, 14.0)], vec![]),
            node(2, Some("front_exit"), vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 14.0)], vec![]),
            node(3, None, vec![cond(func::GET_SITTING, 0, 4.0)], vec![0, 1]),
        ];
        let t = UseIdles { nodes, roots: vec![2] };
        let u = user(state::GETTING_OFF, 14);
        let at = |stage: f32| t.pick_in(&u, &|f, q| (f == func::GET_STAGE && q == Some(quest)).then_some(stage)).map(|p| p.clip);
        assert_eq!(at(45.0).as_deref(), Some("help_up"));
        assert_eq!(at(10.0).as_deref(), Some("help_up"));
        assert_eq!(at(55.0).as_deref(), Some("front_exit"));
        assert_eq!(at(0.0).as_deref(), Some("front_exit"));
        // Without a game the stage is not known: the plain exit.
        assert_eq!(clip(&t, &u).as_deref(), Some("front_exit"));
    }

    /// The add-ons' shapes (#5844): Honest Hearts' cross-legged sit asks `GetInFaction` of
    /// one faction before the plain floor sit; The Pitt's work-spot loop asks
    /// `GetCurrentAIProcedure != 50` with `GetSitting == 1`. Both are answered by the game
    /// for the actor; without one they stay unanswered and the plain clips are taken.
    #[test]
    fn the_actors_faction_and_procedure_choose_the_add_on_clips() {
        let faction = FormId(0x0100_F675);
        let member = Cond { param1: Some(faction), param1_raw: 0xF675, ..cond(func::GET_IN_FACTION, 0, 1.0) };
        let nodes = vec![
            node(1, Some("cross_legged_down"), vec![member.clone()], vec![]),
            node(2, Some("floor_sit_enter"), vec![], vec![]),
            node(3, None, vec![cond(func::GET_SITTING, 0, 2.0)], vec![0, 1]),
            node(4, Some("pitt_work_loop"), vec![cond(func::GET_CURRENT_AI_PROCEDURE, 1, 50.0), cond(func::GET_SITTING, 0, 1.0)], vec![]),
            node(5, Some("plain_loop"), vec![cond(func::GET_SITTING, 0, 1.0)], vec![]),
        ];
        let t = UseIdles { nodes, roots: vec![2, 3, 4] };
        let game = |in_faction: bool, procedure: f32| {
            move |f: u16, p: Option<FormId>| match f {
                func::GET_IN_FACTION => Some(if p == Some(faction) && in_faction { 1.0 } else { 0.0 }),
                func::GET_CURRENT_AI_PROCEDURE => Some(procedure),
                _ => None,
            }
        };
        let on = user(state::GETTING_ON, 13);
        let at = |u: &User, w: World| t.pick_in(u, w).map(|p| p.clip);
        assert_eq!(at(&on, &game(true, 48.0)).as_deref(), Some("cross_legged_down"));
        assert_eq!(at(&on, &game(false, 48.0)).as_deref(), Some("floor_sit_enter"));
        assert_eq!(at(&on, NO_WORLD).as_deref(), Some("floor_sit_enter"));
        let stay = user(state::LOOP, 13);
        assert_eq!(at(&stay, &game(false, 48.0)).as_deref(), Some("pitt_work_loop"));
        assert_eq!(at(&stay, &game(false, 0.0)).as_deref(), Some("pitt_work_loop"));
        // 50 (CANNIBAL_FEED in the wiki's table) is the one procedure that keeps it out.
        assert_eq!(at(&stay, &game(false, 50.0)).as_deref(), Some("plain_loop"));
        assert_eq!(at(&stay, NO_WORLD).as_deref(), Some("plain_loop"));
    }

    /// A tree shaped like the work spots' group (#5550): under `GetFurnitureMarkerID ==
    /// 22`, `NonSitFurniture` picks by `IsCurrentFurnitureObj`; the bar's leaf has no
    /// `GetSitting` condition, the loop-only leaf asks `GetSitting == 1`, and a third base
    /// has no leaf. Own structure, for this test.
    #[test]
    fn a_work_spot_is_got_onto_by_its_clip_its_loop_or_a_step() {
        let obj = |id: u32| Cond { param1: Some(FormId(id)), ..cond(func::IS_CURRENT_FURNITURE_OBJ, 0, 1.0) };
        let (bar, loop_only, bench) = (FormId(0xB24DB), FormId(0x777), FormId(0x888));
        let nodes = vec![
            node(1, Some("barkeeping"), vec![obj(bar.0)], vec![]),
            node(2, Some("work_loop"), vec![obj(loop_only.0), cond(func::GET_SITTING, 0, 1.0)], vec![]),
            node(3, None, vec![cond(func::GET_FURNITURE_MARKER_ID, 0, 22.0)], vec![0, 1]),
            node(4, None, vec![Cond { or: true, ..cond(func::GET_SITTING, 2, 0.0) }, cond(func::GET_SLEEPING, 2, 0.0)], vec![2]),
        ];
        let t = UseIdles { nodes, roots: vec![3] };
        let by = |base: FormId, marker: u8| {
            let at = |state| t.pick(&User { furniture_base: base, ..user(state, marker) });
            get_on_by(marker, at(state::GETTING_ON), at(state::LOOP).as_ref()).map(|g| match g {
                GetOn::Clip(p) => p.clip,
                GetOn::Step => "step".to_string(),
            })
        };
        // The bar's one leaf, both ways (the BarKeep's SpecialIdle_barkeeper03).
        assert_eq!(by(bar, 22).as_deref(), Some("barkeeping"));
        // Only a loop: it gets the actor on.
        assert_eq!(by(loop_only, 22).as_deref(), Some("work_loop"));
        // Nothing for this spot: stepped onto.
        assert_eq!(by(bench, 22).as_deref(), Some("step"));
        // A seat with no clip is still refused.
        assert_eq!(by(bench, 14), None);
        assert!(is_work_spot(WORK_SPOT_MARKER) && !is_work_spot(14) && !is_bed(WORK_SPOT_MARKER));
    }

    #[test]
    fn picks_by_state_and_marker() {
        let t = tree();
        assert_eq!(clip(&t, &user(state::GETTING_ON, 11)).as_deref(), Some("left_enter"));
        assert_eq!(clip(&t, &user(state::GETTING_ON, 14)).as_deref(), Some("front_enter"));
        assert_eq!(clip(&t, &user(state::GETTING_OFF, 11)).as_deref(), Some("left_exit"));
        assert_eq!(clip(&t, &user(state::LOOP, 11)).as_deref(), Some("loop"));
        assert_eq!(clip(&t, &User { first_person: true, ..user(state::LOOP, 11) }).as_deref(), Some("first_person_loop"));
        // Seated with nothing special to play, and not on furniture at all.
        assert_eq!(clip(&t, &user(state::ON, 11)), None);
        assert_eq!(clip(&t, &user(state::NONE, 11)), None);
        // No clip for a marker the tree does not know.
        assert_eq!(clip(&t, &user(state::GETTING_ON, 12)), None);
    }

    #[test]
    fn earlier_siblings_win_and_dead_ends_fall_through() {
        let t = tree();
        let alerted = User { alerted: true, ..user(state::GETTING_OFF, 14) };
        assert_eq!(clip(&t, &alerted).as_deref(), Some("front_exit_fast"));
        assert_eq!(clip(&t, &user(state::GETTING_OFF, 14)).as_deref(), Some("front_exit"));
        // The fast group passes for an attacked actor at the left marker but has no clip
        // for it: the plain exit after it is taken.
        let attacked = User { attacked: true, ..user(state::GETTING_OFF, 11) };
        assert_eq!(clip(&t, &attacked).as_deref(), Some("left_exit"));
    }

    /// "Must Return a File" not checked (DATA bit 0x80 set) on the fast group: picked
    /// with no clip, it ends the walk, and the plain exit after it is not tried
    /// [documented: GECK wiki Idle Animations, #7378]. A pick below it is unchanged.
    #[test]
    fn an_empty_pick_without_must_return_a_file_ends_the_walk() {
        let mut t = tree();
        t.nodes[4].must_return_file = false;
        let attacked = User { attacked: true, ..user(state::GETTING_OFF, 11) };
        assert_eq!(clip(&t, &attacked), None);
        let alerted = User { alerted: true, ..user(state::GETTING_OFF, 14) };
        assert_eq!(clip(&t, &alerted).as_deref(), Some("front_exit_fast"));
        // The group's conditions failing still passes it over.
        assert_eq!(clip(&t, &user(state::GETTING_OFF, 11)).as_deref(), Some("left_exit"));
    }

    #[test]
    fn beds_answer_get_sleeping() {
        let u = user(state::ON, 1);
        assert_eq!(u.value(&cond(func::GET_SLEEPING, 0, 0.0)), Some(3.0));
        assert_eq!(u.value(&cond(func::GET_SITTING, 0, 0.0)), Some(0.0));
        let u = user(state::ON, 11);
        assert_eq!(u.value(&cond(func::GET_SITTING, 0, 0.0)), Some(3.0));
        assert_eq!(u.value(&cond(func::GET_SLEEPING, 0, 0.0)), Some(0.0));
    }

    #[test]
    fn or_runs_group_and_a_trailing_or_joins_nothing() {
        let u = user(state::ON, 11);
        let t = cond(func::GET_SITTING, 0, 3.0);
        let f = cond(func::GET_SITTING, 0, 0.0);
        let or = |c: &Cond| Cond { or: true, ..c.clone() };
        assert!(all_hold(&[or(&f), t.clone()], &u, NO_WORLD));
        assert!(!all_hold(&[or(&f), f.clone(), t.clone()], &u, NO_WORLD));
        assert!(all_hold(&[t.clone(), or(&f), or(&f), t.clone()], &u, NO_WORLD));
        assert!(all_hold(&[or(&t)], &u, NO_WORLD));
        assert!(!all_hold(&[t.clone(), or(&f)], &u, NO_WORLD));
        assert!(all_hold(&[], &u, NO_WORLD));
    }

    #[test]
    fn form_parameters_compare_resolved_ids() {
        let u = user(state::ON, 11);
        let c = |function, id: u32| Cond { param1: Some(FormId(id)), ..cond(function, 0, 1.0) };
        assert!(c(func::IS_CURRENT_FURNITURE_OBJ, 0x100).holds(&u, NO_WORLD));
        assert!(!c(func::IS_CURRENT_FURNITURE_OBJ, 0x101).holds(&u, NO_WORLD));
        assert!(c(func::IS_CURRENT_FURNITURE_REF, 0x200).holds(&u, NO_WORLD));
        assert!(c(func::GET_IS_ID, 0x300).holds(&u, NO_WORLD));
        // A form list of furniture (NVDance's DanceMarkerObjects): any member matches.
        let list = |members: Vec<u32>| Cond { param1_list: members.into_iter().map(FormId).collect(), ..c(func::IS_CURRENT_FURNITURE_OBJ, 0x500) };
        assert!(list(vec![0x101, 0x100]).holds(&u, NO_WORLD));
        assert!(!list(vec![0x101]).holds(&u, NO_WORLD));
        // GetIsSex Female on a male actor.
        assert!(!Cond { param1_raw: 1, ..cond(func::GET_IS_SEX, 0, 1.0) }.holds(&u, NO_WORLD));
        assert!(Cond { param1_raw: 0, ..cond(func::GET_IS_SEX, 0, 1.0) }.holds(&u, NO_WORLD));
    }

    #[test]
    fn non_finite_markers_are_no_entry_points() {
        let m = [
            Marker { offset: [f32::NAN, 0.0, 0.0], orientation: 0, ref_1: 11, ref_2: 11 },
            Marker { offset: [0.0, 54.0, -26.0], orientation: 0, ref_1: 14, ref_2: 14 },
        ];
        let p = entry_points(&m, [0.0; 3], 0.0, 1.0);
        assert_eq!(p.iter().map(|p| (p.index, p.marker_id)).collect::<Vec<_>>(), vec![(1, 14)]);
        assert!(entry_points(&m, [0.0; 3], f32::NAN, 1.0).is_empty());
    }

    #[test]
    fn entry_points_turn_with_the_reference() {
        let m = [
            Marker { offset: [-50.0, 0.0, -26.0], orientation: 1570, ref_1: 11, ref_2: 11 },
            Marker { offset: [0.0, 54.0, -26.0], orientation: 3141, ref_1: 14, ref_2: 14 },
        ];
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        // Unturned: offsets as they are.
        let p = entry_points(&m, [1000.0, 2000.0, 100.0], 0.0, 1.0);
        assert!(close(p[0].pos[0], 950.0) && close(p[0].pos[1], 2000.0) && close(p[0].pos[2], 74.0));
        assert!(close(p[0].heading, 1.57));
        // Turned a quarter clockwise (north becomes east): the front marker (+Y) lies
        // to the east, the left one (−X) to the north.
        let p = entry_points(&m, [0.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2, 2.0);
        assert!(close(p[1].pos[0], 108.0) && close(p[1].pos[1], 0.0));
        assert!(close(p[0].pos[0], 0.0) && close(p[0].pos[1], 100.0));
        assert!(close(p[1].heading, m[1].angle() + std::f32::consts::FRAC_PI_2));
        assert_eq!((p[0].marker_id, p[1].marker_id, p[1].index), (11, 14, 1));
        // The nearest usable point.
        let near = nearest_entry(&p, [100.0, 10.0, 0.0], |_| true).unwrap();
        assert_eq!(near.marker_id, 14);
        let near = nearest_entry(&p, [100.0, 10.0, 0.0], |e| e.marker_id != 14).unwrap();
        assert_eq!(near.marker_id, 11);
        assert!(nearest_entry(&p, [0.0; 3], |_| false).is_none());
    }

    /// The numbers of `chair01.nif` and the chair clips (furniture.md §4): from the left
    /// and from the front the actor ends on the seat facing the chair's front, and after
    /// getting off stands at the entry point with its back to the chair.
    #[test]
    fn frames_put_the_actor_on_the_seat_and_back() {
        use std::f32::consts::{FRAC_PI_2, PI, TAU};
        let near = |a: f32, b: f32, tol: f32| (a - b).abs() < tol;
        let same_turn = |a: f32, b: f32| {
            let d = (a - b).rem_euclid(TAU);
            // A NaN turn is not the same turn, as before the range form.
            !d.is_nan() && !(0.05..=TAU - 0.05).contains(&d)
        };
        let markers = [
            Marker { offset: [-51.87, -0.50, -25.98], orientation: 1570, ref_1: 11, ref_2: 11 },
            Marker { offset: [-0.29, 54.56, -25.98], orientation: 3141, ref_1: 14, ref_2: 14 },
        ];
        let (loop_yaw, standing_yaw) = (1.59, 1.44);
        let at = |x: f32, y: f32, yaw: f32| BodyAt { bip01: [x, y, 0.0], yaw };
        let left_on = ClipEnds { start: at(0.0, 0.0, 1.44), stop: at(0.1, 50.7, -3.13) };
        let left_off = ClipEnds { start: at(0.1, 50.9, -3.12), stop: at(-0.5, -0.8, -1.70) };
        let front_on = ClipEnds { start: at(0.0, -1.1, 1.44), stop: at(0.0, 54.3, -1.55) };
        // The chair unturned at the origin, then turned a quarter and moved.
        for (pos, heading) in [([0.0; 3], 0.0), ([500.0, -200.0, 30.0], FRAC_PI_2)] {
            let chair = Frame { pos, heading };
            let points = entry_points(&markers, pos, heading, 1.0);
            let seat = chair.point([0.0, 0.0, -25.98]);
            for (p, on) in [(&points[0], &left_on), (&points[1], &front_on)] {
                let f = UseFrames::new(p, on, loop_yaw);
                assert!(near(f.on.pos[0], seat[0], 2.5) && near(f.on.pos[1], seat[1], 2.5) && near(f.on.pos[2], seat[2], 0.01), "{f:?}");
                assert!(same_turn(f.on.heading, heading), "{f:?}");
            }
            let f = UseFrames::new(&points[0], &left_on, loop_yaw);
            assert_eq!(f.clip.pos, points[0].pos);
            let out = f.after(&left_off, standing_yaw);
            assert!(near(out.pos[0], points[0].pos[0], 1.5) && near(out.pos[1], points[0].pos[1], 1.5));
            assert!(same_turn(out.heading, points[0].heading + PI), "{out:?}");
        }
        // A clip that starts away from its own origin (the stool's): the clip frame is
        // set back so that the body starts on the entry point.
        let stool = [Marker { offset: [20.5, -41.0, -24.1], orientation: 0, ref_1: 15, ref_2: 15 }];
        let p = entry_points(&stool, [0.0; 3], 0.0, 1.0);
        let on = ClipEnds { start: at(20.5, -41.0, 1.43), stop: at(1.5, 6.2, 1.58) };
        let f = UseFrames::new(&p[0], &on, 1.58);
        assert!(near(f.clip.pos[0], 0.0, 0.01) && near(f.clip.pos[1], 0.0, 0.01));
        assert!(near(f.on.pos[0], 1.5, 0.01) && near(f.on.pos[1], 6.2, 0.01) && same_turn(f.on.heading, 0.0));
    }

    #[test]
    fn marker_flags_enable_markers_and_tell_seats_from_beds() {
        let f = |flags| Furniture { id: FormId(1), edid: None, name: None, model: None, marker_flags: flags, has_script: false };
        let chair_r = f(Some(0x4000_0002));
        assert!(!chair_r.marker_enabled(0) && chair_r.marker_enabled(1) && !chair_r.marker_enabled(2));
        assert!(chair_r.sit() && !chair_r.sleep());
        let bed = f(Some(0x8000_0003));
        assert!(bed.marker_enabled(0) && bed.marker_enabled(1) && bed.sleep() && !bed.sit());
        // The type bits are not markers.
        assert!(!bed.marker_enabled(31) && !chair_r.marker_enabled(30));
        assert!(f(None).marker_enabled(5) && !f(None).sit());
    }

    #[test]
    fn a_use_runs_on_stay_off() {
        let entry = EntryPoint { index: 0, marker_id: 11, pos: [0.0; 3], heading: 0.0 };
        let mut u = Use::begin(FormId(0x200), FormId(0x100), entry, 1.0);
        assert_eq!((u.phase, u.state()), (Phase::GettingOn, state::GETTING_ON));
        assert_eq!(u.advance(0.6), None);
        // Asked to leave too early: remembered, not started.
        assert!(!u.leave());
        assert_eq!(u.advance(0.6), Some(UseEvent::GotOn));
        assert_eq!((u.phase, u.state(), u.leave_wanted), (Phase::On, state::ON, true));
        assert_eq!(u.advance(100.0), None);
        assert!(u.leave());
        u.begin_leaving(1.5);
        assert_eq!((u.phase, u.state(), u.leave_wanted), (Phase::GettingOff, state::GETTING_OFF, false));
        assert!(!u.leave());
        assert_eq!(u.advance(1.0), None);
        assert_eq!(u.advance(0.6), Some(UseEvent::GotOff));
        // No clip: on at once.
        let mut u = Use::begin(FormId(0x200), FormId(0x100), entry, 0.0);
        assert_eq!(u.advance(0.0), Some(UseEvent::GotOn));
    }
}
