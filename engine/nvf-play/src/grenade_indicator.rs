//! The grenade indicator (docs/spec-notes/hud.md §15): a mark on the HUD for each live grenade
//! whose blast would reach the player.
//!
//! - **The picture** [documented: `menus\prefabs\HUDTemplates.xml`
//!   `template_explosive_indicator`, placed in `menus\main\hud_main_menu.xml` under
//!   `Explosive_positioning_rect`]: `Interface\HUD\explosive_indicator.dds` in the HUD's
//!   alternative colour (`&hudalt;`), a box of 151 × 187 interface units whose top left is
//!   75 left of and 93 above the positioning rect, the picture at zoom 120 in it, cut to
//!   the box (the tile renderer's reading of `zoom`, `crate::tiles::draw::Fit::Zoom`). The
//!   picture is the top of a ring with a point at its top [observed: the texture].
//! - **Which grenades** [hypothesis: the same rule as the actors' getting away from them,
//!   docs/design/combat-ai.md §17.7]: a live grenade (`crate::combat::Combat::live_grenades`:
//!   lobbed, with an explosion, in flight or at rest) within its explosion's radius plus
//!   [`REACH_MARGIN`] of the player's feet; not the player's own within its first
//!   [`OWN_GRACE`] seconds (it leaves the hand).
//! - **Where** [design: owner 2026-12-22, #9664]: the mark does not move. The positioning
//!   rect stays at its place from the menu file, the middle of the view, where the
//!   crosshair is (W/2, 480 of 960 [documented: `menus\main\hud_main_menu.xml`]), for
//!   every grenade, in view or not ([`fixed_place`]).
//! - **The turn** [design: owner 2026-12-22, #9664]: the picture turns about that point so
//!   its point faces the explosive, the way it lies on the screen from the crosshair
//!   ([`mark_turn`]), and follows it as it or the player moves. The crosshair itself does
//!   not turn. Several marks share the one spot, each with its own turn.
//! - At most [`MOST_SHOWN`] at once, the nearest first [design].
//! - **The player's tweaks** [design: docs/design/tweaks.md]: Hide Grenade Indicator draws
//!   none; Hide It for Harmless Blasts leaves out grenades whose explosion does no damage;
//!   Exploding Destructible Indicator adds objects burning toward a stage that explodes
//!   (`fnv_game::Game::burning_explosives`), by the same reach.
//!
//! A `hud: grenade indicator` line when the count shown changes.

use crate::combat::Combat;
use crate::hud::{HudSet, HudView};
use crate::interface::{bc_supported, texture, u};
use crate::script::ScriptState;
use crate::sim::SimState;
use crate::{space, PlayerCamera, PlaySet};
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::GameData;

/// The picture [documented: the template's `filename`, under `textures\`].
pub const TEXTURE: &str = "textures\\interface\\hud\\explosive_indicator.dds";
/// The template's box and its top left from the positioning rect, interface units
/// [documented: `width`, `height`, `x`, `y`].
pub const BOX: Vec2 = Vec2::new(151.0, 187.0);
pub const BOX_AT: Vec2 = Vec2::new(-75.0, -93.0);
/// The template's `zoom` [documented].
pub const ZOOM: f32 = 120.0;
/// How far past the explosion's radius a grenade still shows, units [hypothesis: as
/// combat-ai.md §17.7's 64].
pub const REACH_MARGIN: f32 = 64.0;
/// Seconds the player's own grenade is not shown after it leaves [design: as §17.7].
pub const OWN_GRACE: f32 = 0.5;
/// Marks drawn at most [design].
pub const MOST_SHOWN: usize = 8;

/// How near the camera's line of sight something counts as on it, as a share of its
/// distance (about 0.06 degrees) [design: no way to point there].
const ON_THE_LINE: f32 = 1e-3;

/// The mark's place: the positioning rect's, a point in the middle of the view, as the
/// crosshair's root (`crate::reticle`). Nothing moves it.
pub fn fixed_place() -> Node {
    Node { position_type: PositionType::Absolute, left: Val::Percent(50.0), top: Val::Percent(50.0), width: Val::Px(0.0), height: Val::Px(0.0), ..default() }
}

/// The mark's turn for an explosive at `local` in the camera's space (x right, y up, z
/// back): radians, clockwise on the screen, 0 its point up. The point faces the way the
/// explosive lies from the middle of the view; the view's perspective scales both ways
/// alike, so this is so at every field of view and aspect ratio. Behind the camera it is
/// the way it lies from the line of sight: to the right, the point is right. On the line of
/// sight itself: up ahead, down behind [design].
pub fn mark_turn(local: Vec3) -> f32 {
    let side = local.truncate();
    if side.length() <= local.length() * ON_THE_LINE {
        return if local.z > 0.0 { std::f32::consts::PI } else { 0.0 };
    }
    side.x.atan2(side.y)
}

/// Whether a blast at `at` of `radius` reaches the player's feet at `player`.
pub fn reaches(at: [f32; 3], radius: f32, player: [f32; 3]) -> bool {
    let d = Vec3::from_array(at) - Vec3::from_array(player);
    d.length() <= radius + REACH_MARGIN
}

pub struct GrenadeIndicatorPlugin;

impl Plugin for GrenadeIndicatorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, draw.after(HudSet).in_set(PlaySet::Ui));
    }
}

/// One mark: the positioning rect (turned) holding the picture.
#[derive(Component)]
struct Mark(usize);

/// Make mark `i` at its place, hidden: the picture `image`, its part `rect` drawn `shown`
/// units large at the template's place from the positioning rect.
fn spawn_mark(commands: &mut Commands, i: usize, image: Handle<Image>, rect: Rect, shown: Vec2) {
    let picture = Node { position_type: PositionType::Absolute, left: u(BOX_AT.x), top: u(BOX_AT.y), width: u(shown.x), height: u(shown.y), ..default() };
    let colour = crate::reticle::crime_colour();
    commands.spawn((Mark(i), fixed_place(), UiTransform::default(), Visibility::Hidden, GlobalZIndex(3), Pickable::IGNORE)).with_children(|p| {
        // In vector while Sharp (`crate::vector_hud`).
        let decor = crate::vector_hud::Decor::new(crate::vector_hud::Decoration::Grenade);
        p.spawn((picture, ImageNode { rect: Some(rect), color: colour, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }, decor, Pickable::IGNORE));
    });
}

/// Show a mark for each of `places` (game space), turned to face it as `camera` sees it,
/// and hide the rest; none without a camera. Returns how many show.
fn turn_marks<'a>(marks: impl Iterator<Item = (&'a Mark, Mut<'a, UiTransform>, Mut<'a, Visibility>)>, places: &[[f32; 3]], camera: Option<&GlobalTransform>) -> usize {
    let to_camera = camera.map(|t| t.affine().inverse());
    let mut shown = 0;
    for (mark, mut turn, mut vis) in marks {
        let Some((place, to_camera)) = places.get(mark.0).zip(to_camera) else {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        };
        shown += 1;
        turn.rotation = Rot2::radians(mark_turn(to_camera.transform_point3(space::to_bevy(*place))));
        vis.set_if_neq(Visibility::Inherited);
    }
    shown
}

/// The picture, or why there is none.
enum Read {
    Pool,
    Missing,
}

/// The places of the things to mark now, nearest first.
fn wanted(view: &HudView, combat: Option<&Combat>, sim: Option<&SimState>, script: Option<&ScriptState>, tweaks: Option<&crate::tweaks::TweakSettings>) -> Vec<[f32; 3]> {
    let (Some(c), Some(sim)) = (combat, sim) else { return Vec::new() };
    if !view.shown || tweaks.is_some_and(|t| t.no_grenade_indicator) {
        return Vec::new();
    }
    let Some(player) = sim.world.peek(FormId::PLAYER_REF).map(|p| p.pos) else { return Vec::new() };
    let skip_harmless = tweaks.is_some_and(|t| t.grenade_indicator_skip_harmless);
    let harmless = |x: FormId| skip_harmless && c.forms.explosions.get(&x).is_some_and(|e| e.damage <= 0.0);
    let mut out: Vec<[f32; 3]> = c
        .live_grenades()
        .into_iter()
        .filter(|g| !(g.thrower == FormId::PLAYER_REF && g.age < OWN_GRACE))
        .filter(|g| !harmless(g.explosion) && reaches(g.at, g.radius, player))
        .map(|g| g.at)
        .collect();
    if tweaks.is_some_and(|t| t.grenade_indicator_destructibles) {
        if let Some(rt) = script.and_then(|s| s.rt.as_ref()) {
            for (r, x) in rt.game.burning_explosives() {
                let Some(e) = c.forms.explosions.get(&x).filter(|_| !harmless(x)) else { continue };
                let Some(pos) = sim.world.peek(r).map(|s| s.pos).or_else(|| sim.refs.get(r).map(|p| p.pos)) else { continue };
                let at = [pos[0], pos[1], pos[2] + crate::combat::DESTRUCTION_BLAST_HEIGHT];
                if sim.present(r.0) && reaches(at, e.radius, player) {
                    out.push(at);
                }
            }
        }
    }
    let d = |p: &[f32; 3]| (Vec3::from_array(*p) - Vec3::from_array(player)).length();
    out.sort_by(|a, b| d(a).total_cmp(&d(b)));
    out.truncate(MOST_SHOWN);
    out
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    view: Res<HudView>,
    combat: Option<Res<Combat>>,
    sim: Option<Res<SimState>>,
    script: Option<Res<ScriptState>>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    cameras: Query<&GlobalTransform, With<PlayerCamera>>,
    mut marks: Query<(Entity, &Mark, &mut UiTransform, &mut Visibility)>,
    mut read: Local<Option<Read>>,
    (mut last, mut rebuild): (Local<usize>, crate::interface::HudRebuild),
) {
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631).
    let _hud = crate::interface::hud_units();
    // The HUD's scale changed (split screen): the marks are made again at it.
    if rebuild.stale() {
        for (e, ..) in &marks {
            commands.entity(e).try_despawn();
        }
        *read = None;
        *last = 0;
        return;
    }
    let places = wanted(&view, combat.as_deref(), sim.as_deref(), script.as_deref(), tweaks.as_deref());
    if read.is_none() {
        if places.is_empty() {
            return;
        }
        let Some(data) = data.as_deref() else { return };
        let Some((image, texels)) = texture(TEXTURE, data, &mut images, bc_supported(formats.as_deref())) else {
            warn!("hud: no grenade indicator: {TEXTURE} not read");
            *read = Some(Read::Missing);
            return;
        };
        // The picture at zoom 120 from the box's top left, cut to the box.
        let drawn = texels * ZOOM / 100.0;
        let shown = drawn.min(BOX);
        let rect = Rect::from_corners(Vec2::ZERO, shown * 100.0 / ZOOM);
        for i in 0..MOST_SHOWN {
            spawn_mark(&mut commands, i, image.clone(), rect, shown);
        }
        info!("hud: grenade indicator read: {:.0} x {:.0} texels", texels.x, texels.y);
        *read = Some(Read::Pool);
        return;
    }
    let Some(Read::Pool) = read.as_ref() else { return };
    let shown = turn_marks(marks.iter_mut().map(|(_, m, t, v)| (m, t, v)), &places, cameras.single().ok());
    if shown != *last {
        info!("hud: grenade indicator: {shown} shown");
        *last = shown;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{HierarchyPropagatePlugin, PropagateSet};
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ui::{ui_layout_system, ui_surface::UiSurface, update::propagate_ui_target_cameras, ComputedUiRenderTargetInfo, ComputedUiTargetCamera, UiGlobalTransform};
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    /// The game-space eye of the test camera, and it turned `yaw` degrees to the right of
    /// north and `pitch` up.
    const EYE: [f32; 3] = [1000.0, -2000.0, 120.0];
    fn looking(yaw: f32, pitch: f32) -> GlobalTransform {
        let turn = Quat::from_rotation_y(-yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians());
        GlobalTransform::from(Transform::from_translation(space::to_bevy(EYE)).with_rotation(turn))
    }
    /// A game-space point `right` (east), `ahead` (north) and `up` from the eye.
    fn from_eye(right: f32, ahead: f32, up: f32) -> [f32; 3] {
        [EYE[0] + right, EYE[1] + ahead, EYE[2] + up]
    }
    fn turn_seen(camera: &GlobalTransform, at: [f32; 3]) -> f32 {
        mark_turn(camera.affine().inverse().transform_point3(space::to_bevy(at)))
    }
    fn same_turn(a: f32, b: f32) -> bool {
        Rot2::radians(a).angle_to(Rot2::radians(b)).abs() < 1e-3
    }

    #[test]
    fn the_point_faces_the_explosive_all_round() {
        let north = looking(0.0, 0.0);
        for (what, at, turn) in [
            ("ahead", from_eye(0.0, 500.0, 0.0), 0.0),
            ("ahead, at the feet's height", from_eye(0.0, 500.0, -120.0), PI),
            ("ahead to the left", from_eye(-100.0, 500.0, 0.0), -FRAC_PI_2),
            ("left", from_eye(-300.0, 0.0, 0.0), -FRAC_PI_2),
            ("right", from_eye(300.0, 0.0, 0.0), FRAC_PI_2),
            ("behind", from_eye(0.0, -300.0, 0.0), PI),
            ("behind to the right", from_eye(100.0, -300.0, 0.0), FRAC_PI_2),
            ("behind to the left, low", from_eye(-120.0, -300.0, -120.0), -3.0 * FRAC_PI_4),
            ("above", from_eye(0.0, 0.0, 300.0), 0.0),
            ("above and ahead", from_eye(0.0, 500.0, 200.0), 0.0),
            ("below", from_eye(0.0, 0.0, -120.0), PI),
            ("up and to the right", from_eye(200.0, 500.0, 200.0), FRAC_PI_4),
        ] {
            let seen = turn_seen(&north, at);
            assert!(same_turn(seen, turn), "{what}: {seen}, not {turn}");
        }
    }

    #[test]
    fn the_turn_follows_the_camera_and_the_explosive() {
        // One to the north at eye height, the camera turning: it goes to the left as the
        // camera turns right, stays there past behind, and comes round from the right.
        let at = from_eye(0.0, 400.0, 0.0);
        for (yaw, turn) in [(0.0, 0.0), (30.0, -FRAC_PI_2), (90.0, -FRAC_PI_2), (150.0, -FRAC_PI_2), (180.0, PI), (210.0, FRAC_PI_2), (330.0, FRAC_PI_2)] {
            let seen = turn_seen(&looking(yaw, 0.0), at);
            assert!(same_turn(seen, turn), "yaw {yaw}: {seen}, not {turn}");
        }
        // Looking up at the sky it is below, looking down above.
        assert!(same_turn(turn_seen(&looking(0.0, 40.0), at), PI));
        assert!(same_turn(turn_seen(&looking(0.0, -40.0), at), 0.0));
        // One rolling past from the left to the right, on the ground: over the bottom.
        let north = looking(0.0, 0.0);
        let rolled: Vec<f32> = [-240.0, -120.0, 120.0, 240.0].map(|x| turn_seen(&north, from_eye(x, 300.0, -120.0)).rem_euclid(2.0 * PI)).to_vec();
        assert!(rolled.windows(2).all(|w| w[1] < w[0]), "{rolled:?}");
        assert!(same_turn(rolled[1], -3.0 * FRAC_PI_4) && same_turn(rolled[2], 3.0 * FRAC_PI_4), "{rolled:?}");
    }

    /// The marks through the real spawn, turn and UI layout for a view of `size` pixels at
    /// the UI scale `scale`: for each shown mark its place on the view, the way its point
    /// faces and its picture's middle; and where the camera projects each of `places`.
    #[allow(clippy::type_complexity)]
    fn laid_out(size: UVec2, scale: f32, camera_at: GlobalTransform, places: Vec<[f32; 3]>) -> (Vec<(Vec2, Vec2, Vec2)>, Vec<Option<Vec2>>) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin))
            .add_plugins(HierarchyPropagatePlugin::<ComputedUiTargetCamera>::new(PostUpdate))
            .add_plugins(HierarchyPropagatePlugin::<ComputedUiRenderTargetInfo>::new(PostUpdate))
            .init_resource::<UiSurface>()
            .init_resource::<UiScale>()
            .init_resource::<bevy::text::FontCx>()
            .init_resource::<bevy::text::RemSize>()
            .add_systems(PostUpdate, (propagate_ui_target_cameras, ui_layout_system).chain())
            .configure_sets(PostUpdate, PropagateSet::<ComputedUiTargetCamera>::default().after(propagate_ui_target_cameras).before(ui_layout_system))
            .configure_sets(PostUpdate, PropagateSet::<ComputedUiRenderTargetInfo>::default().after(propagate_ui_target_cameras).before(ui_layout_system));
        let mut lens = PerspectiveProjection::default();
        lens.update(size.x as f32, size.y as f32);
        let camera = Camera {
            computed: ComputedCameraValues { clip_from_view: lens.get_clip_from_view(), target_info: Some(RenderTargetInfo { physical_size: size, scale_factor: 1.0 }), ..default() },
            ..default()
        };
        let projected = places.iter().map(|p| camera.world_to_viewport(&camera_at, space::to_bevy(*p)).ok()).collect();
        app.world_mut().spawn((Camera2d, camera));
        app.world_mut()
            .run_system_once(move |mut commands: Commands| {
                let _units = crate::interface::units_at(scale);
                for i in 0..MOST_SHOWN {
                    spawn_mark(&mut commands, i, Handle::default(), Rect::new(0.0, 0.0, 128.0, 128.0), BOX);
                }
            })
            .unwrap();
        let count = places.len();
        let shown = app
            .world_mut()
            .run_system_once(move |mut marks: Query<(&Mark, &mut UiTransform, &mut Visibility)>| turn_marks(marks.iter_mut(), &places, Some(&camera_at)))
            .unwrap();
        assert_eq!(shown, count);
        for _ in 0..3 {
            app.update();
        }
        let mut query = app.world_mut().query::<(&Mark, &Visibility, &UiGlobalTransform, &Children)>();
        let mut marks: Vec<_> = query.iter(app.world()).filter(|(_, v, ..)| **v != Visibility::Hidden).map(|(m, _, t, c)| (m.0, *t, c[0])).collect();
        marks.sort_by_key(|m| m.0);
        assert_eq!(marks.len(), count);
        let marks = marks
            .into_iter()
            .map(|(_, t, picture)| {
                let of_picture = app.world().get::<UiGlobalTransform>(picture).unwrap();
                (t.translation, of_picture.transform_vector2(Vec2::NEG_Y), of_picture.translation)
            })
            .collect();
        (marks, projected)
    }

    #[test]
    fn the_marks_stay_round_the_crosshair_and_face_what_is_on_the_screen() {
        let camera = looking(25.0, -10.0);
        // In view, each in a corner of its own, then one to the side and one behind.
        let ahead = |right: f32, up: f32| space::to_game(camera.transform_point(Vec3::new(right, up, -600.0)));
        let places = vec![ahead(150.0, 90.0), ahead(-200.0, 60.0), ahead(-80.0, -190.0), ahead(210.0, -40.0), from_eye(-300.0, 40.0, -100.0), from_eye(20.0, -300.0, -120.0)];
        // 16:9 at 100%, then 4:3, 21:9 and a tall view at other UI scales.
        for (size, scale) in [(UVec2::new(1920, 1080), 1.0), (UVec2::new(1024, 768), 0.5), (UVec2::new(3440, 1440), 1.5), (UVec2::new(1080, 1200), 0.75)] {
            let (marks, projected) = laid_out(size, scale, camera, places.clone());
            let middle = size.as_vec2() / 2.0;
            let unit = size.y as f32 / 960.0 * scale;
            for (i, (at, point, picture)) in marks.iter().enumerate() {
                assert!((at - middle).length() < 0.51, "{size} {scale} {i}: at {at}");
                // The picture's middle stands by the crosshair (the template's box is half a
                // unit off the rect), within the layout's rounding to whole pixels.
                assert!((picture - middle).length() < unit + 1.5, "{size} {scale} {i}: picture {picture}");
                if i < 4 {
                    let on_screen = projected[i].expect("in front of the camera");
                    assert!(on_screen.cmpge(Vec2::ZERO).all() && on_screen.cmple(size.as_vec2()).all(), "{size} {i}: {on_screen} is out of view");
                    let way = (on_screen - middle).normalize();
                    assert!(point.dot(way) > 0.9999, "{size} {scale} {i}: the point faces {point}, the grenade is to {way}");
                }
            }
            // To the left, and behind to the left of this camera (north turned 25 degrees right).
            assert!(marks[4].1.x < -0.7 && marks[5].1.y > 0.5, "{size}: {marks:?}");
        }
    }

    #[test]
    fn without_a_camera_or_a_grenade_no_mark_shows() {
        let mut world = World::new();
        world.run_system_once(|mut commands: Commands| spawn_mark(&mut commands, 0, Handle::default(), Rect::default(), BOX)).unwrap();
        let shown = |places: Vec<[f32; 3]>, camera: Option<GlobalTransform>, world: &mut World| {
            let n = world.run_system_once(move |mut marks: Query<(&Mark, &mut UiTransform, &mut Visibility)>| turn_marks(marks.iter_mut(), &places, camera.as_ref())).unwrap();
            let seen = world.query_filtered::<&Visibility, With<Mark>>().single(world).unwrap();
            assert_eq!(n == 0, *seen == Visibility::Hidden);
            n
        };
        let at = from_eye(0.0, 100.0, 0.0);
        assert_eq!(shown(vec![at], Some(looking(0.0, 0.0)), &mut world), 1);
        assert_eq!(shown(vec![at], None, &mut world), 0);
        assert_eq!(shown(vec![], Some(looking(0.0, 0.0)), &mut world), 0);
    }

    #[test]
    fn a_blast_reaches_by_its_radius_and_a_margin() {
        assert!(reaches([300.0, 0.0, 0.0], 256.0, [0.0; 3]));
        assert!(!reaches([400.0, 0.0, 0.0], 256.0, [0.0; 3]));
    }
}
