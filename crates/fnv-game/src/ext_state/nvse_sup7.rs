//! The state `nvse_sup7` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use crate::nif_blocks::SceneEdit;
use crate::game::InstKey;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

#[derive(Debug, Clone, Default)]
pub struct Sup7State {
    pub interps: Vec<Interp>,
    /// SetSUPOnInterpolateFinishEvent's handlers and whether each wants the loops' ends.
    pub handlers: Vec<(XVal, bool)>,
    /// The variables handed over by place (`Host::var_place`), by number.
    pub places: Vec<VarPlace>,
    pub feeds: Vec<BarFeed>,
}

/// A variable a script handed over by place (HudBarSetValueScriptVar), read later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VarPlace {
    Global(FormId),
    Var(InstKey, u16),
}

/// A bar's value source: the bar's id, the source, iCalculateValueMax and the game time
/// it is next read.
#[derive(Debug, Clone, PartialEq)]
pub struct BarFeed {
    pub bar: u32,
    pub src: BarSource,
    pub of_max: bool,
    pub next: f64,
}

/// One running interpolation.
#[derive(Debug, Clone, PartialEq)]
pub struct Interp {
    pub r: FormId,
    pub node: String,
    pub kind: u8,
    pub start: [f32; 3],
    pub end: [f32; 3],
    /// Seconds one way.
    pub timer: f64,
    /// 0 start to end once; 1 start to end and back once; 2 there and back again and
    /// again; 3 start to end again and again [hypothesis: the modes' category page is
    /// not in the export; the pages' examples: mode 0 "from start to end in 2 seconds",
    /// 1 "from start to end and to start again", 2 "Infinite amount of times … and then
    /// back"; 3 the remaining case].
    pub mode: u8,
    /// The first-person model (the player only). NVForever's mirror has one tree a
    /// reference, the drawn one, so both change it [decision: kept apart for the
    /// searches and the events].
    pub first_person: bool,
    /// Game time it started.
    pub since: f64,
    /// Trait 0: the start value is set again when it ends [documented:
    /// NifBlockInterpolateSetTrait].
    pub reset_at_end: bool,
    /// The loops finished, for the loop events.
    pub loops: u64,
}

/// Where a HUD bar takes its value from.
#[derive(Debug, Clone, PartialEq)]
pub enum BarSource {
    Var(usize),
    Udf { func: XVal, caller: Option<FormId> },
}

impl Interp {
    /// The value at `t` seconds since the start, and whether it has ended.
    pub fn at(&self, t: f64) -> ([f32; 3], bool) {
        let d = self.timer.max(1e-6);
        let lerp = |f: f64| -> [f32; 3] {
            let f = f.clamp(0.0, 1.0) as f32;
            std::array::from_fn(|i| self.start[i] + (self.end[i] - self.start[i]) * f)
        };
        match self.mode {
            1 => {
                if t >= 2.0 * d {
                    (self.start, true)
                } else if t >= d {
                    (lerp(2.0 - t / d), false)
                } else {
                    (lerp(t / d), false)
                }
            }
            2 => {
                let p = (t / (2.0 * d)).fract() * 2.0;
                (lerp(if p <= 1.0 { p } else { 2.0 - p }), false)
            }
            3 => (lerp((t / d).fract()), false),
            _ => (lerp(t / d), t >= d),
        }
    }

    /// How many whole loops `t` covers (modes 2 and 3).
    pub fn loops_at(&self, t: f64) -> u64 {
        let d = self.timer.max(1e-6) * if self.mode == 2 { 2.0 } else { 1.0 };
        (t / d).floor().max(0.0) as u64
    }

    pub fn edit(&self, v: [f32; 3]) -> SceneEdit {
        let (r, node) = (self.r, self.node.clone());
        match self.kind {
            TRANSLATION => SceneEdit::Translation { r, node, v },
            ROTATION => SceneEdit::Rotation { r, node, v },
            _ => SceneEdit::Scale { r, node, v: v[0] },
        }
    }
}

/// What an interpolation changes: 0 the scale, 1 the rotation, 2 the translation
/// [documented: NifBlockInterpolateStop, "type 1" stops the rotation interpolation;
/// observed: sup7 scale.start and event.read, a scale is type 0 (type 2 does not find
/// it, the finish event says 0); a rotation found by type 1, a translation not by 0;
/// hypothesis: the translation 2, the one left].
pub const SCALE: u8 = 0;
pub const ROTATION: u8 = 1;
pub const TRANSLATION: u8 = 2;

impl Game<'_> {
    /// A variable's place for HudBarSetValueScriptVar: its number in [`Sup7State::places`].
    pub fn add_var_place(&mut self, p: VarPlace) -> u32 {
        if let Some(i) = self.sup7.places.iter().position(|q| *q == p) {
            return i as u32;
        }
        self.sup7.places.push(p);
        (self.sup7.places.len() - 1) as u32
    }
}
