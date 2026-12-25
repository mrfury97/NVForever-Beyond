//! The leveled-list functions of JIP LN / LU and ShowOff [documented: their pages;
//! observed: the peer's lu-leveled set in the original game]. Item lists (LVLI) are
//! edited in the world, where the leveled-item resolver reads them, so containers and
//! loot see the change; actor lists (LVLN, LVLC) also feed template selection.
//! Persistent additions: docs/spec-notes/actor-list-additions.md. LU's edits last
//! for the session ("not savebaked"); ShowOff's RemoveFormFromLeveledList, documented
//! as saved, is kept for the session too [decision: the saving is "EXPERIMENTAL" on its
//! page].

use fnv_game::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::forms::LeveledEntry;
use fnv_sim::FormId;
// Shared with the rules, so defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_leveled::LevList;

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        XVal::Num(x) if *x >= 1.0 && x.fract() == 0.0 => Some(FormId(*x as u32)),
        _ => None,
    }
}

fn num(args: &[XVal], k: usize, dflt: f64) -> f64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x,
        _ => dflt,
    }
}

/// The `Game` methods of this module that only this crate uses.
pub(crate) trait NvseLeveledOwn {
    fn set_lev_list(&mut self, f: FormId, l: LevList);
    fn actor_lists_changed(&mut self);
    fn lev_has_deep(&self, list: FormId, target: FormId, depth: u32) -> bool;
}

impl NvseLeveledOwn for Game<'_> {
    /// Store an edited list where its readers look.
    fn set_lev_list(&mut self, f: FormId, l: LevList) {
        let flags = l.flags;
        let item = self.world.edit_leveled(f, |w| {
            w.chance_none = l.chance_none;
            w.all_levels = flags & 1 != 0;
            w.each = flags & 2 != 0;
            w.use_all = flags & 4 != 0;
            w.global = l.global;
            w.entries = l.entries.iter().map(|&(level, item, count, condition)| LeveledEntry { level, item, count, condition }).collect();
        });
        if item {
            self.other.lev_flags.insert(f, flags);
        } else {
            self.other.lev_actors.insert(f, l);
            self.actor_lists_changed();
        }
    }

    /// An NPC or creature list changed: the placed actors' inventory sources follow it.
    /// Outside a script run that is done now. Inside one it waits
    /// ([`Game::actor_sources_stale`]): the refresh walks every placed actor, and a mod
    /// that edits every list in one loop (Mojave Wildlife's start script takes the
    /// chanced-spawns entry out of each of a load order's LVLC lists) made one walk per
    /// list, 25 s of a 27 s start in a 1665-mod load order [observed: 2026-12-05,
    /// NVF_PLAY_TEST_SCRIPT_TIMES around the start menu's frames]. The walk reads only the
    /// lists' final state, so one walk after the edits gives what one walk after each
    /// did, provided nothing reads a source in between: nothing but another command can,
    /// and every other command settles first ([`Game::settle_actor_sources`]).
    fn actor_lists_changed(&mut self) {
        self.actor_sources_stale = true;
        if self.runs_open() == 0 {
            self.settle_actor_sources();
        }
    }

    /// Whether `target` is in the list or any list inside it.
    fn lev_has_deep(&self, list: FormId, target: FormId, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        self.lev_list(list).is_some_and(|l| l.entries.iter().any(|e| e.1 == target || self.lev_has_deep(e.1, target, depth + 1)))
    }
}

/// The leveled-list functions of [`call`] past the actor-list additions (`name` lower case).
fn is_list_function(name: &str) -> bool {
    matches!(name,
        "getnumlevitems" | "getnthlevitem" | "getnthlevitemcount" | "getnthlevitemlevel" | "getlevitemindexbylevel"
        | "getlevitemindexbyform" | "leveledlisthasformdeep" | "getchancenone" | "setchancenone" | "setchancenoneglobal"
        | "getleveledlistflags" | "setleveledlistflags" | "leveledlistaddform" | "leveledlistremoveform"
        | "removeformfromleveledlist" | "leveledlistreplaceform" | "leveledlistclear" | "removenthlevitem"
        | "setnthlevitem" | "setnthlevitemcount" | "setnthlevitemlevel" | "dumplevlist")
}

/// Whether the command `name` (any case) reads and writes only leveled lists, never a
/// placed actor's inventory source, so a run of them need not bring those sources up to
/// date first ([`Game::settle_actor_sources`]). Every function of [`call`].
pub(crate) fn edits_lists_only(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "addnpctoleveledlist" | "addcreaturetoleveledlist") || is_list_function(&name)
}

/// Whether the command `name` (any case) reads no placed actor's inventory source, so a
/// run of actor-list edits need not bring those sources up to date before it
/// ([`Game::settle_actor_sources`]): the list functions ([`edits_lists_only`]), and the
/// commands that only look up forms, plugins or form lists, print, or work on arrays and
/// strings. Mods wrap every list edit in such lookups: a Script Runner patch that passes
/// each list and actor through EditorIDToFormID made one walk of the placed actors per
/// lookup, 11.7 ms each and about 2 s for the one file in a 244-plugin load order
/// [observed: 2026-12-12, the script profiler, `gr_zzzzz_Dark_Armored_Mutants.txt`]. A
/// command that runs a script (an array function with a callback, say) is still safe:
/// each command inside that script settles first if it reads a source.
pub(crate) fn keeps_actor_sources(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    edits_lists_only(&name)
        || name.starts_with("ar_")
        || name.starts_with("sv_")
        || matches!(name.as_str(),
            "editoridtoformid" | "geteditorid" | "getformfrommod" | "getmodindex" | "getsourcemodindex"
            | "ismodloaded" | "isplugininstalled" | "getpluginversion" | "buildref" | "getformidstring"
            | "getrawformidstring" | "gettype" | "isformvalid" | "isreference" | "listgetcount"
            | "listgetnthform" | "listgetformindex" | "print" | "printc" | "printtoconsole" | "debugprint")
}

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
    let zero = XVal::Num(0.0);
    if matches!(name, "addnpctoleveledlist" | "addcreaturetoleveledlist") {
        // Source-name admission only: native encoding requires a GECK probe.
        // Contract and invalid-input policy: actor-list-additions.md.
        let (list_sig, actor_sig) = if name == "addnpctoleveledlist" { (b"LVLN", b"NPC_") } else { (b"LVLC", b"CREA") };
        let (Some(list), Some(actor), Some(XVal::Num(level))) = (form(args, 0), form(args, 1), args.get(2)) else { return Some(Ok(zero)) };
        if g.data.sig(list).as_ref() != Some(list_sig) || !g.data.leveled_actors.contains_key(&list)
            || !matches!(g.data.sig(actor), Some(s) if &s == actor_sig || &s == list_sig)
            || !level.is_finite()
        {
            return Some(Ok(zero));
        }
        // Original FNV clamps level 0 to 1 and wraps out-of-range integer levels to 16 bits
        // [observed 2026-11-25: w6d7_35_add_npc_and_creature_to_leveled_list_edges:
        // 0 -> 1, 70000 -> 4464, 65535 -> 65535 (-1 as i16), -1 -> 65535 (-1 as i16)].
        let wrapped = (*level as i64 as u16).max(1);
        let entry = (wrapped, actor);
        g.forms.actor_list_additions.entry(list).or_default().push(entry);
        if let Some(l) = g.other.lev_actors.get_mut(&list) {
            l.entries.push((entry.0, actor, 1, None));
        }
        g.actor_lists_changed();
        return Some(Ok(zero));
    }
    if !is_list_function(name) {
        return None;
    }
    let Some(f) = form(args, 0) else { return Some(Ok(zero)) };
    // On anything but a leveled list the getters give 0 [observed: the stimpak].
    let Some(mut l) = g.lev_list(f) else {
        return Some(Ok(match name {
            "getnthlevitem" => XVal::Ref(0),
            "getlevitemindexbylevel" | "getlevitemindexbyform" => XVal::Num(-1.0),
            _ => zero,
        }));
    };
    let idx = |k: usize| usize::try_from(num(args, k, -1.0) as i64).ok();
    let n = l.entries.len();
    // The list as it was, for the setters only: the getters return below without it.
    let getter = name.starts_with("get") || matches!(name, "leveledlisthasformdeep" | "dumplevlist");
    let before = (!getter).then(|| l.clone());
    let v = match name {
        "getnumlevitems" => return Some(Ok(XVal::Num(n as f64))),
        // Past the end: 0 [observed].
        "getnthlevitem" => return Some(Ok(XVal::Ref(idx(1).and_then(|i| l.entries.get(i)).map_or(0, |e| e.1 .0)))),
        "getnthlevitemcount" => return Some(Ok(XVal::Num(idx(1).and_then(|i| l.entries.get(i)).map_or(0.0, |e| f64::from(e.2))))),
        "getnthlevitemlevel" => return Some(Ok(XVal::Num(idx(1).and_then(|i| l.entries.get(i)).map_or(0.0, |e| f64::from(e.0))))),
        // The first entry of exactly that level [observed: level 1 gives -1 on a list
        // whose lowest entry is 33; "<=" would give 0].
        "getlevitemindexbylevel" => {
            let lv = num(args, 1, -1.0) as i64;
            return Some(Ok(XVal::Num(l.entries.iter().position(|e| i64::from(e.0) == lv).map_or(-1.0, |i| i as f64))));
        }
        "getlevitemindexbyform" => {
            let t = form(args, 1);
            return Some(Ok(XVal::Num(l.entries.iter().position(|e| Some(e.1) == t).map_or(-1.0, |i| i as f64))));
        }
        "leveledlisthasformdeep" => {
            let Some(t) = form(args, 1) else { return Some(Ok(zero)) };
            return Some(Ok(XVal::Num(f64::from(u8::from(g.lev_has_deep(f, t, 0))))));
        }
        "getchancenone" => return Some(Ok(XVal::Num(f64::from(l.chance_none)))),
        "getleveledlistflags" => return Some(Ok(XVal::Num(f64::from(l.flags)))),
        "dumplevlist" => {
            for (i, e) in l.entries.iter().enumerate() {
                g.console_out.push(format!("{i}: {} level {} count {}", g.data.name(e.1), e.0, e.2));
            }
            return Some(Ok(zero));
        }
        // Over 100 is refused [observed: 250 left 35].
        "setchancenone" => {
            let c = num(args, 1, -1.0);
            if !(0.0..=100.0).contains(&c) {
                return Some(Ok(zero));
            }
            l.chance_none = c as u8;
            zero
        }
        "setchancenoneglobal" => {
            l.global = form(args, 1);
            zero
        }
        // Kept as given, not masked to the three known bits [observed: 15 reads 15].
        "setleveledlistflags" => {
            l.flags = num(args, 1, 0.0) as i64 as u8;
            zero
        }
        // `list form level count health`: any kind of form; the newest entry first, at
        // index 0; on LVLI an entry above the player's level is not added [observed:
        // lu-leveled2, the player at level 1: adds at level 1 went in, newest first,
        // levels 2 and 7 did not; hypothesis: the rule is "above the player's level", only
        // level 1 seen]; health 0–1, 0 or 1 meaning whole [documented: "pass in 0.0 as
        // the health argument" for a list].
        "leveledlistaddform" => {
            let Some(item) = form(args, 1) else { return Some(Ok(zero)) };
            let level = num(args, 2, 1.0).clamp(0.0, f64::from(u16::MAX)) as u16;
            // Above-player-level rejection applies to LVLI, not LVLN [observed 2026-11-25:
            // w6d7_36_leveled_list_add_form_above_pc_level_and_order]; extending the same
            // acceptance to LVLC (`sig != LVLI`) is [hypothesis] by symmetry with LVLN.
            if g.data.sig(f) == Some(*b"LVLI") && f64::from(level) > g.player_level() {
                return Some(Ok(zero));
            }
            let count = num(args, 3, 1.0).clamp(0.0, f64::from(u16::MAX)) as u16;
            let h = num(args, 4, 0.0);
            let condition = (h > 0.0 && h < 1.0).then_some(h as f32);
            l.entries.insert(0, (level, item, count, condition));
            zero
        }
        // Every entry of the form; gives how many [documented].
        "leveledlistremoveform" | "removeformfromleveledlist" => {
            let t = form(args, 1);
            l.entries.retain(|e| Some(e.1) != t);
            XVal::Num((n - l.entries.len()) as f64)
        }
        "leveledlistreplaceform" => {
            let (Some(old), Some(new)) = (form(args, 1), form(args, 2)) else { return Some(Ok(zero)) };
            for e in l.entries.iter_mut().filter(|e| e.1 == old) {
                e.1 = new;
            }
            zero
        }
        "leveledlistclear" => {
            l.entries.clear();
            zero
        }
        "removenthlevitem" => {
            match idx(1).filter(|&i| i < n) {
                Some(i) => {
                    l.entries.remove(i);
                }
                None => return Some(Ok(zero)),
            }
            zero
        }
        "setnthlevitem" | "setnthlevitemcount" | "setnthlevitemlevel" => {
            let Some(e) = idx(1).and_then(|i| l.entries.get_mut(i)) else { return Some(Ok(zero)) };
            match name {
                "setnthlevitem" => match form(args, 2) {
                    Some(new) => e.1 = new,
                    None => return Some(Ok(zero)),
                },
                "setnthlevitemcount" => e.2 = num(args, 2, 1.0).clamp(0.0, f64::from(u16::MAX)) as u16,
                _ => e.0 = num(args, 2, 1.0).clamp(0.0, f64::from(u16::MAX)) as u16,
            }
            zero
        }
        _ => return None,
    };
    // A setter that changed nothing (a remove of a form the list does not hold, a
    // clear of an empty list) stores nothing: the list reads the same either way, and
    // storing it would copy the list and, for an actor list, mark every placed actor's
    // inventory source for a refresh.
    if before.as_ref() != Some(&l) {
        g.set_lev_list(f, l);
    }
    Some(Ok(v))
}

#[cfg(test)]
mod actor_addition_tests {
    use super::*;
    use fnv_game::common::*;
    use fnv_game::{game::GameConfig, GameData};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    struct Fixture { data: GameData, forms: FormStore, refs: RefTable }

    fn fixture() -> Fixture {
        let actor = |sig: &[u8; 4], id: u32, name: &str, carried: u32| record(sig, 0, id, &[
            sub(b"EDID", z(name)), sub(b"CNTO", [carried.to_le_bytes(), 1i32.to_le_bytes()].concat()),
        ]);
        let list = |sig: &[u8; 4], id: u32, name: &str, item: u32| record(sig, 0, id, &[
            sub(b"EDID", z(name)), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]),
            sub(b"LVLO", [1u16.to_le_bytes().to_vec(), vec![0; 2], item.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat()),
        ]);
        let placed = |id: u32| record(b"ACRE", 0, id, &[sub(b"NAME", 0x831u32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
        let placed_npc = record(b"ACHR", 0, 0xA21, &[sub(b"NAME", 0x821u32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
        let cell = [record(b"CELL", 0, 0xA00, &[sub(b"DATA", vec![1])]),
            group(0xA00u32.to_le_bytes(), 6, &group(0xA00u32.to_le_bytes(), 9, &[placed(0xA11), placed(0xA12), placed(0xA13), placed_npc].concat()))].concat();
        let bytes = [tes4(),
            top(b"NPC_", &[actor(b"NPC_", 0x801, "InitialNPC", 0x901), actor(b"NPC_", 0x802, "AddedNPC", 0x902)].concat()),
            top(b"CREA", &[actor(b"CREA", 0x811, "InitialCreature", 0x901), actor(b"CREA", 0x812, "AddedCreature", 0x902)].concat()),
            top(b"LVLN", &[list(b"LVLN", 0x821, "NPCTiers", 0x801), list(b"LVLN", 0x822, "NestedNPC", 0x802)].concat()),
            top(b"LVLC", &[list(b"LVLC", 0x831, "CreatureTiers", 0x811), list(b"LVLC", 0x832, "NestedCreature", 0x812)].concat()),
            top(b"MISC", &[record(b"MISC", 0, 0x901, &[sub(b"EDID", z("InitialItem"))]), record(b"MISC", 0, 0x902, &[sub(b"EDID", z("AddedItem"))])].concat()),
            top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
        ].concat();
        let plugins = [Plugin::parse(&bytes, "ActorAdditions.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
        Fixture { data, forms, refs }
    }

    fn game(f: &Fixture) -> Game<'_> {
        Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
    }

    fn source(g: &mut Game, text: &str) {
        let (unit, _) = g.compile_statements(text, "ActorAdditions.esm", "SCPT").unwrap();
        assert!(g.run_statements(unit, Default::default()));
    }

    fn selected(g: &Game, list: u32, level: u16) -> Option<FormId> {
        g.runtime_template_source(FormId(list), FormId(0xA01), fnv_sim::zones::LevelAt::plain(level), |_| false).map(|(id, _)| id)
    }

    #[test]
    fn mod_source_additions_reach_level_selection_nested_lists_and_created_inventory() {
        let f = fixture();
        for (command, list, initial, added, nested) in [
            ("AddNPCToLeveledList", 0x821, 0x801, 0x802, "NestedNPC"),
            ("AddCreatureToLeveledList", 0x831, 0x811, 0x812, "NestedCreature"),
        ] {
            let mut g = game(&f);
            assert_eq!(selected(&g, list, 5), Some(FormId(initial)));
            let name = if list == 0x821 { "NPCTiers" } else { "CreatureTiers" };
            source(&mut g, &format!("{command} {name} {nested} 5\n"));
            assert_eq!(selected(&g, list, 4), Some(FormId(initial)));
            assert_eq!(selected(&g, list, 5), Some(FormId(added)));
            g.player.level = Some(5);
            let reference = g.create_at(FormId(list), None, [0.0; 3], [0.0; 3]).unwrap();
            assert_eq!(g.world.inventory_mut(reference).unwrap().count(FormId(0x902)), 1);
            assert_eq!(g.world.inventory_mut(reference).unwrap().count(FormId(0x901)), 0);
            assert_eq!(g.lev_list(FormId(list)).unwrap().entries.len(), 2);
        }
    }

    #[test]
    fn invalid_forms_levels_and_missing_arguments_leave_lists_unchanged() {
        let f = fixture(); let mut g = game(&f);
        for name in ["addnpctoleveledlist", "addcreaturetoleveledlist"] {
            let list = if name == "addnpctoleveledlist" { 0x821 } else { 0x831 };
            let actor = if name == "addnpctoleveledlist" { 0x802 } else { 0x812 };
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                call(&mut g, name, &[XVal::Ref(list), XVal::Ref(actor), XVal::Num(bad)]).unwrap().unwrap();
            }
            for (bad_list, bad_actor) in [(0, actor), (0x901, actor), (list, 0), (list, 0x901), (list, if actor == 0x802 { 0x812 } else { 0x802 })] {
                call(&mut g, name, &[XVal::Ref(bad_list), XVal::Ref(bad_actor), XVal::Num(5.0)]).unwrap().unwrap();
            }
            call(&mut g, name, &[XVal::Ref(list), XVal::Ref(actor)]).unwrap().unwrap();
        }
        assert!(g.forms.actor_list_additions.is_empty());
        assert!(g.other.lev_actors.is_empty());
        // Level 0 clamps to 1; 70000 wraps to 4464; 65535 and -1 wrap to 65535 [observed: w6d7_35].
        for (name, list, actor) in [("addnpctoleveledlist", 0x821, 0x802), ("addcreaturetoleveledlist", 0x831, 0x812)] {
            for (lvl, want) in [(0.0, 1u16), (65535.0, 65535), (70000.0, 4464), (-1.0, 65535)] {
                call(&mut g, name, &[XVal::Ref(list), XVal::Ref(actor), XVal::Num(lvl)]).unwrap().unwrap();
                assert_eq!(g.forms.actor_list_additions[&FormId(list)].last().unwrap().0, want);
            }
        }
    }

    #[test]
    fn saved_additions_survive_roundtrip_without_saving_transient_list_edits() {
        let f = fixture(); let mut g = game(&f);
        source(&mut g, "AddNPCToLeveledList NPCTiers AddedNPC 5\nAddCreatureToLeveledList CreatureTiers AddedCreature 5\n");
        call(&mut g, "setchancenone", &[XVal::Ref(0x821), XVal::Num(100.0)]).unwrap().unwrap();
        assert_eq!(selected(&g, 0x821, 5), None);
        let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
        let saved: fnv_game::game::GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
        assert_eq!(selected(&back, 0x821, 5), Some(FormId(0x802)));
        assert_eq!(selected(&back, 0x831, 5), Some(FormId(0x812)));
        assert_eq!(back.lev_list(FormId(0x821)).unwrap().chance_none, 0);
        assert!(back.other.lev_actors.is_empty());
        assert_eq!(selected(&game(&f), 0x821, 5), Some(FormId(0x801)));
    }

    #[test]
    fn cold_placed_inventories_follow_additions_while_generated_contents_survive() {
        let f = fixture(); let mut g = game(&f);
        g.player.level = Some(5);
        assert_eq!(g.world.item_count(FormId(0xA11), FormId(0x901)).unwrap(), 1);
        source(&mut g, "AddCreatureToLeveledList CreatureTiers AddedCreature 5\n");
        assert_eq!(g.world.item_count(FormId(0xA11), FormId(0x901)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(0xA12), FormId(0x902)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(0xA12), FormId(0x901)).unwrap(), 0);
        let saved = g.checked_snapshot().unwrap();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
        assert_eq!(back.world.item_count(FormId(0xA11), FormId(0x901)).unwrap(), 1);
        assert_eq!(back.world.item_count(FormId(0xA13), FormId(0x902)).unwrap(), 1);
    }

    /// A script that edits actor lists over and over (Mojave Wildlife's start script edits
    /// every LVLC of the load order) walks the placed actors once, when its run ends, and
    /// the cold inventories still follow every edit.
    #[test]
    fn a_run_of_actor_list_edits_walks_the_placed_actors_once() {
        let f = fixture(); let mut g = game(&f);
        g.player.level = Some(5);
        let walks = g.actor_source_walks;
        source(&mut g, &"AddCreatureToLeveledList CreatureTiers AddedCreature 5\nLeveledListAddForm NPCTiers NestedNPC 5 1 0\n".repeat(20));
        assert_eq!(g.actor_source_walks - walks, 1, "one walk for the whole run");
        assert!(!g.actor_sources_stale);
        assert_eq!(g.world.item_count(FormId(0xA12), FormId(0x902)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(0xA12), FormId(0x901)).unwrap(), 0);
    }

    /// Any other command in the same run sees the sources brought up to date first: it
    /// may read a cold actor's inventory. The list functions themselves never do.
    #[test]
    fn another_command_after_list_edits_settles_the_sources_first() {
        let f = fixture(); let mut g = game(&f);
        let walks = g.actor_source_walks;
        source(&mut g, "AddCreatureToLeveledList CreatureTiers AddedCreature 5\nGetNumLevItems CreatureTiers\nGetRandomPercent\nAddCreatureToLeveledList CreatureTiers AddedCreature 6\n");
        assert_eq!(g.actor_source_walks - walks, 2, "before GetRandomPercent, and at the end; not before GetNumLevItems");
        assert!(edits_lists_only("GetNumLevItems") && edits_lists_only("addcreaturetoleveledlist"));
        assert!(!edits_lists_only("getrandompercent") && !edits_lists_only("additem"));
    }

    /// The lookups mods wrap around each list edit (EditorIDToFormID on the list and the
    /// actor) read no source, so a run of them between the edits still walks the placed
    /// actors once; a command that may read one still settles first.
    #[test]
    fn lookups_between_list_edits_do_not_walk_the_placed_actors() {
        let f = fixture(); let mut g = game(&f);
        let walks = g.actor_source_walks;
        let line = "LeveledListAddForm NPCTiers NestedNPC 5 1 0\nEditorIDToFormID \"NPCTiers\"\nGetModIndex \"Nothing.esp\"\n";
        source(&mut g, &line.repeat(20));
        assert_eq!(g.actor_source_walks - walks, 1, "one walk for the whole run, at its end");
        assert!(keeps_actor_sources("EditorIDToFormID") && keeps_actor_sources("ar_Append") && keeps_actor_sources("GetNumLevItems"));
        assert!(!keeps_actor_sources("GetRandomPercent") && !keeps_actor_sources("additem") && !keeps_actor_sources("getitemcount"));
    }

    /// Outside a script (the console, a direct call) an edit takes effect at once, as before.
    #[test]
    fn an_edit_outside_a_script_refreshes_at_once() {
        let f = fixture(); let mut g = game(&f);
        let walks = g.actor_source_walks;
        call(&mut g, "addcreaturetoleveledlist", &[XVal::Ref(0x831), XVal::Ref(0x812), XVal::Num(5.0)]).unwrap().unwrap();
        assert_eq!(g.actor_source_walks - walks, 1);
        assert!(!g.actor_sources_stale);
    }

    /// A setter that changes nothing stores no copy of the list and walks no actors.
    #[test]
    fn a_setter_that_changes_nothing_stores_nothing() {
        let f = fixture(); let mut g = game(&f);
        let walks = g.actor_source_walks;
        let removed = call(&mut g, "leveledlistremoveform", &[XVal::Ref(0x831), XVal::Ref(0x812)]).unwrap().unwrap();
        assert!(matches!(removed, XVal::Num(n) if n == 0.0));
        call(&mut g, "setchancenone", &[XVal::Ref(0x821), XVal::Num(0.0)]).unwrap().unwrap();
        assert!(g.other.lev_actors.is_empty());
        assert_eq!(g.actor_source_walks, walks);
        // A remove that takes something out still stores and refreshes.
        let removed = call(&mut g, "leveledlistremoveform", &[XVal::Ref(0x831), XVal::Ref(0x811)]).unwrap().unwrap();
        assert!(matches!(removed, XVal::Num(n) if n == 1.0));
        assert_eq!(g.lev_list(FormId(0x831)).unwrap().entries.len(), 0);
        assert_eq!(g.actor_source_walks - walks, 1);
    }

    #[test]
    fn permanent_append_does_not_save_an_earlier_session_clear() {
        let f = fixture(); let mut g = game(&f);
        call(&mut g, "leveledlistclear", &[XVal::Ref(0x821)]).unwrap().unwrap();
        source(&mut g, "AddNPCToLeveledList NPCTiers AddedNPC 5\n");
        assert_eq!(g.lev_list(FormId(0x821)).unwrap().entries.len(), 1);
        let saved = g.checked_snapshot().unwrap();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
        assert_eq!(back.lev_list(FormId(0x821)).unwrap().entries.len(), 2);
        // LeveledListAddForm accepts above-player-level entries on LVLN [observed: w6d7_36].
        let before = g.lev_list(FormId(0x821)).unwrap().entries.len();
        call(&mut g, "leveledlistaddform", &[XVal::Ref(0x821), XVal::Ref(0x802), XVal::Num(50.0), XVal::Num(1.0), XVal::Num(1.0)]).unwrap().unwrap();
        assert_eq!(g.lev_list(FormId(0x821)).unwrap().entries.len(), before + 1);
        assert_eq!(selected(&back, 0x821, 1), Some(FormId(0x801)));
        assert_eq!(selected(&back, 0x821, 5), Some(FormId(0x802)));
    }

    #[test]
    fn unrelated_actor_list_edits_preserve_an_ordinary_actors_carried_extras_on_resurrection() {
        let f = fixture();
        for edit in [None, Some("AddNPCToLeveledList NPCTiers AddedNPC 5\n"), Some("AddCreatureToLeveledList CreatureTiers AddedCreature 5\n")] {
            let mut g = game(&f);
            let actor = g.create_at(FormId(0x801), None, [0.0; 3], [0.0; 3]).unwrap();
            g.world.inventory_mut(actor).unwrap().add(FormId(0x902), 3);
            assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 1);
            assert_eq!(g.world.item_count(actor, FormId(0x902)).unwrap(), 3);
            if let Some(edit) = edit { source(&mut g, edit); }
            g.extra.entry(actor).or_default().dead = true;
            g.resurrect(actor, false);
            assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 1, "{edit:?}");
            assert_eq!(g.world.item_count(actor, FormId(0x902)).unwrap(), 3, "{edit:?}");
            assert!(!g.is_dead(actor));
        }
    }

    #[test]
    fn an_edited_list_in_the_actors_inventory_chain_still_regenerates_its_selected_inventory() {
        let f = fixture();
        for (list, edit) in [(0x821, "AddNPCToLeveledList NPCTiers AddedNPC 5\n"), (0x831, "AddCreatureToLeveledList CreatureTiers AddedCreature 5\n")] {
            let mut g = game(&f);
            g.player.level = Some(5);
            let actor = g.create_at(FormId(list), None, [0.0; 3], [0.0; 3]).unwrap();
            g.world.inventory_mut(actor).unwrap().add(FormId(0x902), 3);
            assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 1);
            source(&mut g, edit);
            g.extra.entry(actor).or_default().dead = true;
            g.resurrect(actor, false);
            assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 0);
            assert_eq!(g.world.item_count(actor, FormId(0x902)).unwrap(), 1);
        }
    }

    #[test]
    fn rerolled_actor_inventory_sources_follow_reference_lifetime_through_save_and_reset() {
        let f = fixture();
        for (list, placed, selected, edit) in [
            (0x821, 0xA21, 0x802, "AddNPCToLeveledList NPCTiers AddedNPC 5\n"),
            (0x831, 0xA11, 0x812, "AddCreatureToLeveledList CreatureTiers AddedCreature 5\n"),
        ] {
            for created in [false, true] {
                let mut g = game(&f);
                g.player.level = Some(5);
                let actor = if created {
                    g.create_at(FormId(list), None, [0.0; 3], [0.0; 3]).unwrap()
                } else { FormId(placed) };
                assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 1);
                g.world.inventory_mut(actor).unwrap().add(FormId(0x902), 3);
                source(&mut g, edit);
                g.extra.entry(actor).or_default().dead = true;
                g.resurrect(actor, false);
                assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 0, "created={created}");
                assert_eq!(g.world.item_count(actor, FormId(0x902)).unwrap(), 1, "created={created}");
                let saved = g.checked_snapshot().unwrap();
                assert_eq!(saved.sim.created_inventory_sources.get(&actor).copied(), created.then_some(FormId(selected)));
                let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
                let mut back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
                assert!(back.world.reset_inventory(actor).unwrap());
                assert_eq!(back.world.item_count(actor, FormId(0x901)).unwrap(), 0, "created={created}");
                assert_eq!(back.world.item_count(actor, FormId(0x902)).unwrap(), 1, "created={created}");
            }
        }
    }

    #[test]
    fn restored_placed_source_metadata_tracks_saved_edits_without_regenerating_existing_contents() {
        let f = fixture();
        for (list, placed, edit) in [
            (0x821, 0xA21, "AddNPCToLeveledList NPCTiers AddedNPC 5\n"),
            (0x831, 0xA11, "AddCreatureToLeveledList CreatureTiers AddedCreature 5\n"),
        ] {
            for created in [false, true] {
                let mut g = game(&f);
                g.player.level = Some(5);
                let actor = if created { g.create_at(FormId(list), None, [0.0; 3], [0.0; 3]).unwrap() }
                    else { FormId(placed) };
                assert_eq!(g.world.item_count(actor, FormId(0x901)).unwrap(), 1);
                g.world.inventory_mut(actor).unwrap().add(FormId(0x902), 3);
                source(&mut g, edit);
                let saved = g.checked_snapshot().unwrap();
                let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
                let mut back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
                assert_eq!(back.world.item_count(actor, FormId(0x901)).unwrap(), 1, "contents survive restore: created={created}");
                assert_eq!(back.world.item_count(actor, FormId(0x902)).unwrap(), 3, "extras survive restore: created={created}");
                assert!(back.world.reset_inventory(actor).unwrap());
                assert_eq!(back.world.item_count(actor, FormId(0x901)).unwrap(), i32::from(created), "created={created}");
                assert_eq!(back.world.item_count(actor, FormId(0x902)).unwrap(), i32::from(!created), "created={created}");
            }
        }
    }
}

#[cfg(test)]
mod pinned_picks_tests {
    use super::*;
    use fnv_game::common::*;
    use fnv_game::{game::GameConfig, GameData};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};
    use std::collections::BTreeSet;

    const ALPHA_TOKEN: u32 = 0x951;
    const BETA_TOKEN: u32 = 0x952;
    const ALPHA_CRITTER: u32 = 0x851;
    const BETA_CRITTER: u32 = 0x852;
    const SELECTIVE_HOST: u32 = 0x853;
    const ALPHA_CITIZEN: u32 = 0x861;
    const BETA_CITIZEN: u32 = 0x862;
    const CRITTER_POOL: u32 = 0x871;
    const CITIZEN_POOL: u32 = 0x872;
    const LOOT_POOL: u32 = 0x873;
    const CELL_ALPHA: u32 = 0xB01;
    const CELL_BETA: u32 = 0xB02;
    const LOADED_CRITTER: u32 = 0xB11;
    const LOADED_CITIZEN: u32 = 0xB12;
    const LOADED_SELECTIVE: u32 = 0xB13;
    const RESPAWN_CRITTER: u32 = 0xB14;
    const COLD_CRITTER: u32 = 0xB21;
    const COLD_CITIZEN: u32 = 0xB22;

    const FLAG_RESPAWN: u32 = 1 << 3;
    const FLAG_NO_HEAD: u32 = 1 << 15;
    const FLAG_NOT_PUSHABLE: u32 = 1 << 27;
    const TPLT_MODEL: u16 = 1 << 6;
    const TPLT_INVENTORY: u16 = 1 << 8;

    struct Fixture {
        data: GameData,
        forms: FormStore,
        refs: RefTable,
    }

    fn acbs(flags: u32, template_flags: u16) -> Vec<u8> {
        let mut b = vec![0u8; 24];
        b[0..4].copy_from_slice(&flags.to_le_bytes());
        b[8..10].copy_from_slice(&1u16.to_le_bytes());
        b[22..24].copy_from_slice(&template_flags.to_le_bytes());
        b
    }

    fn lvlo(level: u16, form: u32) -> Vec<u8> {
        [
            level.to_le_bytes().to_vec(),
            vec![0; 2],
            form.to_le_bytes().to_vec(),
            1u16.to_le_bytes().to_vec(),
            vec![0; 2],
        ]
        .concat()
    }

    fn cell_block(cell_id: u32, edid: &str, placed: &[Vec<u8>]) -> Vec<u8> {
        let refs: Vec<u8> = placed.concat();
        [
            record(b"CELL", 0, cell_id, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]),
            group(cell_id.to_le_bytes(), 6, &group(cell_id.to_le_bytes(), 9, &refs)),
        ]
        .concat()
    }

    fn fixture() -> Fixture {
        let actor = |sig: &[u8; 4], id: u32, edid: &str, full: &str, flags: u32, tplt: Option<(u32, u16)>, item: Option<u32>| {
            let mut subs = vec![
                sub(b"EDID", z(edid)),
                sub(b"FULL", z(full)),
                sub(b"ACBS", acbs(flags, tplt.map_or(0, |(_, tf)| tf))),
            ];
            if let Some((t, _)) = tplt {
                subs.push(sub(b"TPLT", t.to_le_bytes().to_vec()));
            }
            if let Some(carried) = item {
                subs.push(sub(b"CNTO", [carried.to_le_bytes(), 1i32.to_le_bytes()].concat()));
            }
            record(sig, 0, id, &subs)
        };
        let list = |sig: &[u8; 4], id: u32, edid: &str, entry: u32| {
            record(
                sig,
                0,
                id,
                &[sub(b"EDID", z(edid)), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", lvlo(1, entry))],
            )
        };
        let placed = |sig: &[u8; 4], id: u32, base: u32| {
            record(sig, 0, id, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
        };
        let cell_alpha = cell_block(
            CELL_ALPHA,
            "CellAlpha",
            &[
                placed(b"ACRE", LOADED_CRITTER, CRITTER_POOL),
                placed(b"ACHR", LOADED_CITIZEN, CITIZEN_POOL),
                placed(b"ACRE", LOADED_SELECTIVE, SELECTIVE_HOST),
                placed(b"ACRE", RESPAWN_CRITTER, CRITTER_POOL),
            ],
        );
        let cell_beta = cell_block(
            CELL_BETA,
            "CellBeta",
            &[
                placed(b"ACRE", COLD_CRITTER, CRITTER_POOL),
                placed(b"ACHR", COLD_CITIZEN, CITIZEN_POOL),
            ],
        );
        let bytes = [
            tes4(),
            top(
                b"MISC",
                &[
                    record(b"MISC", 0, ALPHA_TOKEN, &[sub(b"EDID", z("AlphaToken"))]),
                    record(b"MISC", 0, BETA_TOKEN, &[sub(b"EDID", z("BetaToken"))]),
                ]
                .concat(),
            ),
            top(
                b"NPC_",
                &[
                    actor(b"NPC_", ALPHA_CITIZEN, "AlphaCitizen", "Alpha Citizen", FLAG_RESPAWN, None, Some(ALPHA_TOKEN)),
                    actor(b"NPC_", BETA_CITIZEN, "BetaCitizen", "Beta Citizen", FLAG_RESPAWN, None, Some(BETA_TOKEN)),
                ]
                .concat(),
            ),
            top(
                b"CREA",
                &[
                    actor(
                        b"CREA",
                        ALPHA_CRITTER,
                        "AlphaCritter",
                        "Alpha Critter",
                        FLAG_RESPAWN | FLAG_NOT_PUSHABLE | FLAG_NO_HEAD,
                        None,
                        Some(ALPHA_TOKEN),
                    ),
                    actor(b"CREA", BETA_CRITTER, "BetaCritter", "Beta Critter", FLAG_RESPAWN, None, Some(BETA_TOKEN)),
                    actor(
                        b"CREA",
                        SELECTIVE_HOST,
                        "SelectiveHost",
                        "Selective Host",
                        0,
                        Some((CRITTER_POOL, TPLT_MODEL | TPLT_INVENTORY)),
                        None,
                    ),
                ]
                .concat(),
            ),
            top(b"LVLN", &list(b"LVLN", CITIZEN_POOL, "CitizenPool", ALPHA_CITIZEN)),
            top(b"LVLC", &list(b"LVLC", CRITTER_POOL, "CritterPool", ALPHA_CRITTER)),
            top(b"LVLI", &list(b"LVLI", LOOT_POOL, "LootPool", ALPHA_TOKEN)),
            top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell_alpha, cell_beta].concat()))),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "PinnedPicks.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
        Fixture { data, forms, refs }
    }

    fn game(f: &Fixture) -> Game<'_> {
        Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
    }

    fn run(g: &mut Game, text: &str) {
        let (unit, _) = g.compile_statements(text, "PinnedPicks.esm", "SCPT").unwrap();
        assert!(g.run_statements(unit, Default::default()));
    }

    #[test]
    fn loaded_leveled_creature_and_npc_keep_initial_pick_after_list_edit() {
        let f = fixture();
        let mut g = game(&f);
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA)]));

        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));
        assert_eq!(g.world.item_count(FormId(LOADED_CRITTER), FormId(ALPHA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(LOADED_CITIZEN), FormId(ALPHA_TOKEN)).unwrap(), 1);

        // Replace both pools' entries after CellAlpha is loaded.
        run(
            &mut g,
            "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n\
             LeveledListReplaceForm CitizenPool AlphaCitizen BetaCitizen\n",
        );

        // Already-loaded actors keep their initial pick across name, template, voice, and items.
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));
        assert_eq!(g.voice_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));
        assert_eq!(g.template_source_id(FormId(CRITTER_POOL), FormId(LOADED_CRITTER), |d| d.template_stats), Some(FormId(ALPHA_CRITTER)));
        assert_eq!(g.template_source_id(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN), |d| d.template_stats), Some(FormId(ALPHA_CITIZEN)));

        // Cold cell actors pick the newly edited list entries.
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(COLD_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(COLD_CITIZEN)), FormId(BETA_CITIZEN));
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA), FormId(CELL_BETA)]));
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(COLD_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(COLD_CITIZEN)), FormId(BETA_CITIZEN));
        assert_eq!(g.world.item_count(FormId(COLD_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(COLD_CITIZEN), FormId(BETA_TOKEN)).unwrap(), 1);

        // SetChanceNone 100 and LeveledListClear keep already-loaded actors alive and consistent.
        run(
            &mut g,
            "SetChanceNone CritterPool 100\n\
             SetChanceNone CitizenPool 100\n\
             LeveledListClear CritterPool\n\
             LeveledListClear CitizenPool\n",
        );
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(COLD_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(COLD_CITIZEN)), FormId(BETA_CITIZEN));

        // Restore live pools to Beta entries for resurrection and cell-reset tests.
        run(
            &mut g,
            "SetChanceNone CritterPool 0\n\
             SetChanceNone CitizenPool 0\n\
             LeveledListAddForm CritterPool BetaCritter 1 1 0\n\
             LeveledListAddForm CitizenPool BetaCitizen 1 1 0\n",
        );

        // ResurrectActor 1 keeps the existing pinned pick intact.
        for r in [FormId(LOADED_CRITTER), FormId(LOADED_CITIZEN)] {
            g.extra.entry(r).or_default().dead = true;
            g.resurrect_actor(r, true);
        }
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));

        // ResurrectActor 0 evicts the old seed and rerolls from the live edited list.
        for r in [FormId(LOADED_CRITTER), FormId(LOADED_CITIZEN)] {
            g.extra.entry(r).or_default().dead = true;
            g.resurrect_actor(r, false);
        }
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(BETA_CITIZEN));
        assert_eq!(g.world.item_count(FormId(LOADED_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(LOADED_CITIZEN), FormId(BETA_TOKEN)).unwrap(), 1);

        // Cell reset unpins and recreates a dead respawning actor from the live edited list.
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(RESPAWN_CRITTER)), FormId(ALPHA_CRITTER));
        g.extra.entry(FormId(RESPAWN_CRITTER)).or_default().dead = true;
        g.set_loaded(BTreeSet::new());
        g.forms.expired_cells_full.insert(FormId(CELL_ALPHA));
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA)]));
        assert!(!g.is_dead(FormId(RESPAWN_CRITTER)));
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(RESPAWN_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g.world.item_count(FormId(RESPAWN_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(RESPAWN_CRITTER), FormId(ALPHA_TOKEN)).unwrap(), 0);
    }

    #[test]
    fn pinned_picks_preserve_selective_template_flags_7380() {
        let f = fixture();
        let mut g = game(&f);
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA)]));

        // SelectiveHost only sets Model/Animation and Inventory flags on TPLT = CritterPool.
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_model), Some(FormId(ALPHA_CRITTER)));
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_inventory), Some(FormId(ALPHA_CRITTER)));
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_stats), Some(FormId(SELECTIVE_HOST)));
        assert_eq!(g.display_base(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE)), FormId(SELECTIVE_HOST));

        run(&mut g, "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n");

        // Flagged groups follow the pinned AlphaCritter; unflagged groups stay on SelectiveHost.
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_model), Some(FormId(ALPHA_CRITTER)));
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_inventory), Some(FormId(ALPHA_CRITTER)));
        assert_eq!(g.template_source_id(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE), |d| d.template_stats), Some(FormId(SELECTIVE_HOST)));
        assert_eq!(g.display_base(FormId(SELECTIVE_HOST), FormId(LOADED_SELECTIVE)), FormId(SELECTIVE_HOST));

        let flags = g.runtime_minor_flags(
            FormId(SELECTIVE_HOST),
            g.pick_seed(FormId(LOADED_SELECTIVE)),
            g.leveled_at(FormId(LOADED_SELECTIVE)),
        );
        assert!(flags.not_pushable && flags.no_head, "model flags stay on pinned AlphaCritter");
    }

    #[test]
    fn created_actor_keeps_initial_pick_after_list_edit() {
        let f = fixture();
        let mut g = game(&f);

        let created_crea = g.create_at(FormId(CRITTER_POOL), Some(FormId(CELL_ALPHA)), [0.0; 3], [0.0; 3]).unwrap();
        let created_npc = g.create_at(FormId(CITIZEN_POOL), Some(FormId(CELL_ALPHA)), [0.0; 3], [0.0; 3]).unwrap();
        assert_eq!(g.display_base(FormId(CRITTER_POOL), created_crea), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), created_npc), FormId(ALPHA_CITIZEN));
        assert_eq!(g.world.item_count(created_crea, FormId(ALPHA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(created_npc, FormId(ALPHA_TOKEN)).unwrap(), 1);

        run(
            &mut g,
            "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n\
             LeveledListReplaceForm CitizenPool AlphaCitizen BetaCitizen\n",
        );

        // Previously created actors keep their initial pick.
        assert_eq!(g.display_base(FormId(CRITTER_POOL), created_crea), FormId(ALPHA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), created_npc), FormId(ALPHA_CITIZEN));
        assert_eq!(g.voice_base(FormId(CITIZEN_POOL), created_npc), FormId(ALPHA_CITIZEN));

        // Newly created actors after the edit roll the live edited list.
        let later_crea = g.create_at(FormId(CRITTER_POOL), Some(FormId(CELL_ALPHA)), [0.0; 3], [0.0; 3]).unwrap();
        let later_npc = g.create_at(FormId(CITIZEN_POOL), Some(FormId(CELL_ALPHA)), [0.0; 3], [0.0; 3]).unwrap();
        assert_eq!(g.display_base(FormId(CRITTER_POOL), later_crea), FormId(BETA_CRITTER));
        assert_eq!(g.display_base(FormId(CITIZEN_POOL), later_npc), FormId(BETA_CITIZEN));
        assert_eq!(g.world.item_count(later_crea, FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(later_npc, FormId(BETA_TOKEN)).unwrap(), 1);
    }

    #[test]
    fn session_carries_lev_actors_and_lev_flags_across_take_put_session() {
        let f = fixture();
        let mut g = game(&f);

        run(
            &mut g,
            "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n\
             LeveledListReplaceForm CitizenPool AlphaCitizen BetaCitizen\n\
             SetLeveledListFlags LootPool 7\n",
        );
        assert!(g.other.lev_actors.contains_key(&FormId(CRITTER_POOL)));
        assert!(g.other.lev_actors.contains_key(&FormId(CITIZEN_POOL)));
        assert_eq!(g.other.lev_flags.get(&FormId(LOOT_POOL)), Some(&7));

        let session = g.take_session();

        // A freshly restored game from a save with no pins (an older save), CellAlpha in
        // loaded_cells: before put_session its unpinned actors read the plugin's lists.
        let mut g2 = game(&f);
        g2.loaded_cells.insert(FormId(CELL_ALPHA));
        assert!(g2.pinned_actor_picks().is_empty(), "no pins before put_session");
        assert_eq!(g2.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(ALPHA_CRITTER));
        let gen_before = g2.actor_picks_gen();

        g2.put_session(session);
        assert!(g2.actor_picks_gen() > gen_before);
        assert!(g2.other.lev_actors.contains_key(&FormId(CRITTER_POOL)));
        assert!(g2.other.lev_actors.contains_key(&FormId(CITIZEN_POOL)));
        assert_eq!(g2.other.lev_flags.get(&FormId(LOOT_POOL)), Some(&7));
        assert_eq!(g2.lev_list(FormId(LOOT_POOL)).unwrap().flags, 7);

        // put_session pinned the loaded actors from the session's edited lists (Beta) and
        // refreshed their inventory sources.
        assert_eq!(g2.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(g2.display_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(BETA_CITIZEN));
        assert_eq!(g2.world.item_count(FormId(LOADED_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g2.world.item_count(FormId(LOADED_CITIZEN), FormId(BETA_TOKEN)).unwrap(), 1);
        assert_eq!(g2.world.item_count(FormId(COLD_CRITTER), FormId(BETA_TOKEN)).unwrap(), 1);
    }

    /// The pins of `r`'s current seed for `list`.
    fn pinned(g: &Game, r: u32, list: u32) -> Option<Option<FormId>> {
        g.pinned_actor_picks().get(&g.pick_seed(FormId(r))).and_then(|m| m.get(&FormId(list))).copied()
    }

    /// #8384 on a reload: the save holds the loaded actors' pins, so lists a script edits
    /// before the load (a start-menu block, carried in the session) leave each actor's
    /// body, name, stats, voice and carried items on the one pick its saved items came
    /// from. A save without the field (an older one) still loads, its loaded actors pinned
    /// from the lists as they stand at the load.
    #[test]
    fn saved_pins_keep_items_and_body_on_one_pick_across_a_reload() {
        let f = fixture();
        let mut g = game(&f);
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA)]));
        assert_eq!(g.world.item_count(FormId(LOADED_CRITTER), FormId(ALPHA_TOKEN)).unwrap(), 1);
        assert_eq!(g.world.item_count(FormId(LOADED_CITIZEN), FormId(ALPHA_TOKEN)).unwrap(), 1);

        // Saved, through JSON as a save file is, before any list edit.
        let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
        let saved: fnv_game::game::GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let saved_pick = |r: u32, list: u32| saved.actor_picks.get(&FormId(r)).and_then(|m| m.get(&FormId(list))).copied();
        assert_eq!(saved_pick(LOADED_CRITTER, CRITTER_POOL), Some(Some(FormId(ALPHA_CRITTER))));
        assert_eq!(saved_pick(LOADED_CITIZEN, CITIZEN_POOL), Some(Some(FormId(ALPHA_CITIZEN))));
        assert!(!saved.actor_picks.contains_key(&FormId(COLD_CRITTER)), "never loaded, never pinned");

        // The lists are edited before the load; the session carries the edits into it.
        run(
            &mut g,
            "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n\
             LeveledListReplaceForm CitizenPool AlphaCitizen BetaCitizen\n",
        );
        let session = g.take_session();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
        back.put_session(session);
        assert!(back.other.lev_actors.contains_key(&FormId(CRITTER_POOL)));
        assert!(back.other.lev_actors.contains_key(&FormId(CITIZEN_POOL)));

        for (pool, r, alpha) in [(CRITTER_POOL, LOADED_CRITTER, ALPHA_CRITTER), (CITIZEN_POOL, LOADED_CITIZEN, ALPHA_CITIZEN)] {
            let (pool, r, alpha) = (FormId(pool), FormId(r), FormId(alpha));
            assert_eq!(back.display_base(pool, r), alpha, "{r}: name");
            assert_eq!(back.template_source_id(pool, r, |d| d.template_stats), Some(alpha), "{r}: stats");
            assert_eq!(back.template_source_id(pool, r, |d| d.template_model), Some(alpha), "{r}: body");
            assert_eq!(back.template_source_id(pool, r, |d| d.template_inventory), Some(alpha), "{r}: item source");
            assert_eq!(back.world.item_count(r, FormId(ALPHA_TOKEN)).unwrap(), 1, "{r}: saved items");
            assert_eq!(back.world.item_count(r, FormId(BETA_TOKEN)).unwrap(), 0, "{r}: saved items");
            // Carried items rolled again come from the same pick.
            assert!(back.world.reset_inventory(r).unwrap());
            assert_eq!(back.world.item_count(r, FormId(ALPHA_TOKEN)).unwrap(), 1, "{r}: rerolled items");
            assert_eq!(back.world.item_count(r, FormId(BETA_TOKEN)).unwrap(), 0, "{r}: rerolled items");
        }
        assert_eq!(back.voice_base(FormId(CITIZEN_POOL), FormId(LOADED_CITIZEN)), FormId(ALPHA_CITIZEN));
        // An actor the save holds no pin for reads the edited lists.
        assert_eq!(back.display_base(FormId(CRITTER_POOL), FormId(COLD_CRITTER)), FormId(BETA_CRITTER));
        assert_eq!(back.display_base(FormId(CITIZEN_POOL), FormId(COLD_CITIZEN)), FormId(BETA_CITIZEN));

        // The same save without the field: it loads, and its loaded actors are pinned from
        // the edited lists at the load.
        let mut older: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(older.as_object_mut().unwrap().remove("actor_picks").is_some());
        let older: fnv_game::game::GameSnapshot = serde_json::from_value(older).unwrap();
        assert!(older.actor_picks.is_empty());
        let session = back.take_session();
        let world = World::restore(&f.forms, &f.refs, &older.sim).unwrap();
        let mut old_load = Game::restore(&f.data, world, g.cfg, &older).unwrap();
        old_load.put_session(session);
        assert_eq!(pinned(&old_load, LOADED_CRITTER, CRITTER_POOL), Some(Some(FormId(BETA_CRITTER))));
        assert_eq!(pinned(&old_load, LOADED_CITIZEN, CITIZEN_POOL), Some(Some(FormId(BETA_CITIZEN))));
        assert_eq!(old_load.display_base(FormId(CRITTER_POOL), FormId(LOADED_CRITTER)), FormId(BETA_CRITTER));
    }

    /// A pin under a seed ResurrectActor 0 rolled again is saved under the reference and
    /// comes back under the same seed (the saved rolls give it again).
    #[test]
    fn a_rerolled_actors_pin_is_saved_by_reference_and_restored_under_its_seed() {
        let f = fixture();
        let mut g = game(&f);
        g.set_loaded(BTreeSet::from([FormId(CELL_ALPHA)]));
        assert_eq!(g.display_base(FormId(CRITTER_POOL), FormId(RESPAWN_CRITTER)), FormId(ALPHA_CRITTER));
        run(&mut g, "LeveledListReplaceForm CritterPool AlphaCritter BetaCritter\n");
        g.extra.entry(FormId(RESPAWN_CRITTER)).or_default().dead = true;
        g.resurrect_actor(FormId(RESPAWN_CRITTER), false);
        let seed = g.pick_seed(FormId(RESPAWN_CRITTER));
        assert_ne!(seed, FormId(RESPAWN_CRITTER), "rolled again");
        assert_eq!(pinned(&g, RESPAWN_CRITTER, CRITTER_POOL), Some(Some(FormId(BETA_CRITTER))));

        let saved = g.checked_snapshot().unwrap();
        assert!(!saved.actor_picks.contains_key(&seed), "saved by reference, not by seed");
        assert_eq!(
            saved.actor_picks.get(&FormId(RESPAWN_CRITTER)).and_then(|m| m.get(&FormId(CRITTER_POOL))).copied(),
            Some(Some(FormId(BETA_CRITTER))),
        );

        // The list goes back to Alpha before the load: the rerolled actor stays on Beta.
        run(&mut g, "LeveledListReplaceForm CritterPool BetaCritter AlphaCritter\n");
        let session = g.take_session();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, g.cfg, &saved).unwrap();
        back.put_session(session);
        assert_eq!(back.pick_seed(FormId(RESPAWN_CRITTER)), seed);
        assert_eq!(pinned(&back, RESPAWN_CRITTER, CRITTER_POOL), Some(Some(FormId(BETA_CRITTER))));
        assert_eq!(back.display_base(FormId(CRITTER_POOL), FormId(RESPAWN_CRITTER)), FormId(BETA_CRITTER));
    }
}
