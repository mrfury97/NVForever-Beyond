//! Scoped regression test verifying that `Runtime::restore_save` preserves the live
//! window dimensions (`jip9.window`) across save loads so load-time scripts querying
//! display size or cursor coordinates read the current surface immediately.

use super::*;

#[test]
fn restore_save_preserves_live_window_dimensions() {
    let mut rt = ScriptState::over_no_plugins().rt.unwrap();
    let refs: &'static RefTable = Box::leak(Box::new(RefTable::default()));
    let forms = rt.game.world.forms;
    let mut sim = SimState {
        forms,
        refs,
        world: World::new(forms, refs, fnv_sim::SimConfig::default()),
    };
    let snap = with_world(&mut rt, &mut sim, |rt| rt.game.snapshot());

    // Simulate a live maximized ultrawide surface set before loading a save.
    rt.game.other.jip9.window = Some((3440.0, 1369.0));

    rt.restore_save(&mut sim, snap).unwrap();
    assert_eq!(rt.game.other.jip9.window, Some((3440.0, 1369.0)));
}

#[test]
fn restore_save_preserves_separate_player_models() {
    let mut rt = ScriptState::over_no_plugins().rt.unwrap();
    let refs: &'static RefTable = Box::leak(Box::new(RefTable::default()));
    let forms = rt.game.world.forms;
    let mut sim = SimState {
        forms,
        refs,
        world: World::new(forms, refs, fnv_sim::SimConfig::default()),
    };
    let snap = with_world(&mut rt, &mut sim, |rt| rt.game.snapshot());

    // Simulate a live separate-player-models host (`nvforever::nif_mirror`).
    rt.game.scene.use_separate_player_models();
    assert!(rt.game.scene.uses_separate_player_models());

    rt.restore_save(&mut sim, snap).unwrap();
    assert!(
        rt.game.scene.uses_separate_player_models(),
        "restore_save must keep separate player models enabled so files_wait (#7900) and load-time AttachModel Player see both rigs"
    );
}

#[test]
fn startup_and_save_restore_waits_for_first_person_rig_before_load_camera1st_attach() {
    use fnv_game::nif_blocks::{ModelView, SceneNode};

    struct RootsGuard {
        prev: fnv_game::mod_files::Roots,
        _dir: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
    }
    impl Drop for RootsGuard {
        fn drop(&mut self) {
            fnv_game::mod_files::set_roots(self.prev.clone());
        }
    }

    let lock = crate::mod_roots_test_lock();
    let dir = tempfile::tempdir().unwrap();
    let scripts_dir = dir.path().join("NVSE").join("Plugins").join("Scripts");
    std::fs::create_dir_all(&scripts_dir).unwrap();
    std::fs::write(
        scripts_dir.join("ln_cam1st_test.txt"),
        "AttachModel Player 3 \"Camera1st|test\\cam_injector.nif\"\n",
    )
    .unwrap();
    let mut prev = fnv_game::mod_files::Roots::default();
    fnv_game::mod_files::update_roots(|r| {
        prev = r.clone();
        *r = fnv_game::mod_files::Roots {
            read: vec![dir.path().to_path_buf()],
            write: None,
            ..Default::default()
        };
    });
    let _guard = RootsGuard { prev, _dir: dir, _lock: lock };

    // Capture a clean snapshot, then simulate `--load` startup where `ScriptState::rt` is
    // still `None` when `NifMirrorPlugin::enable_separate_player_models` runs.
    let mut state = ScriptState::over_no_plugins();
    let template_rt = state.rt.take().unwrap();
    let data = template_rt.game.data;
    let forms = template_rt.game.world.forms;
    let refs: &'static RefTable = Box::leak(Box::new(RefTable::default()));
    let mut sim = SimState {
        forms,
        refs,
        world: World::new(forms, refs, fnv_sim::SimConfig::default()),
    };
    let mut snap_rt = template_rt;
    let snap = with_world(&mut snap_rt, &mut sim, |rt| rt.game.snapshot());

    state.set_separate_player_models();
    assert!(
        state.separate_player_models_enabled(),
        "set_separate_player_models must persist on ScriptState even while rt is None"
    );

    // Drive the actual production initialization + save-restore + start-hook path.
    let mut rt = state.init_runtime(data, &mut sim, false, None, false);
    assert!(
        rt.game.scene.uses_separate_player_models(),
        "ScriptState::init_runtime must enable separate player models on the new Runtime"
    );
    rt.restore_save(&mut sim, snap).unwrap();
    assert!(
        rt.game.scene.uses_separate_player_models(),
        "Runtime::restore_save must keep separate player models enabled"
    );
    with_world(&mut rt, &mut sim, |rt| {
        run_restored_hooks_for_test(rt, PathBuf::from("test-load.nvfsave"));
    });
    assert!(rt.load_files, "run_start_hooks must queue Moment::Load files");

    // Frame 1 (before PostUpdate::mirror publishes PLAYER_REF's 1st-person rig):
    // production `run_pending_script_runner_files` must WAIT instead of firing Moment::Load
    // with `ModelState::Loading`.
    with_world(&mut rt, &mut sim, |rt| {
        run_pending_script_runner_files(rt, true, false);
    });
    assert!(
        rt.load_files,
        "Moment::Load must wait for PLAYER_REF FirstPerson publication instead of running on Frame 1"
    );
    assert!(
        rt.game.scene.take_attachment_changes().is_empty(),
        "no Camera1st attachment may fire before FirstPerson is published"
    );

    // Frame 2: PostUpdate::mirror publishes PLAYER_REF's 1st-person tree containing Camera1st.
    // Production `run_pending_script_runner_files` now runs `ln_cam1st_test.txt` and targets
    // `ModelView::FirstPerson` (not legacy `ModelView::Reference`).
    rt.game.scene.set_tree_for(
        FormId::PLAYER_REF,
        ModelView::FirstPerson,
        vec![
            SceneNode { name: "Scene Root".into(), parent: None, translation: [0.0; 3], rotation: [0.0; 3], scale: 1.0, flags: 0, material: None, info: None },
            SceneNode { name: "Camera1st".into(), parent: Some(0), translation: [0.0; 3], rotation: [0.0; 3], scale: 1.0, flags: 0, material: None, info: None },
        ],
    );
    with_world(&mut rt, &mut sim, |rt| {
        run_pending_script_runner_files(rt, true, false);
    });
    assert!(!rt.load_files, "Moment::Load must run once FirstPerson is published");
    let changes = rt.game.scene.take_attachment_changes();
    assert!(
        changes.iter().any(|c| {
            c.reference == FormId::PLAYER_REF
                && c.view == ModelView::FirstPerson
                && c.target == "Camera1st"
                && c.model == r"test\cam_injector.nif"
                && c.mode == 3
        }),
        "Moment::Load AttachModel Player 3 Camera1st must target ModelView::FirstPerson; got {changes:?}"
    );
}
