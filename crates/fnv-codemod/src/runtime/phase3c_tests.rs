//! API 0.3 Pillar 3 (Phase 3C) runtime verification:
//! 2-way `Rust == Luau` parity for `render-fx` (`render.rtt` / `render.material`),
//! `api = "0.1"` / `api = "0.2"` non-leak in Luau, permission
//! denial, handle subkind isolation, trap rollback, `drain_finished_handles()`
//! reclamation, prefix-scoped material layer clearing, and `wit-v03` mirror check.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase3c::{Phase3cAction, Phase3cCommand, Phase3cHost};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3cHost {
    actions: Mutex<Vec<Phase3cAction>>,
    shaders: Mutex<BTreeMap<(String, String), HandleToken>>,
    cameras: Mutex<BTreeMap<(String, String), HandleToken>>,
    mat_layers: Mutex<BTreeSet<(String, String)>>,
    finished: Mutex<Vec<(OwnerScope, HandleToken)>>,
}

impl RecordingPhase3cHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn snapshot(&self) -> Vec<Phase3cAction> {
        self.actions.lock().unwrap().clone()
    }

    fn push_finished(&self, owner: OwnerScope, token: HandleToken, shader_key: Option<&str>) {
        if let Some(k) = shader_key {
            self.shaders
                .lock()
                .unwrap()
                .remove(&(owner.mod_id.to_string(), k.to_owned()));
        }
        self.finished.lock().unwrap().push((owner, token));
    }
}

impl Phase3cHost for RecordingPhase3cHost {
    fn player_view(&self) -> Option<crate::phase3c::PlayerView> {
        Some(crate::phase3c::PlayerView {
            aim_blend: 0.5,
            weapon_form: Some(42),
            sighting_node: Some(crate::phase3c::NodePose {
                pos: [8.0, 9.0, 10.0],
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn apply_actions(&self, actions: &[Phase3cAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
        for action in actions {
            if let Phase3cAction::Command { owner, command } = action {
                let m = owner.mod_id.to_string();
                match command {
                    Phase3cCommand::RegisterPostShader { token, spec } => {
                        self.shaders
                            .lock()
                            .unwrap()
                            .insert((m, spec.shader_key.clone()), *token);
                    }
                    Phase3cCommand::RemovePostShader { token } => {
                        self.shaders.lock().unwrap().retain(|_, t| t != token);
                    }
                    Phase3cCommand::CreateRenderCamera { token, spec } => {
                        self.cameras
                            .lock()
                            .unwrap()
                            .insert((m, spec.camera_key.clone()), *token);
                    }
                    Phase3cCommand::DestroyRenderCamera { token } => {
                        self.cameras.lock().unwrap().retain(|_, t| t != token);
                    }
                    Phase3cCommand::SetMaterialOverrideLayer { layer, .. } => {
                        self.mat_layers
                            .lock()
                            .unwrap()
                            .insert((m, layer.as_str().to_owned()));
                    }
                    Phase3cCommand::ClearMaterialOverrideLayer { layer } => {
                        self.mat_layers
                            .lock()
                            .unwrap()
                            .remove(&(m, layer.as_str().to_owned()));
                    }
                    _ => {}
                }
            }
        }
    }

    fn post_shader_token(&self, mod_id: &str, shader_key: &str) -> Option<HandleToken> {
        self.shaders
            .lock()
            .unwrap()
            .get(&(mod_id.to_owned(), shader_key.to_owned()))
            .copied()
    }

    fn render_camera_token(&self, mod_id: &str, camera_key: &str) -> Option<HandleToken> {
        self.cameras
            .lock()
            .unwrap()
            .get(&(mod_id.to_owned(), camera_key.to_owned()))
            .copied()
    }

    fn material_layer_count(&self, mod_id: &str) -> usize {
        self.mat_layers
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == mod_id)
            .count()
    }

    fn has_material_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.mat_layers
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), layer.to_owned()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut *self.finished.lock().unwrap())
    }
}

#[derive(Clone, Copy, Debug)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p3c_package(
    dir: &std::path::Path,
    id: &str,
    api: &str,
    perms: &str,
    kind: GuestKind,
    inline_source: Option<&str>,
) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let entry_line = match kind {
        GuestKind::Rust => {
            let wasm = include_bytes!(
                "../../tests/fixtures/rust-sdk-v03-p3c/p3c_fixture.wasm"
            );
            std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
            r#"component = "mod.wasm""#
        }
        GuestKind::Luau => {
            let src = inline_source.unwrap_or(include_str!(
                "../../tests/fixtures/rust-sdk-v03-p3c/p3c.luau"
            ));
            std::fs::write(mod_dir.join("mod.luau"), src).unwrap();
            "runtime = \"luau\"\nscripts = [\"mod.luau\"]"
        }
    };
    let manifest = format!(
        r#"
id = "{id}"
name = "P3C {id}"
version = "0.3.0"
api = "{api}"
{entry_line}
authors = ["Test"]
license = "MIT"
description = "Phase 3C render-fx test"
permissions = [{perms}]
function-prefix = "P3c_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

#[test]
fn p3c_v031_registration_is_atomic_and_permissions_are_separate() {
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(tmp.path(), "shader-test", "0.3.1", r#""render.shader""#, GuestKind::Luau, Some(r#"
function on_init()
    local src = "fn mod_post(uv:vec2f,scene:vec4f,u:ModPostUniforms)->vec4f { %s return scene; }"
    for i = 1, 5 do
        local h,e = render_fx.register_post_shader({shader_key="demo", wgsl_source=string.format(src, "loop {}")})
        assert(h == nil and e.code == "invalid-arg")
    end
    local h = assert(render_fx.register_post_shader({shader_key="demo", wgsl_source=string.format(src, "for(var i=0u;i<4u;i++) {}") }))
    assert(render_fx.update_post_shader_uniforms(h, {0.5}, false))
    local _,e = render_fx.clear_material_override_layer("wet")
    assert(e.code == "denied")
    local _,e2 = render_fx.create_render_camera({camera_key="cam",pos={x=0,y=0,z=0},rot={x=0,y=0,z=0,w=1},fov_deg=60,width=128,height=128,update_hz=10})
    assert(e2.code == "denied")
    assert(render_fx.remove_post_shader(h))
end
"#));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let p3c = RecordingPhase3cHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>).unwrap();
    host.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    let actions = p3c.snapshot();
    let commands: Vec<_> = actions.iter()
        .filter(|action| matches!(action, Phase3cAction::Command { .. }))
        .collect();
    assert!(p3c.shaders.lock().unwrap().is_empty());
    assert!(matches!(commands.as_slice(), [
        Phase3cAction::Command { command: Phase3cCommand::RegisterPostShader { token: a, .. }, .. },
        Phase3cAction::Command { command: Phase3cCommand::UpdatePostShaderUniforms { token: b, enabled:false, .. }, .. },
        Phase3cAction::Command { command: Phase3cCommand::RemovePostShader { token: c }, .. },
    ] if a == b && b == c), "{actions:?}");
}

fn run_p3c_parity(kind: GuestKind) -> Vec<String> {
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(
        tmp.path(),
        "p3c-demo",
        "0.3",
        r#""render.rtt", "render.material", "vfx.draw""#,
        kind,
        None,
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let p3c = RecordingPhase3cHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>)
        .unwrap();
    host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();

    let mut trace = Vec::new();
    for action in p3c.snapshot() {
        if let Phase3cAction::Command { command, .. } = action {
            let tag = match command {
                Phase3cCommand::RegisterPostShader { spec, .. } => {
                    format!(
                        "reg_shader:{}:p{}:n{}",
                        spec.shader_key,
                        spec.priority,
                        spec.params.len()
                    )
                }
                Phase3cCommand::UpdatePostShaderUniforms { params, enabled, .. } => {
                    format!("upd_shader:n{}:{enabled}", params.len())
                }
                Phase3cCommand::RemovePostShader { .. } => "rem_shader".into(),
                Phase3cCommand::CreateRenderCamera { spec, .. } => {
                    format!(
                        "create_cam:{}:{}x{}:{:.0}",
                        spec.camera_key, spec.width, spec.height, spec.update_hz
                    )
                }
                Phase3cCommand::UpdateRenderCamera {
                    fov_deg, enabled, ..
                } => {
                    format!("upd_cam:{fov_deg:.0}:{enabled}")
                }
                Phase3cCommand::BindRenderCameraToHud { rect, .. } => {
                    format!("bind_hud:{:?}", rect.label)
                }
                Phase3cCommand::CameraShader { .. } => "camera_shader".into(),
                Phase3cCommand::CapturePipboy(_) => "capture_pipboy".into(),
                Phase3cCommand::HudHidden { .. } => "hud_hidden".into(),
                Phase3cCommand::PipboyCamera(_) => "pipboy_camera".into(),
                Phase3cCommand::ViewmodelOffset { .. } => "viewmodel".into(),
                Phase3cCommand::SuppressVanillaScope(_) => "suppress_scope".into(),
                Phase3cCommand::BindRenderCameraToMesh { part_name, .. } => {
                    format!("bind_mesh:{part_name:?}")
                }
                Phase3cCommand::DestroyRenderCamera { .. } => "destroy_cam".into(),
                Phase3cCommand::SetMaterialOverrideLayer { layer, .. } => {
                    format!("mat_set:{}", layer.as_str())
                }
                Phase3cCommand::ClearMaterialOverrideLayer { layer } => {
                    format!("mat_clear:{}", layer.as_str())
                }
            };
            trace.push(tag);
        }
    }
    trace
}

#[test]
fn p3c_two_way_rust_luau_parity() {
    let rust = run_p3c_parity(GuestKind::Rust);
    let luau = run_p3c_parity(GuestKind::Luau);

    assert_eq!(rust, luau, "Rust vs Luau render-fx parity mismatch");
    assert_eq!(
        rust,
        vec![
            "create_cam:drone_01:256x256:30",
            "upd_cam:70:true",
            "bind_hud:Some(\"CCTV-01\")",
            "bind_mesh:Some(\"Screen\")",
            "mat_set:tmp_wet",
            "mat_set:holo_prop",
            "mat_clear:tmp_wet",
            "create_cam:tmp_cam:128x128:15",
            "destroy_cam",
        ]
    );
}

#[test]
fn p3c_render_fx_does_not_leak_to_v01_or_v02_in_luau() {
    for (api, kind, script) in [
        (
            "0.1",
            GuestKind::Luau,
            "function on_init() assert(render_fx == nil, 'render_fx leaked to 0.1') end",
        ),
        (
            "0.2",
            GuestKind::Luau,
            "function on_init() assert(render_fx == nil, 'render_fx leaked to 0.2') end",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let pkg = write_p3c_package(tmp.path(), "no-leak", api, "", kind, Some(script));
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
    }
}

#[test]
fn p3c_permission_denial_handle_isolation_trap_rollback_and_finished_reclaim() {
    // 1. Material changes require their own grant.
    {
        let tmp = tempdir().unwrap();
        let pkg = write_p3c_package(
            tmp.path(),
            "denied-mod",
            "0.3",
            "",
            GuestKind::Luau,
            Some(
                r#"
function on_init()
    local ok, err = render_fx.set_material_override_layer("wet", {
        target = { kind = "global-wetness" },
        wetness = 0.5,
    })
    assert(ok == nil and err.code == "denied", "expected denied without render.material")
end
"#,
            ),
        );
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
    }

    // 2. Camera/HUD handle isolation and prefix-scoped material clearing.
    {
        let tmp = tempdir().unwrap();
        let pkg = write_p3c_package(
            tmp.path(),
            "iso-mod",
            "0.3",
            r#""render.rtt", "render.material", "weather.write""#,
            GuestKind::Luau,
            Some(
                r#"
function on_init()
    local c = assert(render_fx.create_render_camera({
        camera_key = "c1",
        pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        fov_deg = 60,
        width = 128,
        height = 128,
        update_hz = 10,
    }))
    local h = assert(render_fx.bind_render_camera_to_hud(c, { x = 0.1, y = 0.1, w = 0.2, h = 0.2 }))
    local ok3, err3 = render_fx.destroy_render_camera(h)
    assert(ok3 == nil and err3.code == "invalid-arg", "HudRtt accepted as RenderCamera!")

    -- Prefix-scoped layer clearing must not disturb same-named weather layer.
    assert(weather.set_layer({ name = "shared_name", priority = 1, weight = 1.0, mode = "override" }, { fog_density = 0.2 }))
    assert(render_fx.set_material_override_layer("shared_name", { target = { kind = "global-wetness" }, wetness = 0.4 }))
    assert(render_fx.clear_material_override_layer("shared_name"))
end
"#,
            ),
        );
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let p3c = RecordingPhase3cHost::new();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>)
            .unwrap();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
        // Weather layer "shared_name" must still be live in ScopeState!
        let scope = ownership::lock(&host.scope);
        assert!(
            scope
                .layers()
                .has_layers(&crate::phase2a::TARGET_WEATHER_LAYER.into()),
            "clear_material_override_layer wiped weather layer with same name!"
        );
        drop(scope);

        // 3. Test drain_finished_handles reclamation.
        let (owner, token) = p3c
            .snapshot()
            .into_iter()
            .find_map(|a| match a {
                Phase3cAction::Command {
                    owner,
                    command: Phase3cCommand::CreateRenderCamera { token, .. },
                } => Some((owner, token)),
                _ => None,
            })
            .expect("camera command recorded");
        p3c.push_finished(owner, token, None);
        let reclaimed = ownership::lock(&host.scope).drain_finished_phase2a_handles();
        assert_eq!(reclaimed, 2, "failed camera and its dependent HUD handle must be reclaimed");
    }

    // 4. Trap rollback: mid-call error leaves 0 committed actions.
    {
        let tmp = tempdir().unwrap();
        let pkg = write_p3c_package(
            tmp.path(),
            "trap-mod",
            "0.3",
            r#""render.rtt""#,
            GuestKind::Luau,
            Some(
                r#"
function on_init()
    assert(render_fx.create_render_camera({
        camera_key = "rolled_back",
        pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        fov_deg = 60, width = 128, height = 128, update_hz = 15,
    }))
    error("intentional_trap")
end
"#,
            ),
        );
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let p3c = RecordingPhase3cHost::new();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>)
            .unwrap();
        let err = host.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap_err();
        assert!(format!("{err:#}").contains("intentional_trap"), "{err:#}");
        let cmds: Vec<_> = p3c
            .snapshot()
            .into_iter()
            .filter(|a| matches!(a, Phase3cAction::Command { .. }))
            .collect();
        assert!(
            cmds.is_empty(),
            "trap must roll back staged commands: {cmds:?}"
        );
    }
}

#[test]
fn wit_v03_sdk_mirror_is_byte_identical_after_p3c() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = std::fs::read(root.join("schemas/codemod/wit-v03/world.wit")).unwrap();
    let mirror = std::fs::read(root.join("crates/nvforever-codemod/wit-v03/world.wit")).unwrap();
    assert_eq!(schema, mirror, "wit-v03 mirror drifted from schema");
}

#[test]
fn p3c_same_tick_remove_and_reregister_committed_camera_keys() {
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(
        tmp.path(),
        "hotswap-mod",
        "0.3",
        r#""render.rtt", "events""#,
        GuestKind::Luau,
        Some(
            r#"
local cam_h = nil

function on_init()
    events_v03.subscribe("portal-traversed")
    cam_h = assert(render_fx.create_render_camera({
        camera_key = "drone",
        pos = { x = 0, y = 0, z = 100 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        fov_deg = 60,
        width = 128,
        height = 128,
        update_hz = 15,
    }))
end

function on_event_v03(ev)
    if ev.kind == "portal-traversed" and cam_h ~= nil then
        -- Same-tick destroy + re-register of a committed camera key must succeed.
        assert(render_fx.destroy_render_camera(cam_h))
        cam_h = assert(render_fx.create_render_camera({
            camera_key = "drone",
            pos = { x = 10, y = 20, z = 120 },
            rot = { x = 0, y = 0, z = 0, w = 1 },
            fov_deg = 70,
            width = 256,
            height = 256,
            update_hz = 30,
        }))
    end
end
"#,
        ),
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let p3c = RecordingPhase3cHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>)
        .unwrap();
    host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    host.begin_frame(GameTime {
        frame: 1,
        ..GameTime::default()
    });
    host.dispatch_event_v03(Some(&mut game), crate::phase3a::EventV03::PortalTraversed { target_mod_id: None, portal_handle: 1, actor: 1, dst_cell: None });
    let create_cams = p3c
        .snapshot()
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                Phase3cAction::Command {
                    command: Phase3cCommand::CreateRenderCamera { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(create_cams, 2, "expected initial + same-tick re-registered render-camera");
}

#[test]
fn p3c_older_api_shader_manifest_and_component_imports_fail_before_init() {
    for entry in [
        "component = \"mod.wasm\"",
        "runtime = \"luau\"\nscripts = [\"mod.luau\"]",
    ] {
        let text = super::tests::MANIFEST
            .replace("api = \"0.1\"", "api = \"0.3\"")
            .replace("component = \"mod.wasm\"", entry);
        let error = Manifest::parse(&format!("{text}\npermissions = [\"render.shader\"]"))
            .unwrap_err();
        assert!(error.to_string().contains("render.shader"), "{error:#}");
        assert!(error.to_string().contains("0.3.1"), "{error:#}");
    }

    for member in ["register-post-shader", "update-post-shader-uniforms", "remove-post-shader"] {
        let component = super::tests::fixture(
            &format!(r#"(import "nvforever:api/render-fx@0.3.0"
                (instance (export "{member}" (func))))"#),
            "", "", "", "",
        );
        let manifest = Manifest::parse(&format!(
            "{}\npermissions = [\"render.rtt\", \"render.material\"]",
            super::tests::MANIFEST.replace("api = \"0.1\"", "api = \"0.3.1\"")
        )).unwrap();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let error = host.load(&manifest, &component).unwrap_err();
        assert!(error.to_string().contains("render.shader"), "{member}: {error:#}");
        assert!(!host.gameplay_active("hello"));
    }
}

#[test]
fn p3c_luau_shader_calls_are_denied_with_rtt_and_material_grants() {
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(
        tmp.path(), "shader-denied", "0.3",
        r#""render.rtt", "render.material""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local h, err = render_fx.register_post_shader({
        shader_key = "refused", wgsl_source = "not WGSL",
    })
    assert(h == nil and err.code == "denied")
    local camera = assert(render_fx.create_render_camera({
        camera_key = "allowed", pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        fov_deg = 60, width = 128, height = 128, update_hz = 15,
    }))
    local ok, update_err = render_fx.update_post_shader_uniforms(camera, {}, true)
    assert(ok == nil and update_err.code == "denied")
    local removed, remove_err = render_fx.remove_post_shader(camera)
    assert(removed == nil and remove_err.code == "denied")
    assert(render_fx.set_material_override_layer("wet", {
        target = { kind = "global-wetness" }, wetness = 0.4,
    }))
end
"#),
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let p3c = RecordingPhase3cHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3c_host(Arc::clone(&p3c) as Arc<dyn Phase3cHost>).unwrap();
    host.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    let commands = p3c.snapshot();
    assert!(commands.iter().any(|a| matches!(a, Phase3cAction::Command {
        command: Phase3cCommand::CreateRenderCamera { .. }, ..
    })));
    assert!(commands.iter().any(|a| matches!(a, Phase3cAction::Command {
        command: Phase3cCommand::SetMaterialOverrideLayer { .. }, ..
    })));
    assert!(!commands.iter().any(|a| matches!(a, Phase3cAction::Command {
        command: Phase3cCommand::RegisterPostShader { .. }
            | Phase3cCommand::UpdatePostShaderUniforms { .. }
            | Phase3cCommand::RemovePostShader { .. }, ..
    })));
}

#[test]
fn p3c_camera_and_material_permissions_are_independent() {
    for (permission, source) in [
        ("render.rtt", r#"
function on_init()
    local ok, err = render_fx.set_material_override_layer("refused", {
        target = { kind = "global-wetness" }, wetness = 0.4,
    })
    assert(ok == nil and err.code == "denied")
end
"#),
        ("render.material", r#"
function on_init()
    local camera, err = render_fx.create_render_camera({
        camera_key = "refused", pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        fov_deg = 60, width = 128, height = 128, update_hz = 15,
    })
    assert(camera == nil and err.code == "denied")
end
"#),
    ] {
        let tmp = tempdir().unwrap();
        let pkg = write_p3c_package(tmp.path(), "isolated", "0.3",
            &format!("\"{permission}\""), GuestKind::Luau, Some(source));
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let bridge = RecordingPhase3cHost::new();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.set_phase3c_host(Arc::clone(&bridge) as Arc<dyn Phase3cHost>).unwrap();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
        assert!(!bridge.snapshot().iter().any(|a| matches!(a, Phase3cAction::Command { .. })));
    }
}

#[test]
fn render_ext_luau_tracks_menu_edges_and_validates_decal_patches() {
    use crate::phase2a::{Phase2aAction, Phase2aCommand, RecordingPhase2aHost};
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(tmp.path(), "render-ext-test", "0.3.1",
        r#""render.rtt", "input.bind", "vfx.draw", "events", "game.read""#, GuestKind::Luau, Some(r#"
local cam
function on_init()
    events.subscribe("menu-open")
    events.subscribe("menu-close")
    local v = assert(camera.player_view())
    assert(v.aim_blend == 0.5 and v.weapon_form == 42 and v.sighting_node.pos.z == 10)
    cam = assert(render_fx.create_render_camera({camera_key="cam",pos={x=0,y=0,z=0},rot={x=0,y=0,z=0,w=1},fov_deg=60,width=128,height=128,update_hz=10}))
    local d = assert(vfx.spawn_decal({position={x=0,y=0,z=0},normal={x=0,y=0,z=1},size=4,texture="assets/test.png"}))
    assert(not vfx.update_decal(d, {alpha=1.1}))
    assert(not vfx.update_decal(d, {scale=-1}))
    assert(not vfx.update_decal(d, {}))
    assert(vfx.update_decal(d, {alpha=0.25,scale=2}))
    assert(render_fx.set_suppress_vanilla_scope(true))
end
function on_event(kind, data)
    assert((data.name == "InventoryMenu" and data.code == 1002) or (data.name == "MapMenu" and data.code == 1023))
    if kind == "menu-open" then
        assert(render_fx.bind_render_camera_to_pipboy(cam))
    else
        assert(render_fx.unbind_pipboy_camera())
    end
end
"#));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let fx = RecordingPhase3cHost::new();
    let vfx = Arc::new(RecordingPhase2aHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3c_host(fx.clone()).unwrap();
    host.set_phase2a_host(vfx.clone()).unwrap();
    let host = Arc::new(Mutex::new(host));
    Host::attach_to_game(host.clone(), &mut game);
    host.lock().unwrap().load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    game.open_menu(1002);
    game.open_menu(1002);
    game.run_code_mod_stage(None);
    assert!(game.set_pipboy_menu(1023));
    game.run_code_mod_stage(None);
    assert!(game.engine_menu_closed(1002));
    game.run_code_mod_stage(None);
    let edges: Vec<_> = fx.snapshot().into_iter().filter_map(|a| match a {
        Phase3cAction::Command { command: Phase3cCommand::PipboyCamera(cam), .. } => Some(cam.is_some()),
        _ => None,
    }).collect();
    assert_eq!(edges, [true, false, true, false]);
    let patches: Vec<_> = vfx.actions().into_iter().filter_map(|a| match a {
        Phase2aAction::Command(Phase2aCommand::UpdateDecal { alpha, scale, .. }) => Some((alpha, scale)),
        _ => None,
    }).collect();
    assert_eq!(patches, [(Some(0.25), Some(2.0))]);
}

#[test]
fn render_ext_luau_exercises_owned_inputs_camera_hud_and_actor_queries() {
    use crate::phase2b::{Phase2bCommand, RecordingPhase2bHost};
    use crate::phase2b1::{Phase2b1Command, RecordingPhase2b1Host};
    let tmp = tempdir().unwrap();
    let pkg = write_p3c_package(tmp.path(), "display-test", "0.3.1",
        r#""render.rtt", "render.shader", "input.bind", "physics.write", "game.read", "ui.overlay", "anim.play", "events""#,
        GuestKind::Luau, Some(r##"
function on_init()
    local pos = assert(actors.get_position(0x106))
    assert(pos.x == 3 and pos.y == 4)
    assert(math.abs(actors.get_heading(0x106) - math.deg(1)) < 0.001)
    local weapon, err = actors.get_equipped_weapon(20)
    assert(weapon == nil and err == nil)
    local cam = assert(render_fx.create_render_camera({camera_key="demo",pos=pos,rot={x=0,y=0,z=0,w=1},fov_deg=70,width=128,height=128,update_hz=10}))
    local pass = assert(render_fx.register_post_shader({shader_key="color",wgsl_source="fn mod_post(uv:vec2f,scene:vec4f,u:ModPostUniforms)->vec4f { return scene; }"}))
    assert(not render_fx.set_camera_post_shader(pass, cam))
    assert(render_fx.set_camera_post_shader(cam, pass))
    assert(render_fx.bind_render_camera_to_mesh(cam, "pipboy-screen"))
    assert(pipboy.capture_input(true))
    assert(input.register_action("zoom", "MouseWheelUp"))
    assert(input.set_bind_consumed("zoom", true))
    assert(input_camera.add_camera_trauma(0.3,0.25))
    assert(not input_camera.add_camera_trauma(2,0.25))
    assert(input_camera.set_time_scale_layer("slow",0.25,0.5))
    assert(not input_camera.set_time_scale_layer("slow",0,0))
    local tint = {r=1,g=0.5,b=0,a=1}
    assert(hud_overlay.draw_line({x=0.1,y=0.2,x2=0.7,y2=0.8,color=tint}))
    assert(hud_overlay.draw_circle({x=0.5,y=0.5,radius=24,color=tint}))
    assert(not hud_overlay.draw_circle({x=0.5,y=0.5,radius=-1,color=tint}))
    assert(hud_overlay.draw_image({asset="assets/test.png",x=0.5,y=0.5,w=0.1,h=0.1}))
    assert(animations.attach_prop_to_bone(20,"Weapon","assets/test.nif",{translation=pos},true))
    assert(not animations.attach_prop_to_bone(0x106,"Weapon","assets/test.nif",{translation=pos},true))
end
function on_event(kind, data)
    if kind == "pipboy-input" and data.action == "accept" then
        assert(hud_overlay.set_vanilla_hud_hidden("crosshair",true))
    end
end
"##));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 42, Duration::ZERO).unwrap();
    let fx = RecordingPhase3cHost::new();
    let hud = Arc::new(RecordingPhase2b1Host::default());
    let input = Arc::new(RecordingPhase2bHost::default());
    host.set_phase3c_host(fx.clone()).unwrap();
    host.set_phase2b_host(input.clone()).unwrap();
    host.set_phase2b1_host(hud.clone()).unwrap();
    host.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    let owner = host.scope_owner("display-test", crate::modifiers::TierKind::Gameplay).unwrap();
    host.pipboy_input(&mut game, &owner, "accept");
    let actions = fx.snapshot();
    assert!(actions.iter().any(|a| matches!(a, Phase3cAction::Command { command: Phase3cCommand::CameraShader { .. }, .. })));
    assert!(actions.iter().any(|a| matches!(a, Phase3cAction::Command { command: Phase3cCommand::HudHidden { element: "crosshair", hidden: true }, .. })));
    assert_eq!(hud.commands().iter().filter(|c| matches!(c, Phase2b1Command::DrawStroke { .. })).count(), 2);
    assert!(input.commands().iter().any(|c| matches!(c, Phase2bCommand::AttachPropToBone { first_person: true, .. })));
}

#[test]
fn viewmodel_offsets_and_script_call_follow_manifest_grants() {
    use crate::phase3c::ViewmodelOffset;
    let fixture = WorldFixture::new();
    let tmp = tempdir().unwrap();
    for api in ["0.1", "0.2", "0.3", "0.3.1"] {
        let src = match api {
            "0.1" => "function on_init() assert(script.call == nil) end",
            "0.3.1" => r#"
function on_init()
    local k = "shoulder"
    local offset = {x=1.25,y=-3,z=2}
    assert(not input_camera.set_viewmodel_offset_layer(k,{offset=offset,blend=1.1}))
    assert(not input_camera.set_viewmodel_offset_layer(k,{offset={x=129,y=0,z=0}}))
    assert(not camera.set_viewmodel_offset_layer(k,{offset=offset,rotation_deg={x=0,y=181,z=0}}))
    assert(not camera.clear_viewmodel_offset_layer(k))
    assert(input_camera.set_viewmodel_offset_layer(k,{offset=offset}))
    assert(camera.set_viewmodel_offset_layer(k,{offset=offset,rotation_deg={x=0,y=10,z=-20},blend=0.5}))
    assert(input_camera.clear_viewmodel_offset_layer(k))
    assert(not input_camera.clear_viewmodel_offset_layer(k))
    assert(not pcall(script.call, "TogglePipBoy", nil, {"bad"}))
    assert(not pcall(script.call, "TogglePipBoy", nil, {1003,1002}))
    assert(not pcall(script.call, "TogglePipBoy", nil, {1003.5}))
    assert(not pcall(script.call, "ExitGameAlt", nil, {}))
    script.call("TogglePipBoy", nil, {1003})
end"#,
            _ => r#"function on_init() script.call("TogglePipBoy", nil, {1003}) end"#,
        };
        let perms = if api == "0.3.1" { r#""game.write", "script.functions", "input.bind""# } else { r#""game.write""# };
        let pkg = write_p3c_package(tmp.path(), "pose-test", api, perms, GuestKind::Luau, Some(src));
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fx = RecordingPhase3cHost::new();
        host.set_phase3c_host(fx.clone()).unwrap();
        let mut game = fixture.game();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap_or_else(|err| panic!("api {api}: {err:#}"));
        if api == "0.1" {
            assert!(game.pipboy_requests.is_empty());
        } else {
            assert_eq!(game.pipboy_requests.len(), 1, "api {api}");
            assert_eq!(game.pipboy_requests[0].open, Some(1003));
        }
        if api == "0.3.1" {
            let specs: Vec<_> = fx.snapshot().into_iter().filter_map(|a| match a {
                Phase3cAction::Command { command: Phase3cCommand::ViewmodelOffset { layer, spec }, .. } => {
                    assert_eq!(layer.as_str(), "shoulder");
                    Some(spec)
                }
                _ => None,
            }).collect();
            let offset = [1.25, -3.0, 2.0];
            assert_eq!(specs, [
                Some(ViewmodelOffset { offset, rotation_deg: [0.0; 3], blend: 1.0 }),
                Some(ViewmodelOffset { offset, rotation_deg: [0.0, 10.0, -20.0], blend: 0.5 }),
                None,
            ]);
        }
    }
    let pkg = write_p3c_package(tmp.path(), "pose-denied", "0.3.1", r#""script.functions""#, GuestKind::Luau, Some(r#"
function on_init()
    assert(type(script.call) == "function")
    assert(not pcall(script.call, "TogglePipBoy", nil, {1003}))
    local ok, err = input_camera.set_viewmodel_offset_layer("test", {offset={x=1,y=0,z=0}})
    assert(not ok and err.code == "denied")
end"#));
    let mut game = fixture.game();
    Host::new(None, 7, Duration::ZERO).unwrap()
        .load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    assert!(game.pipboy_requests.is_empty());
}
