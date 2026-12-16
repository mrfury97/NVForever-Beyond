use super::*;

fn placement(id: FormId, flags: u32, parent: Option<(FormId, bool)>) -> PlacedRef {
    PlacedRef {
        id,
        sig: *b"REFR",
        edid: None,
        base: FormId(0x100),
        cell: Some(FormId(0x200)),
        stored_in: None,
        plugin: 0,
        flags,
        in_persistent_group: false,
        pos: [0.0; 3],
        rot: [0.0; 3],
        scale: None,
        count: None,
        ammo: None,
        health: None,
        owner: None,
        lock: None,
        teleport: None,
        enable_parent: parent.map(|(reference, opposite)| EnableParent {
            reference,
            opposite,
            pop_in: true,
        }),
        linked: None,
        patrol_idle: None,
        patrol_topic: None,
        merchant_container: None,
        marker_reputation: None,
        open_by_default: false,
        primitive: None,
        activate_parents: Vec::new(),
        parent_activate_only: false, ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}

#[test]
fn enabled_chain_matches_placed_runtime_and_deleted_states() {
    let disabled = crate::refs::FLAG_INITIALLY_DISABLED;
    let [root, mid, leaf, unknown] = [1, 2, 3, 4].map(FormId);
    let mut refs = RefTable::default();
    refs.refs.insert(leaf, placement(leaf, disabled, Some((mid, true))));
    refs.refs.insert(root, placement(root, 0, None));
    assert_eq!(refs.hot(leaf).unwrap().1.parent_slot, PlacedHot::NO_SLOT);
    refs.refs.insert(mid, placement(mid, 0, Some((root, false))));
    assert_eq!(refs.iter().map(|(&id, _)| id).collect::<Vec<_>>(), [root, mid, leaf]);
    assert_eq!(refs.hot(leaf).unwrap().1.parent_slot, refs.hot(mid).unwrap().0);
    refs.refs.get_mut(&root).unwrap().flags = disabled;

    let mut forms = FormStore::default();
    forms.sigs.insert(FormId(0x100), *b"MISC");
    let mut world = World::new(&forms, &refs, SimConfig::default());
    assert!(world.enable_parent(leaf).unwrap().pop_in);
    assert!(!world.present(root));
    assert!(!world.present(mid));
    assert!(world.present(leaf));
    world.set_enabled(root, true).unwrap();
    assert!(!world.present(leaf));
    world.set_deleted(root, true).unwrap();
    assert!(world.is_enabled(root).unwrap());
    assert!(!world.present(root));
    assert!(world.present(mid), "a deleted parent's enable flag still propagates");

    world.set_enable_parent(mid, Some(leaf));
    assert!(!world.present(leaf), "a cycle falls back to the root query's own flag");
    assert!(world.present(mid));
    world.set_enable_parent(mid, Some(unknown));
    assert!(!world.present(leaf), "a missing ancestor also falls back to the queried reference");
    world.set_enable_parent(mid, None);
    assert!(!world.present(leaf));
    let dynamic = world.place(FormId(0x100), None, [0.0; 3], [0.0; 3], 1).unwrap();
    world.set_enable_parent(mid, Some(dynamic));
    assert!(!world.present(leaf));
    world.set_enabled(dynamic, false).unwrap();
    assert!(world.present(leaf));
    world.keep_own_enable(mid);
    assert!(!world.present(leaf));
    assert!(!world.present(unknown));
    assert!(matches!(world.is_enabled(unknown), Err(SimError::UnknownRef(id)) if id == unknown));
}

#[test]
fn long_chains_keep_traversal_order_and_cycle_fallback() {
    let mut refs = RefTable::default();
    for id in (1..=12).rev() {
        let parent = (id != 12).then_some((FormId(id + 1), id == 5));
        refs.refs.insert(FormId(id), placement(FormId(id), 0, parent));
    }
    let forms = FormStore::default();
    let mut world = World::new(&forms, &refs, SimConfig::default());
    assert!(!world.present(FormId(1)), "one inversion before the terminal parent");
    world.set_enable_parent(FormId(12), Some(FormId(4)));
    assert!(world.present(FormId(1)), "cycle after the inline seen capacity");
}

#[test]
fn warmed_hot_cache_tracks_parent_slot_moves_across_remove_and_reinsert() {
    let disabled = crate::refs::FLAG_INITIALLY_DISABLED;
    let [low, root, mid, leaf] = [1, 2, 3, 4].map(FormId);
    let mut refs = RefTable::default();
    refs.refs.insert(low, placement(low, 0, None));
    refs.refs.insert(root, placement(root, disabled, None));
    refs.refs.insert(mid, placement(mid, 0, Some((root, false))));
    refs.refs.insert(leaf, placement(leaf, disabled, Some((mid, true))));

    // Warm the OnceLock hot cache before removing a lower FormID.
    let mid_slot_before = refs.hot(mid).unwrap().0;
    assert_eq!(mid_slot_before, 2);
    assert_eq!(refs.hot(leaf).unwrap().1.parent_slot, mid_slot_before);

    // Removing `low` shifts `root`, `mid`, and `leaf` down by 1 slot and invalidates `hot`.
    assert!(refs.refs.remove(&low).is_some());
    let mid_slot_after_remove = refs.hot(mid).unwrap().0;
    assert_eq!(mid_slot_after_remove, 1);
    assert_eq!(refs.hot(leaf).unwrap().1.parent_slot, mid_slot_after_remove);

    let forms = FormStore::default();
    {
        let world = World::new(&forms, &refs, SimConfig::default());
        assert!(!world.is_enabled(root).unwrap());
        assert!(!world.is_enabled(mid).unwrap());
        assert!(world.is_enabled(leaf).unwrap());
        assert!(world.present(leaf));
    }

    // Reinserting a lower FormID shifts `mid` back up and refreshes the hot cache again.
    refs.refs.insert(low, placement(low, 0, None));
    let mid_slot_after_reinsert = refs.hot(mid).unwrap().0;
    assert_eq!(mid_slot_after_reinsert, 2);
    assert_eq!(refs.hot(leaf).unwrap().1.parent_slot, mid_slot_after_reinsert);

    let world = World::new(&forms, &refs, SimConfig::default());
    assert!(!world.is_enabled(root).unwrap());
    assert!(!world.is_enabled(mid).unwrap());
    assert!(world.is_enabled(leaf).unwrap());
    assert!(world.present(leaf));
}
