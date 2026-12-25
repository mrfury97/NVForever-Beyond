use super::*;
use bevy::asset::{AssetApp, AssetPlugin};
use bevy::camera::visibility::VisibilityPlugin;
use fnv_actor::resolve::{slot, Part};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;

fn fixture() -> (App, [[Entity; 5]; 2], [Entity; 2]) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::transform::TransformPlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .add_plugins(VisibilityPlugin)
    .insert_resource(ScriptState::over_plugins(&[]))
    .add_systems(
        PostUpdate,
        sync_hidden_biped_slots.before(VisibilitySystems::VisibilityPropagate),
    );

    let mut actors = fnv_actor::ActorForms::default();
    for (form, slots) in [
        (1, slot::UPPER_BODY | slot::BACKPACK),
        (2, slot::LEFT_HAND),
        (3, slot::PIPBOY),
    ] {
        actors.armors.insert(
            FormId(form),
            fnv_actor::records::Armor {
                edid: None,
                slots,
                worn: [None, None],
                dt: 0.0,
                dr_raw: 0,
                power_armor: false,
                ragdoll_template: None,
                addons: Vec::new(),
            },
        );
    }
    let world = app.world_mut();
    let roots = std::array::from_fn(|_| {
        world
            .spawn((Transform::IDENTITY, Visibility::Inherited))
            .id()
    });
    let shapes = roots.map(|root| {
        [
            ("armor", 1, "UpperBody"),
            ("armor", 1, "pipboyonTNW1"),
            ("armor", 2, "LeftGlove"),
            ("body:right_hand", 4, "RightHand"),
            ("armor", 3, "pipboyscreen:0"),
        ]
        .map(|(role, form, shape)| {
            let part = Part {
                role: role.into(),
                form: FormId(form),
                model: String::new(),
                texture: None,
            };
            world
                .spawn((
                    BipedShape::new(biped_part_slots(&actors, &part)),
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    ChildOf(root),
                    Name::new(shape),
                ))
                .id()
        })
    });
    app.update();
    (app, shapes, roots)
}

pub(super) fn toggle(app: &mut App, slots: &[u32], shown: bool) {
    set_slots(&mut app.world_mut().resource_mut::<ScriptState>(), slots, shown);
    app.update();
}

pub(super) fn set_slots(script: &mut ScriptState, slots: &[u32], shown: bool) {
    let game = &mut script.rt.as_mut().unwrap().game;
    let shown = u8::from(shown);
    for slot in slots {
        assert_eq!(
            game.run_query(
                &format!("Begin Function {{}}\nSetFunctionValue (ToggleBipedSlotVisibility {slot} {shown})\nEnd"),
                RunCtx::default(),
            ),
            Ok(XVal::Num(f64::from(shown))),
        );
    }
}

fn visible(app: &App, shapes: [Entity; 5]) -> [bool; 5] {
    shapes.map(|e| app.world().get::<InheritedVisibility>(e).unwrap().get())
}

#[test]
fn hides_armor_sleeve_and_hands_in_both_rigs_with_the_screen_still_visible() {
    let (mut app, shapes, _) = fixture();
    toggle(&mut app, &[2, 3, 4], false);
    for rig in shapes {
        assert_eq!(visible(&app, rig), [false, false, false, false, true]);
    }
}

fn mirror_fixture() -> (App, crate::outfits::tests::TestFiles, [Entity; 2]) {
    let (mut app, files) = crate::outfits::tests::asset_fixture();
    let world = app.world_mut();
    let [third, first] = ["ThirdRoot", "FirstRoot"].map(|name| {
        let root = world
            .spawn((Transform::IDENTITY, Visibility::Inherited))
            .id();
        let mesh = world
            .spawn((
                Transform::IDENTITY,
                Visibility::Inherited,
                ChildOf(root),
                Name::new("Sleeve"),
                BipedShape::new(slot::UPPER_BODY),
            ))
            .id();
        let rig = crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: FormId::PLAYER_BASE.0,
            body: FormId::PLAYER_BASE.0,
            skeleton: String::new(),
            skel: Arc::new(PreparedSkeleton {
                names: vec![Some(name.into())],
                ..default()
            }),
            nodes: vec![root],
            base_scale: 1.0,
        };
        ((root, rig), mesh)
    });
    app.insert_resource(PlayerBody::synthetic_script_models(third.0, Some(first.0)))
        .insert_resource(ScriptState::over_plugins(&[]))
        .add_systems(
            PostUpdate,
            sync_hidden_biped_slots.after(crate::nif_mirror::MirrorSystems),
        );
    crate::nif_mirror::install_test_mirror(&mut app);
    // Register the player as watched before the first publication.
    nif_call(
        &mut app,
        "getchildblocks",
        &[XVal::Str(String::new()), XVal::Num(2.0)],
    );
    app.update();
    (app, files, [third.1, first.1])
}

fn nif_call(app: &mut App, name: &str, args: &[XVal]) -> XVal {
    let mut script = app.world_mut().resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    fnv_extender::nvse::call(
        game,
        &RunCtx::default(),
        name,
        Some(FormId::PLAYER_REF),
        args,
    )
    .unwrap()
    .unwrap()
}

fn names(app: &mut App, command: &str, block: &str, view: f64) -> Vec<XVal> {
    let XVal::Array(id) = nif_call(app, command, &[XVal::Str(block.into()), XVal::Num(view)])
    else {
        panic!("expected a NIF mirror array");
    };
    let game = &app
        .world()
        .resource::<ScriptState>()
        .rt
        .as_ref()
        .unwrap()
        .game;
    game.ext
        .array(id)
        .unwrap()
        .entries
        .iter()
        .map(|(_, v)| v.clone())
        .collect()
}

fn assert_sleeve_tree(app: &mut App) {
    for (view, root) in [(1.0, "ThirdRoot"), (2.0, "FirstRoot")] {
        assert_eq!(
            names(app, "getchildblocks", root, view),
            [XVal::Str("Sleeve".into())]
        );
        assert_eq!(
            names(app, "getnifblockparentnodes", "Sleeve", view),
            [XVal::Str(root.into())]
        );
    }
}

#[test]
fn the_published_hierarchy_survives_hide_and_restore_in_both_rigs() {
    let (mut app, _files, sleeves) = mirror_fixture();
    assert_sleeve_tree(&mut app);
    let parents = sleeves.map(|e| app.world().get::<ChildOf>(e).unwrap().parent());
    for (shown, visibility) in [(false, Visibility::Hidden), (true, Visibility::Inherited)] {
        toggle(&mut app, &[2], shown);
        app.update(); // Observe the next mirror publication too.
        assert_sleeve_tree(&mut app);
        for (sleeve, parent) in sleeves.into_iter().zip(parents) {
            assert_eq!(app.world().get::<ChildOf>(sleeve).unwrap().parent(), parent);
            assert_eq!(*app.world().get::<Visibility>(sleeve).unwrap(), visibility);
        }
    }
}

#[test]
fn insert_node_and_script_visibility_edits_while_hidden_survive_restoration() {
    let (mut app, _files, sleeves) = mirror_fixture();
    toggle(&mut app, &[2], false);
    assert_eq!(
        nif_call(
            &mut app,
            "insertnode",
            &[
                XVal::Ref(FormId::PLAYER_REF.0),
                XVal::Num(1.0),
                XVal::Str("Sleeve|^Inserted".into()),
            ]
        ),
        XVal::Num(1.0)
    );
    nif_call(
        &mut app,
        "setnifblockflag",
        &[
            XVal::Str("Sleeve".into()),
            XVal::Num(0.0),
            XVal::Num(1.0),
            XVal::Num(2.0),
        ],
    );
    app.update();
    app.update();
    let parents = sleeves.map(|e| app.world().get::<ChildOf>(e).unwrap().parent());
    for parent in parents {
        assert_eq!(
            app.world().get::<Name>(parent).unwrap().as_str(),
            "Inserted"
        );
    }
    toggle(&mut app, &[2], true);
    app.update();
    for ((sleeve, parent), (view, root)) in sleeves
        .into_iter()
        .zip(parents)
        .zip([(1.0, "ThirdRoot"), (2.0, "FirstRoot")])
    {
        assert_eq!(app.world().get::<ChildOf>(sleeve).unwrap().parent(), parent);
        assert_eq!(
            names(&mut app, "getnifblockparentnodes", "Sleeve", view),
            [XVal::Str("Inserted".into()), XVal::Str(root.into()),]
        );
    }
    assert_eq!(
        *app.world().get::<Visibility>(sleeves[0]).unwrap(),
        Visibility::Inherited
    );
    assert_eq!(
        *app.world().get::<Visibility>(sleeves[1]).unwrap(),
        Visibility::Hidden
    );
    assert!(app
        .world()
        .get::<nvf_assets::NifHidden>(sleeves[1])
        .is_some());
}

#[test]
fn hides_the_device_without_hiding_the_armor() {
    let (mut app, shapes, _) = fixture();
    toggle(&mut app, &[6], false);
    for rig in shapes {
        assert_eq!(visible(&app, rig), [true, true, true, true, false]);
    }
}

#[test]
fn empty_mask_keeps_appearance_and_rig_roots() {
    let (mut app, shapes, roots) = fixture();
    app.update();
    for (rig, root) in shapes.into_iter().zip(roots) {
        assert_eq!(visible(&app, rig), [true; 5]);
        assert!(rig
            .into_iter()
            .all(|e| app.world().get::<ChildOf>(e).unwrap().parent() == root));
    }

    let (mut app, _files) = super::tests::player_refresh_fixture();
    let player = app.world().resource::<PlayerBody>();
    let roots = player.roots();
    let body = player.body.as_ref().unwrap();
    assert!(body.third.drawn.iter().any(|shape| {
        app.world()
            .get::<BipedShape>(shape.entity)
            .is_some_and(|slots| slots.slots == slot::UPPER_BODY)
    }));
    app.add_systems(
        PostUpdate,
        sync_hidden_biped_slots.before(VisibilitySystems::VisibilityPropagate),
    );
    app.update();
    assert_eq!(app.world().resource::<PlayerBody>().roots(), roots);
}
