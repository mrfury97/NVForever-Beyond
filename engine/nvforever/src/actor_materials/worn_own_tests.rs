//! #6515: a worn model's controllers of their own (texture transform, alpha) play on
//! its drawn shapes as the game clock runs (`pose_own`).

use std::sync::Arc;
use std::time::Duration;

use bevy::math::Affine2;
use bevy::prelude::*;
use fnv_nif::anim::{Channel, Key, KeyKind, Keys, ValueTrack};
use nvf_assets::actor::{OwnMaterialTracks, ShapeName};
use nvf_assets::anim_play::{MaterialTarget, MaterialTrack, OwnCycle};
use nvf_assets::material_anim::{Look, StoredLook};
use nvf_assets::NifMaterial;

use super::{pose_own, ActorMaterials};

fn looping(target: MaterialTarget, stop: f32, from: f32, to: f32) -> MaterialTrack {
    let keys = Keys {
        kind: KeyKind::Linear,
        keys: [(0.0, from), (stop, to)]
            .into_iter()
            .map(|(time, v)| Key { time, value: [v], forward: [0.0], backward: [0.0], tbc: [0.0; 3] })
            .collect(),
    };
    MaterialTrack {
        shape: "OrbittingHelmet:0".into(),
        target,
        values: Arc::new(ValueTrack::Float(Channel::Keys(keys))),
        cycle: Some(OwnCycle { start: 0.0, stop, frequency: 1.0, phase: 0.0, cycle_type: 0 }),
        priority: 0,
    }
}

#[test]
fn worn_shape_scrolls_its_texture_and_fades_its_alpha_over_time() {
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>().init_resource::<Time>().add_systems(Update, pose_own);
    let shared = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(NifMaterial::default());
    // A skinned worn shape under its actor, as `nvf_assets::actor::spawn_parts` draws it.
    let actor = app.world_mut().spawn_empty().id();
    let tracks = vec![looping(MaterialTarget::UvOffset(0), 2.0, 0.0, 1.0), looping(MaterialTarget::Alpha, 1.0, 1.0, 0.0)];
    let shape = app
        .world_mut()
        .spawn((
            MeshMaterial3d(shared.clone()),
            ShapeName("orbittinghelmet:0".into()),
            StoredLook(Look::stored([0.0; 3], 1.0, 1.0)),
            OwnMaterialTracks { tracks: Arc::new(tracks), clock: 0.0 },
            ChildOf(actor),
        ))
        .id();

    let step = |app: &mut App, secs: f32| {
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(secs));
        app.update();
        let handle = app.world().get::<MeshMaterial3d<NifMaterial>>(shape).unwrap().0.clone();
        assert_ne!(handle, shared, "the driven shape wears a copy of its own");
        let m = app.world().resource::<Assets<NifMaterial>>().get(&handle).unwrap();
        (m.base.uv_transform, m.base.base_color.alpha())
    };

    let (uv, alpha) = step(&mut app, 0.5);
    assert!(uv.abs_diff_eq(Affine2::from_translation(Vec2::new(-0.25, 0.0)), 1e-5), "{uv:?} (a U offset moves the lookup against it, #9072)");
    assert!((alpha - 0.5).abs() < 1e-5, "{alpha}");
    assert!(app.world().get::<ActorMaterials>(shape).is_some());

    // One second on: U goes on over its 2 s cycle, alpha has looped its 1 s one.
    let (uv, alpha) = step(&mut app, 1.0);
    assert!(uv.abs_diff_eq(Affine2::from_translation(Vec2::new(-0.75, 0.0)), 1e-5), "{uv:?}");
    assert!((alpha - 0.5).abs() < 1e-5, "{alpha}");
    let (_, alpha) = step(&mut app, 0.25);
    assert!((alpha - 0.25).abs() < 1e-5, "{alpha}");

    // The model's own material is left as it was: other actors wearing it are not driven.
    let stored = app.world().resource::<Assets<NifMaterial>>().get(&shared).unwrap();
    assert!(stored.base.uv_transform.abs_diff_eq(Affine2::IDENTITY, 1e-6));
    assert!((stored.base.base_color.alpha() - 1.0).abs() < 1e-6);
}
