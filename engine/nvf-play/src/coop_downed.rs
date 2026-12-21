//! The downed player's own screen in co-op [design: mockups 4A, 4B and 4D]: while this player is down the death
//! camera fades the view to black (`nvforever`'s `death_cam.rs`), and on it, centred, the
//! Life Giver perk picture in the HUD's colour with one or two lines in the HUD's font:
//!
//! - while the respawn waits: "Respawn in 42" over "or wait for a revive", the picture
//!   dimmed (4A);
//! - once it can: "E) Respawn by <name>" over "or wait for a revive", E being the
//!   Activate control as bound (4B);
//! - while another player revives this one: "<name> is reviving you" (4D).
//!
//! What to show is written by `nvforever`'s `coop.rs` ([`DownedScreen`]); this module
//! only draws it. No backing and no border: the black is the death camera's.
//!
//! **The syncing screen** [design]: a guest that has just joined, or come back by loading
//! a save after going down, sees a black screen in the same style with "Syncing..." (no
//! other text), until its game holds the host's world as it is now (`nvforever`'s
//! `coop/syncing.rs` decides; [`SyncingScreen`]). Its black is its own, drawn over the
//! game and under the loading screen.
//!
//! Neither screen is ever up outside co-op: both resources stay at their defaults
//! (nothing shown) unless `nvforever`'s co-op link writes them.

use crate::interface::{amber, at, in_menu_frame, plain_font, screen_face, Face, Pictures, MIDDLE};
use crate::PlaySet;
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use fnv_util::words::{tr, trf};
use nvf_assets::GameData;

/// The Life Giver perk's Pip-Boy picture [observed: `textures\interface\icons\
/// pipboyimages\perks\perk_life giver.dds` in Fallout - Textures2.bsa; design: the
/// downed screen's picture].
pub const ICON: &str = r"Interface\Icons\PipboyImages\Perks\perk_life giver.dds";
/// The syncing screen's one line [design].
pub const SYNC_TEXT: &str = "Syncing...";
/// The syncing screen over the game and the HUD, under the loading screen (200).
const SYNC_Z: i32 = 150;
/// The picture's side, interface units (960 high) [design: mockups 4A-4D].
const ICON_SIZE: f32 = 128.0;
/// The picture's strength while the respawn waits [design: mockup 4A, "dimmed"].
const DIM: f32 = 0.45;
/// The second line's size against the first's [design: mockups 4A, 4B].
const SMALL: f32 = 0.72;

/// What the downed screen says now.
#[derive(Debug, Clone, PartialEq)]
pub enum Downed {
    /// The respawn waits this many seconds more.
    Waiting { seconds: u32 },
    /// The player can respawn beside `by` (`None`: where the game puts it).
    Ready { by: Option<String> },
    /// Another player is reviving this one.
    Reviving { by: String },
}

impl Downed {
    /// The lines shown, given the Activate control's prompt (`"[E]"`), and whether the
    /// picture is dimmed.
    pub fn lines(&self, key: &str) -> (String, Option<&'static str>, bool) {
        let wait = tr("or wait for a revive");
        match self {
            Downed::Waiting { seconds } => (trf("Respawn in {n}", &[("n", seconds)]), Some(wait), true),
            Downed::Ready { by: Some(n) } => (trf("{key} Respawn by {name}", &[("key", &key), ("name", n)]), Some(wait), false),
            Downed::Ready { by: None } => (trf("{key} Respawn", &[("key", &key)]), Some(wait), false),
            Downed::Reviving { by } => (trf("{name} is reviving you", &[("name", by)]), None, false),
        }
    }
}

/// Written by `coop.rs`: what to show, `None` when this player is not down.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct DownedScreen(pub Option<Downed>);

/// Written by `nvforever`'s `coop/syncing.rs`: whether the syncing screen is up.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncingScreen(pub bool);

/// Who is down in this co-op game, kept by `nvforever`'s `coop.rs` (default outside co-op).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownedPlayers {
    /// Every player in the session is down.
    pub everyone: bool,
    /// This player is down and no other player is near enough to revive it.
    pub alone: bool,
}

/// Each other player's stand-in actor on the host, by its lobby id, kept by
/// `nvforever`'s `coop.rs` (empty outside co-op and on a guest).
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct CoopPeerActors(pub std::collections::BTreeMap<u8, fnv_sim::FormId>);

/// The stand-in actors (on the host) of the players whose games say they have the Meltdown
/// perk, kept by `nvforever`'s `coop.rs` from their states; a stand-in holds no perks of
/// its own, so the host's Meltdown asks this (`crate::combat`). Empty outside co-op and on a guest.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct CoopMeltdown(pub std::collections::BTreeSet<fnv_sim::FormId>);

/// The seat this game has in a co-op session, kept by `nvforever`'s `coop.rs` (both false
/// outside co-op). The host's world is the one world: what only the host may make (an NPC's
/// death drop, `crate::combat`) is made there and replicated, never in a guest's game.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoopSeat {
    pub host: bool,
    pub guest: bool,
}

/// The first reference of the engine-only puppets that stand for the other players on a
/// game that has no stand-in actor for them (a guest's; the puppet of player `id` is
/// `PUPPET_BASE + id`).
pub const PUPPET_BASE: u32 = 0xFE00_C000;
/// How many puppet references there are (a lobby has far fewer players).
pub const PUPPET_COUNT: u32 = 0x100;

/// Whether reference `id` is a player's actor in any game: the player's own, a host's
/// stand-in for another player (`coop_actors`), or a puppet of one. A player's weapon is
/// that player's, so none of these ever drops one as it goes down or dies [design].
pub fn is_player_actor(id: u32, stand_in: bool) -> bool {
    id == fnv_sim::FormId::PLAYER_REF.0 || stand_in || (PUPPET_BASE..PUPPET_BASE + PUPPET_COUNT).contains(&id)
}


pub struct CoopDownedPlugin;

impl Plugin for CoopDownedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DownedScreen>().init_resource::<SyncingScreen>().init_resource::<DownedPlayers>().init_resource::<CoopPeerActors>().init_resource::<CoopMeltdown>().init_resource::<CoopSeat>();
        if app.world().contains_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>() {
            app.add_systems(
                Update,
                (draw, draw_syncing)
                    .in_set(PlaySet::Ui)
                    .run_if(
                        |t: Option<Res<crate::coop_tables::Tables>>,
                         d: Res<DownedScreen>,
                         s: Res<SyncingScreen>| {
                            crate::coop_tables::Tables::in_session(t.as_deref())
                                || d.0.is_some()
                                || s.0
                        },
                    ),
            );
        }
    }
}

#[derive(Component)]
struct DownedRoot;

#[derive(Component)]
struct SyncingRoot;

struct Kit {
    large: Face,
    small: Face,
    pictures: Pictures,
}

/// Where both screens stand in a view `width` units wide (960 high): the middle of the
/// view across, and the picture's top. The units are the menus' scale ([`crate::interface::u`]),
/// so the pieces go in a [`crate::interface::menu_frame`] kept at the view's middle: at a
/// menu scale under 100% they were drawn from the window's top left at that scale, up and
/// left of the middle (#1631).
fn middle(width: f32) -> (f32, f32) {
    (width / 2.0, 960.0 / 2.0 - ICON_SIZE + 20.0)
}

/// The picture's node, centred across a view `width` units wide.
fn icon_node(width: f32) -> Node {
    let (cx, top) = middle(width);
    at(cx - ICON_SIZE / 2.0, top, ICON_SIZE, ICON_SIZE)
}

fn scaled(face: &Face, k: f32) -> Face {
    crate::interface::scaled_face(face, k)
}

/// Both screens' faces: the HUD's font, in the sharp letters while the Menu Font row says
/// Sharp (`crate::interface::screen_face`), the game's as it is otherwise [design: Menu Font
/// Sharp, every screen over the view]; the picture stays the game's.
fn make_kit(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Kit {
    let large = screen_face(crate::hud::FONT, plain_font(36.0, 15.0), data, images, bc);
    Kit { small: scaled(&large, SMALL), large, pictures: Pictures::load(data) }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    screen: Res<DownedScreen>,
    roots: Query<Entity, With<DownedRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    (data, formats): (Option<Res<GameData>>, Option<Res<CompressedImageFormatSupport>>),
    mut images: ResMut<Assets<Image>>,
    bindings: Option<Res<crate::bindings::Bindings>>,
    mut last: Local<Option<(Downed, String, i32)>>,
    mut kit: Local<crate::interface::Kept<Kit>>,
) {
    // Nothing to do (single player: always) without a screen up or one to take down.
    if screen.0.is_none() && last.is_none() {
        return;
    }
    let width = windows.single().map_or(1280.0, |w| 960.0 * w.width() / w.height().max(1.0));
    let key = bindings.as_deref().map_or_else(|| "[E]".to_string(), |b| b.prompt(crate::bindings::Control::Activate));
    let now = screen.0.clone().map(|d| (d, key.clone(), width.round() as i32));
    // New letters (`crate::vector_font::screen_face`): drawn again.
    if now == *last && !(now.is_some() && kit.stale()) {
        return;
    }
    *last = now.clone();
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some((shown, key, _)) = now else { return };
    let bc = crate::interface::bc_supported(formats.as_deref());
    let data = data.as_deref();
    let kit = kit.get_or_make(|| make_kit(data, &mut images, bc));
    let (first, second, dim) = shown.lines(&key);
    let bright = amber(255.0);
    let (cx, top) = middle(width);
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    commands.spawn((DownedRoot, full, GlobalZIndex(104))).with_children(|r| {
        in_menu_frame(r, MIDDLE, |r| {
            if let Some((image, rect)) = kit.pictures.picture(ICON, data, &mut images, bc) {
                let color = bright.with_alpha(if dim { DIM } else { 1.0 });
                r.spawn((icon_node(width), ImageNode { rect, color, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }));
            }
            let y = top + ICON_SIZE + 10.0;
            crate::weapon_wheel::draw::text(r, &kit.large, &first, cx, y, 0, bright);
            if let Some(s) = second {
                crate::weapon_wheel::draw::text(r, &kit.small, s, cx, y + kit.large.font.size + 2.0, 0, bright.with_alpha(0.75));
            }
        });
    });
    info!("co-op downed screen: {first}{}", second.map_or(String::new(), |s| format!(" / {s}")));
}

/// The syncing screen (module notes): the downed screen's look on its own black.
#[allow(clippy::too_many_arguments)]
fn draw_syncing(
    mut commands: Commands,
    screen: Res<SyncingScreen>,
    roots: Query<Entity, With<SyncingRoot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    (data, formats): (Option<Res<GameData>>, Option<Res<CompressedImageFormatSupport>>),
    mut images: ResMut<Assets<Image>>,
    mut last: Local<Option<i32>>,
    mut kit: Local<crate::interface::Kept<Kit>>,
) {
    if !screen.0 && last.is_none() {
        return;
    }
    let width = windows.single().map_or(1280.0, |w| 960.0 * w.width() / w.height().max(1.0));
    let now = screen.0.then_some(width.round() as i32);
    // New letters (`crate::vector_font::screen_face`): drawn again.
    if now == *last && !(now.is_some() && kit.stale()) {
        return;
    }
    let was = last.is_some();
    *last = now;
    for e in &roots {
        commands.entity(e).despawn();
    }
    if now.is_none() {
        if was {
            info!("co-op syncing screen: down");
        }
        return;
    }
    let bc = crate::interface::bc_supported(formats.as_deref());
    let data = data.as_deref();
    let kit = kit.get_or_make(|| make_kit(data, &mut images, bc));
    let bright = amber(255.0);
    let (cx, top) = middle(width);
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    commands.spawn((SyncingRoot, full, BackgroundColor(Color::BLACK), GlobalZIndex(SYNC_Z))).with_children(|r| {
        in_menu_frame(r, MIDDLE, |r| crate::weapon_wheel::draw::text(r, &kit.large, tr(SYNC_TEXT), cx, top + ICON_SIZE + 10.0, 0, bright));
    });
    if !was {
        info!("co-op syncing screen: up ({SYNC_TEXT})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A length as the layout resolves it in a view `view` pixels big: `Percent` of the
    /// parent (`parent` pixels), `Vh` of the view's height.
    fn px(v: Val, parent: f32, view: Vec2) -> f32 {
        match v {
            Val::Px(p) => p,
            Val::Percent(p) => p / 100.0 * parent,
            Val::Vh(p) => p / 100.0 * view.y,
            Val::Auto => 0.0,
            other => panic!("unexpected {other:?}"),
        }
    }

    /// The picture's middle stays the view's middle across, and its distance from the
    /// view's middle up and down keeps to the scale, at every menu scale and aspect: the
    /// playtest's 2000x1125 view at 80% put it near (700, 400) (#1631).
    #[test]
    fn the_picture_stays_in_the_middle_at_every_scale_and_aspect() {
        for view in [Vec2::new(2000.0, 1125.0), Vec2::new(1280.0, 720.0), Vec2::new(1024.0, 768.0), Vec2::new(3440.0, 1440.0)] {
            for scale in [0.5, 0.7, 0.8, 1.0] {
                let _scope = crate::interface::units_at(scale);
                let width = 960.0 * view.x / view.y;
                let (left0, top0) = match crate::interface::menu_frame(MIDDLE) {
                    Some(f) => (px(f.left, view.x, view), px(f.top, view.y, view)),
                    None => (0.0, 0.0),
                };
                let icon = icon_node(width);
                let x = left0 + px(icon.left, view.x, view) + px(icon.width, view.x, view) / 2.0;
                let y = top0 + px(icon.top, view.y, view) + px(icon.height, view.y, view) / 2.0;
                assert!((x - view.x / 2.0).abs() < 0.01, "{view} at {scale}: across {x}");
                let want = view.y / 2.0 + (middle(width).1 + ICON_SIZE / 2.0 - 480.0) * scale * view.y / 960.0;
                assert!((y - want).abs() < 0.01, "{view} at {scale}: down {y}, want {want}");
            }
        }
    }

    #[test]
    fn the_lines_follow_the_mockups() {
        assert_eq!(Downed::Waiting { seconds: 42 }.lines("E)"), ("Respawn in 42".into(), Some("or wait for a revive"), true));
        assert_eq!(Downed::Ready { by: Some("Emi".into()) }.lines("F)"), ("F) Respawn by Emi".into(), Some("or wait for a revive"), false));
        assert_eq!(Downed::Reviving { by: "Emi".into() }.lines("E)"), ("Emi is reviving you".into(), None, false));
    }

    /// Every player's actor, in any game, is one that drops nothing: the player's own, a
    /// host's stand-in, and a guest's puppet of another player (the log's "0xFE00C000
    /// died: its Cowboy Repeater could not be dropped", from a guest where `coop_actors`
    /// is empty); an NPC is not.
    #[test]
    fn no_player_actor_drops_a_weapon_in_any_game() {
        assert!(is_player_actor(fnv_sim::FormId::PLAYER_REF.0, false), "the player");
        assert!(is_player_actor(0xFF00_1234, true), "a host's stand-in");
        assert!(is_player_actor(PUPPET_BASE, false), "player 1's puppet on a guest");
        assert!(is_player_actor(PUPPET_BASE + 3, false), "player 4's puppet");
        assert!(!is_player_actor(PUPPET_BASE + PUPPET_COUNT, false), "past the puppets");
        assert!(!is_player_actor(0x0010_4C1E, false), "a placed NPC");
        assert!(!is_player_actor(0xFF00_1234, false), "a created NPC");
    }

    /// A seat: the host's and a single-player world make death drops, a guest's does not.
    #[test]
    fn a_guest_makes_no_death_drops() {
        use crate::combat::makes_death_drops;
        assert!(!makes_death_drops(CoopSeat { host: false, guest: true }), "a guest shows the host's");
        assert!(makes_death_drops(CoopSeat { host: true, guest: false }), "the host makes them");
        assert!(makes_death_drops(CoopSeat::default()), "single player makes them");
    }
}
