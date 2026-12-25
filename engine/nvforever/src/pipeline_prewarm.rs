//! Under a start's or a travel's loading screen, and under a seamless door's black once the
//! place entered is the current one (`nvf_play::seamless::Staged::arrival_black`), every mesh
//! of the loaded cells is drawn whatever the view's frustum, so the pipelines of what is
//! behind the camera are compiled before the screen comes down instead of while the player
//! turns and walks.
//!
//! Bevy specializes a mesh's material pipelines only for the views that see it [documented:
//! bevy_pbr 0.20.1 `material.rs` `specialize_material_meshes`, over each view's visible
//! entities; the shadows' `specialize_shadows` over each light view's], and a draw whose
//! pipeline is not ready is skipped (`pipeline_gate.rs`). So on the first walk after a screen
//! the meshes coming into view asked for theirs: 45 pipelines in the first seconds at Novac
//! 22:00 (the material, prepass, blended and sun shadow variants), each drawn only once it
//! was ready [observed 2026-11-19, NVF_PLAY_TEST_PIPELINE_LOG, before this module].
//!
//! While the screen is up each mesh without `NoFrustumCulling` gets it, with [`Prewarmed`]
//! to say so, and loses both once the screen only settles before coming down (everything in,
//! its pipelines ready: `Loading::settling`), before that frame's culling, so the first
//! frame seen is culled. The camera's own settings make
//! the view's key, so the variants asked for are those its later frames use; the sun's
//! cascades see the meshes too, for the shadow variants. Explicitly hidden meshes stay hidden. The screen waits for these pipelines like the others (`world::loading_gate`).
//! `NVF_PIPELINE_PREWARM=0` turns it off for comparing.
//!
//! What it gave at Novac [observed 2026-11-19, the same walk, NVF_PLAY_TEST_PIPELINE_DEFS=all]:
//! about 4,800 meshes drawn unculled, 6 more pipelines asked under the screen (152 to 158)
//! and 43 instead of 45 after it. Those after it differ from the screen's in what the
//! frustum does not decide: meshes coming within their visibility range as the player walks
//! (the draw distance, the fade-in's dither, `VISIBILITY_RANGE_DITHER`), actors streamed in
//! (`SKINNED`), and those meshes' material flags (`MAY_DISCARD`, `VERTEX_COLORS`).
//! [design] Widen only during the CPU distance test. Extraction sees the original fade
//! margins so non-abrupt ranges still specialize VISIBILITY_RANGE_DITHER.
//!
//! An entity given `NoFrustumCulling` by other code while marked would lose it at the end;
//! none is (the game's own users add it when they spawn: particles, effects, the player's
//! body, which this leaves alone).

use bevy::camera::visibility::{check_visibility_ranges, NoFrustumCulling, VisibilityRange};
use bevy::prelude::*;
use nvf_play::loading::Loading;
use std::collections::HashSet;

/// Maximum newly-spawned meshes drawn unculled per frame during Android loading prewarm
/// (#7981). Each slice is unculled for a single render frame only (no post-upload hold),
/// keeping main + prepass + shadow draw cost bounded below mobile GPU watchdog limits.
pub(crate) const ANDROID_PREWARM_SLICE: usize = 64;

/// Whether Android's bounded prewarm pass still has unvisited or currently-unculled meshes
/// to drain before Pip-Boy warm-up and loading-screen dismissal, plus a monotonic slice
/// progress counter (`visited`) so active slicing counts as forward progress in
/// `world::AndroidLoadDrain` [#7981, #8433].
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrewarmPending {
    pub(crate) pending: bool,
    pub(crate) visited: u64,
}

/// A mesh drawn unculled under the loading screen by this module.
#[derive(Component)]
pub struct Prewarmed;

pub struct PipelinePrewarmPlugin;

impl Plugin for PipelinePrewarmPlugin {
    fn build(&self, app: &mut App) {
        if std::env::var("NVF_PIPELINE_PREWARM").is_ok_and(|v| v == "0") {
            info!("pipeline prewarm: off (NVF_PIPELINE_PREWARM=0)");
            return;
        }
        // Before this frame's culling, so the frame the screen comes down on is culled
        // already (the marks' removal is applied at the sync point Bevy puts before it).
        app.init_resource::<SavedRanges>()
            .init_resource::<PrewarmState>()
            .init_resource::<PrewarmPending>()
            .add_systems(
                PostUpdate,
                (
                    // Core followers copy their parent's range. Let them finish before widening.
                    (screen_up.pipe(prewarm), widen_ranges)
                        .chain()
                        .after(crate::solid_cores::CoreSystems)
                        .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
                    restore_ranges.after(check_visibility_ranges),
                ),
            );
    }
}

#[derive(Resource, Default)]
struct SavedRanges(Vec<(Entity, VisibilityRange)>);

fn widen_ranges(mut saved: ResMut<SavedRanges>, mut meshes: Query<(Entity, &mut VisibilityRange), With<Prewarmed>>) {
    for (entity, mut range) in &mut meshes {
        saved.0.push((entity, range.clone()));
        let range = range.bypass_change_detection();
        range.start_margin.start = range.start_margin.start.min(0.0);
        range.end_margin.end = f32::MAX;
    }
}

fn restore_ranges(mut saved: ResMut<SavedRanges>, mut meshes: Query<&mut VisibilityRange>) {
    for (entity, original) in saved.0.drain(..) {
        if let Ok(mut range) = meshes.get_mut(entity) {
            *range.bypass_change_detection() = original;
        }
    }
}

#[derive(Resource, Default)]
struct PrewarmState {
    /// Meshes marked under the screen now up.
    marked: usize,
    /// The screen now up settled once and its marks came off: none again until it is down.
    released: bool,
    /// Entities already given their 1-frame Android prewarm slice under the current screen
    /// (prevents re-marking or holding `NoFrustumCulling` across frames) [#7981].
    android_visited: HashSet<Entity>,
    /// Entities currently holding `Prewarmed` on Android (cleared on the very next frame).
    android_active: usize,
}

/// The screen as prewarming sees it: whether one that warms is up (a start's or a
/// travel's, not a cover's: a save loading in a new run, the main menu; or a seamless door's
/// black after its swap), and whether it only settles before coming down (`Loading::settling`:
/// everything is in and its pipelines are ready; the door's black: its place drawn).
fn screen_up(loading: Option<Res<Loading>>, staged: Option<Res<nvf_play::seamless::Staged>>) -> (bool, bool) {
    let (screen, settling) = loading.map_or((false, false), |l| (l.starting() || l.travelling(), l.settling()));
    let black = staged.as_deref().and_then(nvf_play::seamless::Staged::arrival_black);
    (screen || black.is_some(), settling || black == Some(true))
}

/// Marks the meshes while a warming screen is up; takes the marks off once it settles,
/// so the frame it comes down on is culled already, and for good: removing them can make
/// the screen wait a frame more (it starts settling again), and marking again then would
/// draw everything unculled once more [observed 2026-11-20: without this, the marks came
/// off and went back on one frame apart at the `GSDocMitchellHouse` start of smoke's
/// pipeline-cache scenarios, two "pipeline prewarm" lines 12 ms apart].
fn prewarm(
    In((screen, settling)): In<(bool, bool)>,
    commands: Commands,
    state: ResMut<PrewarmState>,
    pending: Option<ResMut<PrewarmPending>>,
    unmarked: Query<Entity, (With<Mesh3d>, Without<NoFrustumCulling>)>,
    marked: Query<Entity, With<Prewarmed>>,
    gate: Option<Res<crate::pipeline_gate::PipelineGate>>,
) {
    prewarm_with_mode(
        (screen, settling),
        commands,
        state,
        pending,
        unmarked,
        marked,
        gate,
        cfg!(target_os = "android"),
    );
}

#[allow(clippy::too_many_arguments)]
fn prewarm_with_mode(
    (screen, settling): (bool, bool),
    mut commands: Commands,
    mut state: ResMut<PrewarmState>,
    mut pending: Option<ResMut<PrewarmPending>>,
    unmarked: Query<Entity, (With<Mesh3d>, Without<NoFrustumCulling>)>,
    marked: Query<Entity, With<Prewarmed>>,
    gate: Option<Res<crate::pipeline_gate::PipelineGate>>,
    is_android: bool,
) {
    if !screen {
        state.released = false;
        state.android_visited.clear();
        state.android_active = 0;
    }
    if screen && settling {
        state.released = true;
    }
    if is_android {
        // Clear the previous frame's 1-frame slice immediately so no mesh is ever held
        // unculled across frames (#7981).
        if state.android_active > 0 || !screen || state.released {
            for e in &marked {
                commands.entity(e).try_remove::<(NoFrustumCulling, Prewarmed)>();
            }
            state.android_active = 0;
        }
        if screen && !state.released {
            let mut added = 0usize;
            let mut has_more = false;
            for e in &unmarked {
                if state.android_visited.contains(&e) {
                    continue;
                }
                if added < ANDROID_PREWARM_SLICE {
                    commands.entity(e).try_insert((NoFrustumCulling, Prewarmed));
                    state.android_visited.insert(e);
                    state.marked += 1;
                    added += 1;
                } else {
                    has_more = true;
                    break;
                }
            }
            state.android_active = added;
            if let Some(p) = pending.as_deref_mut() {
                p.pending = added > 0 || has_more;
                p.visited = p.visited.saturating_add(added as u64);
            }
        } else {
            if let Some(p) = pending.as_deref_mut() {
                p.pending = false;
            }
            if state.marked > 0 {
                info!(
                    "pipeline prewarm: {} meshes drawn unculled in 1-frame slices ({}/frame) under the screen; {} pipelines asked by then",
                    state.marked,
                    ANDROID_PREWARM_SLICE,
                    gate.map_or(0, |g| g.asked())
                );
                state.marked = 0;
            }
        }
        return;
    }

    if let Some(p) = pending.as_deref_mut() {
        p.pending = false;
    }
    if screen && !state.released {
        for e in &unmarked {
            // A solid core (solid_cores.rs) may go before this is applied.
            commands.entity(e).try_insert((NoFrustumCulling, Prewarmed));
            state.marked += 1;
        }
    } else if state.marked > 0 {
        for e in &marked {
            commands.entity(e).try_remove::<(NoFrustumCulling, Prewarmed)>();
        }
        info!(
            "pipeline prewarm: {} meshes drawn unculled under the screen; {} pipelines asked by then",
            state.marked,
            gate.map_or(0, |g| g.asked())
        );
        state.marked = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_followers_copy_the_original_range_before_distance_culling() {
        use bevy::camera::visibility::{VisibilityRangePlugin, VisibilitySystems};
        #[derive(Resource, Default)]
        struct Seen {
            core: Option<VisibilityRange>,
            culling: Option<VisibilityRange>,
        }

        let mut app = App::new();
        app.add_plugins((VisibilityRangePlugin, PipelinePrewarmPlugin))
            .insert_resource(Loading::starting_for_test(false))
            .init_resource::<Seen>()
            .add_systems(PostUpdate, (
                (|mut seen: ResMut<Seen>, range: Single<&VisibilityRange>| seen.core = Some((*range).clone()))
                    .in_set(crate::solid_cores::CoreSystems),
                (|mut seen: ResMut<Seen>, range: Single<&VisibilityRange>| seen.culling = Some((*range).clone()))
                    .in_set(VisibilitySystems::CheckVisibility)
                    .before(check_visibility_ranges),
            ));
        let original = VisibilityRange { start_margin: 1.0..2.0, end_margin: 30.0..40.0, use_aabb: true };
        let mesh = app.world_mut().spawn((Mesh3d::default(), original.clone())).id();
        app.update();
        let seen = app.world().resource::<Seen>();
        assert!(seen.core.as_ref() == Some(&original));
        assert_eq!(seen.culling.as_ref().unwrap().end_margin.end, f32::MAX);
        assert!(app.world().get::<VisibilityRange>(mesh) == Some(&original));
    }

    #[test]
    fn distant_dithered_meshes_pass_only_during_prewarm() {
        use bevy::camera::visibility::{VisibilityRangePlugin, VisibleEntityRanges};
        for settling in [false, true] {
            let mut app = App::new();
            app.add_plugins(VisibilityRangePlugin)
                .init_resource::<SavedRanges>()
                .init_resource::<PrewarmState>()
                .insert_resource(Screen(true, false))
                .add_systems(PostUpdate, (
                    ((|s: Res<Screen>| (s.0, s.1)).pipe(prewarm), widen_ranges).chain().before(check_visibility_ranges),
                    restore_ranges.after(check_visibility_ranges),
                ));
            let camera = app.world_mut().spawn(Camera::default()).id();
            let original = VisibilityRange { start_margin: 1.0..3.0, end_margin: 20.0..25.0, use_aabb: true };
            let mesh = app.world_mut().spawn((Mesh3d::default(), Transform::from_xyz(100.0, 0.0, 0.0), original.clone())).id();
            app.world_mut().entity_mut(mesh).insert(GlobalTransform::from_xyz(100.0, 0.0, 0.0));
            let other = app.world_mut().spawn((Mesh3d::default(), original.clone())).id();
            let visible = |app: &App| app.world().resource::<VisibleEntityRanges>().entity_is_in_range_of_view(mesh, camera);
            app.update();
            assert!(visible(&app));
            assert!(app.world().get::<VisibilityRange>(mesh) == Some(&original));
            assert!(!app.world().get::<VisibilityRange>(mesh).unwrap().is_abrupt());
            app.world_mut().despawn(other);
            app.insert_resource(Screen(settling, settling));
            app.update();
            assert!(!visible(&app));
            assert!(app.world().get::<VisibilityRange>(mesh) == Some(&original));
            assert!(app.world().resource::<SavedRanges>().0.is_empty());
            assert!(!app.world().entity(mesh).contains::<Prewarmed>());
        }
    }

    #[test]
    fn marks_meshes_while_the_screen_is_up_and_clears_them_after() {
        let mut app = test_app();
        let mesh = app.world_mut().spawn(Mesh3d::default()).id();
        let own = app.world_mut().spawn((Mesh3d::default(), NoFrustumCulling)).id();
        let not_a_mesh = app.world_mut().spawn(Transform::default()).id();
        app.update();
        assert!(!app.world().entity(mesh).contains::<Prewarmed>(), "no loading screen: nothing");

        app.insert_resource(Screen(true, false));
        app.update();
        assert!(app.world().entity(mesh).contains::<NoFrustumCulling>());
        assert!(app.world().entity(mesh).contains::<Prewarmed>());
        assert!(!app.world().entity(own).contains::<Prewarmed>(), "its own NoFrustumCulling: left alone");
        assert!(!app.world().entity(not_a_mesh).contains::<NoFrustumCulling>());

        app.insert_resource(Screen(false, false));
        app.update();
        assert!(!app.world().entity(mesh).contains::<NoFrustumCulling>(), "the screen is down: culled again");
        assert!(!app.world().entity(mesh).contains::<Prewarmed>());
        assert!(app.world().entity(own).contains::<NoFrustumCulling>(), "another's NoFrustumCulling stays");
    }

    #[derive(Resource)]
    struct Screen(bool, bool);

    fn test_app() -> App {
        let mut app = App::new();
        app.init_resource::<PrewarmState>()
            .insert_resource(Screen(false, false))
            .add_systems(Update, (|s: Res<Screen>| (s.0, s.1)).pipe(prewarm));
        app
    }

    #[test]
    fn the_marks_come_off_once_the_screen_settles_and_stay_off_until_the_next() {
        let mut app = test_app();
        let mesh = app.world_mut().spawn(Mesh3d::default()).id();
        app.insert_resource(Screen(true, false));
        app.update();
        assert!(app.world().entity(mesh).contains::<Prewarmed>());

        app.insert_resource(Screen(true, true));
        app.update();
        assert!(!app.world().entity(mesh).contains::<NoFrustumCulling>(), "settling: culled before the screen drops");

        app.insert_resource(Screen(true, false));
        app.update();
        assert!(
            !app.world().entity(mesh).contains::<Prewarmed>(),
            "waiting again after it settled once: not marked again"
        );

        app.insert_resource(Screen(false, false));
        app.update();
        app.insert_resource(Screen(true, false));
        app.update();
        assert!(app.world().entity(mesh).contains::<Prewarmed>(), "the next screen warms again");
    }

    /// #5771: a seamless door's black after its swap warms the place entered like a travel's
    /// screen, and settles once that place is drawn; before the swap, or with no crossing,
    /// nothing warms.
    #[test]
    fn a_seamless_doors_black_after_its_swap_warms_like_a_screen() {
        use fnv_world::doorway::DoorFrame;
        use nvf_play::seamless::{DoorLink, Staged};
        #[derive(Resource, Default)]
        struct Seen((bool, bool));
        let mut app = App::new();
        app.init_resource::<Staged>().init_resource::<Seen>().add_systems(Update, screen_up.pipe(|In(s): In<(bool, bool)>, mut seen: ResMut<Seen>| seen.0 = s));
        let frame = DoorFrame { origin: [0.0; 3], n: [0.0, 1.0], half_width: 50.0, height: 150.0 };
        let dest = nvf_play::Location { world: 0xDA726, interior: Some(0x106185) };
        let link = DoorLink { door: 0x10636F, partner: 0x10618E, kind: fnv_sim::refs::LinkKind::ExteriorInterior, near: frame, far: frame, dest, cell: 0x106185, arrival: ([0.0; 3], 0.0) };
        let look = |app: &mut App| {
            app.update();
            app.world().resource::<Seen>().0
        };
        assert_eq!(look(&mut app), (false, false), "no crossing");
        app.world_mut().resource_mut::<Staged>().cross(link, 0.0);
        assert_eq!(look(&mut app), (false, false), "held, before its swap");
        app.world_mut().resource_mut::<Staged>().crossing.as_mut().expect("crossing").swapped = Some(0.2);
        assert_eq!(look(&mut app), (true, false), "black after the swap: warming");
        app.world_mut().resource_mut::<Staged>().crossing.as_mut().expect("crossing").drawn = Some(1.4);
        assert_eq!(look(&mut app), (true, true), "its place drawn: settling");
    }

    #[test]
    fn android_prewarm_slices_one_frame_without_holding_no_frustum_culling() {
        let mut app = App::new();
        app.init_resource::<PrewarmState>()
            .init_resource::<PrewarmPending>()
            .insert_resource(Screen(true, false))
            .add_systems(
                Update,
                |s: Res<Screen>,
                 commands: Commands,
                 state: ResMut<PrewarmState>,
                 pending: Option<ResMut<PrewarmPending>>,
                 unmarked: Query<Entity, (With<Mesh3d>, Without<NoFrustumCulling>)>,
                 marked: Query<Entity, With<Prewarmed>>,
                 gate: Option<Res<crate::pipeline_gate::PipelineGate>>| {
                    prewarm_with_mode((s.0, s.1), commands, state, pending, unmarked, marked, gate, true);
                },
            );

        let total = ANDROID_PREWARM_SLICE * 2 + 10;
        let entities: Vec<Entity> = (0..total).map(|_| app.world_mut().spawn(Mesh3d::default()).id()).collect();

        // Frame 1: at most ANDROID_PREWARM_SLICE marked; pending is true.
        app.update();
        let active1: Vec<Entity> = entities.iter().copied().filter(|&e| app.world().entity(e).contains::<Prewarmed>()).collect();
        assert_eq!(active1.len(), ANDROID_PREWARM_SLICE);
        assert!(app.world().resource::<PrewarmPending>().pending);
        assert_eq!(app.world().resource::<PrewarmPending>().visited, ANDROID_PREWARM_SLICE as u64);

        // Frame 2: previous slice cleared (zero post-upload hold!), next slice marked.
        app.update();
        assert!(active1.iter().all(|&e| !app.world().entity(e).contains::<NoFrustumCulling>()), "previous slice must be culled immediately");
        let active2: Vec<Entity> = entities.iter().copied().filter(|&e| app.world().entity(e).contains::<Prewarmed>()).collect();
        assert_eq!(active2.len(), ANDROID_PREWARM_SLICE);
        assert!(app.world().resource::<PrewarmPending>().pending);
        assert_eq!(app.world().resource::<PrewarmPending>().visited, (ANDROID_PREWARM_SLICE * 2) as u64);

        // Frame 3: final 10 marked.
        app.update();
        let active3: Vec<Entity> = entities.iter().copied().filter(|&e| app.world().entity(e).contains::<Prewarmed>()).collect();
        assert_eq!(active3.len(), 10);
        assert!(app.world().resource::<PrewarmPending>().pending);
        assert_eq!(app.world().resource::<PrewarmPending>().visited, total as u64);

        // Frame 4: final slice cleared and PrewarmPending self-clears without needing settling=true!
        app.update();
        assert!(entities.iter().all(|&e| !app.world().entity(e).contains::<NoFrustumCulling>()));
        assert!(!app.world().resource::<PrewarmPending>().pending, "Android prewarm must self-finish without deadlocking settling");
        assert_eq!(app.world().resource::<PrewarmPending>().visited, total as u64);
    }
}
