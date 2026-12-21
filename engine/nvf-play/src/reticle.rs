//! The crosshair and what is written under it, drawn as the original draws them
//! (docs/spec-notes/reticle.md).
//!
//! - The crosshair is the game's `glow_crosshair.dds`, two arrows pointing in; with
//!   something under it the player can use, `glow_crosshair_filled.dds`, the same arrows
//!   in a box [documented: the HUD's template names the two; observed: the owner's
//!   screenshots, §2, §3].
//! - Under it, the key and the action ("[E] Take"), the target's name, and for an item a
//!   line across with its weight and value either side of a stem (§3). [`layout`] sets
//!   them out (pure, tested) from the measurements of §3, in the HUD's font 7.
//! - **Spread**: while a weapon with a firing cycle is drawn the plain crosshair's two
//!   arrows stand apart by the cone a shot would leave in now (`Combat::crosshair_cone`,
//!   bloom included), each arrow's tip on the cone's edge [hypothesis: the HUD file's
//!   `_SpreadPercentage` trait says the code sets a spread; owner's playtest list 5,
//!   item 15]; they move there at `_SpreadChangeSpeed` [documented: 0.125, in
//!   hud_main_menu.xml; hypothesis: a share of the way per frame at 60 frames a second].
//!   A switch of the settings page's Gameplay group, on by default ([`DynamicCrosshair`];
//!   owner 2026-10-25): off, the arrows stay together whatever is drawn.
//! - **Gun cross**: with the switch on and such a weapon drawn, the plain crosshair is
//!   four thin solid bars put together as a cross, each bar's inner end on the cone's
//!   edge, no nearer the middle than the chosen gap [owner 2026-10-27]. The engine draws
//!   them itself in the crosshair's colour, so the cross needs no picture from the game
//!   [owner 2026-12-07, #5369: the HUD's `target_*.dds` bars were too big and thick]. The
//!   settings page's Crosshair style ([`CrosshairStyle`]; owner 2026-10-30, #6663) picks
//!   the cross, a dot, the cross with a dot, or the parting arrows; the rows under it
//!   (size, thickness, gap, colour, outline) are [`look`]'s, with a preview beside their
//!   note on the page.
//! - **Hostile**: over an actor hostile to the player the crosshair is red, the crime
//!   colour (`crate::hud_target::AimHostile`) [owner's playtest list 5, item 58;
//!   documented: GECK wiki IsCrimeOrEnemy, "the red color of the crosshair"].
//! - Hidden outside play. A script's DisablePlayerControls hides the crosshair with the
//!   movement flag and the texts with the rollover text flag [documented: GECK wiki
//!   DisablePlayerControls, MovementFlag and RolloverTextFlag; controls.md §5].
//! - Without the game's files: a small square, and the texts in Bevy's font.

use crate::activate::outcome::{self, Action};
use crate::activate::{Target, Targeted};
use crate::control::ControlLocks;
use crate::interface::{amber, at, bc_supported, plain_font, set_text, Face, Picture, Pictures, Set};
use crate::sim::SimState;
use crate::tiles::vanilla::{DrawnByTiles, PromptTexts as Texts};
use crate::vector_hud::{Decor, Decoration};
use crate::{PlaySet, PlayState};
use bevy::image::CompressedImageFormatSupport;

pub mod look;
use bevy::prelude::*;
use fnv_font::{Font, Line};
use fnv_sim::forms::BaseData;
use nvf_assets::GameData;

// ---- the interface files' [documented: menus\prefabs\hudtemplates.xml, §2] -------------

const PLAIN: &str = "interface\\hud\\glow_crosshair.dds";
const FILLED: &str = "interface\\hud\\glow_crosshair_filled.dds";
/// The crosshair's picture, 64 by 64, its middle on the view's middle [observed: the
/// arrows' middle is the picture's, and on the screenshots the view's].
const RETICLE: f32 = 64.0;
/// The arrows' tips stand this far either side of the middle in the picture [observed:
/// `glow_crosshair.dds`, the left arrow's tip at texel 30, the right's at 34].
const TIP: f32 = 2.0;
/// The arrows go no further apart than this from the middle by default [design]; the
/// Widest spread row (`look::SPREAD_LIMITS`) sets it, and the Spread speed row the pace
/// (Normal: hud_main_menu.xml `_SpreadChangeSpeed`, 0.125) [documented].
const MAX_SPREAD: f32 = 240.0;
/// Font 7 [documented: the prompt's text box with the glow set and no font of its own;
/// Fallout_default.ini `sFontFile_7`].
const FONT: &str = "textures\\fonts\\baked-in_monofonto_large.fnt";
/// The item's line across, with its stem [hypothesis: the HUD's `info_seperator`
/// template, the only picture of its shape; §3].
const DIVIDER: &str = "interface\\hud\\glow_hud_bottom_info_seperator_divider.dds";
/// The picture's size, drawn texel for unit [observed: its double line is 9 texels and
/// 7 pixels of the 720-high screenshot], and where its stem's middle is in it [observed].
const DIVIDER_SIZE: Vec2 = Vec2::new(512.0, 128.0);
const STEM_IN_PICTURE: f32 = 160.5;

// ---- measured on the owner's screenshots [observed, §3] --------------------------------
// In the interface's units (960 to the view's height) from the view's middle.

/// The action's middle and the name's, across: not the same, on both screenshots.
const ACTION_X: f32 = -3.0;
const NAME_X: f32 = 1.0;
/// The action's line, and the name's under it.
const ACTION_BASE: f32 = 326.5;
const LINE_PITCH: f32 = 40.0;
/// From the key's end to the action's start.
const KEY_GAP: f32 = 11.0;
/// Between the first action's word and the second action's key [design].
const SECOND_GAP: f32 = 24.0;
/// The divider picture's top under the name's line; its stem's middle, across.
const DIVIDER_BELOW: f32 = 8.5;
const STEM_X: f32 = -4.0;
/// While the letters are sharp the key's line, the name's and the divider's stem are centred,
/// by their ink, on the view's middle line, the crosshair's ([`layout_inked`]) [design:
/// the lines to follow the middle line; the game's font keeps the
/// places above].
const MIDDLE: f32 = 0.0;
/// The item's figures: their line under the divider picture's top; from the stem, where
/// the weight's word starts and the weight ends (left of it) and where the value's word
/// starts and the value ends (right of it).
const FIGURES_BELOW: f32 = 50.5;
const WG_X: f32 = -145.0;
const WEIGHT_END: f32 = -21.0;
const VAL_X: f32 = 9.5;
const VALUE_END: f32 = 135.0;

/// The key that activates when no binding says: E, the Activate control's default
/// (bindings.rs), in brackets as every hint is [design, #4495]. The prompt names the
/// Activate control's own key, or its controller button while a controller works the
/// controls (`crate::bindings::Bindings::prompt`: "[A]").
const KEY: &str = "[E]";
/// The least room between a figure's word and the figure, when a long word or figure
/// would otherwise meet it [design].
const FIGURE_GAP: f32 = 8.0;

/// The figures' words: the settings the item stats display's weight and value cards show
/// (`sInventoryWeightUpper`, `sInventoryValue`), as the Pip-Boy's cards read them: the load
/// order's text, else NVForever's own label (`fnv_ui::strings::BUILT_IN`) [design, #4495:
/// in place of the abbreviations read from the original's screen].
fn weight_word() -> &'static str {
    crate::pipboy::labels::built_in_label("sInventoryWeightUpper")
}

/// The weight's word in the sharp prompt: only its first letter a capital, as the value's
/// word ("Weight", not the card's "WEIGHT") [design].
/// `word` with its first letter a capital and the rest small.
fn first_capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect())
}

/// How far the divider and the figures under it stand nearer the name while the letters are
/// sharp, in units: the sharp letters stand higher in their line than the game font's, which
/// left a wide gap over the divider [design: "the space between
/// the decoration and drinking glass/item name text is too big"].
const SHARP_RAISE: f32 = 8.0;

fn value_word() -> &'static str {
    crate::pipboy::labels::built_in_label("sInventoryValue")
}

/// What is written under the crosshair.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Prompt {
    pub action: String,
    pub name: String,
    /// An item's weight and value, as written.
    pub figures: Option<[String; 2]>,
    /// Drawn in the crime colour: someone else owns the target (`crate::crime`).
    pub crime: bool,
    /// The Activate control's key or button in brackets; empty: [`KEY`].
    pub key: String,
    /// A line under the name: [`EMPTY`] for a container or body with nothing in it.
    pub note: Option<String>,
    /// Drawn greyed: E would do nothing (a co-op revive with nothing to revive with).
    pub grey: bool,
    /// A second action on the action line, its key ("[R]") and word: a cold campfire's
    /// "Light fire" (`crate::campfire`).
    pub second: Option<(String, String)>,
}

/// Under the name of an empty container or body [owner 2026-10-27].
const EMPTY: &str = "[Empty]";
/// Under the name of a downed co-op player one has nothing to revive with [design].
const NOTHING_TO_REVIVE_WITH: &str = "[No Stimpak]";
/// A greyed prompt's strength [design].
const GREY: f32 = 0.45;

/// The player's tweak: a stack's weight and value are the whole stack's [design: docs/design/tweaks.md].
static STACK_FIGURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by the Tweaks tab.
pub fn set_stack_figures(on: bool) {
    STACK_FIGURES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The XATO Activation Prompt of reference `form_id`, else of its base (an ACTI).
pub fn activation_prompt(sim: &SimState, form_id: u32) -> Option<String> {
    // NVForever's poker tables are blackjack tables in the plugins (`crate::poker_tables`).
    if crate::poker_tables::is_poker_table(sim, fnv_sim::FormId(form_id)) {
        return Some(crate::poker_tables::prompt().into());
    }
    let own = sim.refs.get(fnv_sim::FormId(form_id)).and_then(|r| r.prompt.clone());
    own.or_else(|| sim.base_of(form_id).and_then(|b| sim.forms.get(b)).and_then(|b| b.prompt.clone()))
}

impl Prompt {
    /// The drawn key, including its fallback [design: shared with the tile tree].
    pub(crate) fn key_text(&self) -> &str {
        if self.key.is_empty() { KEY } else { &self.key }
    }

    /// Bind the same prompt for drawing and tile writes [design].
    pub(crate) fn bound(t: &Targeted, sim: &SimState, bindings: Option<&crate::bindings::Bindings>) -> Prompt {
        let key = bindings.map(|b| b.prompt(crate::bindings::Control::Activate)).unwrap_or_default();
        Prompt { key, ..Prompt::of(t, sim) }
    }

    /// With the second action of a cold campfire (`crate::campfire`): Activate's word is
    /// "Craft" and Ready Item's "Light fire". Anything else is left as it is.
    pub(crate) fn with_second(mut self, t: &Targeted, campfires: Option<&crate::campfire::Campfires>, bindings: Option<&crate::bindings::Bindings>) -> Prompt {
        if let Some((action, second)) = crate::campfire::prompt_actions(campfires, t.form_id, bindings) {
            self.action = action.into();
            self.second = Some(second);
        }
        self
    }

    pub fn of(t: &Targeted, sim: &SimState) -> Prompt {
        let (mut action, mut name) = outcome::prompt(&t.name, &t.action);
        if crate::poker_tables::is_poker_table(sim, fnv_sim::FormId(t.form_id)) {
            name = crate::poker_tables::name().into();
        }
        // Session changes share the script reader's authority; XATO below still wins
        // (docs/spec-notes/string-settings.md).
        if matches!(t.action, Action::Talk) {
            // Without the `:` a localized install's setting ends with, as
            // `crate::pipboy::labels::verb` (#5956).
            if let Some(fnv_sim::settings::Setting::Str(text)) = sim.world.setting_value("sTargetTypeTalk") {
                let t = text.trim_end();
                action = t.strip_suffix(':').map_or(t, str::trim_end).to_string();
            }
        }
        // An owned item is stolen, not taken [hypothesis: the game's word; owner's
        // playtest list 2 of 2026-10-12].
        if t.crime && matches!(t.action, Action::Take { .. }) {
            action = crate::pipboy::labels::verb("sSteal", "Steal").into();
        }
        // An Activation Prompt (XATO) of the reference, else of its activator base, in
        // place of the action word; not over a lock or an inaccessible door
        // (docs/spec-notes/cells-refs.md §3) [hypothesis: which states it replaces].
        if !matches!(t.action, Action::Locked { .. } | Action::UsePassword | Action::Unlock | Action::Name | Action::Hostile | Action::Inaccessible | Action::Revive { .. } | Action::Player) {
            if let Some(p) = activation_prompt(sim, t.form_id) {
                action = p;
            }
        }
        let figures = item_figures(sim, t.form_id, &t.action);
        // A localized install's language plugin names it (`sEmpty`) [observed: a Russian
        // install, 2026-12-05, #5956]; else ours in the language shown.
        let mut note = t.empty.then(|| crate::pipboy::labels::word("sEmpty", EMPTY).to_string());
        // A co-op revive with nothing to revive with says so, greyed [design: as the game
        // shows a missing key].
        let grey = matches!(t.action, Action::Revive { with: None });
        if grey {
            note = Some(fnv_util::words::tr(NOTHING_TO_REVIVE_WITH).into());
        }
        Prompt { action, name, figures, crime: t.crime, key: String::new(), note, grey, second: None }
    }
}

/// The same stack-aware item figures for drawing and crosshair event queries.
pub(crate) fn item_figures(sim: &SimState, form_id: u32, action: &Action) -> Option<[String; 2]> {
    let Action::Take { count } = *action else { return None };
    let BaseData::Item(item) = &sim.forms.get(sim.base_of(form_id)?)?.data else { return None };
    let n = if count > 1 && STACK_FIGURES.load(std::sync::atomic::Ordering::Relaxed) { count } else { 1 };
    Some([weight_text(item.weight.map(|w| w * n as f32)), value_text(item.worth().map(|v| v.saturating_mul(n)))])
}

/// An item's weight as written: "--" for none [observed: a bottle cap's, §3]; else
/// without the zeros after the point [hypothesis, §5].
pub fn weight_text(w: Option<f32>) -> String {
    match w.filter(|w| *w > 0.0) {
        Some(w) => {
            let s = format!("{w:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        None => "--".into(),
    }
}

/// An item's value as written; "--" for none [hypothesis: as the barter menu's price of
/// an item worth nothing, §5].
pub fn value_text(v: Option<i32>) -> String {
    match v.filter(|v| *v > 0) {
        Some(v) => v.to_string(),
        None => "--".into(),
    }
}

/// The texts set out from the view's middle, and the divider picture's top left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub texts: Vec<Set>,
    pub divider: Option<Vec2>,
    /// A PlayStation face button's glyph in the key's place ("[Cross]" drawn as "[", the
    /// cross and "]"): the glyph, its top left corner and its side [design, #1452]. The
    /// "[" follows the other [`Layout::texts`] (the second key's "[" after it).
    pub glyph: Option<(crate::pad::Glyph, Vec2, f32)>,
    /// The same for the second action's key, when it has one.
    pub glyph2: Option<(crate::pad::Glyph, Vec2, f32)>,
}

pub fn layout(p: &Prompt, font: &Font) -> Layout {
    laid_out(p, font, weight_word())
}

/// [`layout`] with `wg_word` for the weight's word.
fn laid_out(p: &Prompt, font: &Font, wg_word: &str) -> Layout {
    let line = |s: &str| font.lines(s, None).into_iter().next().unwrap_or_default();
    let set = |line: Line, x: f32, base: f32| Set { line, x, base };
    let action = line(&p.action);
    // A face button under the PlayStation names: "[", its glyph, "]" [design, #1452]. The
    // labelled buttons (L1, Select…) are drawn by the menu hints, not the crosshair.
    let glyph = p.key_text().strip_prefix('[').and_then(|k| k.strip_suffix(']')).and_then(crate::pad::Glyph::named).filter(|g| g.is_face()).filter(|_| !p.action.is_empty());
    let key = line(if glyph.is_some() { "]" } else { p.key_text() });
    let name = line(&p.name);
    let name_base = ACTION_BASE + LINE_PITCH;
    // The second action's key and word, when there is one (a cold campfire).
    // Its key gets a glyph the same way as the first [design, #1452].
    let face = |k: &str| k.strip_prefix('[').and_then(|k| k.strip_suffix(']')).and_then(crate::pad::Glyph::named).filter(|g| g.is_face());
    let glyph2 = p.second.as_ref().and_then(|(k, a)| face(k).filter(|_| !a.is_empty()));
    let second = p.second.as_ref().map(|(k, a)| (line(if glyph2.is_some() { "]" } else { k }), line(a)));
    // A glyph and its "[" before the second key need room beside the gap: the first
    // action's word must not run under them.
    let gap2 = SECOND_GAP + if glyph2.is_some() { font.size * GLYPH_SHARE + 2.0 * GLYPH_GAP + line("[").width } else { 0.0 };
    // One action: its word centred, the key before it. Two: "[E] Craft   [R] Light fire",
    // the pair centred where the one action is [design].
    let action_x = match &second {
        None => ACTION_X - action.width / 2.0,
        Some((key2, action2)) => {
            let width = key.width + KEY_GAP + action.width + gap2 + key2.width + KEY_GAP + action2.width;
            ACTION_X - width / 2.0 + key.width + KEY_GAP
        }
    };
    let key_x = action_x - KEY_GAP - key.width;
    // No action (an actor shown by name only, `Action::Name`): the name alone, on its
    // own line [hypothesis: the line stays where it is with an action].
    let mut texts = if p.action.is_empty() {
        vec![set(name.clone(), NAME_X - name.width / 2.0, name_base)]
    } else {
        let mut texts = vec![set(key.clone(), key_x, ACTION_BASE), set(action.clone(), action_x, ACTION_BASE)];
        if let Some((key2, action2)) = second {
            let key2_x = action_x + action.width + gap2;
            let action2_x = key2_x + key2.width + KEY_GAP;
            texts.push(set(key2, key2_x, ACTION_BASE));
            texts.push(set(action2, action2_x, ACTION_BASE));
        }
        texts.push(set(name.clone(), NAME_X - name.width / 2.0, name_base));
        texts
    };
    // The note on its own line under the name, centred as the name is [design].
    if let Some(note) = p.note.as_deref().map(line) {
        texts.push(set(note.clone(), NAME_X - note.width / 2.0, name_base + LINE_PITCH));
    }
    let divider = p.figures.as_ref().map(|[weight, value]| {
        let top = name_base + DIVIDER_BELOW;
        let base = top + FIGURES_BELOW;
        let (weight, value, wg, val) = (line(weight), line(value), line(wg_word), line(value_word()));
        // The weight ends against the stem; its word starts at its place, or further left
        // when the two would meet. The value's word starts by the stem; the value ends at
        // its place, or further right after its word.
        let weight_x = STEM_X + WEIGHT_END - weight.width;
        let wg_x = (STEM_X + WG_X).min(weight_x - FIGURE_GAP - wg.width);
        let value_x = (STEM_X + VALUE_END - value.width).max(STEM_X + VAL_X + val.width + FIGURE_GAP);
        texts.push(set(wg, wg_x, base));
        texts.push(set(weight.clone(), weight_x, base));
        texts.push(set(val, STEM_X + VAL_X, base));
        texts.push(set(value.clone(), value_x, base));
        Vec2::new(STEM_X - STEM_IN_PICTURE, top)
    });
    let glyph = glyph.map(|g| {
        let side = font.size * GLYPH_SHARE;
        let x = key_x - GLYPH_GAP - side;
        let open = line("[");
        texts.push(set(open.clone(), x - GLYPH_GAP - open.width, ACTION_BASE));
        (g, Vec2::new(x, ACTION_BASE - side * GLYPH_RISE), side)
    });
    let glyph2 = glyph2.and_then(|g| {
        let key2_x = texts.get(2).filter(|_| !p.action.is_empty())?.x;
        let side = font.size * GLYPH_SHARE;
        let x = key2_x - GLYPH_GAP - side;
        let open = line("[");
        texts.push(set(open.clone(), x - GLYPH_GAP - open.width, ACTION_BASE));
        Some((g, Vec2::new(x, ACTION_BASE - side * GLYPH_RISE), side))
    });
    Layout { texts, divider, glyph, glyph2 }
}

/// The sharp letters' layout: [`layout`]'s, then its lines centred by where `ink` says their
/// letters are, on the view's middle line ([`MIDDLE`]): the key's row (its glyphs and
/// brackets too), the name and the note, the divider's stem with its figures under it. The
/// weight's word with only its first letter a capital. The game font's layout is
/// [`layout`]'s, untouched.
pub(crate) fn layout_inked(p: &Prompt, font: &Font, ink: &Ink) -> Layout {
    let mut l = laid_out(p, font, &first_capital(weight_word()));
    let span = |set: &Set| ink.span(font, &set.line).map_or((set.x, set.x + set.line.width), |(a, b)| (set.x + a, set.x + b));
    // The texts in `layout`'s order: the key's row, the name, the note, the four figures,
    // then the glyphs' "[" on the key's row.
    let (row, named, figures) = text_groups(p, l.divider.is_some());
    let on_row: Vec<usize> = (0..row).chain(figures..l.texts.len()).collect();
    let glyphs = [l.glyph.as_ref(), l.glyph2.as_ref()].into_iter().flatten().map(|(_, at, side)| (at.x, at.x + side));
    if let Some((lo, hi)) = on_row.iter().map(|&i| span(&l.texts[i])).chain(glyphs).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) {
        let dx = MIDDLE - (lo + hi) / 2.0;
        for &i in &on_row {
            l.texts[i].x += dx;
        }
        for (_, at, _) in [l.glyph.as_mut(), l.glyph2.as_mut()].into_iter().flatten() {
            at.x += dx;
        }
    }
    for set in &mut l.texts[row..named] {
        set.x = ink.centred(font, &set.line, MIDDLE);
    }
    if let Some(corner) = l.divider.as_mut() {
        corner.x += MIDDLE - STEM_X;
        for set in &mut l.texts[named..figures] {
            set.x += MIDDLE - STEM_X;
        }
    }
    l
}

/// Where [`layout`]'s texts end: the key's row (`0..row`), the name and note
/// (`row..named`), the figures (`named..figures`); the glyphs' "[" follow.
fn text_groups(p: &Prompt, figures: bool) -> (usize, usize, usize) {
    let row = if p.action.is_empty() { 0 } else { 2 + 2 * usize::from(p.second.is_some()) };
    let named = row + 1 + usize::from(p.note.is_some());
    (row, named, named + if figures { 4 } else { 0 })
}

/// A glyph's side as a share of the font's size, how much of it stands above the line
/// and the room between it and its brackets [design, #1452].
const GLYPH_SHARE: f32 = 0.7;
const GLYPH_RISE: f32 = 0.92;
const GLYPH_GAP: f32 = 0.5;
/// The glyph pictures' side in pixels (drawn smaller) [design].
const GLYPH_PIXELS: u32 = 64;

/// The crime colour: the prompt over something another owns, and the crosshair with it
/// [documented: GECK wiki IsCrimeOrEnemy, the "red color of the crosshair or the
/// activation prompt"; HudBarSetSystemColor, the system colour "Crime" of the prompt].
/// Its value: the HUD's alternative colour, `iSystemColorHUDAlt*` 255, 67, 42 in
/// Fallout_default.ini [observed; hypothesis: that it is the crime colour].
pub fn crime_colour() -> Color {
    Color::srgb_u8(255, 67, 42)
}

// ---- where the letters' ink is ----------------------------------------------------------

/// Where a face's letters are inked, each from its place in a line (`Placed::x`): a line
/// centred or ended by the room it measures (`Line::width`) has its ink off to one side.
/// The game font's pictures hold a margin for the glow: in font 7 the ink starts 6 units
/// after a letter's place and ends 4 past its room, 5 right of the room's middle; in font 8
/// it starts 8 in and ends 6 past [observed: `baked-in_monofonto_large` and
/// `glow_futura_caps_large` of Fallout - Textures2.bsa, read 2026-11-27]. A sharp face's
/// lines are drawn `VectorFace::shift` right so their ink starts where the game font's did
/// (`crate::vector_font::screen_face`), its letters inside their advances by the font's side
/// bearings ([`sharp_right_edges`]). Placed by its ink a line looks the same in both fonts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Ink {
    /// Not read: each letter's picture box (`Glyph::before`, `width`) holds its ink.
    #[default]
    Boxes,
    /// The game font's picture read: each code's ink start and end from its place, `None`
    /// where it has none.
    Picture(Vec<Option<(f32, f32)>>),
    /// The sharp font (`crate::interface::VectorFace`): its lines' shift, size, weight and
    /// capitals.
    Sharp { shift: f32, em: f32, weight: u16, caps: bool },
}

/// A texel of the game font's picture that is its letters', not their glow: half bright and
/// half opaque at least (as `crate::vector_font::ink_leads` measures).
fn inked(p: &[u8]) -> bool {
    (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) * u32::from(p[3]) >= 128 * 3 * 255
}

impl Ink {
    /// The ink of `face`, whose game font's picture (a `.tex`, plain texels) is in `images`.
    pub fn of(face: &Face, images: &Assets<Image>) -> Ink {
        use bevy::render::render_resource::TextureFormat;
        if let Some(v) = &face.vector {
            return Ink::Sharp { shift: v.shift, em: v.em, weight: v.weight, caps: v.caps };
        }
        let Some(image) = face.image.as_ref().and_then(|(h, _)| images.get(h)) else { return Ink::Boxes };
        if !matches!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb) {
            return Ink::Boxes;
        }
        image.data.as_deref().map_or(Ink::Boxes, |rgba| Ink::read(&face.font, rgba, image.width(), image.height()))
    }

    /// Each code's ink in a font's picture of `tex_w` by `tex_h` texels, four bytes each.
    pub fn read(font: &Font, rgba: &[u8], tex_w: u32, tex_h: u32) -> Ink {
        let (w, h) = (tex_w as usize, tex_h as usize);
        let column = |x: usize, rows: std::ops::Range<usize>| rows.clone().any(|y| rgba.get(4 * (y * w + x)..4 * (y * w + x) + 4).is_some_and(inked));
        let one = |g: &fnv_font::Glyph| {
            if !g.drawn() {
                return None;
            }
            let (x0, y0) = ((g.uv[0] * tex_w as f32).round() as usize, (g.uv[1] * tex_h as f32).round() as usize);
            let (x1, y1) = (((g.uv[2] * tex_w as f32).round() as usize).min(w), ((g.uv[3] * tex_h as f32).round() as usize).min(h));
            let per_unit = x1.saturating_sub(x0) as f32 / g.width;
            let first = (x0..x1).find(|&x| column(x, y0..y1))?;
            let last = (x0..x1).rev().find(|&x| column(x, y0..y1))?;
            Some((g.before + (first - x0) as f32 / per_unit, g.before + (last + 1 - x0) as f32 / per_unit))
        };
        Ink::Picture(font.glyphs.iter().map(one).collect())
    }

    /// Where the letter `p` of a line in `font` is inked, from its place.
    fn letter(&self, font: &Font, p: &fnv_font::Placed) -> Option<(f32, f32)> {
        let g = font.bitmap_glyph(p);
        let boxed = g.drawn().then_some((g.before, g.before + g.width));
        match self {
            Ink::Boxes => boxed,
            Ink::Picture(codes) => codes.get(usize::from(p.code)).copied().flatten().or(boxed),
            Ink::Sharp { shift, em, weight, caps } => {
                let c = if *caps { p.ch.to_uppercase().next().unwrap_or(p.ch) } else { p.ch };
                let m = crate::vector_font::metrics().filter(|m| m.has(c));
                let Some(m) = m else { return boxed.map(|(a, b)| (a + shift, b + shift)) };
                // The room after the outline at the font's default weight, kept at this one.
                let right = sharp_right_edges().get(usize::from(m.glyph(c))).map_or(m.advance(c), |&x| f32::from(x) / m.units_per_em);
                let after = m.advance(c) - right;
                Some((shift + m.lead(c) * em, shift + (m.advance_at(c, *weight) - after) * em))
            }
        }
    }

    /// Where `line`'s ink starts and ends from the line's start; `None` with nothing inked.
    pub fn span(&self, font: &Font, line: &Line) -> Option<(f32, f32)> {
        line.glyphs.iter().filter_map(|p| self.letter(font, p).map(|(a, b)| (p.x + a, p.x + b))).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// The start that puts `line`'s ink's middle on `middle` (its room's without ink).
    pub fn centred(&self, font: &Font, line: &Line, middle: f32) -> f32 {
        self.span(font, line).map_or(middle - line.width / 2.0, |(a, b)| middle - (a + b) / 2.0)
    }

    /// The start that ends `line`'s ink at `end` (its room without ink).
    pub fn ended(&self, font: &Font, line: &Line, end: f32) -> f32 {
        self.span(font, line).map_or(end - line.width, |(_, b)| end - b)
    }

    /// The start that starts `line`'s ink at `start` (its room's start without ink).
    pub fn started(&self, font: &Font, line: &Line, start: f32) -> f32 {
        self.span(font, line).map_or(start, |(a, _)| start - a)
    }
}

/// Each glyph's right edge (the `glyf` header's xMax) in the sharp font's units at its
/// default weight, by glyph; empty if the file does not read [documented: OpenType 1.9,
/// the table directory, `head` indexToLocFormat at byte 50, `maxp` numGlyphs at 4, `loca`,
/// the `glyf` header's xMax at byte 6]. `crate::vector_font::Metrics` has the room before
/// each outline, not after it; Roboto Condensed's "1" has 0.18 of the em after its outline
/// and 0.08 before [observed: the font file].
fn sharp_right_edges() -> &'static [i16] {
    static READ: std::sync::OnceLock<Vec<i16>> = std::sync::OnceLock::new();
    READ.get_or_init(|| right_edges(crate::vector_font::FONT_BYTES).unwrap_or_default())
}

fn right_edges(b: &[u8]) -> Option<Vec<i16>> {
    let u16_at = |at: usize| b.get(at..at + 2).map(|s| u16::from_be_bytes([s[0], s[1]]));
    let u32_at = |at: usize| b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize);
    let tables = usize::from(u16_at(4)?);
    let find = |tag: &[u8]| (0..tables).map(|i| 12 + 16 * i).find(|&r| b.get(r..r + 4) == Some(tag)).and_then(|r| u32_at(r + 8));
    let (head, maxp, loca, glyf) = (find(b"head")?, find(b"maxp")?, find(b"loca")?, find(b"glyf")?);
    let long = u16_at(head + 50)? != 0;
    let at = |g: usize| if long { u32_at(loca + 4 * g) } else { u16_at(loca + 2 * g).map(|o| 2 * usize::from(o)) };
    (0..usize::from(u16_at(maxp + 4)?))
        .map(|g| {
            let (start, end) = (at(g)?, at(g + 1)?);
            Some(if end > start { u16_at(glyf + start + 6)? as i16 } else { 0 })
        })
        .collect()
}

/// How far below its place at the original's size the prompt stands at UI scale `scale`,
/// in the HUD's units: the HUD's pieces keep to the view's foot, the prompt is placed from
/// the view's middle, so at 100% the prompt's lines stand level with the HP and AP
/// decorations as in the original and at any other scale they would part. Moved by the
/// view's half (480 units) less its half at the scale, they stay level at every scale
/// [design: the prompt aligned to the HP/AP decorations at every HUD scale, as at 100%].
pub(crate) fn prompt_drop(scale: f32) -> f32 {
    if scale > 0.0 { 480.0 * (1.0 / scale - 1.0) } else { 0.0 }
}

// ---- drawing ----------------------------------------------------------------------------

/// The enemy health bar names the actor it shows (`crate::hud_target`): while it shows the
/// actor under the crosshair, the prompt under the crosshair is not drawn, so the name is
/// not written twice [owner's playtest, 2026-10-16: the bar's name and the prompt's both
/// over a cazador in combat].
pub fn under_bar(t: &Targeted, bar_form_id: u32) -> bool {
    t.form_id == bar_form_id
}

/// Whether the crosshair's arrows part with the weapon's spread (module notes).
#[derive(Resource, Clone, Copy, Debug)]
pub struct DynamicCrosshair(pub bool);

impl Default for DynamicCrosshair {
    fn default() -> Self {
        DynamicCrosshair(true)
    }
}

/// What the dynamic crosshair looks like with a gun or thrown weapon drawn (module
/// notes): the gun cross, or the arrows parting [owner 2026-10-30].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrosshairStyle {
    /// The four bars of §7.
    #[default]
    Cross,
    /// A dot in the middle (§8).
    Dot,
    /// The four bars with a dot in the middle (§8).
    CrossAndDot,
    /// A circle of four arcs that opens with the spread (§8).
    Circle,
    /// The plain crosshair's two arrows, parting with the spread (§6).
    Arrows,
}

impl CrosshairStyle {
    pub const ALL: [CrosshairStyle; 5] = [CrosshairStyle::Cross, CrosshairStyle::Dot, CrosshairStyle::CrossAndDot, CrosshairStyle::Circle, CrosshairStyle::Arrows];

    pub fn name(self) -> &'static str {
        match self {
            CrosshairStyle::Cross => "Cross",
            CrosshairStyle::Dot => "Dot",
            CrosshairStyle::CrossAndDot => "Cross and dot",
            CrosshairStyle::Circle => "Circle",
            CrosshairStyle::Arrows => "Arrows",
        }
    }

    /// The style of this name, any case.
    pub fn by_name(name: &str) -> Option<CrosshairStyle> {
        CrosshairStyle::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

fn style_pick(w: &mut World, name: &str) -> bool {
    match CrosshairStyle::by_name(name) {
        Some(s) => {
            *w.resource_mut::<CrosshairStyle>() = s;
            true
        }
        None => false,
    }
}

/// Whether the glance keeps the crosshair off the screen, anywhere from coming up to gone
/// down. The full Pip-Boy pauses, leaves `PlayState::Playing` and takes the crosshair
/// with it as on main; the glance never pauses, so it is asked here [observed: buckallobill,
/// in game: the crosshair drew over the glance].
pub fn pipboy_hides_crosshair(glance: Option<&crate::pipboy::glance::Glance>) -> bool {
    glance.is_some_and(|g| g.shown())
}

pub struct ReticlePlugin;

impl Plugin for ReticlePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DynamicCrosshair>()
            .init_resource::<CrosshairStyle>()
            .init_resource::<look::ArrowPicture>()
            .add_systems(Update, (draw.in_set(PlaySet::Ui).in_set(crate::test_aid::activation_sweep::Draw), look::update_preview));
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "dynamic-crosshair",
                group: crate::pause::GROUP_MENUS,
                label: "Dynamic crosshair",
                note: "On: with a gun or thrown weapon drawn the crosshair opens with how wide your shots spread now. Off: the arrows stay together.",
                switches: "",
                get: |w| w.resource::<DynamicCrosshair>().0,
                set: |w, on| w.resource_mut::<DynamicCrosshair>().0 = on,
                slider: None,
            },
        );
        crate::settings::add_choice_list(
            app,
            crate::settings::Setting {
                key: "crosshair-style",
                group: crate::pause::GROUP_MENUS,
                label: "Crosshair style",
                note: "With a gun or thrown weapon drawn; otherwise the arrows show. Cross: four bars that part with the spread. Dot, Cross and dot, Circle. Arrows: the original's.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList {
                names: |_| CrosshairStyle::ALL.iter().map(|s| s.name().to_string()).collect(),
                chosen: |w| w.resource::<CrosshairStyle>().name().to_string(),
                pick: style_pick,
                save: |w| w.resource::<CrosshairStyle>().name().to_string(),
                load: style_pick,
                ask_keep: false,
            },
        );
        look::add_rows(app);
    }
}

/// What the crosshair and the prompt are drawn with, read the first time play starts.
struct Kit {
    face: Face,
    plain: Option<Picture>,
    filled: Option<Picture>,
    divider: Option<Picture>,
    /// NVForever's PlayStation face button glyphs, in [`crate::pad::Glyph::FACES`]'s order.
    glyphs: Vec<Handle<Image>>,
    /// Where the face's letters are inked: the sharp lines are centred by it.
    ink: Ink,
}

impl Kit {
    fn load(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Kit {
        let mut pictures = Pictures::load(data);
        let mut picture = |path: &str| pictures.picture(path, data, images, bc);
        let (plain, filled, divider) = (picture(PLAIN), picture(FILLED), picture(DIVIDER));
        let glyphs = crate::pad::Glyph::FACES.iter().map(|g| images.add(g.image(GLYPH_PIXELS))).collect();
        let face = crate::interface::screen_face(FONT, plain_font(36.0, 17.0), data, images, bc);
        let ink = Ink::of(&face, images);
        Kit { face, plain, filled, divider, glyphs, ink }
    }
}

#[derive(Component)]
pub(crate) struct Root;

/// One of the two crosshairs: the filled one is shown while something can be used. The
/// plain one is drawn in two halves (`side` −1 left, 1 right) that the spread moves apart.
#[derive(Component)]
struct Cross {
    filled: bool,
    side: f32,
}

/// One of the drawn crosshair's pieces (module notes, [`look::Piece`]).
#[derive(Component)]
struct Drawn(look::Piece);

/// How far an arrow's tip stands from the view's middle for a cone of `cone` degrees
/// (half-angle) in a view `fov` radians high, in the interface's units (960 to the view's
/// height): where the cone's edge meets the screen.
pub fn spread_units(cone: f32, fov: f32) -> f32 {
    spread_raw(cone, fov).clamp(0.0, MAX_SPREAD)
}

/// As [`spread_units`] without the limit (the look's scale and limit apply after).
pub fn spread_raw(cone: f32, fov: f32) -> f32 {
    let half = (fov / 2.0).tan();
    if half <= 0.0 {
        return 0.0;
    }
    cone.to_radians().tan() / half * 480.0
}

/// The half of a picture: its left or right half.
fn half_rect(rect: Option<Rect>, side: f32) -> Rect {
    let r = rect.unwrap_or(Rect::new(0.0, 0.0, RETICLE, RETICLE));
    let mid = (r.min.x + r.max.x) / 2.0;
    if side < 0.0 {
        Rect::new(r.min.x, r.min.y, mid, r.max.y)
    } else {
        Rect::new(mid, r.min.y, r.max.x, r.max.y)
    }
}

fn picture_node((image, rect): Picture, color: Color) -> ImageNode {
    ImageNode { rect, color, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }
}

fn spawn(commands: &mut Commands, kit: &Kit) {
    let middle = Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        top: Val::Percent(50.0),
        width: Val::Px(0.0),
        height: Val::Px(0.0),
        ..default()
    };
    let color = amber(255.0);
    commands.spawn((Root, middle, Visibility::Hidden, Pickable::IGNORE)).with_children(|r| {
        let half = RETICLE / 2.0;
        match kit.plain.clone() {
            Some((image, rect)) => {
                for side in [-1.0, 1.0] {
                    let x = if side < 0.0 { -half } else { 0.0 };
                    // In vector while Sharp (`crate::vector_hud`), each half its own shape.
                    let shape = if side < 0.0 { Decoration::CrossLeft } else { Decoration::CrossRight };
                    r.spawn((Cross { filled: false, side }, at(x, -half, half, RETICLE), picture_node((image.clone(), Some(half_rect(rect, side))), color), Visibility::Hidden, DrawnByTiles, Decor::new(shape)));
                }
            }
            None => {
                for side in [-1.0, 1.0] {
                    r.spawn((Cross { filled: false, side }, at(if side < 0.0 { -5.0 } else { 2.0 }, -1.5, 3.0, 3.0), BackgroundColor(color), Visibility::Hidden, DrawnByTiles));
                }
            }
        }
        match kit.filled.clone() {
            Some(p) => r.spawn((Cross { filled: true, side: 0.0 }, at(-half, -half, RETICLE, RETICLE), picture_node(p, color), Visibility::Hidden, DrawnByTiles, Decor::new(Decoration::CrossFilled))),
            None => r.spawn((Cross { filled: true, side: 0.0 }, at(-3.0, -3.0, 6.0, 6.0), BackgroundColor(color), Visibility::Hidden, DrawnByTiles)),
        };
        for piece in look::PIECES {
            look::spawn_piece(r, piece, (Drawn(piece), DrawnByTiles));
        }
        r.spawn((Texts, Node { position_type: PositionType::Absolute, top: crate::interface::u(prompt_drop(crate::interface::ui_scale())), ..default() }));
    });
}

fn spawn_texts(p: &mut ChildSpawnerCommands, kit: &Kit, prompt: &Prompt) {
    let color = if prompt.crime { crime_colour() } else { amber(255.0) };
    let color = if prompt.grey { color.with_alpha(GREY) } else { color };
    // The game font: the game's places. The sharp letters: their lines centred by their ink,
    // the divider and its figures nearer the name.
    let l = if kit.face.vector.is_some() {
        let mut l = layout_inked(prompt, &kit.face.font, &kit.ink);
        if let Some(corner) = l.divider.as_mut() {
            corner.y -= SHARP_RAISE;
            let (_, named, figures) = text_groups(prompt, true);
            for set in &mut l.texts[named..figures] {
                set.base -= SHARP_RAISE;
            }
        }
        l
    } else {
        layout(prompt, &kit.face.font)
    };
    if let (Some(corner), Some(picture)) = (l.divider, kit.divider.clone()) {
        p.spawn((at(corner.x, corner.y, DIVIDER_SIZE.x, DIVIDER_SIZE.y), picture_node(picture, color), Decor::new(Decoration::PromptDivider)));
    }
    for set in &l.texts {
        set_text(p, &kit.face, set, Vec2::ZERO, color, ());
    }
    for (g, corner, side) in [l.glyph, l.glyph2].into_iter().flatten() {
        let i = crate::pad::Glyph::FACES.iter().position(|x| *x == g).unwrap_or(0);
        if let Some(image) = kit.glyphs.get(i) {
            p.spawn((at(corner.x, corner.y, side, side), ImageNode { color, ..ImageNode::new(image.clone()) }));
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    (state, wheel, style, chosen, mut arrow_picture, aim_zoom): (Res<State<PlayState>>, Option<Res<crate::weapon_wheel::WeaponWheel>>, Option<Res<CrosshairStyle>>, Option<Res<look::CrosshairLook>>, Option<ResMut<look::ArrowPicture>>, Option<Res<crate::aim_zoom::AimZoom>>),
    target: Res<Target>,
    sim: Res<SimState>,
    (combat, hostile, bar, camera, time, dynamic, control): (Option<Res<crate::combat::Combat>>, Option<Res<crate::hud_target::AimHostile>>, Option<Res<crate::hud_target::HudTarget>>, Query<&Projection, With<crate::PlayerCamera>>, Res<Time>, Option<Res<DynamicCrosshair>>, Option<Res<crate::control::PlayerControl>>),
    (mut spread, mut tile_logged, mut ui_supp_cache, mut words_key): (
        Local<f32>,
        Local<Option<bool>>,
        Local<Option<((u64, u64, u64, bool), (bool, bool))>>,
        Local<Option<(look::Shown, CrosshairStyle, bool)>>,
    ),
    mut logged: Local<(bool, i32, bool, Option<String>, Option<bool>, Option<String>, Option<CrosshairStyle>, Option<bool>)>,
    (locks, bindings, creator, sights, scope, driven, kill_cam, tweaks, vats): (
        Option<Res<ControlLocks>>,
        Option<Res<crate::bindings::Bindings>>,
        Option<Res<crate::creator::CreatorMenu>>,
        Option<Res<crate::aim_zoom::TrueSights>>,
        Option<Res<crate::aim_zoom::Scope>>,
        Option<Res<crate::player::ViewDriven>>,
        Option<Res<crate::kill_cam::KillCam>>,
        Option<Res<crate::tweaks::TweakSettings>>,
        Option<Res<crate::vats_mode::VatsMode>>,
    ),
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    mut kit: Local<Option<Kit>>,
    (mut shown, mut sweep, campfires): (Local<Option<Prompt>>, Option<ResMut<crate::test_aid::activation_sweep::ActivationSweep>>, Option<Res<crate::campfire::Campfires>>),
    mut root: Query<&mut Visibility, With<Root>>,
    (mut crosses, mut bars, mut rings): (
        Query<(&Cross, &mut Visibility, &mut Node, Option<&mut ImageNode>), (Without<Root>, Without<look::Ring>)>,
        Query<(&Drawn, &mut Visibility, &mut Node, &mut BackgroundColor, &mut Outline, Option<&Children>), (Without<Root>, Without<Cross>, Without<look::Ring>)>,
        look::Rings,
    ),
    (texts, (roots, mut rebuild, mut seen), glance, arm, arm_seat, script): (Query<Entity, With<Texts>>, (Query<Entity, With<Root>>, crate::interface::HudRebuild, Local<u32>), Option<Res<crate::pipboy::glance::Glance>>, Option<Res<crate::armwrestle::ArmScreen>>, Option<Res<crate::armwrestle_coop::ArmSeat>>, Option<Res<crate::script::ScriptState>>),
) {
    let _probe = bevy::log::info_span!("upd::ui_reticle").entered();
    // Record only what this drawing pass shows, including early hidden returns
    // [design: #2528, test_aid/activation_sweep.rs].
    if let Some(s) = sweep.as_deref_mut() {
        s.drawn = None;
    }
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631).
    let _hud = crate::interface::hud_units();
    // The HUD's scale changed (split screen): the crosshair and the prompt are made again
    // at it.
    if rebuild.stale() {
        for e in &roots {
            commands.entity(e).try_despawn();
        }
        *kit = None;
        *shown = None;
        return;
    }
    // Not over the character creator, whatever state the opening leaves the game in
    // [owner 2026-10-17: "E) Talk" stayed under it]. Nor while an idle holds the camera
    // (the opening's wake-up, `crate::player::ViewDriven`): only subtitles then [owner
    // 2026-10-24: "E) Talk Doc Mitchell" showed in the starting bed sequence].
    let held = driven.is_some_and(|d| d.0);
    // Nor while a kill camera plays (`crate::kill_cam`) [owner's playtest request #1034],
    // nor under the weapon wheel (docs/design/weapon-wheel.md §7).
    let killcam = kill_cam.is_some_and(|k| k.active());
    // Nor while the classic VATS style chooses targets: the pointer and the target screen
    // have the view [observed: the owner's screenshots of the original's VATS, 2026-11-10,
    // no crosshair and no prompt].
    // Nor while it plays its queued attacks (`VatsMode::playing_back`).
    let targeting = vats.is_some_and(|v| v.classic_target().is_some() || v.playing_back());
    let playing = *state.get() == PlayState::Playing && !creator.is_some_and(|c| c.is_open()) && !held && !killcam && !targeting && !wheel.is_some_and(|w| w.is_open());
    // What the idle keeps off the screen, once per target.
    let kept = held.then(|| target.0.as_ref().map(|t| t.name.clone())).flatten();
    if kept != logged.3 {
        if let Some(name) = &kept {
            info!("reticle: no prompt on \"{name}\": an idle holds the camera");
        }
        logged.3 = kept;
    }
    if crate::interface::letters_changed(&mut seen) {
        // New letters (`crate::vector_font::screen_face`): the prompt's face made again and
        // the prompt drawn again.
        if let Some(k) = kit.as_mut() {
            k.face = crate::interface::screen_face(FONT, plain_font(36.0, 17.0), data.as_deref(), &mut images, bc_supported(formats.as_deref()));
            k.ink = Ink::of(&k.face, &images);
        }
        *shown = None;
    }
    let Some(kit) = kit.as_ref() else {
        if playing {
            let loaded = Kit::load(data.as_deref(), &mut images, bc_supported(formats.as_deref()));
            spawn(&mut commands, &loaded);
            if let Some(a) = arrow_picture.as_deref_mut() {
                a.0 = loaded.plain.clone();
            }
            *kit = Some(loaded);
        }
        return;
    };
    let show = |on: bool| if on { Visibility::Inherited } else { Visibility::Hidden };
    // Down a gun's true iron sights the sights are the aim, through a scope its reticle
    // (docs/spec-notes/weapon-scopes.md §2): no crosshair, unless the crosshair's aiming
    // or scope row puts a dot there (`look::shown`, #6663).
    let scoped = scope.is_some_and(|s| s.on);
    // The player's tweak hides it while reloading too [design: docs/design/tweaks.md].
    // Reloading now (a reload or a jam's clearing), not `WeaponAnim::reload`, which names the
    // weapon's reload clip and is set for every weapon held: read as "reloading" it hid the
    // crosshair and every prompt for good with this tweak on (#4611).
    let reloading = tweaks.as_ref().is_some_and(|t| t.hide_crosshair_reloading) && combat.as_deref().is_some_and(crate::combat::Combat::player_reloading);
    // The player's tweak keeps it down the iron sights (a scope still hides it) [design: docs/design/tweaks.md].
    let keep = tweaks.as_ref().is_some_and(|t| t.crosshair_when_aiming);
    let look = chosen.as_deref().copied().unwrap_or_default();
    let style = style.map_or_else(CrosshairStyle::default, |s| *s);
    let dynamic = dynamic.is_none_or(|d| d.0);
    let third = control.as_ref().is_some_and(|c| c.third_person_view());
    let situation = look::Situation {
        gun: combat.as_ref().is_some_and(|c| c.crosshair_cone.is_some()),
        shotgun: combat.as_ref().is_some_and(|c| c.crosshair_aim_cone.is_some()),
        third_person: third,
        sights: sights.is_some_and(|s| s.0),
        aiming: aim_zoom.is_some_and(|a| a.aimed),
        scoped,
        keep_down_sights: keep,
    };
    let plain = look::shown(dynamic, style, &look, situation);
    // Hidden down the sights or by a scope: the crosshair and its prompt go, as before.
    let sights = (plain == look::Shown::Hidden && ((situation.sights && !keep) || scoped)) || reloading;
    if sights != logged.2 {
        logged.2 = sights;
        info!("crosshair: {}", if !sights { "shown again" } else if scoped { "hidden by the scope" } else if reloading { "hidden while reloading" } else { "hidden down the true iron sights" });
    }
    for mut v in &mut root {
        // The Tweaks tab's crosshair key hides it [design: docs/design/tweaks.md].
        v.set_if_neq(show(playing && !sights && !tweaks.as_ref().is_some_and(|t| t.crosshair_hidden)));
    }
    if !playing || sights {
        return;
    }
    // The glance up while still playing: no crosshair; the prompt stays (the player
    // still walks and acts).
    let pip_up = pipboy_hides_crosshair(glance.as_deref());
    if logged.7 != Some(pip_up) {
        if pip_up || logged.7.is_some() {
            info!("crosshair: {}", if pip_up { "hidden under the Pip-Boy" } else { "back from under the Pip-Boy" });
        }
        logged.7 = Some(pip_up);
    }
    let mut locks = locks.as_deref().copied().unwrap_or_default();
    // Nor over an arm-wrestling match: its card holds the keys (in co-op it stays up while
    // playing). Nor is the crosshair itself over the bout and its result, drawn by the
    // table's own HUD (`ArmSeat::hud`): it sat on the clasped hands [design].
    let wrestling = arm.is_some_and(|a| a.0.is_some());
    let bout = arm_seat.is_some_and(|a| a.hud);
    locks.movement |= pip_up || bout;
    locks.rollover |= wrestling;
    let aimed = target.0.as_ref().is_some_and(Targeted::prompted);
    let foe = hostile.is_some_and(|h| h.0);
    // The chosen colour, red over a hostile, at the crosshair's opacity.
    let colour = look.faded(if foe || target.0.as_ref().is_some_and(|t| t.crime) { crime_colour() } else { look.colour() });
    // The arrows' tips on the cone's edge, moving there a share of the way each frame.
    let fov = camera.iter().find_map(|p| match p {
        Projection::Perspective(p) => Some(p.fov),
        _ => None,
    });
    if logged.4 != Some(dynamic) {
        info!("reticle: dynamic crosshair {}", if dynamic { "on" } else { "off: the arrows stay together" });
        logged.4 = Some(dynamic);
    }
    // A shotgun's aim alone with the Shotguns row on Aim (`Combat::crosshair_aim_cone`).
    let cone = combat.as_ref().and_then(|c| if look.shotgun_aim() { c.crosshair_aim_cone.or(c.crosshair_cone) } else { c.crosshair_cone });
    let want = match (cone.filter(|_| plain.spreads()), fov) {
        (Some(cone), Some(fov)) => look.spread_on_screen(spread_raw(cone, fov)),
        _ => 0.0,
    };
    let share = (look.spread_speed() * time.delta_secs() * 60.0).min(1.0);
    *spread += (want - *spread) * share;
    if (want - *spread).abs() < 0.05 {
        *spread = want;
    }
    // One line when the colour changes or the spread settles somewhere new.
    let now = (foe, spread.round() as i32);
    if now.0 != logged.0 || (*spread == want && (now.1 - logged.1).abs() >= 2) {
        info!("reticle: {} spread {:.1} (cone {:.2} deg)", if foe { "hostile" } else { "plain" }, *spread, cone.unwrap_or(0.0));
        (logged.0, logged.1) = now;
    }
    if logged.6 != Some(style) {
        info!("reticle: crosshair style {}", style.name());
        logged.6 = Some(style);
    }
    // What the crosshair is now (module notes, `look::shown`): one line when it changes.
    let cur_words_key = (plain, style, situation.gun);
    if *words_key != Some(cur_words_key) {
        *words_key = Some(cur_words_key);
        let words = look::words(plain, style, situation.gun);
        if logged.5.as_deref() != Some(words.as_str()) {
            info!("reticle: {words}");
            logged.5 = Some(words);
        }
    }
    let hud_ui = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.ui_tree);
    let engine_zero = situation.aiming || situation.sights || scoped;
    let (info_hidden, reticle_hidden) = match hud_ui {
        Some(ui) => {
            let key = (ui.instance_id(), ui.shape(), ui.value_gen(), engine_zero);
            match *ui_supp_cache {
                Some((k, val)) if k == key => val,
                _ => {
                    let val = (hud_info_suppressed(ui), hud_reticle_suppressed(ui, engine_zero));
                    *ui_supp_cache = Some((key, val));
                    val
                }
            }
        }
        None => {
            *ui_supp_cache = None;
            (false, false)
        }
    };
    // One line when the HUD's ReticleCenter starts or stops hiding the crosshair: the
    // only hide that said nothing before (#7741).
    if *tile_logged != Some(reticle_hidden) {
        if reticle_hidden || tile_logged.is_some() {
            info!("crosshair: {}", if reticle_hidden { "hidden: the HUD's ReticleCenter is hidden or off the screen (a script or menu mod)" } else { "the HUD's ReticleCenter shows again" });
        }
        *tile_logged = Some(reticle_hidden);
    }
    // The player's tweaks: no crosshair in first or in third person (the prompt stays)
    // [design: docs/design/tweaks.md].
    let view_hidden = reticle_hidden || tweaks.as_ref().is_some_and(|t| if third { t.hide_crosshair_third } else { t.hide_crosshair_first });
    for (d, mut v, mut node, mut fill, mut edge, children) in &mut bars {
        let on = look::apply(d.0, plain, &look, *spread, colour, (&mut node, &mut fill, &mut edge), children, &mut rings);
        v.set_if_neq(show(!view_hidden && !locks.movement && !aimed && on));
    }
    let arrows = matches!(plain, look::Shown::Arrows { .. });
    // The vector arrows' tips stand further from the middle (`crate::vector_hud::CHEVRON_TIP`).
    let tip = if crate::vector_font::sharp() { crate::vector_hud::CHEVRON_TIP } else { TIP };
    let shift = if plain.spreads() { (*spread - tip).max(0.0) } else { 0.0 };
    for (c, mut v, mut node, image) in &mut crosses {
        v.set_if_neq(show(!view_hidden && !locks.movement && c.filled == aimed && (c.filled || arrows)));
        if let Some(mut image) = image.filter(|i| i.color != colour) {
            image.color = colour;
        }
        if !c.filled {
            let half = RETICLE / 2.0;
            let x = if c.side < 0.0 { -half - shift } else { shift };
            let want_left = crate::interface::u(x);
            if node.left != want_left && kit.plain.is_some() {
                node.left = want_left;
            }
        }
    }
    let barred = |t: &Targeted| bar.as_ref().and_then(|b| b.0.as_ref()).is_some_and(|b| under_bar(t, b.form_id));
    // Quick Loot's list stands for the prompt while it shows (`crate::quick_loot`);
    // a HUD mod that hides or moves `HUDMainMenu/Info` (or `InfoWrap`) offscreen
    // suppresses the hand-built prompt so no duplicate draws alongside its replacement.
    let want = target.0.as_ref().filter(|t| !info_hidden && !locks.rollover && t.prompted() && !barred(t) && !crate::quick_loot::holds_input()).map(|t| Prompt::bound(t, &sim, bindings.as_deref()).with_second(t, campfires.as_deref(), bindings.as_deref()));
    if *shown != want {
        let Ok(e) = texts.single() else { return };
        commands.entity(e).despawn_related::<Children>().with_children(|p| {
            if let Some(prompt) = &want {
                spawn_texts(p, kit, prompt);
            }
        });
        // What the prompt says, once per change (docs/spec-notes/cells-refs.md §3).
        if let Some(p) = &want {
            match &p.second {
                Some((key, second)) => info!("reticle: prompt \"{}\" and \"{key} {second}\" on \"{}\"", p.action, p.name),
                None => info!("reticle: prompt \"{}\" on \"{}\"", p.action, p.name),
            }
        }
        *shown = want;
    }
    if let Some(s) = sweep.as_deref_mut() {
        s.drawn = shown.clone();
    }
}

/// Whether a tile in `HUDMainMenu` has been explicitly hidden (`visible == 0` while the
/// HUD root itself is visible, or `alpha <= 0`) or moved completely outside the HUD
/// virtual viewport (`x`/`y`, e.g. `SetUIFloatMultiple "HUDMainMenu/Info" "x" -5000`)
/// [design]. Unmodded vanilla `FalloutNV.esm` leaves `Info` and `ReticleCenter` onscreen
/// with positive alpha and non-zero `visible`, so this returns `false` on stock installs.
/// `visible_counts` false leaves `visible` out: the engine wrote 0 there itself this frame.
fn tile_hidden_or_offscreen(ui: &fnv_ui::Ui, root: fnv_ui::TileId, tile_id: fnv_ui::TileId, default_w: f64, default_h: f64, visible_counts: bool) -> bool {
    let root_visible = ui.tile(root).get("visible").is_none_or(fnv_ui::Value::truthy);
    let tile = ui.tile(tile_id);
    if !tile.live {
        return false;
    }
    if visible_counts && root_visible && tile.get("visible").is_some_and(|v| !v.truthy()) {
        return true;
    }
    if tile.get("alpha").is_some_and(|v| v.num() <= 0.0) {
        return true;
    }
    let screen = ui.tile(ui.screen());
    let size = screen.get("width").zip(screen.get("height")).map(|(w, h)| (w.num(), h.num()));
    let (view_w, view_h) = match size.filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0) {
        Some((sw, sh)) => {
            let scale = f64::from(crate::interface::ui_scale()).max(0.1);
            let vh = 960.0 / scale;
            (vh * sw / sh, vh)
        }
        None => (1707.0, 960.0),
    };
    let w = tile.get("width").map_or(default_w, fnv_ui::Value::num).max(0.0);
    let h = tile.get("height").map_or(default_h, fnv_ui::Value::num).max(0.0);
    if let Some(x) = tile.get("x").map(fnv_ui::Value::num).filter(|x| x.is_finite()) {
        if x + w <= 0.0 || x >= view_w {
            return true;
        }
    }
    if let Some(y) = tile.get("y").map(fnv_ui::Value::num).filter(|y| y.is_finite()) {
        if y + h <= 0.0 || y >= view_h {
            return true;
        }
    }
    false
}

/// Whether a script or mod XML has hidden or moved `HUDMainMenu/Info` (or `InfoWrap`, or
/// its prompt caption children) offscreen in the tile tree, suppressing the hand-built
/// crosshair prompt.
pub(crate) fn hud_info_suppressed(ui: &fnv_ui::Ui) -> bool {
    let Some(root) = ui.find_tile("HUDMainMenu") else { return false };
    let info = ui.find_child_path(root, "Info").or_else(|| ui.find_child_path(root, "InfoWrap/Info"));
    let Some(info) = info else { return false };
    let wrap = ui.find_child_path(root, "InfoWrap").filter(|&w| ui.tile(info).parent == Some(w));
    if tile_hidden_or_offscreen(ui, root, info, 320.0, 80.0, true)
        || wrap.is_some_and(|w| tile_hidden_or_offscreen(ui, root, w, 320.0, 80.0, true))
    {
        return true;
    }
    // Defense-in-depth: if a script moved Info's caption children far offscreen (e.g.
    // `SetUIFloatMultiple "HUDMainMenu/Info" "x" -5000`), suppress the hand-built prompt.
    let screen = ui.tile(ui.screen());
    let view_w = screen
        .get("width")
        .zip(screen.get("height"))
        .map(|(w, h)| (w.num(), h.num()))
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .map_or(1707.0, |(w, h)| (960.0 * w / h).floor());
    ["justify_center_text:2", "justify_center_hotrect"].iter().any(|child| {
        ui.find_child_path(info, child).is_some_and(|c| {
            let t = ui.tile(c);
            let x_off = t.get("x").map(fnv_ui::Value::num).filter(|v| v.is_finite()).is_some_and(|x| x <= -1000.0 || x >= view_w + 1000.0);
            let y_off = t.get("y").map(fnv_ui::Value::num).filter(|v| v.is_finite()).is_some_and(|y| y <= -1000.0 || y >= 1960.0);
            x_off || y_off
        })
    })
}

/// Whether a script or mod XML has hidden or moved `HUDMainMenu/ReticleCenter` offscreen
/// in the tile tree, suppressing the hand-built crosshair. `engine_zero`: aiming, down the
/// true sights or through a scope, where `fnv_game::ui_hud::write` itself writes the
/// piece's `visible` 0 [observed: hud.md §14.1]; that 0 is not a mod's, so only `alpha`
/// and the place count then, and the crosshair rows decide what shows (#7741).
pub(crate) fn hud_reticle_suppressed(ui: &fnv_ui::Ui, engine_zero: bool) -> bool {
    let Some(root) = ui.find_tile("HUDMainMenu") else { return false };
    let Some(reticle) = ui.find_child_path(root, "ReticleCenter") else { return false };
    tile_hidden_or_offscreen(ui, root, reticle, 63.0, 75.0, !engine_zero)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 17 wide: about the game's font 7.
    fn font() -> Font {
        plain_font(36.0, 17.0)
    }

    #[test]
    fn the_glance_up_without_a_pause_hides_the_crosshair() {
        use crate::pipboy::{glance::Glance, Phase};
        assert!(!pipboy_hides_crosshair(None));
        let mut glance = Glance::default();
        assert!(!pipboy_hides_crosshair(Some(&glance)), "down");
        for phase in [Phase::Raising, Phase::Up, Phase::Lowering] {
            glance.phase = phase;
            assert!(pipboy_hides_crosshair(Some(&glance)), "the glance {phase:?}");
        }
    }

    fn prompt(action: &str, name: &str, figures: Option<[&str; 2]>) -> Prompt {
        Prompt { action: action.into(), name: name.into(), figures: figures.map(|f| f.map(String::from)), crime: false, key: String::new(), note: None, grey: false, second: None }
    }

    #[test]
    fn two_actions_stand_side_by_side_centred_where_one_stands() {
        let one = layout(&prompt("Craft", "Campfire", None), &font());
        let two = Prompt { second: Some(("[R]".into(), "Light fire".into())), ..prompt("Craft", "Campfire", None) };
        let l = layout(&two, &font());
        let [key, action, key2, action2, name] = &l.texts[..] else { panic!("{:?}", l.texts) };
        assert_eq!(key2.line.text(), "[R]");
        assert_eq!(action2.line.text().replace(" ", ""), "Lightfire", "the words of the second action");
        // All four on the action line, left to right, with the gaps of the one action.
        assert!([key, action, key2, action2].iter().all(|t| t.base == ACTION_BASE));
        assert_eq!(key.x + key.line.width, action.x - KEY_GAP);
        assert_eq!(action.x + action.line.width + SECOND_GAP, key2.x);
        assert_eq!(key2.x + key2.line.width, action2.x - KEY_GAP);
        // The pair centred where the one action is; the name where it was.
        assert!(((key.x + action2.x + action2.line.width) / 2.0 - ACTION_X).abs() < 0.01);
        assert_eq!(name, &one.texts[2]);
        // The first key moves left with the pair: a PlayStation glyph stays before it.
        let ps = Prompt { key: "[Cross]".into(), ..two };
        let l = layout(&ps, &font());
        let (_, corner, side) = l.glyph.expect("a glyph");
        assert!(corner.x + side <= l.texts[0].x && l.texts[0].x < l.texts[1].x);
        let open = l.texts.last().unwrap();
        assert_eq!(open.line.text(), "[", "the \"[\" before the glyph");
        assert!(open.x + open.line.width < corner.x);
        assert_eq!(l.glyph2, None, "a keyboard letter for the second key has no glyph");
        // The second key too: "[", a glyph, "]", the pair still centred.
        let both = Prompt { key: "[Cross]".into(), second: Some(("[Triangle]".into(), "Light fire".into())), ..prompt("Craft", "Campfire", None) };
        let l = layout(&both, &font());
        let [_, action, key2, action2, _, open, open2] = &l.texts[..] else { panic!("{:?}", l.texts) };
        assert_eq!(key2.line.text(), "]");
        assert_eq!(open.line.text(), "[");
        assert_eq!(open2.line.text(), "[");
        let (g, corner, side) = l.glyph2.expect("a glyph for the second key");
        assert_eq!(g, crate::pad::Glyph::Triangle);
        assert!(corner.x + side <= key2.x && action.x + action.line.width < open2.x && open2.x + open2.line.width < corner.x && side > 0.0);
        assert_eq!(l.glyph.map(|g| g.0), Some(crate::pad::Glyph::Cross));
        assert!(((l.texts[0].x + action2.x + action2.line.width) / 2.0 - ACTION_X).abs() < 0.01);
        // Without a second action the line is as before.
        assert_eq!(one.texts.len(), 3);
    }

    #[test]
    fn crosshair_styles_are_known_by_their_names() {
        assert_eq!(CrosshairStyle::default(), CrosshairStyle::Cross);
        for s in CrosshairStyle::ALL {
            assert_eq!(CrosshairStyle::by_name(s.name()), Some(s));
        }
        assert_eq!(CrosshairStyle::by_name(" arrows "), Some(CrosshairStyle::Arrows));
        assert_eq!(CrosshairStyle::by_name("cross AND dot"), Some(CrosshairStyle::CrossAndDot));
        assert_eq!(CrosshairStyle::by_name("Ring"), None);
    }

    #[test]
    fn an_empty_container_says_so_under_its_name() {
        let p = Prompt { note: Some(EMPTY.into()), ..prompt("Open", "Footlocker", None) };
        let l = layout(&p, &font());
        let [_, _, name, note] = &l.texts[..] else { panic!("{:?}", l.texts) };
        assert_eq!((note.x + note.line.width / 2.0, note.base), (NAME_X, name.base + LINE_PITCH));
        assert_eq!(layout(&prompt("Open", "Footlocker", None), &font()).texts.len(), 3);
        assert_eq!(layout(&prompt("Open", "Footlocker", None), &font()).glyph, None);
        // A PlayStation face button: its glyph between a "[" and a "]" (#1452).
        let ps = Prompt { key: "[Cross]".into(), ..prompt("Open", "Footlocker", None) };
        let l = layout(&ps, &font());
        let (g, corner, side) = l.glyph.expect("a glyph");
        assert_eq!(g, crate::pad::Glyph::Cross);
        assert_eq!(l.texts[0].line.text(), "]");
        assert!(corner.x + side <= l.texts[0].x && side > 0.0);
        let open = l.texts.last().unwrap();
        assert_eq!(open.line.text(), "[");
        assert!(open.x + open.line.width <= corner.x);
        // "[L2]" has no glyph: written as it is.
        let l2 = Prompt { key: "[L2]".into(), ..prompt("Open", "Footlocker", None) };
        assert_eq!(layout(&l2, &font()).glyph, None);
    }

    #[test]
    fn the_action_and_the_name_are_centred_with_the_key_before_the_action() {
        let l = layout(&prompt("Open", "Gun Case", None), &font());
        assert_eq!(l.divider, None);
        let [key, action, name] = &l.texts[..] else { panic!("{:?}", l.texts) };
        // The key's end is the gap before the action, whatever the name's width.
        assert_eq!((key.x + key.line.width, key.base), (action.x - KEY_GAP, ACTION_BASE));
        assert_eq!(action.x + action.line.width / 2.0, ACTION_X);
        assert_eq!((name.x + name.line.width / 2.0, name.base), (NAME_X, ACTION_BASE + LINE_PITCH));
        let wider = layout(&prompt("Open", "A Much Longer Name", None), &font());
        assert_eq!(wider.texts[0], l.texts[0]);
    }

    /// The game font's ink, as font 7's: from 6 units into each letter's room to 4 past it.
    fn font7_ink() -> Ink {
        Ink::Picture(vec![Some((6.0, 21.0)); 256])
    }

    #[test]
    fn the_prompt_keeps_its_place_above_the_views_foot_at_every_scale() {
        // At the original's size it stands where the original's does.
        assert_eq!(prompt_drop(1.0), 0.0);
        // Its distance from the view's foot, in view units, scales as the HUD's pieces do.
        let from_foot = |scale: f32| 480.0 - scale * (ACTION_BASE + prompt_drop(scale));
        for scale in [0.5, 0.75, 1.25, 1.5] {
            assert!((from_foot(scale) - scale * from_foot(1.0)).abs() < 1e-3, "{scale}");
        }
    }

    #[test]
    fn the_sharp_lines_are_centred_by_their_ink() {
        let ink = font7_ink();
        let p = prompt("Take", "Antivenom", Some(["0.5", "25"]));
        let l = layout_inked(&p, &font(), &ink);
        let [key, action, name, ..] = &l.texts[..] else { panic!("{:?}", l.texts) };
        // The row from the key's ink to the action's, and the name's ink, on the middle line.
        assert_eq!(((key.x + 6.0) + (action.x + action.line.width + 4.0)) / 2.0, MIDDLE);
        assert_eq!(((name.x + 6.0) + (name.x + name.line.width + 4.0)) / 2.0, MIDDLE);
        assert_eq!(action.x - (key.x + key.line.width), KEY_GAP);
        // The stem on the same line, its figures moved with it.
        assert_eq!(l.divider.unwrap().x + STEM_IN_PICTURE, MIDDLE);
        let game = layout(&p, &font());
        assert_eq!(l.texts[4].x - game.texts[4].x, MIDDLE - STEM_X);
        // The weight's word with only its first letter a capital; the game font's as the card's.
        assert_eq!(l.texts[3].line.glyphs.len(), game.texts[3].line.glyphs.len());
        assert_eq!(first_capital("WEIGHT"), "Weight");
        // A glyph in the key's place: the row from its "[" to the action's ink.
        let ps = Prompt { key: "[Cross]".into(), ..prompt("Take", "Antivenom", None) };
        let l = layout_inked(&ps, &font(), &ink);
        let action = &l.texts[1];
        let open = l.texts.last().unwrap();
        assert!(((open.x + 6.0) + (action.x + action.line.width + 4.0)).abs() < 1e-4, "{open:?} {action:?}");
        let (_, corner, _) = l.glyph.unwrap();
        let game = layout(&ps, &font());
        assert!((corner.x - game.glyph.unwrap().1.x - (open.x - game.texts.last().unwrap().x)).abs() < 1e-4);
    }

    #[test]
    fn the_game_fonts_layout_is_untouched_by_the_sharp_pass() {
        // `layout` is the game font's: the places measured on the original's screen.
        let l = layout(&prompt("Take", "Antivenom", Some(["0.5", "25"])), &font());
        let [_, action, name, ..] = &l.texts[..] else { panic!("{:?}", l.texts) };
        assert_eq!(action.x + action.line.width / 2.0, ACTION_X);
        assert_eq!(name.x + name.line.width / 2.0, NAME_X);
        assert_eq!(l.divider.unwrap().x + STEM_IN_PICTURE, STEM_X);
    }

    #[test]
    fn a_sharp_lines_ink_is_its_shift_and_side_bearings_in() {
        let Some(m) = crate::vector_font::metrics() else { return };
        let em = 31.0;
        let font = crate::vector_font::metric_table(m, em, 36.0, crate::vector_font::REGULAR);
        let ink = Ink::Sharp { shift: 5.0, em, weight: crate::vector_font::REGULAR, caps: false };
        let one = font.lines("1", None).remove(0);
        let (start, end) = ink.span(&font, &one).unwrap();
        // Roboto Condensed's "1": 0.08 of the em before its outline, 0.18 after.
        assert!((start - (5.0 + 0.079 * em)).abs() < 0.1, "{start}");
        assert!((end - (5.0 + one.width - 0.179 * em)).abs() < 0.1, "{end} of {}", one.width);
        assert_eq!(ink.ended(&font, &one, 70.0) + end, 70.0);
        // Without the font's own measures the letters fill their advances, shifted.
        assert_eq!(Ink::Boxes.span(&font, &one), Some((0.0, one.width)));
    }

    #[test]
    fn an_items_figures_stand_either_side_of_the_stem() {
        let l = layout(&prompt("Take", "Bottle Cap", Some(["--", "1"])), &font());
        let corner = l.divider.unwrap();
        assert_eq!(corner.x + STEM_IN_PICTURE, STEM_X);
        assert_eq!(corner.y, ACTION_BASE + LINE_PITCH + DIVIDER_BELOW);
        let figures = &l.texts[3..];
        assert_eq!(figures.len(), 4);
        assert!(figures.iter().all(|s| s.base == corner.y + FIGURES_BELOW));
        let [wg, weight, val, value] = figures else { unreachable!() };
        // The weight's word starts at its place, or further left when it would meet the weight.
        assert!(wg.x <= STEM_X + WG_X && wg.x + wg.line.width + FIGURE_GAP <= weight.x + 1e-3, "{wg:?} before {weight:?}");
        assert_eq!(weight.x + weight.line.width, STEM_X + WEIGHT_END);
        assert_eq!(val.x, STEM_X + VAL_X);
        assert_eq!(value.x + value.line.width, STEM_X + VALUE_END);
        // The words are the item stats display's settings: NVForever's labels with no plugin's.
        let width = |s: &str| font().lines(s, None)[0].width;
        assert_eq!((wg.line.width, val.line.width), (width("WEIGHT"), width("Value")));
    }

    #[test]
    fn a_long_figure_and_its_word_never_meet() {
        let l = layout(&prompt("Take", "Anvil", Some(["123456789.5", "123456789012"])), &font());
        let [wg, weight, val, value] = &l.texts[3..] else { panic!("{:?}", l.texts) };
        assert_eq!(weight.x + weight.line.width, STEM_X + WEIGHT_END, "the weight stays against the stem");
        assert!(weight.x >= wg.x + wg.line.width + FIGURE_GAP - 1e-3, "{weight:?} after {wg:?}");
        assert!(value.x >= val.x + val.line.width + FIGURE_GAP, "{value:?} after {val:?}");
    }

    /// A long name (#6229: "Sunset Sarsaparilla Crate") stands on its own row: neither an
    /// empty container's note nor an item's weight and value line meets it, whatever its width.
    #[test]
    fn a_long_name_meets_neither_the_note_nor_the_figures() {
        let f = font();
        // A text's box: its advances across, a font size up from its line.
        let boxed = |s: &Set| (s.x, s.base - f.size, s.x + s.line.width, s.base);
        let meet = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3;
        for name in ["Sunset Sarsaparilla Crate", "Sunset Sarsaparilla Crate Sunset Sarsaparilla Crate"] {
            let empty = Prompt { note: Some(EMPTY.into()), ..prompt("Open", name, None) };
            let item = prompt("Take", name, Some(["123.5", "1234"]));
            for p in [empty, item] {
                let l = layout(&p, &f);
                // The key, the action, then the name.
                let name_box = boxed(&l.texts[2]);
                assert_eq!(l.texts[2].base, ACTION_BASE + LINE_PITCH, "{name:?}: the name's line");
                for (i, other) in l.texts.iter().enumerate().filter(|(i, _)| *i != 2) {
                    assert!(!meet(name_box, boxed(other)), "{name:?} meets text {i} {:?}", other.line.text());
                }
                if let Some(corner) = l.divider {
                    assert!(corner.y >= name_box.3, "the divider starts under the name's line");
                }
            }
        }
    }

    #[test]
    fn the_arrows_stand_on_the_cones_edge() {
        let fov = 2.0 * (0.5f32).atan();
        // tan(fov / 2) = 0.5: a cone of 45 degrees reaches twice the half height, capped.
        assert_eq!(spread_units(0.0, fov), 0.0);
        assert!((spread_units(1.0, fov) - 1f32.to_radians().tan() / 0.5 * 480.0).abs() < 1e-3);
        assert_eq!(spread_units(45.0, fov), MAX_SPREAD);
        assert_eq!(half_rect(None, -1.0), Rect::new(0.0, 0.0, 32.0, 64.0));
        assert_eq!(half_rect(Some(Rect::new(10.0, 0.0, 30.0, 20.0)), 1.0), Rect::new(20.0, 0.0, 30.0, 20.0));
    }

    #[test]
    fn the_prompt_steps_aside_for_the_bar_over_the_same_actor() {
        let t = Targeted { form_id: 0x1234, name: "Cazador".into(), action: Action::Name, distance: 100.0, source: crate::activate::pick::Source::Bounds, crime: false, empty: false, through: None };
        assert!(under_bar(&t, 0x1234));
        assert!(!under_bar(&t, 0x5678));
    }

    /// Issue #2536: a living hostile under the crosshair is a target with no prompt (and
    /// no word for E); a peaceful creature with nothing to say keeps its name.
    #[test]
    fn a_hostile_actor_has_no_prompt() {
        let of = |action| Targeted { form_id: 0x1234, name: "Radscorpion".into(), action, distance: 100.0, source: crate::activate::pick::Source::Bounds, crime: false, empty: false, through: None };
        assert!(!of(Action::Hostile).prompted());
        assert_eq!(Action::Hostile.label(), "");
        for shown in [Action::Name, Action::Talk, Action::Steal, Action::Search] {
            assert!(of(shown.clone()).prompted(), "{shown:?}");
        }
    }

    #[test]
    fn weights_and_values_are_written_as_on_the_hud() {
        assert_eq!(weight_text(Some(0.0)), "--");
        assert_eq!(weight_text(None), "--");
        assert_eq!(weight_text(Some(2.0)), "2");
        assert_eq!(weight_text(Some(0.5)), "0.5");
        assert_eq!(weight_text(Some(0.25)), "0.25");
        assert_eq!(value_text(Some(1)), "1");
        assert_eq!(value_text(Some(0)), "--");
        assert_eq!(value_text(None), "--");
    }

    #[test]
    fn hud_info_and_reticle_suppression_respects_script_hiding_without_affecting_vanilla() {
        let mut ui = fnv_ui::Ui::new();
        ui.set_trait(ui.screen(), "width", fnv_ui::Value::Num(1280.0));
        ui.set_trait(ui.screen(), "height", fnv_ui::Value::Num(720.0));
        let src = fnv_ui::MemSource::default().with(
            "menus/hud.xml",
            r#"<menu name="HUDMainMenu"><visible>1</visible>
                <rect name="ReticleCenter"><width>63</width><height>75</height></rect>
                <rect name="Info"><width>320</width><height>80</height></rect>
            </menu>"#,
        );
        ui.load_menu(&src, "menus/hud.xml").unwrap();
        let texts = fnv_game::ui_hud::Texts {
            radiation_word: String::new(),
            radiation_value: String::new(),
            xp_label: String::new(),
            xp_level_up: String::new(),
            needs: Default::default(),
            sneak: None,
            prompt_key: None,
            prompt_verb: None,
            frame: Default::default(),
        };
        let shown = fnv_game::ui_hud::Shown { root: true, corners: true, reticle: true, info: true, ..Default::default() };
        fnv_game::ui_hud::write(&mut ui, shown, &texts);
        ui.update();

        // Vanilla placement: neither prompt nor reticle is suppressed.
        assert!(!hud_info_suppressed(&ui));
        assert!(!hud_reticle_suppressed(&ui, false));

        // Script moves Info offscreen (e.g. SetUIFloatMultiple "HUDMainMenu/Info" "x" -5000).
        let info = ui.find_tile("HUDMainMenu/Info").unwrap();
        ui.set_trait(info, "x", fnv_ui::Value::Num(-5000.0));
        // Subsequent ui_hud::write at the same resolution must preserve x = -5000.
        fnv_game::ui_hud::write(&mut ui, shown, &texts);
        ui.update();
        assert_eq!(ui.get_float("HUDMainMenu/Info/x"), Some(-5000.0));
        assert!(hud_info_suppressed(&ui));
        assert!(!hud_reticle_suppressed(&ui, false));

        // Script hides ReticleCenter via alpha = 0 or x = -5000.
        let reticle = ui.find_tile("HUDMainMenu/ReticleCenter").unwrap();
        ui.set_trait(reticle, "alpha", fnv_ui::Value::Num(0.0));
        assert!(hud_reticle_suppressed(&ui, false));
        ui.set_trait(reticle, "alpha", fnv_ui::Value::Num(255.0));
        assert!(!hud_reticle_suppressed(&ui, false));
        ui.set_trait(reticle, "x", fnv_ui::Value::Num(-5000.0));
        fnv_game::ui_hud::write(&mut ui, shown, &texts);
        assert_eq!(ui.get_float("HUDMainMenu/ReticleCenter/x"), Some(-5000.0));
        assert!(hud_reticle_suppressed(&ui, false));
    }

    /// The engine's own `visible` 0 while aiming is not a mod hiding the crosshair (#7741):
    /// aiming in third person or without sights keeps the crosshair the rows choose.
    #[test]
    fn the_engines_own_aiming_zero_does_not_hide_the_crosshair() {
        let mut ui = fnv_ui::Ui::new();
        ui.set_trait(ui.screen(), "width", fnv_ui::Value::Num(1280.0));
        ui.set_trait(ui.screen(), "height", fnv_ui::Value::Num(720.0));
        let src = fnv_ui::MemSource::default().with(
            "menus/hud.xml",
            r#"<menu name="HUDMainMenu"><visible>1</visible>
                <rect name="ReticleCenter"><width>63</width><height>75</height></rect>
            </menu>"#,
        );
        ui.load_menu(&src, "menus/hud.xml").unwrap();
        let texts = fnv_game::ui_hud::Texts {
            radiation_word: String::new(),
            radiation_value: String::new(),
            xp_label: String::new(),
            xp_level_up: String::new(),
            needs: Default::default(),
            sneak: None,
            prompt_key: None,
            prompt_verb: None,
            frame: Default::default(),
        };
        let aiming = fnv_game::ui_hud::Shown { root: true, corners: true, reticle: true, aiming: true, ..Default::default() };
        fnv_game::ui_hud::write(&mut ui, aiming, &texts);
        ui.update();
        assert_eq!(ui.get_float("HUDMainMenu/ReticleCenter/visible"), Some(0.0), "the engine writes 0 while aiming");
        assert!(hud_reticle_suppressed(&ui, false), "read without the engine's note, the 0 looks like a mod's");
        assert!(!hud_reticle_suppressed(&ui, true), "the engine's own 0 leaves the crosshair to its rows");
        // A mod's hide by alpha or place still counts while aiming.
        let reticle = ui.find_tile("HUDMainMenu/ReticleCenter").unwrap();
        ui.set_trait(reticle, "alpha", fnv_ui::Value::Num(0.0));
        assert!(hud_reticle_suppressed(&ui, true));
        ui.set_trait(reticle, "alpha", fnv_ui::Value::Num(255.0));
        ui.set_trait(reticle, "x", fnv_ui::Value::Num(-5000.0));
        assert!(hud_reticle_suppressed(&ui, true));
    }
}

#[cfg(test)]
mod string_settings_tests;
