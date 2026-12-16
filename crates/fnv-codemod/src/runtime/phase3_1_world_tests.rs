use crate::capabilities::{import_rule, ImportRule};
use crate::phase3_1_world::{
    validate_asset_request, validate_travel_request, AssetBudgetSnapshot, AssetKind, AssetRequest,
    AssetState, EnvironmentKind, EnvironmentSpec, ExtensionEvent, ExtensionEventKind,
    FailureReason, TravelState,
};
use crate::{ApiVersion, Manifest};

#[test]
fn wit_v031_schema_and_sdk_mirror_stay_byte_identical() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = std::fs::read(root.join("schemas/codemod/wit-v031/world.wit")).unwrap();
    let mirror = std::fs::read(root.join("crates/nvforever-codemod/wit-v031/world.wit")).unwrap();
    assert_eq!(schema, mirror, "wit-v031 world.wit mirror drifted from schema");

    for dep in [
        "deps/api-0.1.0/world.wit",
        "deps/api-0.2.0/world.wit",
        "deps/api-0.3.0/world.wit",
    ] {
        let s = std::fs::read(root.join("schemas/codemod/wit-v031").join(dep)).unwrap();
        let m = std::fs::read(root.join("crates/nvforever-codemod/wit-v031").join(dep)).unwrap();
        assert_eq!(s, m, "wit-v031 {dep} drifted from schema");
    }
}

#[test]
fn api_031_manifest_gates_assets_preload_and_imports() {
    let raw_v03 = r#"
id = "world-ext-test"
name = "World Ext Test"
version = "0.1.0"
api = "0.3"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Test"
permissions = ["assets.preload"]
function-prefix = "Wet_"
"#;
    assert!(Manifest::parse(raw_v03).is_err());

    let raw_v031 = raw_v03.replace("api = \"0.3\"", "api = \"0.3.1\"");
    let m = Manifest::parse(&raw_v031).expect("0.3.1 manifest should parse");
    assert_eq!(m.api_version().unwrap(), ApiVersion::V031);
    assert!(m.permissions.contains("assets.preload"));

    assert_eq!(
        import_rule(ApiVersion::V031, (0, 3, 1), "assets").unwrap(),
        ImportRule::Gated
    );
    assert!(import_rule(ApiVersion::V03, (0, 3, 1), "assets").is_err());
    assert!(import_rule(ApiVersion::V03, (0, 3, 1), "world-builder-ext").is_err());
}

#[test]
fn extension_event_routing_and_validation_types() {
    let ev = ExtensionEvent::AssetFinished {
        owner_mod_id: "mod-a".into(),
        ticket: 7,
        state: AssetState::Failed(FailureReason::Budget),
    };
    assert_eq!(ev.kind(), ExtensionEventKind::AssetFinished);
    assert_eq!(ev.owner_mod_id(), "mod-a");

    let tv = ExtensionEvent::TravelFinished {
        owner_mod_id: "mod-b".into(),
        ticket: 9,
        state: TravelState::Superseded,
    };
    assert_eq!(tv.kind(), ExtensionEventKind::TravelFinished);
    assert_eq!(tv.owner_mod_id(), "mod-b");

    assert!(validate_asset_request(&AssetRequest {
        path: "assets/test.glb".into(),
        kind: AssetKind::StaticGltf,
    })
    .is_ok());
    assert!(validate_travel_request(Some([1.0, 2.0, 3.0]), Some(0.0)).is_ok());

    let env = EnvironmentSpec {
        kind: EnvironmentKind::ShelteredExterior,
        climate: Some(0x1234),
    };
    assert_eq!(env.kind, EnvironmentKind::ShelteredExterior);
    assert_eq!(AssetBudgetSnapshot::default().pending_jobs, 0);
}

mod guest_031_parity {
    use super::super::gameplay_tests::WorldFixture;
    use super::super::*;
    use crate::modifiers::OwnerScope;
    use crate::owned_handles::HandleToken;
    use crate::phase2b::{BodyVisibility, Phase2bCommand, Phase2bHost, RecordingPhase2bHost};
    use crate::phase3_1_world::{
        Arrival, AssetBudgetSnapshot, AssetRequest, AssetState, EnvironmentKind, EnvironmentSpec,
        ExtensionEvent, Phase3_1AssetsHost, TravelState,
    };
    use crate::phase3b::{Phase3bAction, Phase3bCommand, Phase3bHost};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tempfile::tempdir;

    #[derive(Default)]
    struct MockPhase3b031Host {
        cells: Mutex<BTreeSet<(String, u64)>>,
        env_calls: Mutex<Vec<(String, EnvironmentSpec)>>,
        travels: Mutex<BTreeMap<u64, (String, HandleToken, TravelState)>>,
        released_travels: Mutex<Vec<u64>>,
        cancelled_travels: Mutex<Vec<u64>>,
        queued_events: Mutex<Vec<ExtensionEvent>>,
        next_ticket: AtomicU64,
    }

    impl MockPhase3b031Host {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                next_ticket: AtomicU64::new(100),
                ..Self::default()
            })
        }

        fn push_travel_finished(&self, owner_mod_id: &str, ticket: u64, state: TravelState) {
            self.queued_events
                .lock()
                .unwrap()
                .push(ExtensionEvent::TravelFinished {
                    owner_mod_id: owner_mod_id.to_owned(),
                    ticket,
                    state,
                });
        }
    }

    impl Phase3bHost for MockPhase3b031Host {
        fn apply_actions(&self, actions: &[Phase3bAction]) {
            for action in actions {
                if let Phase3bAction::Command {
                    owner,
                    command: Phase3bCommand::DefineInteriorCell { token, .. },
                } = action
                {
                    self.cells
                        .lock()
                        .unwrap()
                        .insert((owner.mod_id.to_string(), token.get()));
                }
            }
        }

        fn has_interior_cell(&self, _mod_id: &str, _cell_key: &str) -> bool {
            false
        }

        fn set_cell_environment(
            &self,
            owner: &OwnerScope,
            _cell_token: HandleToken,
            spec: EnvironmentSpec,
        ) -> Result<(), String> {
            self.env_calls
                .lock()
                .unwrap()
                .push((owner.mod_id.to_string(), spec));
            Ok(())
        }

        fn request_travel(
            &self,
            owner: &OwnerScope,
            cell_token: HandleToken,
            _feet: Option<[f32; 3]>,
            _heading_deg: Option<f32>,
        ) -> Result<u64, String> {
            let ticket = self.next_ticket.fetch_add(1, Ordering::Relaxed);
            self.travels.lock().unwrap().insert(
                ticket,
                (owner.mod_id.to_string(), cell_token, TravelState::Pending),
            );
            Ok(ticket)
        }

        fn travel_status(&self, owner: &OwnerScope, ticket: u64) -> Result<TravelState, String> {
            self.travels
                .lock()
                .unwrap()
                .get(&ticket)
                .filter(|(m, _, _)| m == &owner.mod_id.to_string())
                .map(|(_, _, st)| *st)
                .ok_or_else(|| "travel ticket not found".into())
        }

        fn cancel_travel(&self, owner: &OwnerScope, ticket: u64) -> Result<bool, String> {
            let mut map = self.travels.lock().unwrap();
            let Some((m, _, st)) = map.get_mut(&ticket) else {
                return Err("travel ticket not found".into());
            };
            if m != &owner.mod_id.to_string() {
                return Err("travel ticket not found".into());
            }
            let was_pending = matches!(*st, TravelState::Pending);
            if was_pending {
                *st = TravelState::Cancelled;
                self.cancelled_travels.lock().unwrap().push(ticket);
            }
            Ok(was_pending)
        }

        fn release_travel(&self, owner: &OwnerScope, ticket: u64) -> Result<(), String> {
            let mut map = self.travels.lock().unwrap();
            let Some((m, _, _)) = map.get(&ticket) else {
                return Err("travel ticket not found".into());
            };
            if m != &owner.mod_id.to_string() {
                return Err("travel ticket not found".into());
            }
            map.remove(&ticket);
            self.released_travels.lock().unwrap().push(ticket);
            Ok(())
        }

        fn drain_v031_events(&self) -> Vec<ExtensionEvent> {
            std::mem::take(&mut *self.queued_events.lock().unwrap())
        }
    }

    #[derive(Default)]
    struct MockAssets031Host {
        assets: Mutex<BTreeMap<u64, (String, AssetRequest, AssetState)>>,
        released: Mutex<Vec<u64>>,
        cancelled: Mutex<Vec<u64>>,
        queued_events: Mutex<Vec<ExtensionEvent>>,
        next_ticket: AtomicU64,
    }

    impl MockAssets031Host {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                next_ticket: AtomicU64::new(500),
                ..Self::default()
            })
        }

        fn push_asset_finished(&self, owner_mod_id: &str, ticket: u64, state: AssetState) {
            self.queued_events
                .lock()
                .unwrap()
                .push(ExtensionEvent::AssetFinished {
                    owner_mod_id: owner_mod_id.to_owned(),
                    ticket,
                    state,
                });
        }
    }

    impl Phase3_1AssetsHost for MockAssets031Host {
        fn preload(&self, owner: &OwnerScope, request: AssetRequest) -> Result<u64, String> {
            let ticket = self.next_ticket.fetch_add(1, Ordering::Relaxed);
            self.assets
                .lock()
                .unwrap()
                .insert(ticket, (owner.mod_id.to_string(), request, AssetState::Queued));
            Ok(ticket)
        }

        fn get_status(&self, owner: &OwnerScope, ticket: u64) -> Result<AssetState, String> {
            self.assets
                .lock()
                .unwrap()
                .get(&ticket)
                .filter(|(m, _, _)| m == &owner.mod_id.to_string())
                .map(|(_, _, st)| *st)
                .ok_or_else(|| "asset ticket not found".into())
        }

        fn cancel(&self, owner: &OwnerScope, ticket: u64) -> Result<bool, String> {
            let mut map = self.assets.lock().unwrap();
            let Some((m, _, st)) = map.get_mut(&ticket) else {
                return Err("asset ticket not found".into());
            };
            if m != &owner.mod_id.to_string() {
                return Err("asset ticket not found".into());
            }
            let was_active =
                matches!(st, AssetState::Queued | AssetState::Preparing | AssetState::Uploading);
            if was_active {
                *st = AssetState::Cancelled;
                self.cancelled.lock().unwrap().push(ticket);
            }
            Ok(was_active)
        }

        fn release(&self, owner: &OwnerScope, ticket: u64) -> Result<(), String> {
            let mut map = self.assets.lock().unwrap();
            let Some((m, _, _)) = map.get(&ticket) else {
                return Err("asset ticket not found".into());
            };
            if m != &owner.mod_id.to_string() {
                return Err("asset ticket not found".into());
            }
            map.remove(&ticket);
            self.released.lock().unwrap().push(ticket);
            Ok(())
        }

        fn budget_snapshot(&self, owner: &OwnerScope) -> AssetBudgetSnapshot {
            let active = self
                .assets
                .lock()
                .unwrap()
                .values()
                .filter(|(m, _, _)| m == &owner.mod_id.to_string())
                .count() as u32;
            AssetBudgetSnapshot {
                cpu_staging_bytes: 1024,
                gpu_resident_bytes: 2048,
                cpu_staging_cap_bytes: 64 * 1024 * 1024,
                gpu_resident_cap_bytes: 256 * 1024 * 1024,
                pending_jobs: active,
                pending_job_cap: 32,
                cache_hits: 3,
                budget_denials: 0,
            }
        }

        fn drain_events(&self) -> Vec<ExtensionEvent> {
            std::mem::take(&mut *self.queued_events.lock().unwrap())
        }
    }

    fn write_script_pkg(
        root: &std::path::Path,
        id: &str,
        api: &str,
        runtime: &str,
        permissions: &str,
        script: &str,
    ) -> Package {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let ext = "main.luau";
        std::fs::write(dir.join(ext), script).unwrap();
        std::fs::write(
            dir.join("codemod.toml"),
            format!(
                "id = \"{id}\"\n\
                 name = \"0.3.1 Test\"\n\
                 version = \"0.3.1\"\n\
                 api = \"{api}\"\n\
                 runtime = \"{runtime}\"\n\
                 scripts = [\"{ext}\"]\n\
                 authors = [\"Test\"]\n\
                 license = \"MIT\"\n\
                 description = \"0.3.1 parity test\"\n\
                 permissions = [{permissions}]\n\
                 function-prefix = \"T031_\"\n"
            ),
        )
        .unwrap();
        Package::open(&dir).unwrap()
    }

    #[test]
    fn api_031_non_leak_in_earlier_versions_luau() {
        for api in ["0.1", "0.2", "0.3"] {
            let perm = if api == "0.3" {
                r#""input.bind", "world.build""#
            } else if api == "0.2" {
                r#""input.bind""#
            } else {
                ""
            };
            let lua_src = match api {
                "0.1" => {
                    r#"
                    function on_init()
                        assert(assets == nil, "assets leaked into 0.1")
                        assert(events_v031 == nil, "events_v031 leaked into 0.1")
                        assert(camera == nil, "camera leaked into 0.1")
                    end
                "#
                }
                "0.2" => {
                    r#"
                    function on_init()
                        assert(assets == nil, "assets leaked into 0.2")
                        assert(events_v031 == nil, "events_v031 leaked into 0.2")
                        assert(camera.set_layer_with_body == nil, "set_layer_with_body leaked into 0.2")
                    end
                "#
                }
                _ => {
                    r#"
                    function on_init()
                        assert(assets == nil, "assets leaked into 0.3")
                        assert(events_v031 == nil, "events_v031 leaked into 0.3")
                        assert(camera.set_layer_with_body == nil, "set_layer_with_body leaked into 0.3")
                        assert(world_builder.request_travel == nil, "request_travel leaked into 0.3")
                        assert(world_builder.set_cell_environment == nil, "set_cell_environment leaked into 0.3")
                    end
                "#
                }
            };

            let dir = tempdir().unwrap();
            let pkg_lua = write_script_pkg(dir.path(), "nonleak-lua", api, "luau", perm, lua_src);
            {
                let pkg = pkg_lua;
                let fixture = WorldFixture::new();
                let mut game = fixture.game();
                let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
                host.load_package_in_game(&pkg, dir.path(), None, &mut game)
                    .unwrap();
            }
        }
    }

    #[test]
    fn api_031_luau_assets_travel_env_camera_and_events() {
        let luau_src = r#"
            local cell
            local travel_main
            local travel_cancel
            local asset_main
            local asset_cancel

            function on_init()
                events_v031.subscribe_v031("travel-finished")
                events_v031.subscribe_v031("asset-finished")

                asset_main = assert(assets.preload({ path = "assets/house.glb", kind = "static-gltf" }))
                local st = assert(assets.get_status(asset_main))
                assert(st.state == "queued")
                local snap = assert(assets.budget_snapshot())
                assert(snap.pending_jobs == 1 and snap.cache_hits == 3)

                asset_cancel = assert(assets.preload({ path = "assets/cancel.glb", kind = "skinned-gltf" }))
                assert(assets.cancel(asset_cancel) == true)
                local st_c = assert(assets.get_status(asset_cancel))
                assert(st_c.state == "cancelled")
                assert(assets.release(asset_cancel) == true)

                cell = assert(world_builder.define_interior_cell({
                    cell_key = "ext_yard",
                    name = "Exterior Yard",
                    bounds_min = { x = -100, y = -100, z = -10 },
                    bounds_max = { x = 100, y = 100, z = 100 },
                    ambient_color = { r = 0.2, g = 0.2, b = 0.2, a = 1 },
                    ambient_intensity = 0.5,
                    fog_color = { r = 0.1, g = 0.1, b = 0.1, a = 1 },
                    fog_near = 10,
                    fog_far = 500,
                    default_spawn = { pos = { x = 0, y = 0, z = 16 }, yaw = 0 },
                }))
                assert(world_builder.set_cell_environment(cell, { kind = "exterior", climate = 42 }))

                travel_cancel = assert(world_builder.request_travel(cell, { x = 10, y = 20, z = 30 }, 45))
                assert(world_builder.travel_status(travel_cancel).state == "pending")
                assert(world_builder.cancel_travel(travel_cancel) == true)
                assert(world_builder.travel_status(travel_cancel).state == "cancelled")
                assert(world_builder.release_travel(travel_cancel) == true)

                travel_main = assert(world_builder.request_travel(cell))
            end

            function on_event_v031(kind, data)
                if kind == "asset-finished" then
                    assert(data.ticket == asset_main, "Luau asset ticket identity mismatch")
                    assert(data.state == "ready")
                    assert(assets.release(data.ticket) == true)
                elseif kind == "travel-finished" then
                    assert(data.ticket == travel_main, "Luau travel ticket identity mismatch")
                    assert(data.state == "committed")
                    assert(data.arrival.feet.z == 16 and data.arrival.heading_deg == 90)
                    assert(camera.set_layer_with_body(
                        { name = "arrival_cutscene", mode = "override", priority = 20, weight = 1 },
                        { override_pos = { x = 64, y = 96, z = 180 }, look_at = { x = 0, y = 0, z = 16 }, lock_player_movement = true },
                        "hide-third-person"
                    ))
                    assert(world_builder.release_travel(data.ticket) == true)
                end
            end
        "#;


        let perms = r#""input.bind", "world.build", "assets.preload", "events""#;

        {
            let (runtime, src) = ("luau", luau_src);
            let dir = tempdir().unwrap();
            let id = "v031-parity";
            let pkg = write_script_pkg(dir.path(), id, "0.3.1", runtime, perms, src);
            let fixture = WorldFixture::new();
            let mut game = fixture.game();
            let mut host = Host::new(None, 7, Duration::ZERO).unwrap();

            let p2b = Arc::new(RecordingPhase2bHost::default());
            let p3b = MockPhase3b031Host::new();
            let assets_host = MockAssets031Host::new();
            host.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn Phase2bHost>)
                .unwrap();
            host.set_phase3b_host(Arc::clone(&p3b) as Arc<dyn Phase3bHost>)
                .unwrap();
            host.set_phase3_1_assets_host(Arc::clone(&assets_host) as Arc<dyn Phase3_1AssetsHost>)
                .unwrap();
            host.load_package_in_game(&pkg, dir.path(), None, &mut game)
                .unwrap();

            let cell_tok = *p3b
                .cells
                .lock()
                .unwrap()
                .iter()
                .next()
                .map(|(_, tok)| tok)
                .unwrap();
            assets_host.push_asset_finished(id, 500, AssetState::Ready);
            p3b.push_travel_finished(
                id,
                101,
                TravelState::Committed(Arrival {
                    cell: HandleToken::new(cell_tok).unwrap(),
                    feet: [0.0, 0.0, 16.0],
                    heading_deg: 90.0,
                }),
            );
            host.drain_phase3_1_events(Some(&mut game));

            let p2b_vis: Vec<BodyVisibility> = p2b
                .commands()
                .into_iter()
                .filter_map(|command| match command {
                    Phase2bCommand::SetCameraLayer { patch, .. } => Some(patch.body_visibility),
                    _ => None,
                })
                .collect();
            let envs = p3b.env_calls.lock().unwrap().clone();
            let released_assets = assets_host.released.lock().unwrap().clone();
            let cancelled_assets = assets_host.cancelled.lock().unwrap().clone();
            let released_travels = p3b.released_travels.lock().unwrap().clone();
            let cancelled_travels = p3b.cancelled_travels.lock().unwrap().clone();

            assert_eq!(p2b_vis, vec![BodyVisibility::HideThirdPerson], "{runtime}");
            assert_eq!(
                envs,
                vec![(
                    id.to_owned(),
                    EnvironmentSpec {
                        kind: EnvironmentKind::Exterior,
                        climate: Some(42),
                    }
                )],
                "{runtime}"
            );
            assert_eq!(cancelled_assets, vec![501], "{runtime}");
            assert_eq!(released_assets, vec![501, 500], "{runtime}");
            assert_eq!(cancelled_travels, vec![100], "{runtime}");
            assert_eq!(released_travels, vec![100, 101], "{runtime}");
        }

    }

    #[test]
    fn api_031_assets_permission_denial_in_luau() {
        let luau_src = r#"
            function on_init()
                local ticket, err = assets.preload({ path = "assets/x.glb", kind = "static-gltf" })
                assert(ticket == nil and err ~= nil and err.code == "denied")
            end
        "#;

        {
            let (runtime, src) = ("luau", luau_src);
            let dir = tempdir().unwrap();
            let pkg = write_script_pkg(dir.path(), "deny-assets", "0.3.1", runtime, "", src);
            let fixture = WorldFixture::new();
            let mut game = fixture.game();
            let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
            host.set_phase3_1_assets_host(MockAssets031Host::new())
                .unwrap();
            host.load_package_in_game(&pkg, dir.path(), None, &mut game)
                .unwrap();
        }
    }
}
