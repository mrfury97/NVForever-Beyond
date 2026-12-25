//! SUP NVSE, batch 6 (#1008; docs/spec-notes/ext-sup6.md): the mouse, the cursor's look,
//! the debug texts, the screen, fonts, plugin headers and the machine, the HUD's
//! visibility flags, the lockpick menu and the grenade held. The engine fills what only
//! it knows into [`SupState`] each frame (the mouse, the window, the fonts, the lockpick
//! menu, the throw held) and takes the scripts' requests (fake mouse moves, a bobby pin's
//! new health); it draws the debug texts and the cursor's traits (`nvf_play::sup_screen`).

use fnv_game::game::{Game, RunCtx};
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;
// This module's state in `Game` is defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_sup6::{CURSOR_TRAITS, CursorTrait, DebugText, LockpickView, Mouse, SupState};
pub use fnv_game::ext_state::nvse_sup6::gradual_value;

fn num(args: &[XVal], k: usize, dflt: f64) -> f64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x,
        _ => dflt,
    }
}

fn text(args: &[XVal], k: usize) -> Option<String> {
    match args.get(k)? {
        XVal::Str(s) => Some(s.clone()),
        XVal::Num(x) => Some(format!("{x}")),
        _ => None,
    }
}

/// The return value and the outputs, for the VM to write (`out_call`).
fn outputs(g: &mut Game, ret: f64, vals: &[f64]) -> XVal {
    let entries = std::iter::once(ret).chain(vals.iter().copied()).enumerate().map(|(i, v)| (XKey::Num(i as f64), XVal::Num(v))).collect();
    XVal::Array(g.ext.new_array(ArrayKind::List, entries))
}

/// The font files by number 1-9 [documented: Fallout_default.ini `[Fonts]`; the engine's
/// `nvf_play::interface::FONT_FILES`].
pub const FONT_FILES: [&str; 9] = [
    "textures\\fonts\\glow_monofonto_large.fnt",
    "textures\\fonts\\monofonto_large.fnt",
    "textures\\fonts\\glow_monofonto_medium.fnt",
    "textures\\fonts\\monofonto_verylarge02_dialogs2.fnt",
    "textures\\fonts\\fixedsys_comp_uniform_width.fnt",
    "textures\\fonts\\glow_monofonto_vl_dialogs.fnt",
    "textures\\fonts\\baked-in_monofonto_large.fnt",
    "textures\\fonts\\glow_futura_caps_large.fnt",
    "textures\\fonts\\nvfont_test.fnt",
];

/// GetFontTrait answers fonts 1-8; font 9 reads 0 [observed: sup6 fonts].
pub const LOADED_FONTS: usize = 8;

/// GetModTraitSTR's text for a header without the field [observed: sup6 modtraits].
const NO_TEXT: &str = "(null)";

/// A font file's line height, its first number (a little-endian float) [documented:
/// fonts.md §2]; 0 for a file too short.
pub fn font_line_height(bytes: &[u8]) -> f64 {
    bytes.get(..4).map_or(0.0, |b| f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
}

/// The default size of a debug text's letters [hypothesis].
pub const DEBUG_TEXT_ZOOM: f32 = 16.0;

pub(crate) fn call(g: &mut Game, ctx: &RunCtx, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let _ = (ctx, subject);
    let zero = XVal::Num(0.0);
    let menu = g.in_menu() || g.loading;
    let v = match name {
        // ---- the mouse ----
        // `xOut yOut`: the system's pointer [documented: GetMousePosition]. The original's
        // runtime compiler refused this and GetMouseMovement with their variables
        // [observed: sup6 mouse.pos, mouse.moves], as SUP's other getters into variables
        // (ext-sup3.md); scripts compiled ahead keep the pages' form.
        "getmouseposition" => {
            let (x, y) = g.sup.mouse.pos;
            outputs(g, 0.0, &[x, y])
        }
        // `xOut yOut request`: this frame's movement (0) or the last (1), only in a menu
        // [documented: GetMouseMovement]; 0 0 out of menus (see docs/spec-notes/ext-sup6.md §1). The VM leaves
        // the two output variables out of `args`: the request is the first left.
        "getmousemovement" => {
            let m = g.sup.mouse;
            let (x, y) = match (menu, num(args, 0, 0.0) as i32) {
                (false, _) => (0.0, 0.0),
                (true, 1) => m.last_moved,
                (true, _) => m.moved,
            };
            outputs(g, 0.0, &[x, y])
        }
        // `request`: the wheel's notches, the same way [documented: GetMouseWheelMovement].
        "getmousewheelmovement" => {
            let m = g.sup.mouse;
            XVal::Num(match (menu, num(args, 0, 0.0) as i32) {
                (false, _) => 0.0,
                (true, 1) => m.last_wheel,
                (true, _) => m.wheel,
            })
        }
        // `x y`: moves the camera or the cursor as the mouse would, by pixels
        // [documented: FakeMouseMovement]; the engine adds it to the next frame's
        // movement. Non-finite deltas are ignored [design].
        "fakemousemovement" => {
            let (x, y) = (num(args, 0, 0.0), num(args, 1, 0.0));
            if x.is_finite() && y.is_finite() {
                g.sup.fake_moves.push((x as f32, y as f32));
            }
            zero
        }
        // ---- the cursor's look ----
        // [documented: GetCursorTrait, SetCursorTrait, the traits 0-5]. The colours and
        // the alpha are 0-255 [hypothesis: as the UI's rgb traits].
        // Out of menus a gradual change does not move the value read: it reads what it
        // read before the change [observed: sup6 cursor.gradual, 255 at the call, and
        // cursor.gradual.next, a frame on still outside 50-200 and the same after the
        // stop; hypothesis: the change runs only while the cursor is shown].
        "getcursortrait" => {
            let k = num(args, 0, -1.0);
            XVal::Num(if (0.0..CURSOR_TRAITS as f64).contains(&k) { g.sup.cursor_read(k as usize, g.time, menu) } else { 0.0 })
        }
        "setcursortrait" => {
            let k = num(args, 0, -1.0);
            if (0.0..CURSOR_TRAITS as f64).contains(&k) {
                let v = num(args, 1, 0.0);
                if v.is_finite() {
                    g.sup.cursor[k as usize] = CursorTrait { value: v, gradual: None };
                }
            }
            zero
        }
        // `trait [start [end [duration [mode]]]]`: no more than the trait stops the
        // change where it is [documented: "SetCursorTraitGradual 0 Will stop"]; a start
        // alone sets it (see docs/spec-notes/ext-sup6.md §2). Modes over 3 read 0.
        "setcursortraitgradual" => {
            let k = num(args, 0, -1.0);
            if (0.0..CURSOR_TRAITS as f64).contains(&k) {
                let k = k as usize;
                let now = g.time;
                let here = g.sup.cursor_read(k, now, menu);
                let fin = |i: usize| num(args, i, 0.0).is_finite().then(|| num(args, i, 0.0));
                g.sup.cursor[k] = match args.len() {
                    0 | 1 => CursorTrait { value: here, gradual: None },
                    2 => CursorTrait { value: fin(1).unwrap_or(here), gradual: None },
                    _ => {
                        let mode = num(args, 4, 0.0) as i64;
                        let mode = if (0..=3).contains(&mode) { mode as u8 } else { 0 };
                        let (s, e, d) = (fin(1).unwrap_or(here), fin(2).unwrap_or(here), fin(3).unwrap_or(0.0).max(0.0));
                        // `value` keeps the value read out of menus (above).
                        CursorTrait { value: g.sup.cursor[k].value, gradual: Some((s, e, d, mode, now)) }
                    }
                };
            }
            zero
        }
        // ---- the debug texts ----
        // `name x y text`: creates a new debug text and returns 1; if `name` already
        // exists, updates its position and text in place (preserving zoom) [documented:
        // DebugTextCreate; hypothesis: an existing name is moved and changed, not doubled]
        // while returning -1 [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 +
        // SUP NVSE 855, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official
        // base masters, `w4c_b4_03_sup6_bobbypin_debugtext`: `dt(1,-1)`].
        "debugtextcreate" => {
            let Some(n) = text(args, 0) else { return Some(Ok(zero)) };
            let existed = g.sup.debug_texts.contains_key(&n);
            let zoom = g.sup.debug_texts.get(&n).map_or(DEBUG_TEXT_ZOOM, |d| d.zoom);
            g.sup.debug_texts.insert(n, DebugText { x: num(args, 1, 0.0) as f32, y: num(args, 2, 0.0) as f32, text: text(args, 3).unwrap_or_default(), zoom });
            XVal::Num(if existed { -1.0 } else { 1.0 })
        }
        "debugtextdestroy" => {
            if let Some(n) = text(args, 0) {
                g.sup.debug_texts.remove(&n);
            }
            zero
        }
        // [documented: DebugTextExists, 0/1].
        "debugtextexists" => XVal::Num(f64::from(u8::from(text(args, 0).is_some_and(|n| g.sup.debug_texts.contains_key(&n))))),
        "debugtextsetpos" | "debugtextsetstring" | "debugtextsetzoom" => {
            let Some(d) = text(args, 0).and_then(|n| g.sup.debug_texts.get_mut(&n)) else { return Some(Ok(zero)) };
            match name {
                "debugtextsetpos" => (d.x, d.y) = (num(args, 1, f64::from(d.x)) as f32, num(args, 2, f64::from(d.y)) as f32),
                "debugtextsetstring" => d.text = text(args, 1).unwrap_or_default(),
                _ => d.zoom = num(args, 1, f64::from(d.zoom)).max(0.0) as f32,
            }
            zero
        }
        // ---- the HUD's visibility flags ----
        // "replaced by an equivalent function in JohnnyGuitar NVSE" [documented:
        // GetHUDVisibilityFlags, SetHUDVisibilityFlags]: the same flags as
        // Get/SetHUDVisibilityOverride (`crate::nvse_hud`).
        "gethudvisibilityflags" => XVal::Num(f64::from(g.hud.visibility)),
        "sethudvisibilityflags" => {
            g.hud.visibility = (num(args, 0, 0.0) as i64) as u32;
            zero
        }
        // ---- the screen ----
        // [documented: GetScreenTrait] 0, 1 the UI's width and height, 2, 3 the window's
        // pixels, 4 the resolution converter. The UI's size is in interface units with no
        // menu open too: 960 high and 960 x width/height wide, the converter 960/height
        // [observed: sup6 screen, `1706.67 960 1280 720 1.33333` in a 1280 x 720 window;
        // the hud_menus capture of 2026-10-31, menu-xml.md]. No window (a headless run):
        // 0 for all five [decision: the values are the window's].
        "getscreentrait" => {
            let (w, h) = g.sup.window;
            let has = w > 0.0 && h > 0.0;
            XVal::Num(match (has, num(args, 0, -1.0) as i32) {
                (false, _) => 0.0,
                (true, 0) => 960.0 * w / h,
                (true, 1) => 960.0,
                (true, 2) => w,
                (true, 3) => h,
                (true, 4) => 960.0 / h,
                _ => 0.0,
            })
        }
        // `font trait`: 0 the base height, 1 the line height [documented: GetFontTrait];
        // both are the font file's line height, its first number, in fonts 1-8, and font 9
        // reads 0 0 [observed: sup6 fonts, `31/31 31/31 26/26 36/36 25/25 34/34 36/36
        // 52/52 0/0`; fonts.md, monofonto_large 31 and glow_monofonto_vl_dialogs 34]. The
        // engine gives its fonts (the install's own files); with none given (a headless
        // run) the default files are read [`FONT_FILES`].
        "getfonttrait" => {
            let f = num(args, 0, 0.0) as i64;
            if g.sup.fonts.is_empty() {
                g.sup.fonts = FONT_FILES.iter().map(|p| font_line_height(&fnv_game::mod_files::read_data(p).unwrap_or_default())).collect();
            }
            let v = usize::try_from(f - 1).ok().filter(|&i| i < LOADED_FONTS).and_then(|i| g.sup.fonts.get(i)).copied().unwrap_or(0.0);
            XVal::Num(v)
        }
        // `modIndex trait`: the plugin's author (0) and description (1), TES4's CNAM and
        // SNAM [documented: GetModTraitSTR]; "" for another index or trait.
        "getmodtraitstr" => {
            let i = num(args, 0, -1.0);
            let t = num(args, 1, -1.0) as i32;
            let v = (i >= 0.0).then(|| g.data.plugin_texts.get(i as usize)).flatten().map(|(a, d)| match t {
                // A text the header lacks reads "(null)" [observed: sup6 modtraits,
                // FalloutNV.esm's description].
                0 => a.clone().unwrap_or_else(|| NO_TEXT.into()),
                1 => d.clone().unwrap_or_else(|| NO_TEXT.into()),
                _ => String::new(),
            });
            XVal::Str(v.unwrap_or_default())
        }
        // The computer's Windows version, memory and time since it started: 0
        // [decision: no channel to the machine's state (the 2026-11-08 brief); follow-up].
        "getpctrait" => zero,
        // ---- the lockpick menu ----
        // `request`: 0 the pin's angle (NVForever's 0..180 degrees [design]; original SUP
        // NVSE 855 returned 0.89 in `w4h_11_sup_lockpick_menu_tiers` and 952.47 in
        // `w4e_12_sup_lockpick_menu_value_tiers`), 1 the lock tier enum (0 Very Easy/0,
        // 1 Easy/1..=25, 2 Average/26..=50, 3 Hard/51..=75, 4 Very Hard/76..=100), 2 the
        // Lockpick skill, other requests 0.0 while open; -1 with the menu shut
        // [documented: GetLockPickMenuValue; observed: Fallout: New Vegas 1.4.0.525 +
        // xNVSE 6.4.9 + SUP NVSE 855, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`),
        // 10 official base masters, isolated clean-room staging copy (read-only
        // `PrintToConsole` probe; zero writes to game install or Saves),
        // `sup_20_lockpick_and_bobbypin_closed`, `w4e_12_sup_lockpick_menu_value_tiers`
        // (`tools/capture/nvse/catalogs/wave4e_mods.json`, #3802), and
        // `w4h_11_sup_lockpick_menu_tiers` (`tools/capture/nvse/catalogs/wave4h_reconcile.json`,
        // #3802): `PROBE|w4h_11_sup_lockpick_menu_tiers|shut(-1.0,-1.0,-1.0,-1.0,-1.0)|open50(mm=1014,0.89,2.0,100.0,0.0,0.0)|tiers(1=1.0,25=1.0,50=2.0,75=3.0,100=4.0)`;
        // zero DLL, PDB, or third-party source consulted].
        "getlockpickmenuvalue" => XVal::Num(match (g.sup.lockpick, num(args, 0, -1.0) as i32) {
            (Some(l), 0) => f64::from(l.angle),
            (Some(l), 1) => {
                let raw = if l.level.is_finite() { l.level.clamp(0.0, 255.0) as u8 } else { 0 };
                fnv_game::lockpick::Level::of(raw).index() as f64
            }
            (Some(l), 2) => f64::from(l.skill),
            (Some(_), _) => 0.0,
            (None, _) => -1.0,
        }),
        // `[health]`: sets the pin's health, above 1 too; without it returns the health
        // [documented: SetBobbyPinHealth]. With the menu shut: -1 and nothing set
        // [hypothesis: as GetLockPickMenuValue].
        "setbobbypinhealth" => match (g.sup.lockpick.as_mut(), args.first()) {
            (None, _) => XVal::Num(-1.0),
            (Some(l), Some(XVal::Num(h))) if h.is_finite() => {
                l.health = (*h as f32).max(0.0);
                g.sup.pin_health = Some(l.health);
                XVal::Num(f64::from(l.health))
            }
            (Some(l), _) => XVal::Num(f64::from(l.health)),
        },
        // ---- the throw held ----
        // [documented: GetGrenadeTimeHeld].
        "getgrenadetimeheld" => XVal::Num(g.sup.grenade_held),
        _ => return None,
    };
    Some(Ok(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradual_modes() {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        assert_eq!(r(gradual_value(200.0, 50.0, 4.0, 0, 2.0)), 125.0);
        assert_eq!(r(gradual_value(200.0, 50.0, 4.0, 0, 9.0)), 50.0);
        // Mode 1: up in a sixth, held, down in a sixth.
        assert_eq!(r(gradual_value(0.0, 60.0, 6.0, 1, 0.5)), 30.0);
        assert_eq!(r(gradual_value(0.0, 60.0, 6.0, 1, 3.0)), 60.0);
        assert_eq!(r(gradual_value(0.0, 60.0, 6.0, 1, 5.5)), 30.0);
        assert_eq!(r(gradual_value(0.0, 60.0, 6.0, 1, 7.0)), 0.0);
        // Mode 2: there and back each period; mode 3: there each period.
        assert_eq!(r(gradual_value(0.0, 10.0, 2.0, 2, 1.0)), 10.0);
        assert_eq!(r(gradual_value(0.0, 10.0, 2.0, 2, 2.5)), 5.0);
        assert_eq!(r(gradual_value(0.0, 10.0, 2.0, 3, 3.0)), 5.0);
    }
}
