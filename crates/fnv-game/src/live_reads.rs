//! What the records and the world say now: a record's fields, names and definitions as
//! the scripts changed them this session, else as the plugins have them. Rules and extender
//! functions read these alike, so they stand below both (#9648).

use crate::camera_paths::CameraShotDef;
use crate::casino::CasinoDef;
use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

thread_local! {
    /// The `(form, "SUB/path")` key [`field_override`] looks up, kept so a lookup builds
    /// it in place instead of allocating a `String` (it keeps its capacity).
    static FIELD_KEY: std::cell::RefCell<(FormId, String)> = std::cell::RefCell::new((FormId(0), String::with_capacity(32)));
}

/// What a setter put in `form`'s `sub`/`path` field this session (`g.field_overrides`,
/// key `"SUB/path"`), without allocating: the map is skipped when empty, and the key is
/// built in [`FIELD_KEY`]. The same answer as `g.field_overrides.get(&(form,
/// format!("{sub}/{path}")))`, which cost one `String` a lookup and up to two a [`record_value`]
/// [observed: 2026-12-12, the script profiler, 244-plugin load order: GetEquippedObject
/// (a lookup per worn item) 3.7–4.5 µs × 34–66 calls a frame, GetModelPath 3 µs × 49].
pub(crate) fn field_override(g: &Game, form: FormId, sub: &str, path: &str) -> Option<XVal> {
    if g.field_overrides.is_empty() {
        return None;
    }
    FIELD_KEY.with(|key| {
        let mut key = key.borrow_mut();
        key.0 = form;
        key.1.clear();
        key.1.push_str(sub);
        key.1.push('/');
        key.1.push_str(path);
        g.field_overrides.get(&*key).cloned()
    })
}

/// A record field of `form`: a number, a form or a string (`GameData::record_field`),
/// or what a setter put there this session.
pub fn record_value(g: &Game, form: FormId, sub: &str, path: &str) -> Option<XVal> {
    use serde_json::Value as Json;
    if let Some(v) = field_override(g, form, sub, path) {
        return Some(v);
    }
    // A clone reads its original's fields (TempCloneForm).
    // Cloned PROJ records snapshot all active overrides at clone creation time
    // [observed: w4g_02_tempcloneform_world_proj_csty], and `MODL/` is snapshotted at
    // clone creation (`Game::snapshot_model_path`) [observed:
    // w4g_02_tempcloneform_world_proj_csty, w4g_13_isidleplaying_and_idle_replace], so
    // untouched fields fall back directly to the authored record rather than inheriting
    // post-clone source edits.
    let orig = g.unclone(form);
    if orig != form && g.data.sig(orig) != Some(*b"PROJ") && sub != "MODL" {
        if let Some(v) = field_override(g, orig, sub, path) {
            return Some(v);
        }
    }
    Some(match g.data.record_field(orig, sub, path)? {
        Json::Number(n) => XVal::Num(record_float(n.as_f64()?)),
        Json::String(s) if s.starts_with("0x") => XVal::Ref(u32::from_str_radix(&s[2..], 16).ok()?),
        Json::String(s) => XVal::Str(s.clone()),
        _ => return None,
    })
}

/// A record's number as the game reads it: a float32 field by its shortest decimal (1.3,
/// not 1.29999995), so that `x * 1000` floors to 1300 [observed: gaps9, Floor of
/// GetWeaponAnimAttackMult × 1000 on the machete (1.3 in the record) reads 1300].
pub fn record_float(x: f64) -> f64 {
    let f = x as f32;
    if x.fract() != 0.0 && f64::from(f) == x {
        format!("{f}").parse().unwrap_or(x)
    } else {
        x
    }
}

pub fn as_form(v: Option<&XVal>) -> Option<FormId> {
    match v? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        XVal::Num(x) if *x >= 1.0 && x.fract() == 0.0 => Some(FormId(*x as u32)),
        _ => None,
    }
}

/// GetName's name of a form (module notes at its arm): the base's full name, as set
/// names change it; "<no name>" for a static without one; empty otherwise.
pub fn shown_name(g: &Game, f: FormId) -> String {
    let named = |x: FormId| g.renamed(x).map(str::to_string).or_else(|| g.data.full_names.get(&g.unclone(x)).cloned());
    let b = crate::functions::base_of(g, f).filter(|&b| b != f).unwrap_or(f);
    named(b).or_else(|| (g.data.sig(b) == Some(*b"STAT")).then(|| "<no name>".to_string())).unwrap_or_default()
}

/// The skeleton model (MODL) of an actor, or of an actor base, "" when it has none. A
/// leveled base reads the actor drawn for the reference, and a template with Use
/// Model/Animation the template's [documented: actors.md §2.2, the Model/Animation group;
/// hypothesis: the skeleton is in that group].
pub fn skeleton_model(g: &Game, f: FormId) -> String {
    let base = crate::functions::base_of(g, f).unwrap_or(f);
    let b = g.template_source(base, f, |d| d.template_model).map_or(base, |(s, _)| s);
    // SetCRESkeletonModel's and SetNPCSkeletonModel's change first (`crate::nvse_jip8`).
    match record_value(g, b, "MODL", "") {
        Some(XVal::Str(s)) => s,
        _ => String::new(),
    }
}

/// Whether the actor of a reference is a creature, by its own record: its base, or the
/// pick of a leveled base. Templates are not followed: a person on a creature's
/// Model/Animation stays a person, and a creature on a person's stays a creature; the
/// skeleton they have is [`skeleton_model`]'s. `None`: it comes to no actor record.
pub fn is_creature(g: &Game, f: FormId) -> Option<bool> {
    let base = crate::functions::base_of(g, f).unwrap_or(f);
    g.template_source(base, f, |_| false).map(|(_, d)| &d.sig == b"CREA")
}

/// A camera shot as it stands now: a script's changes for the session, else the
/// record's (CAMS). The kill camera reads this.
pub fn camera_shot<'a>(g: &'a Game, shot: FormId) -> Option<&'a CameraShotDef> {
    g.other.jg5.camera_shots.get(&shot).or_else(|| g.data.camera_shots.get(&shot))
}

/// A casino as it stands now: a script's changes, else the record's (CSNO).
pub fn casino<'a>(g: &'a Game, c: FormId) -> Option<&'a CasinoDef> {
    g.other.lutana.casinos.get(&c).or_else(|| g.data.casinos.get(&c))
}

/// The 3-D distance between two references in the same space.
pub fn distance_between(g: &Game, a: FormId, b: FormId) -> Option<f64> {
    let at = |r: FormId| g.world.peek(r).map(|s| (s.cell, s.pos)).or_else(|| g.world.placed.get(r).map(|p| (p.cell, p.pos)));
    let ((c1, p1), (c2, p2)) = (at(a)?, at(b)?);
    let space = |c: Option<FormId>| c.map(|c| g.world.placed.world_of(c).unwrap_or(c));
    if c1.is_none() || space(c1) != space(c2) {
        return None;
    }
    Some((0..3).map(|i| (f64::from(p1[i]) - f64::from(p2[i])).powi(2)).sum::<f64>().sqrt())
}
