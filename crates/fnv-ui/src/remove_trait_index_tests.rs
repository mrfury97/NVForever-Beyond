//! [`Ui::remove_trait`] redoes only the index entries a removal touches while the index is
//! exact, and rebuilds it whole otherwise. These tests hold that the narrow way leaves every
//! trait, every queued expression and the index itself (as sets) as a whole rebuild would:
//! successive removals before an update, writes from outside, readers of later traits in
//! other menus, removing and making again, kept ids of unloaded tiles, `childcount`, unloads
//! and reloads, all in seeded random orders.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

const MENU_A: &str = r#"<menu name="MenuA"> <_p1> 1 </_p1> <_p2> 2 </_p2>
  <rect name="R">
    <_a> <copy src="screen()" trait="one"/> <add src="screen()" trait="two"/> </_a>
    <_b> <copy src="screen()" trait="three"/> <add src="parent()" trait="_p2"/> </_b>
    <_q1> 4 </_q1>
    <_c> <copy src="me()" trait="_q1"/> <add src="me()" trait="_a"/> </_c>
    <_d> <copy src="MenuB" trait="_v"/> <add src="me()" trait="childcount"/> </_d>
    <_m> <copy src="me()" trait="_missing"/> <add src="screen()" trait="cropy"/> </_m>
    <rect name="Kid"> <_e> <copy src="parent()" trait="_c"/> <add src="parent()" trait="_q1"/> </_e> </rect>
    <rect name="Kid2"/>
  </rect>
</menu>"#;

const MENU_B: &str = r#"<menu name="MenuB"> <_v> 7 </_v>
  <rect name="S">
    <_f> <copy src="MenuA" trait="_p1"/> <add src="screen()" trait="cropx"/> <add src="screen()" trait="cropy"/> </_f>
    <_g> <copy src="screen()" trait="width"/> <add src="me()" trait="_f"/> </_g>
    <_h> 3 </_h>
  </rect>
</menu>"#;

/// Reads a child (`child()`, `child(Q)`), a tile by name (a descendant's name), the same
/// source twice apart (`_y`: cropx, one, cropx), and a tile whose early traits many later
/// ones read (`Early`).
const MENU_C: &str = r#"<menu name="MenuC"> <_w> 1 </_w>
  <rect name="P">
    <_x> <copy src="child()" trait="_k"/> <add src="child(Q)" trait="_k2"/> </_x>
    <_y> <copy src="screen()" trait="cropx"/> <add src="screen()" trait="one"/> <add src="screen()" trait="cropx"/> </_y>
    <_z> <copy src="Q" trait="_k"/> <add src="me()" trait="_y"/> </_z>
    <rect name="Q"> <_k> 3 </_k> <_k2> 4 </_k2> </rect>
  </rect>
  <rect name="Early"> <_e0> 1 </_e0>
    <_e1> <copy src="me()" trait="_e0"/> </_e1>
    <_e2> <copy src="me()" trait="_e1"/> <add src="me()" trait="_e0"/> </_e2>
    <_e3> <copy src="me()" trait="_e2"/> <add src="screen()" trait="cropy"/> </_e3>
    <_e4> <copy src="MenuA" trait="_p1"/> <add src="me()" trait="_e3"/> <add src="me()" trait="_e0"/> </_e4>
  </rect>
</menu>"#;

const INJECTED: &str = r#"<rect name="J"> <_j> <copy src="Q" trait="_k2"/> <add src="screen()" trait="cropx"/> <add src="parent()" trait="_y"/> </_j> </rect>"#;

fn source() -> MemSource {
    MemSource::default().with("a.xml", MENU_A).with("b.xml", MENU_B).with("c.xml", MENU_C).with("inj.xml", INJECTED)
}

/// Drops the tree number from a debug string: two trees made for one comparison differ there
/// and nowhere else.
fn untree(s: String) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(at) = rest.find("tree: ") {
        out.push_str(&rest[..at]);
        rest = rest[at + 6..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    out
}

fn watch(w: &ShapeWatch) -> String {
    match *w {
        ShapeWatch::Root(t) => format!("root {}:{}", t.index, t.gen),
        ShapeWatch::RootName(k) => format!("name {k}"),
    }
}

type IndexSets = (BTreeMap<(u32, u32), BTreeSet<(u32, u32)>>, BTreeMap<String, BTreeSet<(u32, u32)>>, BTreeMap<(u32, u32), BTreeSet<String>>);

/// The index as sets: who reads each trait, who watches each change of shape, and what each
/// expression watches.
fn index_sets(ui: &Ui) -> IndexSets {
    let dependents = ui.dependents.iter().map(|(&k, v)| (k, v.iter().copied().collect())).collect();
    let watchers = ui.shape_watchers.iter().map(|(w, v)| (watch(w), v.iter().copied().collect())).collect();
    let watches = ui.expression_watches.iter().map(|(&k, v)| (k, v.iter().map(watch).collect())).collect();
    (dependents, watchers, watches)
}

/// Everything else a removal could leave differently: every live tile's traits (value,
/// operators, sources, structural reads, when worked out and changed), the queued
/// expressions as a set, and the counters.
fn state(ui: &Ui) -> String {
    let mut s = String::new();
    for (i, t) in ui.tiles.iter().enumerate().filter(|(_, t)| t.live) {
        s.push_str(&format!("{i}:{} {} expr_traits {:?} traits_shape {} children_changed {}\n", ui.slot_gens[i], t.name, t.expr_traits, t.traits_shape, t.children_changed));
        for tr in &t.traits {
            let sources: Vec<_> = tr.sources.iter().map(|(t, k)| (t.index, t.gen, *k)).collect();
            s.push_str(&untree(format!(
                "  {} = {:?} expr {} sources {:?} deps {:?} evaluated {} changed {} valid {} serial {:?}\n",
                tr.name,
                tr.value,
                tr.expr.is_some(),
                sources,
                tr.struct_deps,
                tr.evaluated,
                tr.changed,
                tr.seen_valid,
                tr.write_serial
            )));
        }
    }
    // As a set: `update` pops the queue as a heap and skips a key equal to the one just
    // popped, and what it pushes while working is always above the key popped, so neither
    // the order of the queue nor a key queued twice changes what is worked out.
    let queued: BTreeSet<_> = ui.dirty_exprs.iter().copied().collect();
    s.push_str(&format!("queued {queued:?} dirty {} gen {} value_gen {} shape {}\n", ui.dirty, ui.gen, ui.value_gen, ui.shape));
    s
}

/// A small seeded generator, so a failing order can be run again.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[(self.next() % of.len() as u64) as usize]
    }
}

const SCREEN: [&str; 7] = ["one", "two", "three", "cropx", "cropy", "width", "_spare"];
const ON_R: [&str; 9] = ["_a", "_b", "_q1", "_c", "_d", "_m", "childcount", "_missing", "_new"];
const ON_S: [&str; 4] = ["_f", "_g", "_h", "_extra"];
const ON_ROOT_A: [&str; 3] = ["_p1", "_p2", "_p3"];
const ON_P: [&str; 5] = ["_x", "_y", "_z", "_w2", "childcount"];
const ON_EARLY: [&str; 6] = ["_e0", "_e1", "_e2", "_e3", "_e4", "_e5"];

fn read(src: crate::expr::Src, name: &str) -> crate::expr::Arg {
    crate::expr::Arg::Ref { src, name: name.into() }
}

/// One step on one tree; what it returned, to compare too.
fn step(ui: &mut Ui, src: &MemSource, op: u64, name: &str, v: f64, kept: &mut Vec<TileId>) -> String {
    let screen = ui.screen();
    let find = |ui: &Ui, path: &str| ui.find_tile(path);
    match op {
        0..=3 => {
            ui.set_trait(screen, name, Value::Num(v));
            String::new()
        }
        4..=7 => format!("{}", ui.remove_trait(screen, name)),
        8 => match find(ui, "MenuA/R") {
            Some(r) => {
                ui.set_trait(r, name, Value::Num(v));
                String::new()
            }
            None => "no R".into(),
        },
        9..=11 => match find(ui, "MenuA/R") {
            Some(r) => format!("{}", ui.remove_trait(r, name)),
            None => "no R".into(),
        },
        12 => match find(ui, "MenuB/S") {
            Some(s) => format!("{}", ui.remove_trait(s, name)),
            None => "no S".into(),
        },
        13 => match find(ui, "MenuB/S") {
            Some(s) => {
                ui.set_trait(s, name, Value::Num(v));
                String::new()
            }
            None => "no S".into(),
        },
        14 => match find(ui, "MenuA") {
            Some(a) => format!("{}", ui.remove_trait(a, name)),
            None => "no A".into(),
        },
        15 => match find(ui, "MenuA") {
            Some(a) => {
                ui.set_trait(a, name, Value::Num(v));
                String::new()
            }
            None => "no A".into(),
        },
        16..=19 => format!("update {}", ui.update()),
        20 => {
            // Unload menu B (its ids kept, for a later removal through a stale id) or load it again.
            match find(ui, "MenuB") {
                Some(b) => {
                    kept.extend(find(ui, "MenuB/S"));
                    ui.unload_tile(b);
                    "unloaded B".into()
                }
                None => format!("loaded B {}", ui.load_menu(src, "b.xml").is_ok()),
            }
        }
        21 => match find(ui, "MenuA/R/Kid2") {
            Some(k) => {
                ui.unload_tile(k);
                "unloaded Kid2".into()
            }
            None => format!("injected {}", ui.inject_text(src, "MenuA/R", r#"<rect name="Kid2"/>"#)),
        },
        22 => format!("injected {}", ui.inject_text(src, "MenuA/R", r#"<_b> <copy src="screen()" trait="two"/> <add src="me()" trait="_q1"/> </_b>"#)),
        23 => match kept.last().copied() {
            Some(stale) => format!("stale {}", ui.remove_trait(stale, name)),
            None => String::new(),
        },
        24 => match find(ui, "MenuC/P") {
            // A new expression over a trait: the same source twice apart, or constants only.
            Some(p) => {
                use crate::expr::{Op, OpKind, Src};
                let ops = if (v as u64).is_multiple_of(2) {
                    vec![
                        Op { kind: OpKind::Copy, arg: read(Src::Screen, "cropy") },
                        Op { kind: OpKind::Add, arg: read(Src::Screen, "one") },
                        Op { kind: OpKind::Add, arg: read(Src::Screen, "cropy") },
                    ]
                } else {
                    vec![Op { kind: OpKind::Copy, arg: crate::expr::Arg::Const(Value::Num(v)) }]
                };
                ui.set_trait_expr(p, name, ops);
                String::new()
            }
            None => "no P".into(),
        },
        25 => format!("modded {}", ui.mod_float_by_script(&format!("MenuC/P/{name}"), 1.0)),
        26 => {
            ui.set_trait_str(screen, name, "s");
            String::new()
        }
        27 => format!("injected file {}", ui.inject_file(src, "MenuC/P", "data/inj.xml")),
        28 => match find(ui, "MenuC/Early") {
            Some(e) => format!("{}", ui.remove_trait(e, name)),
            None => "no Early".into(),
        },
        29 => match find(ui, "MenuC/Early") {
            Some(e) => {
                ui.set_trait(e, name, Value::Num(v));
                String::new()
            }
            None => "no Early".into(),
        },
        30 => match find(ui, "MenuC/P") {
            Some(p) => format!("{}", ui.remove_trait(p, name)),
            None => "no P".into(),
        },
        31 => match find(ui, "MenuC/P/Q") {
            // The child the expressions read goes and comes back.
            Some(q) => {
                ui.unload_tile(q);
                "unloaded Q".into()
            }
            None => format!("injected Q {}", ui.inject_text(src, "MenuC/P", r#"<rect name="Q"> <_k> 5 </_k> <_k2> 6 </_k2> </rect>"#)),
        },
        _ => unreachable!(),
    }
}

fn three_trees() -> (Ui, Ui, Ui, MemSource) {
    let src = source();
    let make = |always: bool| {
        let mut ui = Ui::new();
        ui.load_menu(&src, "a.xml").unwrap();
        ui.load_menu(&src, "b.xml").unwrap();
        ui.load_menu(&src, "c.xml").unwrap();
        ui.always_reindex = always;
        for (name, v) in [("one", 10.0), ("two", 20.0), ("three", 30.0), ("width", 1280.0), ("cropx", 5.0), ("cropy", 6.0)] {
            ui.set_trait(ui.screen(), name, Value::Num(v));
        }
        ui.update();
        ui
    };
    (make(false), make(true), make(false), src)
}

#[test]
fn a_removal_redone_narrowly_leaves_what_a_whole_rebuild_does() {
    let mut narrow_ran = 0;
    for seed in 1..=40u64 {
        let (mut a, mut b, mut c, src) = three_trees();
        let (mut kept_a, mut kept_b, mut kept_c) = (Vec::new(), Vec::new(), Vec::new());
        let mut rng = Rng(seed);
        for n in 0..400 {
            let op = rng.next() % 32;
            let pool: &[&str] = match op {
                0..=7 | 26 => &SCREEN,
                8..=11 => &ON_R,
                12 | 13 => &ON_S,
                14 | 15 => &ON_ROOT_A,
                24 | 25 | 30 => &ON_P,
                28 | 29 => &ON_EARLY,
                _ => &SCREEN,
            };
            let name = rng.pick(pool);
            let v = (rng.next() % 50) as f64;
            let rebuilt_before = a.full_reindexes;
            let ra = step(&mut a, &src, op, name, v, &mut kept_a);
            let rb = step(&mut b, &src, op, name, v, &mut kept_b);
            let rc = step(&mut c, &src, op, name, v, &mut kept_c);
            if ((4..=14).contains(&op) || op == 28 || op == 30) && ra == "true" && a.full_reindexes == rebuilt_before {
                narrow_ran += 1;
            }
            let at = format!("seed {seed} step {n}: op {op} {name} {v}");
            assert_eq!(ra, rb, "{at}: returns");
            assert_eq!(ra, rc, "{at}: returns");
            assert_eq!(state(&a), state(&b), "{at}: traits and queue");
            assert_eq!(index_sets(&a), index_sets(&b), "{at}: index");
            assert_eq!(state(&c), state(&b), "{at}: traits and queue (c)");
            // While the index says it is exact, a rebuild finds it unchanged.
            if !c.index_has_stale {
                let before = index_sets(&c);
                c.reindex_expressions();
                assert_eq!(index_sets(&c), before, "{at}: an exact index is what a rebuild makes");
            }
        }
        // Worked out at the end, the trees read the same.
        assert_eq!(a.update(), b.update(), "seed {seed}: last update");
        assert_eq!(state(&a), state(&b), "seed {seed}: after the last update");
    }
    assert!(narrow_ran > 500, "the narrow way ran {narrow_ran} times");
}

#[test]
fn the_dialogue_crop_pair_comes_off_without_a_rebuild() {
    // The engine's dialogue menu sets `cropx` and `cropy` on `screen()` and takes them off
    // again on every frame it falls back: neither removal may rebuild the index, and the
    // readers in both menus read the crop as never set afterwards.
    let (mut ui, _, _, _) = three_trees();
    let screen = ui.screen();
    assert!(!ui.index_has_stale);
    let rebuilt = ui.full_reindexes;
    for frame in 0..5 {
        ui.set_trait(screen, "cropx", Value::Num(3.0 + frame as f64));
        ui.set_trait(screen, "cropy", Value::Num(4.0));
        ui.update();
        assert_eq!(ui.get_float("MenuB/S/_f"), Some(1.0 + 3.0 + frame as f64 + 4.0));
        assert_eq!(ui.get_float("MenuA/R/_m"), Some(4.0));
        assert!(ui.remove_trait(screen, "cropx"));
        assert!(ui.remove_trait(screen, "cropy"));
        ui.update();
        assert_eq!(ui.get_float("MenuB/S/_f"), Some(1.0));
        assert_eq!(ui.get_float("MenuA/R/_m"), Some(0.0));
    }
    assert_eq!(ui.full_reindexes, rebuilt, "no whole rebuild for the crop pair");
}

#[test]
fn after_an_unload_the_next_removal_rebuilds_and_the_one_after_does_not() {
    let (mut ui, _, _, _) = three_trees();
    let screen = ui.screen();
    let kid = ui.find_tile("MenuA/R/Kid2").unwrap();
    ui.unload_tile(kid);
    assert!(ui.index_has_stale);
    let rebuilt = ui.full_reindexes;
    assert!(ui.remove_trait(screen, "cropx"));
    assert_eq!(ui.full_reindexes, rebuilt + 1, "a stale index is rebuilt whole");
    assert!(!ui.index_has_stale);
    assert!(ui.remove_trait(screen, "cropy"));
    assert_eq!(ui.full_reindexes, rebuilt + 1, "then exact again: no rebuild");
    // A kept id of an unloaded tile has nothing to take off.
    assert!(!ui.remove_trait(kid, "_x"));
}

/// A menu of `n` tiles, each with one expression reading `cropx`, `cropy` and `width` of
/// `screen()` and one reading `width` alone: every first one is touched by a crop removal,
/// every second one is not.
fn fan_out_menu(n: usize) -> String {
    let mut s = String::from(r#"<menu name="Fan">"#);
    for i in 0..n {
        s.push_str(&format!(
            r#"<rect name="T{i}"> <_r> <copy src="screen()" trait="cropx"/> <add src="screen()" trait="cropy"/> <add src="screen()" trait="width"/> </_r> <_s> <copy src="screen()" trait="width"/> </_s> </rect>"#
        ));
    }
    s.push_str("</menu>");
    s
}

fn fan_out_tree(n: usize, always: bool) -> Ui {
    let src = MemSource::default().with("fan.xml", &fan_out_menu(n));
    let mut ui = Ui::new();
    ui.load_menu(&src, "fan.xml").unwrap();
    ui.always_reindex = always;
    for (name, v) in [("width", 1280.0), ("cropx", 5.0), ("cropy", 6.0), ("later", 7.0)] {
        ui.set_trait(ui.screen(), name, Value::Num(v));
    }
    ui.update();
    ui
}

#[test]
fn many_readers_of_one_trait_come_off_as_a_rebuild_leaves_them() {
    // Hundreds of readers share the crop traits (a heavily modded HUD could): the narrow way
    // drops and indexes them again in one go, and leaves what a whole rebuild does.
    let (mut a, mut b) = (fan_out_tree(300, false), fan_out_tree(300, true));
    let rebuilt = a.full_reindexes;
    for frame in 0..3 {
        for ui in [&mut a, &mut b] {
            let screen = ui.screen();
            ui.set_trait(screen, "cropx", Value::Num(1.0 + frame as f64));
            ui.set_trait(screen, "cropy", Value::Num(2.0));
            ui.update();
        }
        assert_eq!(a.get_float("Fan/T299/_r"), Some(1280.0 + 1.0 + frame as f64 + 2.0));
        for name in ["cropx", "cropy"] {
            let (sa, sb) = (a.screen(), b.screen());
            assert_eq!(a.remove_trait(sa, name), b.remove_trait(sb, name));
            assert_eq!(state(&a), state(&b), "frame {frame} {name}: traits and queue");
            assert_eq!(index_sets(&a), index_sets(&b), "frame {frame} {name}: index");
        }
        assert_eq!(a.update(), b.update());
        assert_eq!(state(&a), state(&b), "frame {frame}: after the update");
        assert_eq!(a.get_float("Fan/T0/_r"), Some(1280.0));
    }
    assert_eq!(a.full_reindexes, rebuilt, "no whole rebuild");
}

/// Not a check: the time a crop pair's removal takes, narrow and whole, as readers of the
/// crop grow. `cargo test --release -p fnv-ui fan_out_scaling -- --ignored --nocapture`.
#[test]
#[ignore = "a timing to read, not a check: run by hand with --ignored --nocapture"]
fn fan_out_scaling() {
    for n in [1usize, 10, 100, 1000, 4000] {
        let mut times = Vec::new();
        for always in [false, true] {
            let mut ui = fan_out_tree(n, always);
            let rounds = if n >= 1000 { 5 } else { 50 };
            let mut took = std::time::Duration::ZERO;
            for frame in 0..rounds {
                let screen = ui.screen();
                ui.set_trait(screen, "cropx", Value::Num(frame as f64));
                ui.set_trait(screen, "cropy", Value::Num(2.0));
                ui.update();
                let t = std::time::Instant::now();
                ui.remove_trait(screen, "cropx");
                ui.remove_trait(screen, "cropy");
                took += t.elapsed();
                ui.update();
            }
            times.push(took.as_secs_f64() * 1e6 / rounds as f64);
        }
        println!("fan-out {n:5} readers ({} traits in all): crop pair narrow {:10.1} us, whole {:10.1} us", 2 * n, times[0], times[1]);
    }
}