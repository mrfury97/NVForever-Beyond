//! **The menus' lines and marks in vector** [design: second test of the
//! sharp letters: "disconnected lines are a common issue - make sure all corner lines
//! connect", "make the lines end sharply instead of the gradual opacity change - make them the
//! same thickness as the loot menu is", "standardize all elements - same gray background
//! opacity and same dark glow behind all elements and text, same line thickness, same
//! scrollbars"]: while the Menu Font row says Sharp ([`on`]), the menus' frames, brackets,
//! scroll bars, the titles' arrows and the container's transfer arrow are drawn from the
//! shapes here; Original keeps the game's pictures.
//!
//! - **One kit for every box**: a [`Drawing`] is a box's lines and marks in interface units
//!   from its top left; [`spawn`] bakes it with `crate::vector_hud`'s drawing at the screen's
//!   own pixels (a line a whole number of pixels thick from its near edge, every other length
//!   ending on a line's far edge on that same pixel, so corners meet) with the sharp letters'
//!   dark glow, and sets the picture over the box, tinted the node's colour.
//! - **Lines** are [`LINE`] thick, Quick Loot's frame line (`crate::quick_loot`'s `FRAME`),
//!   and end square: the game's corner lines that fade out ([`STUB`] long) end sharp.
//! - **Arrows** are solid triangles as the titles' (`interface\main\main_arrow_left.dds`,
//!   17.5 by 35 units): the scroll bars' ends are the same triangle turned, their marker a
//!   thin bar ([`scrollbar`]).
//! - **The backing** of a box is plain black at the Box Background row's darkness
//!   (`crate::interface::box_shade`), over the box only ([`backing`]).
//! - Baked pictures are kept by what they draw and the pixels a unit (made again at another
//!   view size or scale), up to [`KEPT_BYTES`], the least lately used let go first; each is
//!   set in a node of its own whole pixels, so none loses or doubles a row.

use crate::interface::{at, box_shade};
use crate::vector_hud::{self, Part, Shape};
use bevy::prelude::*;
use std::collections::HashMap;
use std::sync::Mutex;

/// A frame's line, in interface units: Quick Loot's (`crate::quick_loot`'s `FRAME`).
pub const LINE: f32 = 3.0;
/// The short line at a bracket's corner, as the game's fading ones are long [documented:
/// the menus' `CORNER`, 40].
pub const STUB: f32 = 40.0;
/// The titles' arrows: 17.5 by 35 [documented: the menus' `ARROW`].
pub const ARROW: Vec2 = Vec2::new(17.5, 35.0);
/// A title between two [`ARROW`]s in a box's top line: the room between each arrow and the
/// title's ink, the same on both sides, and between each arrow and the line's cut [design:
/// "fix the recipe alignment and the arrows";
/// "Arrows in the trading menu are not aligned correctly to the line."].
pub const ARROW_GAP: f32 = 6.0;
pub const LINE_GAP: f32 = 5.0;

/// Whether the menus draw their lines and marks here (the Menu Font row says Sharp).
pub fn on() -> bool {
    crate::vector_font::sharp()
}

/// The screen's physical pixels to an interface unit here and now (`crate::interface::u`'s
/// scale); 1 before the view's size is known.
pub fn px_per_unit() -> f32 {
    let (h, _) = crate::interface::view_px();
    if h <= 0.0 {
        return 1.0;
    }
    (h * crate::interface::unit_scale() / 960.0).max(0.1)
}

/// What a menu's drawing was made for: the view's pixels and scale factor
/// (`crate::interface::view_px`) and the letters (`crate::vector_font::letters`). The kit's
/// pictures and whole-pixel lines are baked for the view, and the faces made for the letters,
/// so a menu keyed on this draws again at another resolution or Menu Font.
pub type DrawnFor = ((f32, f32), u32);

/// [`DrawnFor`] now.
pub fn drawn_for() -> DrawnFor {
    (crate::interface::view_px(), crate::vector_font::letters())
}

/// A direction an arrow points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// A box's lines and marks, in interface units from its top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub size: Vec2,
    pub parts: Vec<Part>,
    /// The box's backing ([`Drawing::fill`]), baked on the lines' own pixels.
    pub fills: Vec<Rect>,
}

impl Drawing {
    pub fn new(w: f32, h: f32) -> Drawing {
        Drawing { size: Vec2::new(w, h), parts: Vec::new(), fills: Vec::new() }
    }

    /// The box's backing from `(x0, y0)` to `(x1, y1)`: plain black at the Box Background
    /// row's darkness, drawn under the lines on the same pixels, so it ends where they end
    /// [design: "the box background is aligned correctly to the end of the
    /// line on one end of box but ends before the line ends on the other end - fix for all
    /// boxes, background always ends with the lines"; a backing node of its own was rounded
    /// to the pixel apart from the lines' picture].
    /// The drawing without its backing (drawn before, [`spawn_backing`]).
    pub fn without_fills(mut self) -> Drawing {
        self.fills.clear();
        self
    }

    pub fn fill(mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Drawing {
        self.fills.push(Rect::new(x0, y0, x1, y1));
        self
    }

    /// A line across from `x0` to `x1`, its top edge on `y`.
    pub fn hline(mut self, x0: f32, x1: f32, y: f32) -> Drawing {
        self.parts.push(vector_hud::rect(x0.min(x1), y, x0.max(x1), y + LINE));
        self
    }

    /// A line across from `x0` to `x1`, its bottom edge on `y`.
    pub fn hline_up(mut self, x0: f32, x1: f32, y: f32) -> Drawing {
        self.parts.push(vector_hud::rect(x0.min(x1), y - LINE, x0.max(x1), y));
        self
    }

    /// A line down from `y0` to `y1`, its left edge on `x`.
    pub fn vline(mut self, x: f32, y0: f32, y1: f32) -> Drawing {
        self.parts.push(vector_hud::rect(x, y0.min(y1), x + LINE, y0.max(y1)));
        self
    }

    /// A line down from `y0` to `y1`, its right edge on `x`.
    pub fn vline_left(mut self, x: f32, y0: f32, y1: f32) -> Drawing {
        self.parts.push(vector_hud::rect(x - LINE, y0.min(y1), x, y0.max(y1)));
        self
    }

    /// The four sides of the box from `(x0, y0)` to `(x1, y1)`, inside it.
    pub fn frame(self, x0: f32, y0: f32, x1: f32, y1: f32) -> Drawing {
        self.hline(x0, x1, y0).hline_up(x0, x1, y1).vline(x0, y0, y1).vline_left(x1, y0, y1)
    }

    /// A bracket open below: the line across `x0`..`x1` at `y` (top edge) and a [`STUB`]
    /// down from each end, inside the ends.
    pub fn bracket_down(self, x0: f32, x1: f32, y: f32) -> Drawing {
        self.hline(x0, x1, y).vline(x0, y, y + STUB).vline_left(x1, y, y + STUB)
    }

    /// A bracket open above: the line across `x0`..`x1` with its bottom edge at `y` and a
    /// [`STUB`] up from each end.
    pub fn bracket_up(self, x0: f32, x1: f32, y: f32) -> Drawing {
        self.hline_up(x0, x1, y).vline(x0, y - STUB, y).vline_left(x1, y - STUB, y)
    }

    /// A solid triangle filling the box `x, y, w, h`, pointing `dir`.
    pub fn arrow(mut self, x: f32, y: f32, w: f32, h: f32, dir: Dir) -> Drawing {
        let (x1, y1, mx, my) = (x + w, y + h, x + w / 2.0, y + h / 2.0);
        let points = match dir {
            Dir::Left => [(x1, y), (x, my), (x1, y1)],
            Dir::Right => [(x, y), (x1, my), (x, y1)],
            Dir::Up => [(x, y1), (mx, y), (x1, y1)],
            Dir::Down => [(x, y), (x1, y), (mx, y1)],
        };
        self.parts.push(vector_hud::poly(&points));
        self
    }

    /// [`Drawing::arrow`] hollow: the triangle's sides [`LINE`] thick inside its box, its back
    /// a line of the kit's (whole pixels from its near edge) and its inside cut out, so the
    /// slanted sides are as thick as the back, measured across [design: Menu Font Sharp, a
    /// game picture drawn as an outline].
    pub fn hollow_arrow(mut self, x: f32, y: f32, w: f32, h: f32, dir: Dir) -> Drawing {
        let (x1, y1, mx, my) = (x + w, y + h, x + w / 2.0, y + h / 2.0);
        // Back to tip and half across, and the inside's: the back moves in a line, the tip
        // back by a line over the sine of the tip's half angle.
        let (depth, half) = match dir {
            Dir::Left | Dir::Right => (w, h / 2.0),
            Dir::Up | Dir::Down => (h, w / 2.0),
        };
        let sine = half / (half * half + depth * depth).sqrt();
        let inner = (depth - LINE - LINE / sine.max(1e-3)).max(0.0);
        let inner_half = inner * half / depth.max(1e-3);
        // A point `along` from the back towards the tip, `across` off the middle.
        let to = |along: f32, across: f32| match dir {
            Dir::Right => (x + along, my + across),
            Dir::Left => (x1 - along, my + across),
            Dir::Down => (mx + across, y + along),
            Dir::Up => (mx + across, y1 - along),
        };
        self = self.arrow(x, y, w, h, dir);
        self = match dir {
            Dir::Right => self.vline(x, y, y1),
            Dir::Left => self.vline_left(x1, y, y1),
            Dir::Down => self.hline(x, x1, y),
            Dir::Up => self.hline_up(x, x1, y1),
        };
        if inner > 0.0 {
            let points = [to(LINE, -inner_half), to(LINE + inner, 0.0), to(LINE, inner_half)];
            self.parts.push(vector_hud::poly(&points).cut());
        }
        self
    }

    /// A filled rectangle (a scroll marker, a tick).
    pub fn block(mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Drawing {
        self.parts.push(vector_hud::rect(x0, y0, x1, y1));
        self
    }

    /// A polygon through `points`.
    pub fn poly(mut self, points: &[(f32, f32)]) -> Drawing {
        self.parts.push(vector_hud::poly(points));
        self
    }

    /// The shape to bake: the drawing moved `margin` in from a box `margin` larger on every
    /// side, room for the glow.
    fn shape(&self, margin: f32) -> Shape {
        let d = Vec2::splat(margin);
        let parts = self
            .parts
            .iter()
            .map(|p| {
                let mut p = p.clone();
                p.form = match p.form {
                    vector_hud::Form::Rect(r) => vector_hud::Form::Rect(Rect::from_corners(r.min + d, r.max + d)),
                    vector_hud::Form::Poly(v) => vector_hud::Form::Poly(v.into_iter().map(|q| q + d).collect()),
                };
                p
            })
            .collect();
        Shape::new(self.size + 2.0 * d, parts)
    }
}

/// The baked pictures, by what they draw and the pixels a unit: each with its bytes and when
/// it was last asked for.
static BAKED: Mutex<Option<Baked>> = Mutex::new(None);
/// The most the kept pictures may take: the least lately asked for go first past it [design:
/// a box's picture at 4K is a few MB, two a backed box; 512 of them had no bound in bytes].
const KEPT_BYTES: usize = 64 << 20;

#[derive(Default)]
struct Baked {
    map: HashMap<String, (Handle<Image>, usize, u64)>,
    bytes: usize,
    tick: u64,
}

impl Baked {
    /// The picture kept for `key`, else `make`'s, `bytes` big, kept after the least lately
    /// used are let go to make room.
    fn get(&mut self, key: String, bytes: usize, make: impl FnOnce() -> Handle<Image>) -> Handle<Image> {
        self.tick += 1;
        if let Some((image, _, used)) = self.map.get_mut(&key) {
            *used = self.tick;
            return image.clone();
        }
        while self.bytes + bytes > KEPT_BYTES && !self.map.is_empty() {
            let oldest = self.map.iter().min_by_key(|(_, e)| e.2).map(|(k, _)| k.clone()).unwrap();
            if let Some((_, b, _)) = self.map.remove(&oldest) {
                self.bytes -= b;
            }
        }
        let image = make();
        self.bytes += bytes;
        self.map.insert(key, (image.clone(), bytes, self.tick));
        image
    }
}

/// `d`'s picture size in pixels at `scale`, with the glow's room (`vector_hud::pixels`).
fn picture_px(d: &Drawing, scale: f32) -> (usize, usize) {
    vector_hud::pixels(&Shape::new(d.size + 2.0 * Vec2::splat(vector_hud::glow_reach()), Vec::new()), scale)
}

/// `d` baked at the screen's pixels with the glow, kept for its next drawing.
pub fn picture(d: &Drawing, images: &mut Assets<Image>) -> Handle<Image> {
    let scale = px_per_unit();
    let margin = vector_hud::glow_reach();
    let key = format!("{:?}|{}", d, scale.to_bits());
    let (w, h) = picture_px(d, scale);
    let mut kept = BAKED.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_with(Baked::default).get(key, w * h * 4, || images.add(vector_hud::image(&d.shape(margin), scale)))
}

/// `d`'s backing ([`Drawing::fill`]) baked white where it covers, on the pixels `d`'s lines
/// take ([`vector_hud::Snap`]: an edge where a line ends is that line's pixel).
pub fn backing_picture(d: &Drawing, images: &mut Assets<Image>) -> Handle<Image> {
    use bevy::asset::RenderAssetUsages;
    use bevy::image::ImageSampler;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let scale = px_per_unit();
    let margin = vector_hud::glow_reach();
    let key = format!("fill|{:?}|{}", d, scale.to_bits());
    let (pw, ph) = picture_px(d, scale);
    let mut kept = BAKED.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_with(Baked::default)
        .get(key, pw * ph * 4, || {
            let shape = d.shape(margin);
            let snap = vector_hud::Snap::new(&shape, scale);
            let (w, h) = vector_hud::pixels(&shape, scale);
            let mut rgba = vec![0u8; w * h * 4];
            for r in &d.fills {
                let (x0, x1) = (snap.edge(0, r.min.x + margin).max(0.0) as usize, (snap.edge(0, r.max.x + margin).max(0.0) as usize).min(w));
                let (y0, y1) = (snap.edge(1, r.min.y + margin).max(0.0) as usize, (snap.edge(1, r.max.y + margin).max(0.0) as usize).min(h));
                for y in y0..y1 {
                    for x in x0..x1 {
                        rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
            let size = Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 };
            let mut image = Image::new(size, TextureDimension::D2, rgba, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
            image.sampler = ImageSampler::nearest();
            images.add(image)
        })
}

/// Draw `d` with its top left at `x, y` (interface units, from the parent's top left),
/// tinted `color`: its picture over a box the glow's reach larger on every side, its
/// backing ([`Drawing::fill`]) under it on the same box.
pub fn spawn(p: &mut ChildSpawnerCommands, d: &Drawing, x: f32, y: f32, color: Color, images: &mut Assets<Image>) -> Entity {
    spawn_shaded(p, d, x, y, color, box_shade(), images)
}

/// [`spawn`] with the backing tinted `shade` rather than the Box Background row's darkness:
/// for a panel that keeps a darkness of its own (the frame rate counter's faint one, so the
/// world shows through) [design: "check all box UIs and make
/// sure they have their Sharp font version"].
pub fn spawn_shaded(p: &mut ChildSpawnerCommands, d: &Drawing, x: f32, y: f32, color: Color, shade: Color, images: &mut Assets<Image>) -> Entity {
    let node = picture_node(d, x, y);
    if !d.fills.is_empty() {
        let back = backing_picture(d, images);
        p.spawn((node.clone(), ImageNode { color: shade, ..backing_node(back) }, Pickable::IGNORE));
    }
    let image = picture(d, images);
    p.spawn((node, ImageNode { color, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }, Pickable::IGNORE)).id()
}

/// `d`'s backing alone ([`Drawing::fill`]) at `x, y`, on the pixels `d`'s lines take: for a
/// box whose words are set before its lines are drawn (the lines then drawn with
/// [`Drawing::without_fills`]).
pub fn spawn_backing(p: &mut ChildSpawnerCommands, d: &Drawing, x: f32, y: f32, images: &mut Assets<Image>) -> Entity {
    let back = backing_picture(d, images);
    p.spawn((picture_node(d, x, y), backing_node(back), Pickable::IGNORE)).id()
}

/// The node `d`'s pictures stand in with its top left at `x, y`: the glow's reach larger on
/// every side, placed in units, and sized in the pictures' own whole pixels
/// ([`picture_px`]), so the node and the bake are the same pixels. A node sized in units
/// that are not a whole number of pixels is laid out a pixel narrower or wider than the
/// picture by where it stands (taffy rounds its size from its unrounded place), and the
/// picture, sampled nearest, then loses or doubles a row or column of its lines
/// [observed: a line a pixel thicker, a corner a pixel apart].
fn picture_node(d: &Drawing, x: f32, y: f32) -> Node {
    let m = vector_hud::glow_reach();
    let mut node = at(x - m, y - m, d.size.x + 2.0 * m, d.size.y + 2.0 * m);
    let (h, sf) = crate::interface::view_px();
    if h > 0.0 && sf > 0.0 {
        let (w, h) = picture_px(d, px_per_unit());
        node.width = Val::Px(w as f32 / sf);
        node.height = Val::Px(h as f32 / sf);
    }
    node
}

/// The backing's picture node: black at the Box Background row's darkness.
fn backing_node(image: Handle<Image>) -> ImageNode {
    ImageNode { color: box_shade(), image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }
}

/// A box's backing: plain black at the Box Background row's darkness, sharp-edged, over the
/// box only.
pub fn backing(p: &mut ChildSpawnerCommands, x: f32, y: f32, w: f32, h: f32) -> Entity {
    p.spawn((at(x, y, w, h), BackgroundColor(box_shade()), Pickable::IGNORE)).id()
}

/// A scroll bar `w` wide and `h` high: a triangle pointing up at its top and down at its
/// foot, the titles' arrow turned ([`ARROW`], as wide as the bar allows), and the marker, a
/// thin bar ([`LINE`] wide, in the bar's middle) `marker` (top, height) inside the track
/// between the arrows; `None`: the arrows alone.
pub fn scrollbar(w: f32, h: f32, marker: Option<(f32, f32)>) -> Drawing {
    let (aw, ah) = scroll_arrow(w);
    let x = (w - aw) / 2.0;
    let mut d = Drawing::new(w, h).arrow(x, 0.0, aw, ah, Dir::Up).arrow(x, h - ah, aw, ah, Dir::Down);
    if let Some((top, height)) = marker {
        let mx = (w - LINE) / 2.0;
        d = d.block(mx, ah + top, mx + LINE, ah + top + height.max(LINE));
    }
    d
}

/// A scroll bar's arrow (width, height) in a bar `w` wide: the titles' arrow turned, its
/// long side at most three quarters of the bar.
pub fn scroll_arrow(w: f32) -> (f32, f32) {
    let long = ARROW.y.min(w * 0.75);
    (long, long * ARROW.x / ARROW.y)
}

/// The container menu's transfer arrow in a box `w` by `h` (the picture's 64 by 128),
/// pointing `dir` (Left or Right): a chevron of two bars and two bars across at its back,
/// the game's arrow's look in lines [observed: `interface\shared\arrow\right.dds`, the
/// owner's screenshot, 2026-11-27].
pub fn transfer_arrow(w: f32, h: f32, dir: Dir) -> Drawing {
    let t = 2.0 * LINE;
    let (tip, back) = (w * 0.85, w * 0.3);
    let my = h / 2.0;
    let arm = h * 0.45;
    // Pointing right; turned for left.
    let pts: [[(f32, f32); 4]; 2] = [
        [(back, my - arm), (back + t, my - arm), (tip + t / 2.0, my), (tip - t / 2.0, my)],
        [(tip - t / 2.0, my), (tip + t / 2.0, my), (back + t, my + arm), (back, my + arm)],
    ];
    let bars = [(0.0, my - arm * 0.45), (0.0, my + arm * 0.45)];
    let flip = |(x, y): (f32, f32)| if dir == Dir::Left { (w - x, y) } else { (x, y) };
    let mut d = Drawing::new(w, h);
    for p in pts {
        d = d.poly(&p.map(flip));
    }
    for (x0, y) in bars {
        let (a, b) = (flip((x0, y)), flip((back + t * 0.5 + (arm * 0.45) * (tip - back) / arm, y)));
        d = d.block(a.0.min(b.0), y - t / 2.0, a.0.max(b.0), y + t / 2.0);
    }
    d
}

/// How much of its picture's box the lists' marker square fills, from the box's top left, as
/// a part of the box's side: the square 19 texels of the 32 at the cell's top left, drawn
/// from the atlas piece's 31 (the half texel in from each side), so its edge falls 18.5 of
/// the 31 in [observed: `textures\interface\interfaceshared0.dds`, `square_filled.dds`'s
/// cell at 544, 832, and `interface\shared\marker\square_filled.dds`, read 2026-12-01; its
/// inside is a little fainter, alpha 221 of 255 within a 3-texel rim, not drawn here].
pub const MARKER_SQUARE: f32 = 18.5 / 31.0;

/// The lists' marker (`square_filled.dds`) in its picture's box `size` square, Sharp only: a
/// filled square [`MARKER_SQUARE`] of the box at its top left, where the picture's is, its
/// sides alike to the pixel (the drawing's top left on the box's) [design: Menu Font Sharp].
pub fn marker(size: f32) -> Drawing {
    let side = size * MARKER_SQUARE;
    Drawing::new(size, size).block(0.0, 0.0, side, side)
}

/// The adjust arrows' shapes in their 64-texel pictures (left, top, right, bottom, texels):
/// a box with a 90-degree point, 23 high, the increase's from 16 to its point at 45, the
/// decrease's from its point at 20 to 49, both from 20 to 43 down; the plain one an outline 3
/// texels thick round a "+" or "−", the lit one (`_over`) filled [observed:
/// `textures\interface\shared\arrow\adjust_increase.dds`, `adjust_increase_over.dds`,
/// `adjust_decrease.dds`, `adjust_decrease_over.dds`, texels at half strength or more, read
/// 2026-12-01].
pub const ADJUST_INCREASE: [f32; 4] = [16.0, 20.0, 45.0, 43.0];
pub const ADJUST_DECREASE: [f32; 4] = [20.0, 20.0, 49.0, 43.0];
/// The adjust arrows' pictures' texels across.
const ADJUST_TEXELS: f32 = 64.0;

/// A list row's "+" (`increase`) or "−" in its picture's box `size` square, Sharp only: the
/// menus' one triangle ([`ARROW`]'s 90 degrees) as high as the picture's shape and on its
/// middle, pointing as it does, filled when `lit` (the `_over` picture's) and an outline
/// otherwise (the plain one's) [design: Menu Font Sharp; the shapes: [`ADJUST_INCREASE`]].
pub fn adjust_arrow(size: f32, increase: bool, lit: bool) -> Drawing {
    let k = size / ADJUST_TEXELS;
    let [l, t, r, b] = if increase { ADJUST_INCREASE } else { ADJUST_DECREASE };
    let (h, mid) = ((b - t) * k, (l + r) / 2.0 * k);
    let (w, x, y) = (h / 2.0, mid - h / 4.0, t * k);
    let dir = if increase { Dir::Right } else { Dir::Left };
    let d = Drawing::new(size, size);
    if lit {
        d.arrow(x, y, w, h, dir)
    } else {
        d.hollow_arrow(x, y, w, h, dir)
    }
}

/// A backing at least `alpha` dark: the Box Background row's darkness, or `alpha` where that
/// is darker (a box over a busy list, the "How many?" prompt, whose game file's own backing is
/// darker than the row's default) [design: Menu Font Sharp].
pub fn shade_at_least(alpha: f32) -> Color {
    Color::BLACK.with_alpha(crate::interface::box_backing().max(alpha.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frames_corners_meet_on_the_pixel() {
        // At 1.125 pixels a unit (50% on a 4K view), a frame 200.3 by 90.7 units: each line's
        // far edge and the side that ends there take the same pixel.
        let d = Drawing::new(210.0, 100.0).frame(4.0, 4.0, 204.3, 94.7);
        let shape = d.shape(0.0);
        let mask = vector_hud::ink(&shape, 1.125);
        let lit = |x: usize, y: usize| mask.at(x, y) >= 0.5;
        // The right side's last lit column is the top and bottom lines' last lit column.
        let last_col = |y: usize| (0..mask.width).rev().find(|&x| lit(x, y)).unwrap();
        let top_y = (0..mask.height).find(|&y| lit(mask.width / 2, y)).unwrap();
        let bottom_y = (0..mask.height).rev().find(|&y| lit(mask.width / 2, y)).unwrap();
        let mid_y = mask.height / 2;
        assert_eq!(last_col(top_y), last_col(mid_y), "the top line ends on the right side");
        assert_eq!(last_col(bottom_y), last_col(mid_y), "the bottom line ends on the right side");
        // Every side is as thick (whole pixels).
        let thick_h = (0..mask.height).filter(|&y| lit(mask.width / 2, y)).count();
        let thick_v = (0..mask.width).filter(|&x| lit(x, mid_y)).count();
        assert_eq!(thick_h, thick_v, "top + bottom as thick as left + right");
    }

    #[test]
    fn a_boxs_backing_ends_on_its_lines_pixels() {
        // At 1.125 pixels a unit, the frame's outer edges and the backing's are one pixel.
        let d = Drawing::new(210.0, 100.0).frame(4.0, 4.0, 204.3, 94.7).fill(4.0, 4.0, 204.3, 94.7);
        let m = vector_hud::glow_reach();
        let shape = d.shape(m);
        let snap = vector_hud::Snap::new(&shape, 1.125);
        let mask = vector_hud::ink(&shape, 1.125);
        let row = mask.height / 2;
        let last_lit = (0..mask.width).rev().find(|&x| mask.at(x, row) >= 0.5).unwrap();
        assert_eq!(snap.edge(0, 204.3 + m) as usize, last_lit + 1, "the backing's right edge is the line's");
        let col = mask.width / 2;
        let last_lit = (0..mask.height).rev().find(|&y| mask.at(col, y) >= 0.5).unwrap();
        assert_eq!(snap.edge(1, 94.7 + m) as usize, last_lit + 1, "the backing's foot is the line's");
    }

    #[test]
    fn the_picture_node_is_the_baked_pictures_pixels() {
        // A size in units that is not a whole number of pixels at 50% on a 4K view: the node
        // takes the bake's whole pixels, not the units' fraction.
        let d = Drawing::new(200.3, 90.7);
        let shape = d.shape(vector_hud::glow_reach());
        assert_eq!(picture_px(&d, 1.125), vector_hud::pixels(&shape, 1.125));
        assert_eq!(picture_px(&d, 2.25), vector_hud::pixels(&shape, 2.25));
    }

    #[test]
    fn the_kept_pictures_stay_under_their_bytes_least_lately_used_first() {
        let mut kept = Baked::default();
        let big = KEPT_BYTES / 3;
        let mut made = 0;
        let mut get = |kept: &mut Baked, key: &str| kept.get(key.to_string(), big, || {
            made += 1;
            Handle::default()
        });
        for key in ["a", "b", "c"] {
            get(&mut kept, key);
        }
        assert_eq!(kept.map.len(), 3);
        // "a" asked for again: kept, made once; "d" then lets "b" go, the least lately used.
        get(&mut kept, "a");
        get(&mut kept, "d");
        assert!(kept.bytes <= KEPT_BYTES);
        assert!(kept.map.contains_key("a") && !kept.map.contains_key("b"));
        assert!(kept.map.contains_key("c") && kept.map.contains_key("d"));
        drop(get);
        assert_eq!(made, 4);
        // One picture larger than the bound is still made and kept alone.
        let one = kept.get("huge".to_string(), 2 * KEPT_BYTES, Handle::default);
        assert_eq!(one, Handle::default());
        assert_eq!(kept.map.len(), 1);
    }

    #[test]
    fn the_scroll_bars_arrows_are_the_titles_turned() {
        let (w, h) = scroll_arrow(32.0);
        assert!((w / h - 2.0).abs() < 1e-4 && w <= 24.0 + 1e-4, "{w} {h}");
        let d = scrollbar(32.0, 365.0, Some((10.0, 50.0)));
        assert_eq!(d.parts.len(), 3);
        assert_eq!(scrollbar(32.0, 365.0, None).parts.len(), 2);
    }

    #[test]
    fn the_marker_is_a_square_where_the_pictures_is() {
        let d = marker(25.0);
        let r = match &d.parts[0].form {
            vector_hud::Form::Rect(r) => *r,
            _ => panic!("a block"),
        };
        assert!((r.max.x - 25.0 * 18.5 / 31.0).abs() < 1e-4 && r.min == Vec2::ZERO && r.max.x == r.max.y, "{r:?}");
        // As many pixels across as down at 50% on a 4K view.
        let mask = vector_hud::ink(&d.shape(vector_hud::glow_reach()), 1.125);
        let lit = |x: usize, y: usize| mask.at(x, y) >= 0.5;
        let across = (0..mask.width).filter(|&x| (0..mask.height).any(|y| lit(x, y))).count();
        let down = (0..mask.height).filter(|&y| (0..mask.width).any(|x| lit(x, y))).count();
        assert_eq!(across, down);
    }

    #[test]
    fn the_adjust_arrows_are_the_one_triangle_on_the_pictures_shapes() {
        // The "+": 23 high on the shape's middle (30.5, 31.5 texels), half as deep (90 degrees).
        let lit = adjust_arrow(64.0, true, true);
        let vector_hud::Form::Poly(p) = &lit.parts[0].form else { panic!("a triangle") };
        let (lo, hi) = p.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(a, b), q| (a.min(*q), b.max(*q)));
        assert!((hi.y - lo.y - 23.0).abs() < 1e-4 && (hi.x - lo.x - 11.5).abs() < 1e-4);
        assert!(((lo.x + hi.x) / 2.0 - 30.5).abs() < 1e-4 && ((lo.y + hi.y) / 2.0 - 31.5).abs() < 1e-4);
        assert_eq!(lit.parts.len(), 1);
        // The "−" points left on its own shape's middle (34.5).
        let minus = adjust_arrow(64.0, false, true);
        let vector_hud::Form::Poly(p) = &minus.parts[0].form else { panic!("a triangle") };
        assert!(p.iter().any(|q| (q.x - (34.5 - 5.75)).abs() < 1e-4 && (q.y - 31.5).abs() < 1e-4), "{p:?}");
        // The plain one: the outline, its inside cut.
        let plain = adjust_arrow(64.0, true, false);
        assert!(plain.parts.last().is_some_and(|p| p.cut));
    }

    #[test]
    fn a_hollow_arrow_is_lit_on_its_sides_and_empty_inside() {
        // A right-pointing 90-degree triangle 40 high at 2 pixels a unit.
        let d = Drawing::new(20.0, 40.0).hollow_arrow(0.0, 0.0, 20.0, 40.0, Dir::Right);
        let mask = vector_hud::ink(&d.shape(0.0), 2.0);
        let row = mask.height / 2;
        let lit: Vec<usize> = (0..mask.width).filter(|&x| mask.at(x, row) >= 0.5).collect();
        // The back a line (6 pixels), the inside empty, the tip lit.
        assert_eq!(lit.iter().take_while(|&&x| x < 6).count(), 6, "{lit:?}");
        assert!(mask.at(15, row) < 0.5 && mask.at(10, row) < 0.5, "{lit:?}");
        assert!(mask.at(37, row) >= 0.5);
        // Each way it points, mirrored.
        let l = Drawing::new(20.0, 40.0).hollow_arrow(0.0, 0.0, 20.0, 40.0, Dir::Left);
        let ml = vector_hud::ink(&l.shape(0.0), 2.0);
        for x in 0..mask.width {
            assert!((mask.at(x, row) - ml.at(mask.width - 1 - x, row)).abs() < 0.3, "{x}");
        }
    }

    #[test]
    fn a_backing_is_at_least_as_dark_as_asked() {
        let row = crate::interface::box_backing();
        assert_eq!(shade_at_least(0.0).alpha(), row);
        assert_eq!(shade_at_least(1.0).alpha(), 1.0);
        assert_eq!(shade_at_least(row.max(0.93)).alpha(), row.max(0.93));
    }

    #[test]
    fn the_transfer_arrow_points_both_ways_as_mirrors() {
        let r = transfer_arrow(64.0, 128.0, Dir::Right);
        let l = transfer_arrow(64.0, 128.0, Dir::Left);
        let ink = |d: &Drawing| vector_hud::ink(&d.shape(0.0), 2.0);
        let (mr, ml) = (ink(&r), ink(&l));
        for y in 0..mr.height {
            for x in 0..mr.width {
                assert!((mr.at(x, y) - ml.at(mr.width - 1 - x, y)).abs() < 0.2, "{x} {y}");
            }
        }
    }
}
