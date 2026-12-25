//! Source VM queries against authored published scene trees; no installed data.
use crate::model_queries::*;
use fnv_game::game::GameSnapshot;
use fnv_game::nif_blocks::ModelView;
use fnv_script::vm::XVal;
use fnv_sim::{FormId, World};

#[test]
fn published_reference_names_are_exact_and_instance_local() {
    with_game(|g| {
        g.scene.set_tree(FIRST, tree("OwnedAttachment"));
        g.scene.set_tree(SECOND, tree("OtherAttachment"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, tree("FirstOnly"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, tree("ThirdOnly"));
        g.scene.use_separate_player_models();
        assert_eq!(has(g, "OwnedRefA", "OwnedAttachment"), XVal::Num(1.0));
        assert_eq!(has(g, "OwnedRefB", "OwnedAttachment"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedRefA", "ownedattachment"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedRefA", "Missing"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedRefA", ""), XVal::Num(0.0));
        assert_eq!(has(g, "PlayerREF", "FirstOnly"), XVal::Num(1.0), "in 1st person (default), ModelHasBlock queries FirstPerson");
        assert_eq!(has(g, "PlayerREF", "ThirdOnly"), XVal::Num(0.0));
        g.set_first_person(false);
        assert_eq!(has(g, "PlayerREF", "ThirdOnly"), XVal::Num(1.0), "in 3rd person, ModelHasBlock queries ThirdPerson");
        assert_eq!(has(g, "PlayerREF", "FirstOnly"), XVal::Num(0.0));
        g.scene.set_tree(FIRST, tree(""));
        assert_eq!(has(g, "OwnedRefA", ""), XVal::Num(0.0), "retain the file helper's empty-name result even with an unnamed scene node");
        assert!(g.scene.take_edits().is_empty(), "queries do not queue scene edits");
    });
}

#[test]
fn source_vm_sees_insert_rename_and_remove_without_a_new_publication() {
    with_game(|g| {
        g.scene.set_tree(FIRST, tree("OwnedRoot"));
        assert_eq!(query(g, "InsertNode OwnedRefA 3 \"OwnedRoot|Added\"\nSetFunctionValue (ModelHasBlock OwnedRefA \"Added\")"), XVal::Num(1.0));
        assert_eq!(query(g, "OwnedRefA.RenameNifBlock \"Added\" \"Renamed\"\nSetFunctionValue (ModelHasBlock OwnedRefA \"Renamed\")"), XVal::Num(1.0));
        assert_eq!(has(g, "OwnedRefA", "Added"), XVal::Num(0.0));
        assert_eq!(query(g, "OwnedRefA.RemoveNifBlock \"Renamed\"\nSetFunctionValue (ModelHasBlock OwnedRefA \"Renamed\")"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedRefA", "OwnedRoot"), XVal::Num(1.0));
        assert_eq!(g.scene.take_edits().len(), 3, "only the three explicit mutations queue edits");
    });
}

#[test]
fn empty_and_invalid_objects_do_not_become_the_running_self() {
    with_game(|g| {
        g.scene.set_tree(FormId::PLAYER_REF, tree("SelfOnly"));
        g.scene.set_tree(FormId(0), tree("SelfOnly"));
        g.scene.set_tree(FormId(0xDEAD), tree("SelfOnly"));
        assert_eq!(has(g, "PlayerREF", "SelfOnly"), XVal::Num(1.0));
        assert_eq!(has(g, "empty", "SelfOnly"), XVal::Num(0.0));
        assert_eq!(has(g, "0", "SelfOnly"), XVal::Num(0.0));
        assert_eq!(has(g, "57005", "SelfOnly"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedModel", "SelfOnly"), XVal::Num(0.0));
        assert!(g.scene.take_edits().is_empty());
    });
}

#[test]
fn host_forget_and_save_restore_drop_session_model_publications() {
    with_game(|g| {
        g.scene.set_tree(FIRST, tree("SessionOnly"));
        assert_eq!(has(g, "OwnedRefA", "SessionOnly"), XVal::Num(1.0));
        g.scene.forget(FIRST);
        assert_eq!(has(g, "OwnedRefA", "SessionOnly"), XVal::Num(0.0), "unpublished model after unload");
        g.scene.set_tree(FIRST, tree("Rebuilt"));
        assert_eq!(has(g, "OwnedRefA", "Rebuilt"), XVal::Num(1.0));
        g.world.set_deleted(FIRST, true).unwrap();
        g.scene.forget(FIRST);
        assert_eq!(has(g, "OwnedRefA", "Rebuilt"), XVal::Num(0.0), "host removes a deleted reference's model");
        g.scene.set_tree(SECOND, tree("SavedSession"));
        assert_eq!(has(g, "OwnedRefB", "SavedSession"), XVal::Num(1.0));
        let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
        let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let world = World::restore(g.world.forms, g.world.placed, &snapshot.sim).unwrap();
        let mut back = fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap();
        assert_eq!(has(&mut back, "OwnedRefB", "SavedSession"), XVal::Num(0.0));
        assert_eq!(has(g, "OwnedRefB", "SavedSession"), XVal::Num(1.0), "saving does not mutate the running mirror");
        back.scene.set_tree(SECOND, tree("AfterLoad"));
        assert_eq!(has(&mut back, "OwnedRefB", "AfterLoad"), XVal::Num(1.0));
    });
}

#[test]
fn base_weapon_insert_node_replays_into_equipped_player_weapon_and_formats_block_name() {
    with_game(|g| {
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, tree("##SightingNode"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, tree("##SightingNode"));
        g.scene.use_separate_player_models();

        // Base weapon form InsertNode before equipping replays into PlayerREF once equipped.
        g.world.add_item(FormId::PLAYER_REF, RIFLE, 1).unwrap();

        assert_eq!(query(g, "InsertNode OwnedRifle 3 \"##SightingNode|^##SightHelper\"\nSetFunctionValue (ModelHasBlock OwnedRifle \"##SightHelper\")"), XVal::Num(1.0));
        assert_eq!(has(g, "PlayerREF", "##SightHelper"), XVal::Num(0.0), "not equipped yet");

        g.world.equip(FormId::PLAYER_REF, RIFLE).unwrap();
        g.tick();
        assert_eq!(has(g, "PlayerREF", "##SightHelper"), XVal::Num(1.0), "replayed into equipped player weapon tree");
        assert!(
            g.scene.take_edits().iter().any(|e| matches!(e, fnv_game::nif_blocks::SceneEdit::ForModel { view: ModelView::FirstPerson, edit } if matches!(edit.as_ref(), fnv_game::nif_blocks::SceneEdit::Insert { r, target, name, as_parent: true } if *r == FormId::PLAYER_REF && target == "##SightingNode" && name == "##SightHelper"))),
            "queued as-parent Insert edit on PlayerREF FirstPerson"
        );

        // ModelHasBlock takes a formatted block name (`object, blockName, format_args...`),
        // not a `pcModel` selector: in 3rd person, `2` formats `"Node%g"` -> `"Node2"` on
        // the active 3rd-person model and does not switch to 1st person.
        g.set_first_person(false);
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, tree("Node2"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, tree("FirstOnly"));
        assert_eq!(query(g, "SetFunctionValue (ModelHasBlock PlayerREF \"Node%g\" 2)"), XVal::Num(1.0), "formats Node%g with 2 -> Node2");
        assert_eq!(query(g, "SetFunctionValue (ModelHasBlock PlayerREF \"FirstOnly\" 2)"), XVal::Num(0.0), "extra arg 2 is not treated as pcModel=1P");
    });
}

#[test]
fn base_weapon_attach_model_without_pipe_replays_into_equipped_player_weapon_and_detaches_on_unequip() {
    with_game(|g| {
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, tree("Weapon"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, tree("Weapon"));
        g.scene.use_separate_player_models();

        g.scene.set_model_nodes(
            "opt/lens.nif",
            vec![
                fnv_game::nif_blocks::SceneNode {
                    name: "LensRoot".into(),
                    parent: None,
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
                fnv_game::nif_blocks::SceneNode {
                    name: "NewIS".into(),
                    parent: Some(0),
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
            ],
        );

        g.world.add_item(FormId::PLAYER_REF, RIFLE, 1).unwrap();
        // Bare model path (no `|`) attaches to the weapon's root node ("Weapon" on PlayerREF).
        query(g, "AttachModel OwnedRifle 1 \"opt\\lens.nif\"");
        let pre = g.scene.take_attachment_changes();
        assert!(
            !pre.iter().any(|c| c.reference == FormId::PLAYER_REF),
            "not equipped yet, must not replay onto PlayerREF: {pre:?}"
        );
        assert_eq!(has(g, "PlayerREF", "LensRoot"), XVal::Num(0.0), "not equipped yet");

        g.world.equip(FormId::PLAYER_REF, RIFLE).unwrap();
        g.tick();
        assert_eq!(has(g, "PlayerREF", "LensRoot"), XVal::Num(1.0));
        assert_eq!(has(g, "PlayerREF", "NewIS"), XVal::Num(1.0));
        let attach = g.scene.take_attachment_changes();
        for view in [ModelView::FirstPerson, ModelView::ThirdPerson] {
            assert!(
                attach.iter().any(|c| c.reference == FormId::PLAYER_REF
                    && c.view == view
                    && c.target == "Weapon"
                    && c.model == "opt\\lens.nif"
                    && c.mode == 3),
                "expected {view:?} Weapon attachment on equip, got {attach:?}"
            );
        }

        // Unequipping detaches the replayed base-weapon model cleanly (mode = 2).
        g.world.unequip(FormId::PLAYER_REF, RIFLE).unwrap();
        g.tick();
        let detach = g.scene.take_attachment_changes();
        for view in [ModelView::FirstPerson, ModelView::ThirdPerson] {
            assert!(
                detach.iter().any(|c| c.reference == FormId::PLAYER_REF
                    && c.view == view
                    && c.target == "Weapon"
                    && c.model == "opt\\lens.nif"
                    && c.mode == 2),
                "expected {view:?} Weapon detach on unequip, got {detach:?}"
            );
        }
    });
}

#[test]
fn swapping_between_weapons_sharing_attach_model_emits_detach_then_reattach() {
    with_game(|g| {
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, tree("Weapon"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, tree("Weapon"));
        g.scene.use_separate_player_models();
        g.scene.set_model_nodes(
            "opt/lens.nif",
            vec![
                fnv_game::nif_blocks::SceneNode {
                    name: "LensRoot".into(),
                    parent: None,
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
                fnv_game::nif_blocks::SceneNode {
                    name: "NewIS".into(),
                    parent: Some(0),
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
            ],
        );

        g.world.add_item(FormId::PLAYER_REF, RIFLE, 1).unwrap();
        g.world.add_item(FormId::PLAYER_REF, RIFLE2, 1).unwrap();
        query(g, "AttachModel OwnedRifle 1 \"opt\\lens.nif\"");
        query(g, "AttachModel OwnedRifle2 1 \"opt\\lens.nif\"");
        let _ = g.scene.take_attachment_changes();

        g.world.equip(FormId::PLAYER_REF, RIFLE).unwrap();
        g.tick();
        let _ = g.scene.take_attachment_changes();
        // Mutate the attached node name on RIFLE in both rigs (as scripted optics do on ADS).
        query(g, "PlayerREF.RenameNifBlock \"NewIS\" \"##SightingNode\" 1");
        query(g, "PlayerREF.RenameNifBlock \"NewIS\" \"##SightingNode\" 2");
        assert_eq!(has(g, "PlayerREF", "NewIS"), XVal::Num(0.0));
        assert_eq!(query(g, "SetFunctionValue (PlayerREF.GetNifBlockScale \"NewIS\" 2)"), XVal::Num(0.0));

        // Swapping directly to RIFLE2 (which shares the same AttachModel NIF) must detach
        // the previous weapon's instance (mode 2) and attach a fresh one (mode 3).
        g.world.equip(FormId::PLAYER_REF, RIFLE2).unwrap();
        g.tick();
        let changes = g.scene.take_attachment_changes();
        for view in [ModelView::FirstPerson, ModelView::ThirdPerson] {
            let modes: Vec<u8> = changes
                .iter()
                .filter(|c| {
                    c.reference == FormId::PLAYER_REF
                        && c.view == view
                        && c.target == "Weapon"
                        && c.model == "opt\\lens.nif"
                })
                .map(|c| c.mode)
                .collect();
            assert_eq!(modes, vec![2, 3], "expected detach (2) then re-attach (3) for {view:?} on weapon swap");
        }
        assert_eq!(
            has(g, "PlayerREF", "NewIS"),
            XVal::Num(1.0),
            "fresh attached model must restore NewIS after swapping weapons"
        );
        assert_eq!(
            query(g, "SetFunctionValue (PlayerREF.GetNifBlockScale \"NewIS\" 2)"),
            XVal::Num(1.0),
            "fresh attached model must restore NewIS in FirstPerson after swapping weapons"
        );

        // Steady frame on RIFLE2 emits no duplicate attachment changes.
        g.tick();
        assert!(g.scene.take_attachment_changes().is_empty());

        // Direct AttachModel detach (mode 2 / 0) removes attached nodes immediately in the same frame.
        query(g, "PlayerREF.AttachModel PlayerREF 2 \"Weapon|opt\\lens.nif\"");
        assert_eq!(has(g, "PlayerREF", "LensRoot"), XVal::Num(0.0));
        assert_eq!(query(g, "SetFunctionValue (PlayerREF.GetNifBlockScale \"LensRoot\" 2)"), XVal::Num(0.0));
    });
}

#[test]
fn non_weapon_reference_with_bare_attach_model_path_returns_zero_and_queues_no_attach() {
    with_game(|g| {
        g.scene.set_tree(FIRST, tree("OwnedRoot"));
        let ret = query(g, "SetFunctionValue (AttachModel OwnedRefA 1 \"opt\\lens.nif\")");
        assert_eq!(ret, XVal::Num(0.0), "non-weapon reference with bare path must return 0");
        assert!(g.scene.take_edits().is_empty(), "must queue no SceneEdit::Attach");
        assert!(g.scene.take_attachment_changes().is_empty(), "must queue no attachment_change");
    });
}

#[test]
fn model_has_block_follows_active_player_camera_view_after_first_person_rename() {
    with_game(|g| {
        let mk_nodes = |extra: &str| {
            vec![
                fnv_game::nif_blocks::SceneNode {
                    name: "Weapon".into(),
                    parent: None,
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
                fnv_game::nif_blocks::SceneNode {
                    name: "##SightingNode".into(),
                    parent: Some(0),
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
                fnv_game::nif_blocks::SceneNode {
                    name: "NewIS".into(),
                    parent: Some(0),
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
                fnv_game::nif_blocks::SceneNode {
                    name: extra.into(),
                    parent: Some(0),
                    translation: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                    flags: 0,
                    material: None,
                    info: None,
                },
            ]
        };
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::FirstPerson, mk_nodes("FirstOnly"));
        g.scene.set_tree_for(FormId::PLAYER_REF, ModelView::ThirdPerson, mk_nodes("ThirdOnly"));
        g.scene.use_separate_player_models();

        // In third person (default), ModelHasBlock queries ThirdPerson.
        g.set_first_person(false);
        assert_eq!(has(g, "PlayerREF", "ThirdOnly"), XVal::Num(1.0));
        assert_eq!(has(g, "PlayerREF", "FirstOnly"), XVal::Num(0.0));

        // In first person, ModelHasBlock queries FirstPerson.
        g.set_first_person(true);
        assert_eq!(has(g, "PlayerREF", "FirstOnly"), XVal::Num(1.0));
        assert_eq!(has(g, "PlayerREF", "ThirdOnly"), XVal::Num(0.0));
        assert_eq!(has(g, "PlayerREF", "NewIS"), XVal::Num(1.0));

        // First-person-only sighting swap (`pcModel = 2`, as scripted optics perform on ADS #1).
        query(g, "PlayerREF.RenameNifBlock \"##SightingNode\" \"OldIS\" 2");
        query(g, "PlayerREF.RenameNifBlock \"NewIS\" \"##SightingNode\" 2");

        // In first person, NewIS is now gone while ##SightingNode and OldIS exist,
        // preventing a second ADS from re-running the swap and destroying ##SightingNode.
        assert_eq!(has(g, "PlayerREF", "NewIS"), XVal::Num(0.0), "1P NewIS was renamed to ##SightingNode");
        assert_eq!(has(g, "PlayerREF", "##SightingNode"), XVal::Num(1.0));
        assert_eq!(has(g, "PlayerREF", "OldIS"), XVal::Num(1.0));

        // Third person remains untouched when switching back to 3P.
        g.set_first_person(false);
        assert_eq!(has(g, "PlayerREF", "NewIS"), XVal::Num(1.0), "3P still has its untouched NewIS");
        assert_eq!(has(g, "PlayerREF", "OldIS"), XVal::Num(0.0));
    });
}

#[test]
fn base_weapon_attach_model_replay_uses_legacy_target_across_rig_rebuild() {
    with_game(|g| {
        let mut nodes = tree("Weapon");
        nodes[0].info = Some(Box::new(fnv_game::nif_blocks::NodeInfo {
            identity: Some(fnv_game::nif_blocks::SceneIdentity { model: 0xDEAD, node: 0x1111 }),
            ..Default::default()
        }));
        g.scene.set_identified_model_for(FormId::PLAYER_REF, ModelView::FirstPerson, 0xDEAD, nodes.clone());
        g.scene.set_identified_model_for(FormId::PLAYER_REF, ModelView::ThirdPerson, 0xBEEF, nodes);
        g.scene.use_separate_player_models();

        g.world.add_item(FormId::PLAYER_REF, RIFLE, 1).unwrap();
        query(g, "AttachModel OwnedRifle 1 \"opt\\lens.nif\"");
        let _ = g.scene.take_attachment_changes();

        g.world.equip(FormId::PLAYER_REF, RIFLE).unwrap();
        g.tick();
        let changes = g.scene.take_attachment_changes();
        for view in [ModelView::FirstPerson, ModelView::ThirdPerson] {
            let change = changes
                .iter()
                .find(|c| {
                    c.reference == FormId::PLAYER_REF
                        && c.view == view
                        && c.target == "Weapon"
                        && c.model == "opt\\lens.nif"
                        && c.mode == 3
                })
                .unwrap_or_else(|| panic!("expected mode-3 replay for {view:?}, got {changes:?}"));
            assert_eq!(
                change.captured,
                fnv_game::nif_blocks::SceneTarget::Legacy,
                "base-WEAP replay must not pin to pre-rebuild rig identity {view:?}"
            );
        }
    });
}
