//! The interaction wheel's look: the weapon wheel's (`crate::weapon_wheel::draw`: its
//! matte, its slice shader, its fonts) with two slices; the invitation's Y/N prompt and
//! the duel's directions in a line under the crosshair. The trade is the barter menu's
//! screen (`super::barter`).

use fnv_util::words::{tr, trf};
use super::duel::{Phase, Stance};
use super::wire::Kind;
use super::{Social, SocialMates};
use crate::interface::{amber, at, in_menu_frame, plain_font, screen_face, set_line, Face, Pictures, MIDDLE};
use super::wheel::{span, SLICES};
use crate::weapon_wheel::draw::{slice_uniform, text, SliceMaterial, FONT_1, FONT_3, HUB, INNER, LINE, MATTE, OUTER, RAISE, RIM, SIZE};
use crate::PlaySet;
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::ui_render::prelude::MaterialNode;
use bevy::window::PrimaryWindow;
use nvf_assets::GameData;

pub fn build(app: &mut App) {
    if app.world().contains_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>() {
        app.add_systems(
            Update,
            (draw_wheel, draw_banner)
                .in_set(PlaySet::Ui)
                .run_if(crate::coop_tables::Tables::coop_active),
        );
    }
}

/// What the wheel shows.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    picked: usize,
    /// The slices on the wheel (fewer while the Extra co-op games are off).
    n: usize,
    name: String,
    refusals: [Option<String>; SLICES],
    width: i32,
    /// The Activate control's key or button, as the prompts name it.
    key: String,
}

struct Kit {
    large: Face,
    medium: Face,
    /// The medium font drawn smaller ([`SMALL`]): why a slice cannot be asked.
    small: Face,
    pictures: Pictures,
}

#[derive(Component)]
struct SocialWheelRoot;

/// A slice's picture side, interface units (the weapon wheel's item pictures are 132).
const ICON: f32 = 132.0;
/// A slice not picked: its picture and name this strong (the weapon wheel's).
const DIM: f32 = 0.62;

/// The slice's picture: the game's own Vault Boy art, white on clear like the Pip-Boy's
/// pictures [observed: the `Fallout - Textures2.bsa` listing, FNV 1.4.0.525,
/// 2026-12-03]. Nothing is drawn when the load order has none.
fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Duel => r"Interface\Icons\PipboyImages\Perks\perk_cowboy.dds",
        Kind::Trade => r"Interface\Icons\PipboyImages\Perks\perk_scrounger.dds",
        Kind::Caravan => r"Interface\Icons\PipboyImages\Items\item_caravan_deck.dds",
    }
}

/// How much smaller than the medium font a refusal's reason is drawn [design]; the game
/// has no smaller font.
const SMALL: f32 = 0.72;

#[allow(clippy::too_many_arguments)]
fn draw_wheel(
    mut commands: Commands,
    social: Res<Social>,
    roots: Query<Entity, With<SocialWheelRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    (data, formats): (Option<Res<GameData>>, Option<Res<CompressedImageFormatSupport>>),
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<SliceMaterial>>,
    bindings: Option<Res<crate::bindings::Bindings>>,
    mut last: Local<Option<Shown>>,
    mut kit: Local<crate::interface::Kept<Kit>>,
) {
    let width = windows.single().map_or(1280.0, |w| 960.0 * w.width() / w.height().max(1.0));
    // Asking is the Activate control and backing out Menu Mode (`coop_social::input`):
    // named as they are bound on the device in use, as the crosshair's prompts name them.
    let key = footer(bindings.as_deref());
    let now = social.wheel.as_ref().map(|w| Shown { picked: w.picked, n: w.n, name: w.name.clone(), refusals: w.refusals.clone(), width: width.round() as i32, key: key.clone() });
    // New letters (`crate::vector_font::screen_face`): drawn again.
    if now == *last && !(now.is_some() && kit.stale()) {
        return;
    }
    *last = now.clone();
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(s) = now else { return };
    let bc = crate::interface::bc_supported(formats.as_deref());
    let data = data.as_deref();
    // In the sharp letters while the Menu Font row says Sharp, as the weapon wheel's
    // (`crate::interface::screen_face`) [design: "check all box
    // UIs and make sure they have their Sharp font version"].
    let kit = kit.get_or_make(|| Kit {
        large: screen_face(FONT_1, plain_font(31.0, 12.0), data, &mut images, bc),
        medium: screen_face(FONT_3, plain_font(25.0, 10.0), data, &mut images, bc),
        small: crate::interface::scaled_face(&screen_face(FONT_3, plain_font(25.0, 10.0), data, &mut images, bc), SMALL),
        pictures: Pictures::load(data),
    });
    let bright = amber(255.0);
    let dark = Color::srgb(0.08, 0.055, 0.025);
    let left = (width - SIZE) / 2.0;
    let top = (960.0 - SIZE) / 2.0 - RAISE;
    let c = SIZE / 2.0;
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    let matte = kit.pictures.picture(MATTE, data, &mut images, bc);
    // The darkening covers the view; the wheel and its key keep to the view's middle at the
    // UI scale, as the weapon wheel's do (#1631).
    commands.spawn((SocialWheelRoot, full, BackgroundColor(Color::BLACK.with_alpha(crate::weapon_wheel::DARKEN)), GlobalZIndex(105))).with_children(|r| in_menu_frame(r, MIDDLE, |r| {
        r.spawn(at(left, top, SIZE, SIZE)).with_children(|m| {
            if let Some((image, rect)) = matte {
                m.spawn((at(0.0, 0.0, SIZE, SIZE), ImageNode { rect, color: Color::BLACK.with_alpha(0.88), image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }));
            }
            for i in 0..s.n {
                let mid = super::wheel::angle_of(i, s.n);
                let (from, to) = (mid - span(s.n) / 2.0, mid + span(s.n) / 2.0);
                let lit = i == s.picked;
                let refused = s.refusals[i].is_some();
                let (fill, edge) = if lit { (bright.with_alpha(if refused { 0.08 } else { 0.15 }), bright.with_alpha(0.9)) } else { (dark.with_alpha(0.6), bright.with_alpha(0.35)) };
                m.spawn((at(0.0, 0.0, SIZE, SIZE), MaterialNode(materials.add(SliceMaterial { u: slice_uniform(from, to, INNER, OUTER, fill, edge, if lit { 1.5 * LINE } else { LINE }) }))));
                if lit {
                    m.spawn((at(0.0, 0.0, SIZE, SIZE), MaterialNode(materials.add(SliceMaterial { u: slice_uniform(from, to, RIM[0], RIM[1], bright, bright, 0.0) }))));
                }
            }
            m.spawn((at(0.0, 0.0, SIZE, SIZE), MaterialNode(materials.add(SliceMaterial { u: slice_uniform(0.0, 360.0, 0.0, HUB, dark.with_alpha(0.92), bright.with_alpha(0.63), LINE) }))));
            for (i, kind) in Kind::ALL.iter().enumerate().take(s.n) {
                let lit = i == s.picked;
                let refused = s.refusals[i].is_some();
                // Midway across the slice.
                let r = (INNER + OUTER) / 2.0;
                let p = crate::weapon_wheel::point(super::wheel::angle_of(i, s.n), r) + Vec2::splat(c);
                let strength = if lit { 1.0 } else { DIM } * if refused { 0.5 } else { 1.0 };
                let tint = bright.with_alpha(strength);
                // The game's Vault Boy picture, white on clear, tinted the HUD's colour as
                // the weapon wheel's item pictures are; under it the name, small.
                if let Some((image, rect)) = kit.pictures.picture(icon_of(*kind), data, &mut images, bc) {
                    m.spawn((at(p.x - ICON / 2.0, p.y - ICON / 2.0 - 16.0, ICON, ICON), ImageNode { rect, color: tint, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }));
                }
                let size = kit.medium.font.size;
                text(m, &kit.medium, &kind.label().to_uppercase(), p.x, p.y + ICON / 2.0 - 14.0, 0, bright.with_alpha(strength.max(0.68)));
                if let Some(why) = &s.refusals[i] {
                    // Why it cannot be asked, in two lines when long.
                    let words: Vec<&str> = why.split(' ').collect();
                    let half = if why.len() > 32 { words.len().div_ceil(2) } else { words.len() };
                    let (a, b) = (words[..half].join(" "), words[half..].join(" "));
                    let (y, line) = (p.y + ICON / 2.0 - 14.0 + size, kit.small.font.size);
                    text(m, &kit.small, &a, p.x, y, 0, bright.with_alpha(0.6));
                    text(m, &kit.small, &b, p.x, y + line, 0, bright.with_alpha(0.6));
                }
            }
            text(m, &kit.medium, tr("INTERACT"), c, c - 40.0, 0, bright.with_alpha(0.7));
            text(m, &kit.large, &s.name, c, c - 10.0, 0, bright);
        });
        text(r, &kit.medium, &s.key, width / 2.0, top + SIZE - 10.0, 0, bright.with_alpha(0.8));
    }));
}

/// The line under the wheel for the device in use: on a controller the right stick picks,
/// Activate asks and Menu Mode backs out; on the keyboard and mouse the mouse picks, a
/// click or Activate asks, and Esc or Menu Mode cancels.
pub(super) fn footer(bindings: Option<&crate::bindings::Bindings>) -> String {
    use crate::bindings::{Control, InputDevice};
    let name = |c: Control, or: &str| bindings.map_or_else(|| or.to_string(), |b| b.prompt(c).trim_start_matches('[').trim_end_matches([']', ')']).to_string());
    match bindings.map(|b| b.device) {
        Some(InputDevice::Controller) => trf("RS: pick      {ask}: ask      {back}: back", &[("ask", &name(Control::Activate, "A")), ("back", &name(Control::MenuMode, "B"))]),
        _ => trf("Mouse: pick      Click or {ask}: ask      Esc or {back}: cancel", &[("ask", &name(Control::Activate, "E")), ("back", &name(Control::MenuMode, "Tab"))]),
    }
}

#[derive(Component)]
struct BannerRoot;

/// What the line under the crosshair shows: a small message box [design], its title in the menus' glow Monofonto, and under a
/// fading rule either the keys of an invitation or one more line in the HUD's font.
#[derive(Debug, Clone, PartialEq)]
struct BannerShown {
    title: String,
    lower: Lower,
}

#[derive(Debug, Clone, PartialEq)]
enum Lower {
    None,
    /// "[Y] Accept" and "[N] Decline", side by side (the key hints' shape, #4495).
    Keys,
    Line(String),
}

/// The invitation's keys, as the input reads them (`super::answer`): Y and N, or on a
/// controller the buttons Y and X (by the labels in use).
fn accept(pad: bool) -> String {
    let key = if pad { crate::pad::pad_label(crate::pad::PadInput::Button(GamepadButton::North), crate::pad::pad_labels()) } else { "Y" };
    trf("[{key}] Accept", &[("key", &key)])
}
fn decline(pad: bool) -> String {
    let key = if pad { crate::pad::pad_label(crate::pad::PadInput::Button(GamepadButton::West), crate::pad::pad_labels()) } else { "N" };
    trf("[{key}] Decline", &[("key", &key)])
}

/// The box's measures, interface units under the view's middle: the backing's top and
/// bottom (with and without a lower line), the title's, the rule's and the lower line's
/// base, the room beside the widest line, the gap between the keys [design].
const BOX_TOP: f32 = 160.0;
const BOX_BOTTOM: f32 = 330.0;
const BOX_BOTTOM_TITLE_ONLY: f32 = 255.0;
const TITLE_BASE: f32 = 215.0;
const RULE_Y: f32 = 240.0;
const LOWER_BASE: f32 = 295.0;
const BOX_SIDE: f32 = 60.0;
const KEY_GAP: f32 = 90.0;
const RULE_OVER: f32 = 20.0;
const BACKING: f32 = 0.85;
const FEATHER: f32 = 40.0;
/// The decline key a little dimmer than the accept key [design].
const DECLINE_DIM: f32 = 0.8;
const RULE_ALPHA: f32 = 0.8;

/// The HUD's own font (rollover prompts, corner messages) [documented: Fallout_default.ini
/// `sFontFile_7`].
const HUD_FONT: &str = crate::interface::FONT_FILES[6];

/// The line under the crosshair: the invitation first, then the duel's direction, then
/// the last thing said.
fn banner(social: &Social, mates: &SocialMates, now: f32) -> Option<BannerShown> {
    if let Some(i) = social.invites.shown() {
        let name = super::name_of(mates, i.with);
        return Some(BannerShown { title: super::invite::invite_line(&name, i.kind), lower: Lower::Keys });
    }
    let said = social.banner.as_ref().filter(|(_, until)| now < *until).map(|(l, _)| l.clone());
    if let Some(d) = social.duel.as_ref() {
        let name = super::name_of(mates, d.with);
        match d.phase {
            // The countdown is never shown, nor anything else meanwhile.
            Phase::Countdown { .. } => return None,
            Phase::Positioning => {
                let dir = d.mine.hint(&name).unwrap_or_else(|| trf("In position: wait for {name}, then for the signal to draw", &[("name", &name)]));
                return Some(match said.filter(|l| *l != dir && d.mine != Stance::Ready) {
                    Some(l) if super::duel::is_called_off(&l) => BannerShown { title: l, lower: Lower::None },
                    _ => BannerShown { title: trf("DUEL WITH {name}", &[("name", &name.to_uppercase())]), lower: Lower::Line(dir) },
                });
            }
            Phase::Draw { .. } => return Some(BannerShown { title: tr("DRAW!").into(), lower: Lower::None }),
            _ => {}
        }
    }
    said.filter(|l| !l.is_empty()).map(|title| BannerShown { title, lower: Lower::None })
}

struct BannerKit {
    title: Face,
    hud: Face,
    rule: Handle<Image>,
}

/// The banner's box `bw` by `bh` with Sharp on, from the backing's top left: the boxes'
/// backing over all of it and, with a lower line (`rule`), the kit's line where the fading
/// rule stood, [`RULE_OVER`] past the widest line on each side ([`BOX_SIDE`] in from the
/// box's sides less that), its middle on [`RULE_Y`].
fn sharp_banner(bw: f32, bh: f32, rule: bool) -> crate::vector_menu::Drawing {
    let d = crate::vector_menu::Drawing::new(bw, bh).fill(0.0, 0.0, bw, bh);
    if !rule {
        return d;
    }
    let inset = BOX_SIDE - RULE_OVER;
    d.hline(inset, bw - inset, RULE_Y - BOX_TOP - crate::vector_menu::LINE / 2.0)
}

#[allow(clippy::too_many_arguments)]
fn draw_banner(
    mut commands: Commands,
    real: Res<Time<Real>>,
    social: Res<Social>,
    mates: Res<SocialMates>,
    roots: Query<Entity, With<BannerRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    (data, formats): (Option<Res<GameData>>, Option<Res<CompressedImageFormatSupport>>),
    mut images: ResMut<Assets<Image>>,
    bindings: Option<Res<crate::bindings::Bindings>>,
    mut last: Local<Option<(BannerShown, i32, bool)>>,
    (mut kit, mut drawn_for): (Local<crate::interface::Kept<BannerKit>>, Local<Option<crate::vector_menu::DrawnFor>>),
) {
    let pad = bindings.is_some_and(|b| b.device == crate::bindings::InputDevice::Controller);
    // Under the trade's barter screen its line is the screen's own (`super::barter`).
    let trading = social.trade.as_ref().is_some_and(|t| t.opened && t.closing.is_none());
    let width = windows.single().map_or(1280.0, |w| 960.0 * w.width() / w.height().max(1.0));
    let now = if trading { None } else { banner(&social, &mates, real.elapsed_secs()).map(|s| (s, width.round() as i32, pad)) };
    // New letters, or with Sharp another view's pixels for its baked box
    // (`crate::vector_menu::DrawnFor`): drawn again.
    let redraw = now.is_some() && (kit.stale() || (crate::vector_menu::on() && *drawn_for != Some(crate::vector_menu::drawn_for())));
    if now == *last && !redraw {
        return;
    }
    *drawn_for = Some(crate::vector_menu::drawn_for());
    *last = now.clone();
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some((s, ..)) = now else { return };
    let bc = crate::interface::bc_supported(formats.as_deref());
    let data = data.as_deref();
    // In the sharp letters while the Menu Font row says Sharp (`crate::interface::screen_face`).
    let kit = kit.get_or_make(|| BannerKit {
        title: screen_face(FONT_1, plain_font(31.0, 12.0), data, &mut images, bc),
        hud: screen_face(HUD_FONT, plain_font(25.0, 11.0), data, &mut images, bc),
        rule: images.add(crate::interface::fading_rule_image()),
    });
    // The game's fonts have no ellipsis: three dots instead.
    let line_of = |f: &Face, t: &str| f.font.lines(&t.trim().replace('\u{2026}', "..."), None).into_iter().next();
    let Some(title) = line_of(&kit.title, &s.title) else { return };
    let lower_w = match &s.lower {
        Lower::None => 0.0,
        Lower::Keys => kit.hud.font.width(&accept(pad)) + KEY_GAP + kit.hud.font.width(&decline(pad)),
        Lower::Line(l) => kit.hud.font.width(l),
    };
    let widest = title.width.max(lower_w);
    let (cx, cy) = (width / 2.0, 480.0);
    let bottom = if s.lower == Lower::None { BOX_BOTTOM_TITLE_ONLY } else { BOX_BOTTOM };
    let (bw, bh) = (widest + 2.0 * BOX_SIDE, bottom - BOX_TOP);
    // Sharp: the backing plain and sharp-edged, as dark as the Box Background row, and the
    // rule the kit's square-ended line, baked together on the same pixels (`sharp_banner`), as
    // the message boxes' [design: "check all box UIs and make sure
    // they have their Sharp font version"]. The game's font keeps upstream's soft backing
    // and fading rule.
    let sharp = crate::vector_menu::on();
    let backing = (!sharp).then(|| images.add(crate::interface::soft_backing_image(bw, bh, FEATHER, BACKING)));
    let bright = amber(255.0);
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    // Under the view's middle at the UI scale too (#1631).
    commands.spawn((BannerRoot, crate::interface::framed_root(full, MIDDLE), GlobalZIndex(40))).with_children(|r| {
        match backing {
            Some(backing) => {
                r.spawn((crate::interface::soft_backing_node(cx - bw / 2.0, cy + BOX_TOP, bw, bh, FEATHER), ImageNode { image_mode: NodeImageMode::Stretch, ..ImageNode::new(backing) }));
            }
            None => {
                crate::vector_menu::spawn(r, &sharp_banner(bw, bh, s.lower != Lower::None), cx - bw / 2.0, cy + BOX_TOP, bright.with_alpha(RULE_ALPHA), &mut images);
            }
        }
        set_line(r, &kit.title, &title, cx - title.width / 2.0, cy + TITLE_BASE, bright);
        if s.lower == Lower::None {
            return;
        }
        let rw = widest + 2.0 * RULE_OVER;
        if !sharp {
            r.spawn((at(cx - rw / 2.0, cy + RULE_Y - 1.0, rw, 2.0), ImageNode { color: bright.with_alpha(RULE_ALPHA), image_mode: NodeImageMode::Stretch, ..ImageNode::new(kit.rule.clone()) }));
        }
        let lower = |r: &mut ChildSpawnerCommands, t: &str, x: f32, a: f32| {
            if let Some(l) = line_of(&kit.hud, t) {
                set_line(r, &kit.hud, &l, x, cy + LOWER_BASE, bright.with_alpha(a));
            }
        };
        match &s.lower {
            Lower::Keys => {
                let left = cx - lower_w / 2.0;
                let (yes, no) = (accept(pad), decline(pad));
                lower(r, &yes, left, 1.0);
                lower(r, &no, left + kit.hud.font.width(&yes) + KEY_GAP, DECLINE_DIM);
            }
            Lower::Line(l) => lower(r, l, cx - lower_w / 2.0, 1.0),
            Lower::None => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop_social::duel::Duel;
    use crate::coop_social::{Mate, SocialMates};

    fn mates() -> SocialMates {
        SocialMates { me: Some(0), interior: false, mates: vec![Mate { id: 1, name: "Veronica".into(), reference: 1, here: true, feet: [0.0; 3], yaw: 0.0, down: false, lost: false, ..Mate::default() }] }
    }

    #[test]
    fn the_banner_shows_the_prompt_then_the_duels_directions() {
        let m = mates();
        let mut s = Social::default();
        let mut sink = Vec::new();
        s.invites.heard(0, 1, Kind::Trade, 1 << 12 | 1, 0.0, false, &mut sink);
        assert_eq!(banner(&s, &m, 0.0), Some(BannerShown { title: "Veronica would like to trade".into(), lower: Lower::Keys }));
        s.invites.asked.clear();
        let mut d = Duel::new(0, 1, 1, true, 0.0);
        d.step(0.0, Stance::Facing, "Veronica", 0);
        s.duel = Some(d);
        assert_eq!(banner(&s, &m, 0.0), Some(BannerShown { title: "DUEL WITH VERONICA".into(), lower: Lower::Line("Turn your back to Veronica".into()) }));
        s.duel.as_mut().unwrap().phase = Phase::Countdown { draw_at: 3.0 };
        s.banner = Some(("anything".into(), 99.0));
        assert_eq!(banner(&s, &m, 1.0), None, "the countdown is never shown");
    }

    #[test]
    fn the_sharp_banner_backs_its_box_and_draws_the_rule_where_it_stood() {
        use crate::vector_menu::LINE;
        let (bw, bh) = (500.0, BOX_BOTTOM - BOX_TOP);
        let d = sharp_banner(bw, bh, true);
        assert_eq!(d.fills, vec![Rect::new(0.0, 0.0, bw, bh)]);
        let crate::vector_hud::Form::Rect(r) = &d.parts[0].form else { panic!("a line is a rectangle") };
        // RULE_OVER past the widest line (BOX_SIDE in from the box), its middle on RULE_Y.
        assert_eq!((r.min.x, r.max.x), (BOX_SIDE - RULE_OVER, bw - BOX_SIDE + RULE_OVER));
        assert!((r.center().y + BOX_TOP - RULE_Y).abs() < 1e-4 && (r.height() - LINE).abs() < 1e-4);
        // A title alone: the backing only.
        assert!(sharp_banner(bw, BOX_BOTTOM_TITLE_ONLY - BOX_TOP, false).parts.is_empty());
    }

    #[test]
    fn the_keys_are_named_for_the_device() {
        assert_eq!((accept(false), decline(false)), ("[Y] Accept".to_string(), "[N] Decline".to_string()));
        assert_eq!((accept(true), decline(true)), ("[Y] Accept".to_string(), "[X] Decline".to_string()), "a controller's buttons, by the Xbox labels");
    }

    #[test]
    fn the_backing_fades_out_past_its_box_and_the_rule_towards_its_ends() {
        let img = crate::interface::soft_backing_image(400.0, 200.0, 40.0, 0.85);
        let (w, h) = (img.width() as usize, img.height() as usize);
        let alpha = |x: usize, y: usize| img.data.as_ref().unwrap()[(y * w + x) * 4 + 3];
        assert_eq!((w, h), (560, 360), "the box and 2 feathers around it");
        assert!((alpha(w / 2, h / 2) as f32 - 0.85 * 255.0).abs() < 2.0, "full in the middle");
        assert!(alpha(0, 0) < 3 && alpha(w / 2, 0) < 3, "nothing at the image's edge: no border");
        let edge = alpha(w / 2, 80);
        assert!((100..=117).contains(&edge), "about half on the box's own edge: {edge}");
        let rule = crate::interface::fading_rule_image();
        let a = |x: usize| rule.data.as_ref().unwrap()[x * 4 + 3];
        assert!(a(0) < 10 && a(63) < 10 && a(32) == 255 && a(16) == 255 && a(8) < 200);
    }
}
