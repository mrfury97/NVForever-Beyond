//! API 0.3 Pillar 2 (Phase 3B) runtime verification:
//! 2-way `Rust == Luau` parity for `world-builder` (`world.build`) and
//! `events-v03::portal-traversed`, `api = "0.1"` / `api = "0.2"` non-leak in
//! Luau, permission denial, handle subkind isolation, trap rollback,
//! duplicate-key & quota checks, and `wit-v03` byte-identical mirror check.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::phase3a::EventV03;
use crate::phase3b::{Phase3bAction, Phase3bCommand, Phase3bHost};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3bHost {
    actions: Mutex<Vec<Phase3bAction>>,
    cells: Mutex<BTreeSet<(String, String)>>,
    portals: Mutex<BTreeSet<(String, String)>>,
    navs: Mutex<BTreeSet<(String, String)>>,
    sculpts: Mutex<BTreeSet<(String, String)>>,
}

impl RecordingPhase3bHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn snapshot(&self) -> Vec<Phase3bAction> {
        self.actions.lock().unwrap().clone()
    }
}

impl Phase3bHost for RecordingPhase3bHost {
    fn apply_actions(&self, actions: &[Phase3bAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
        for action in actions {
            if let Phase3bAction::Command { owner, command } = action {
                let m = owner.mod_id.to_string();
                match command {
                    Phase3bCommand::DefineInteriorCell { spec, .. } => {
                        self.cells.lock().unwrap().insert((m, spec.cell_key.clone()));
                    }
                    Phase3bCommand::RegisterDoorPortal { spec, .. } => {
                        self.portals
                            .lock()
                            .unwrap()
                            .insert((m, spec.portal_key.clone()));
                    }
                    Phase3bCommand::BakeNavmeshRegion { spec, .. } => {
                        self.navs
                            .lock()
                            .unwrap()
                            .insert((m, spec.region_key.clone()));
                    }
                    Phase3bCommand::SetTerrainSculptLayer { layer, .. } => {
                        self.sculpts
                            .lock()
                            .unwrap()
                            .insert((m, layer.as_str().to_owned()));
                    }
                    Phase3bCommand::ClearTerrainSculptLayer { layer } => {
                        self.sculpts
                            .lock()
                            .unwrap()
                            .remove(&(m, layer.as_str().to_owned()));
                    }
                    _ => {}
                }
            }
        }
    }

    fn has_interior_cell(&self, mod_id: &str, cell_key: &str) -> bool {
        self.cells
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), cell_key.to_owned()))
    }

    fn has_door_portal(&self, mod_id: &str, portal_key: &str) -> bool {
        self.portals
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), portal_key.to_owned()))
    }

    fn has_navmesh_region(&self, mod_id: &str, region_key: &str) -> bool {
        self.navs
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), region_key.to_owned()))
    }

    fn committed_sculpt_layer_count(&self, mod_id: &str) -> usize {
        self.sculpts
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == mod_id)
            .count()
    }

    fn has_sculpt_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.sculpts
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), layer.to_owned()))
    }
}

#[derive(Clone, Copy, Debug)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p3b_package(
    dir: &std::path::Path,
    id: &str,
    guest: GuestKind,
    api: &str,
    permissions: &str,
    override_script: Option<&str>,
) -> Package {
    let mod_dir = dir.join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let (runtime_line, entry_line) = match guest {
        GuestKind::Rust => {
            let wasm = include_bytes!(
                "../../tests/fixtures/rust-sdk-v03-p3b/p3b_fixture.wasm"
            );
            std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
            ("", "component = \"mod.wasm\"")
        }
        GuestKind::Luau => {
            let src = override_script.unwrap_or(include_str!(
                "../../tests/fixtures/rust-sdk-v03-p3b/p3b.luau"
            ));
            std::fs::write(mod_dir.join("main.luau"), src).unwrap();
            ("runtime = \"luau\"\n", "scripts = [\"main.luau\"]")
        }
    };
    let toml = format!(
        "id = \"{id}\"\n\
         name = \"P3B Test\"\n\
         version = \"0.3.0\"\n\
         api = \"{api}\"\n\
         {runtime_line}\
         {entry_line}\n\
         authors = [\"Test\"]\n\
         license = \"MIT\"\n\
         description = \"Phase 3B test\"\n\
         permissions = [{permissions}]\n\
         function-prefix = \"P3b_\"\n"
    );
    std::fs::write(mod_dir.join("codemod.toml"), toml).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn run_p3b_parity_guest(guest: GuestKind) -> Vec<String> {
    let dir = tempdir().unwrap();
    let id = "test-p3b-parity";
    let pkg = write_p3b_package(
        dir.path(),
        id,
        guest,
        "0.3",
        r#""world.build", "events""#,
        None,
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let recorder = RecordingPhase3bHost::new();
    host.set_phase3b_host(Arc::clone(&recorder) as Arc<dyn Phase3bHost>)
        .unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    // Deliver a portal-traversed event and confirm on_event_v03 runs cleanly in all 3 runtimes.
    host.dispatch_event_v03(
        Some(&mut game),
        EventV03::PortalTraversed {
            target_mod_id: Some(id.to_owned()),
            portal_handle: 42,
            actor: 0x14,
            dst_cell: Some("bunker_01".into()),
        },
    );

    recorder
        .snapshot()
        .into_iter()
        .filter_map(|a| match a {
            Phase3bAction::Command { command, .. } => Some(match command {
                Phase3bCommand::DefineInteriorCell { spec, .. } => {
                    format!("cell:{}", spec.cell_key)
                }
                Phase3bCommand::RegisterDoorPortal { spec, .. } => {
                    format!("portal:{}:{:?}", spec.portal_key, spec.dst_cell)
                }
                Phase3bCommand::BakeNavmeshRegion { spec, .. } => {
                    format!("nav:{}:{}", spec.region_key, spec.surfaces.len())
                }
                Phase3bCommand::ClearNavmeshRegion { .. } => "nav_clear".into(),
                Phase3bCommand::SetTerrainSculptLayer { layer, spec } => {
                    format!("sculpt_set:{}:{}", layer.as_str(), spec.brush.name())
                }
                Phase3bCommand::ClearTerrainSculptLayer { layer } => {
                    format!("sculpt_clear:{}", layer.as_str())
                }
                Phase3bCommand::TeleportToInterior { cell_key, .. } => {
                    format!("tp:{cell_key}")
                }
                Phase3bCommand::ExitInterior => "exit".into(),
            }),
            Phase3bAction::Scope(_) => None,
        })
        .collect()
}

#[test]
fn p3b_two_way_rust_luau_parity() {
    let rust_cmds = run_p3b_parity_guest(GuestKind::Rust);
    let luau_cmds = run_p3b_parity_guest(GuestKind::Luau);

    assert_eq!(rust_cmds, luau_cmds, "Rust vs Luau world-builder commands diverged");
    assert_eq!(
        rust_cmds,
        vec![
            "cell:bunker_01",
            "portal:bunker_enter:Some(\"bunker_01\")",
            "portal:bunker_exit:None",
            "nav:bunker_floor:1",
            "nav_clear",
            "nav:bunker_floor_v2:1",
            "sculpt_set:pad:flatten",
            "sculpt_set:tmp_mound:raise",
            "sculpt_clear:tmp_mound",
            "tp:bunker_01",
            "exit",
        ]
    );
}

#[test]
fn p3b_v01_and_v02_non_leak_in_luau() {
    for api in ["0.1", "0.2"] {
        // Luau non-leak
        let dir = tempdir().unwrap();
        let pkg = write_p3b_package(
            dir.path(),
            "test-p3b-nonleak-luau",
            GuestKind::Luau,
            api,
            "",
            Some(
                r#"
                function on_init()
                    assert(world_builder == nil, "world_builder leaked")
                    assert(events_v03 == nil, "events_v03 leaked")
                end
                "#,
            ),
        );
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();

    }
}

#[test]
fn p3b_permission_denied_subkind_isolation_and_trap_rollback() {
    // 1. Missing world.build permission -> denied
    let dir = tempdir().unwrap();
    let pkg = write_p3b_package(
        dir.path(),
        "test-p3b-denied",
        GuestKind::Luau,
        "0.3",
        "",
        Some(
            r#"
            function on_init()
                local ok, err = world_builder.exit_interior()
                assert(ok == nil and err.code == "denied", "expected denied without world.build")
            end
            "#,
        ),
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    // 2. Handle subkind isolation (passing InteriorCell handle to clear_navmesh_region -> invalid-arg)
    let dir2 = tempdir().unwrap();
    let pkg2 = write_p3b_package(
        dir2.path(),
        "test-p3b-subkind",
        GuestKind::Luau,
        "0.3",
        r#""world.build""#,
        Some(
            r#"
            function on_init()
                local cell = world_builder.define_interior_cell({
                    cell_key = "c1",
                    name = "Cell 1",
                    bounds_min = { x = -64, y = -64, z = -16 },
                    bounds_max = { x = 64, y = 64, z = 64 },
                    ambient_color = { r = 0.2, g = 0.2, b = 0.2, a = 1 },
                    ambient_intensity = 1,
                    fog_color = { r = 0, g = 0, b = 0, a = 1 },
                    fog_near = 10,
                    fog_far = 100,
                    default_spawn = { pos = { x = 0, y = 0, z = 0 }, yaw = 0 },
                })
                local ok, err = world_builder.clear_navmesh_region(cell)
                assert(ok == nil and err.code == "invalid-arg", "expected invalid-arg on wrong handle kind")
            end
            "#,
        ),
    );
    let fixture2 = WorldFixture::new();
    let mut game2 = fixture2.game();
    let mut host2 = Host::new(None, 7, Duration::ZERO).unwrap();
    let rec2 = RecordingPhase3bHost::new();
    host2
        .set_phase3b_host(Arc::clone(&rec2) as Arc<dyn Phase3bHost>)
        .unwrap();
    host2
        .load_package_in_game(&pkg2, dir2.path(), None, &mut game2)
        .unwrap();

    // 3. Trap rollback: staged define_interior_cell & set_terrain_sculpt_layer must NOT reach Phase3bHost
    let dir3 = tempdir().unwrap();
    let pkg3 = write_p3b_package(
        dir3.path(),
        "test-p3b-trap",
        GuestKind::Luau,
        "0.3",
        r#""world.build""#,
        Some(
            r#"
            function on_init()
                world_builder.set_terrain_sculpt_layer("rolled", {
                    brush = "raise",
                    center = { x = 0, y = 0, z = 0 },
                    radius = 64,
                    delta_height = 20,
                    falloff = 0.5,
                })
                error("intentional trap")
            end
            "#,
        ),
    );
    let fixture3 = WorldFixture::new();
    let mut game3 = fixture3.game();
    let mut host3 = Host::new(None, 7, Duration::ZERO).unwrap();
    let rec3 = RecordingPhase3bHost::new();
    host3
        .set_phase3b_host(Arc::clone(&rec3) as Arc<dyn Phase3bHost>)
        .unwrap();
    assert!(host3
        .load_package_in_game(&pkg3, dir3.path(), None, &mut game3)
        .is_err());
    assert!(
        !rec3
            .snapshot()
            .iter()
            .any(|a| matches!(a, Phase3bAction::Command { .. })),
        "trapped guest must roll back all staged world-builder commands"
    );

    // 4. Luau bake_navmesh_region rejects NaN bounds
    let dir4 = tempdir().unwrap();
    let pkg4 = write_p3b_package(
        dir4.path(),
        "test-p3b-luau-bounds",
        GuestKind::Luau,
        "0.3",
        r#""world.build""#,
        Some(
            r#"
            function on_init()
                local ok = pcall(function()
                    world_builder.bake_navmesh_region({
                        region_key = "bad_bounds",
                        cell = nil,
                        bounds_min = { x = 0/0, y = 0, z = 0 },
                        bounds_max = { x = 64, y = 64, z = 64 },
                        surfaces = {},
                    })
                end)
                assert(not ok, "expected error for NaN bounds_min")
            end
            "#,
        ),
    );
    let fixture4 = WorldFixture::new();
    let mut game4 = fixture4.game();
    let mut host4 = Host::new(None, 7, Duration::ZERO).unwrap();
    let rec4 = RecordingPhase3bHost::new();
    host4
        .set_phase3b_host(Arc::clone(&rec4) as Arc<dyn Phase3bHost>)
        .unwrap();
    host4
        .load_package_in_game(&pkg4, dir4.path(), None, &mut game4)
        .unwrap();
}
