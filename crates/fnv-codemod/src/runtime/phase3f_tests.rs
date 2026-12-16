//! API 0.3 Pillar 6 (Phase 3F) runtime verification:
//! 2-way `Rust == Luau` parity for `ui-menus` (`ui.menus`),
//! `api = "0.1"` / `api = "0.2"` non-leak in Luau, capability gating,
//! `events_v03_mask` `ui-menu` routing & cross-mod owner isolation,
//! panel/widget/preview quotas (including idempotent upsert without double-counting),
//! trap rollback, `OwnerRetired`/`RetireReason::Restore` cleanup, and strict Luau type checks.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase3f::{Phase3fAction, Phase3fCommand, Phase3fHost, UiMenuEvent, UiMenuEventKind};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3fHost {
    actions: Mutex<Vec<Phase3fAction>>,
    panels: Mutex<BTreeMap<(OwnerScope, HandleToken), BTreeMap<String, bool>>>,
    events: Mutex<Vec<UiMenuEvent>>,
    finished: Mutex<Vec<(OwnerScope, HandleToken)>>,
}

impl RecordingPhase3fHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn commands(&self) -> Vec<Phase3fCommand> {
        self.actions
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                Phase3fAction::Command { command, .. } => Some(command.clone()),
                Phase3fAction::Scope(_) => None,
            })
            .collect()
    }

    fn snapshot(&self) -> Vec<Phase3fAction> {
        self.actions.lock().unwrap().clone()
    }

    fn push_event(&self, ev: UiMenuEvent) {
        self.events.lock().unwrap().push(ev);
    }
}

impl Phase3fHost for RecordingPhase3fHost {
    fn apply_actions(&self, actions: &[Phase3fAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
        let mut panels = self.panels.lock().unwrap();
        for action in actions {
            match action {
                Phase3fAction::Command { owner, command } => match command {
                    Phase3fCommand::CreatePanel { token, .. } => {
                        panels.insert((owner.clone(), *token), BTreeMap::new());
                    }
                    Phase3fCommand::UpsertWidget { token, widget } => {
                        if let Some(w) = panels.get_mut(&(owner.clone(), *token)) {
                            w.insert(widget.widget_id.clone(), widget.kind.is_preview_3d());
                        }
                    }
                    Phase3fCommand::RemoveWidget { token, widget_id } => {
                        if let Some(w) = panels.get_mut(&(owner.clone(), *token)) {
                            w.remove(widget_id);
                        }
                    }
                    Phase3fCommand::DestroyPanel { token } => {
                        panels.remove(&(owner.clone(), *token));
                    }
                    Phase3fCommand::SetPanelVisible { .. }
                    | Phase3fCommand::SetWidgetValue { .. } => {}
                },
                Phase3fAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    panels.retain(|(o, _), _| o != owner);
                }
                Phase3fAction::Scope(_) => {}
            }
        }
    }

    fn panel_widget_count(&self, owner: &OwnerScope, token: HandleToken) -> usize {
        self.panels
            .lock()
            .unwrap()
            .get(&(owner.clone(), token))
            .map_or(0, BTreeMap::len)
    }

    fn panel_widget_info(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        widget_id: &str,
    ) -> Option<bool> {
        self.panels
            .lock()
            .unwrap()
            .get(&(owner.clone(), token))
            .and_then(|w| w.get(widget_id).copied())
    }

    fn panel_preview_count(&self, owner: &OwnerScope, token: HandleToken) -> usize {
        self.panels
            .lock()
            .unwrap()
            .get(&(owner.clone(), token))
            .map_or(0, |w| w.values().filter(|&&p| p).count())
    }

    fn global_preview_count(&self) -> usize {
        self.panels
            .lock()
            .unwrap()
            .values()
            .map(|w| w.values().filter(|&&p| p).count())
            .sum()
    }

    fn drain_events(&self) -> Vec<UiMenuEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut *self.finished.lock().unwrap())
    }
}

#[derive(Clone, Copy)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p6_package(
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
            let fixture_wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/rust-sdk-v03-p6/p6_fixture.wasm");
            let wasm = std::fs::read(&fixture_wasm).expect("p6_fixture.wasm must be built");
            std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
            r#"component = "mod.wasm""#
        }
        GuestKind::Luau => {
            std::fs::write(mod_dir.join("mod.luau"), inline_source.unwrap()).unwrap();
            "runtime = \"luau\"\nscripts = [\"mod.luau\"]"
        }
    };
    let manifest = format!(
        r#"
id = "{id}"
name = "P6 {id}"
version = "0.3.0"
api = "{api}"
{entry_line}
authors = ["Test"]
license = "MIT"
description = "Phase 3F ui-menus test"
permissions = [{perms}]
function-prefix = "P6_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn is_alive(host: &Host, id: &str) -> bool {
    host.mods.iter().any(|m| m.id == id && m.gameplay.is_some())
}

fn run_pkg(
    tmp: &std::path::Path,
    pkg: Package,
) -> (Host, Arc<RecordingPhase3fHost>, WorldFixture) {
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = RecordingPhase3fHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3f_host(Arc::clone(&rec) as Arc<dyn Phase3fHost>)
        .unwrap();
    host.load_package_in_game(&pkg, tmp, None, &mut game)
        .unwrap();
    (host, rec, fixture)
}

#[test]
fn two_way_parity_rust_luau_emit_identical_commands() {
    let luau_script = r#"
function on_init()
    events_v03.subscribe("ui-menu")
    local panel = assert(ui_menus.create_panel({
        panel_key = "parity_panel",
        title = "Cyberware Parity",
        x = 0.1, y = 0.1, w = 0.8, h = 0.8,
        modal = true,
        layout = "grid",
        grid_columns = 2,
        bg_color = { r = 0.05, g = 0.06, b = 0.09, a = 0.95 },
        border_color = { r = 0.95, g = 0.68, b = 0.22, a = 1.0 },
        accent_color = { r = 0.22, g = 0.85, b = 0.95, a = 1.0 },
        visible = true,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "tabs", kind = "tabs", order = 0, grid_span = 2,
        labels = { "Loadout", "Implants" }, active_index = 0,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "hdr", kind = "label", parent_tab = 0, order = 1, grid_span = 1,
        text = "System Ready", font_size = 16.0,
        color = { r = 0.95, g = 0.95, b = 0.92, a = 1.0 }, align = "left",
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "apply_btn", kind = "button", parent_tab = 0, order = 2, grid_span = 1,
        label = "Apply", enabled = true, accent = true,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "voltage", kind = "slider", parent_tab = 0, order = 3, grid_span = 1,
        label = "Voltage", min = 0.0, max = 100.0, step = 5.0, value = 70.0,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "boost", kind = "toggle", parent_tab = 0, order = 4, grid_span = 1,
        label = "Reflex Boost", checked = true,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "profile", kind = "text-input", parent_tab = 0, order = 5, grid_span = 1,
        label = "Profile", placeholder = "Enter name", text = "UNIT-06", max_len = 32,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "implants_list", kind = "scroll-list", parent_tab = 0, order = 6, grid_span = 1,
        items = { { id = "optic_mk2", label = "Optic Lens Mk.II", sublabel = "+15% Crit", badge = "MK2" } },
        selected_id = "optic_mk2", max_height_px = 160.0,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "inv_grid", kind = "inventory-grid", parent_tab = 0, order = 7, grid_span = 2,
        cols = 4, rows = 2,
        slots = { { index = 0, item_id = "core_v3", label = "Neuro Core", count = 1 } },
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "core_preview", kind = "preview-3d", parent_tab = 0, order = 8, grid_span = 1,
        asset_path = "assets/cyberware_core.glb",
        width_px = 256, height_px = 256,
        yaw_deg = 25.0, pitch_deg = 12.0, zoom = 1.1, auto_spin_deg_per_sec = 30.0,
        bg_color = { r = 0.04, g = 0.05, b = 0.08, a = 1.0 },
    }))
    assert(ui_menus.set_widget_value(panel, "voltage", { kind = "slider", value = 75.0 }))
    assert(ui_menus.set_widget_value(panel, "core_preview", { kind = "preview-angles", yaw_deg = 45.0, pitch_deg = 15.0, zoom = 1.25 }))
    assert(ui_menus.remove_widget(panel, "hdr"))
    assert(ui_menus.set_panel_visible(panel, false))
    assert(ui_menus.set_panel_visible(panel, true))
    assert(ui_menus.destroy_panel(panel))
end
"#;

    let tmp = tempdir().unwrap();
    let rust_pkg = write_p6_package(tmp.path(), "p6-rust", "0.3", r#""ui.menus", "events""#, GuestKind::Rust, None);
    let luau_pkg = write_p6_package(tmp.path(), "p6-luau", "0.3", r#""ui.menus", "events""#, GuestKind::Luau, Some(luau_script));

    let (_h_r, rec_r, _f_r) = run_pkg(tmp.path(), rust_pkg);
    let (_h_l, rec_l, _f_l) = run_pkg(tmp.path(), luau_pkg);

    let rust_cmds = rec_r.commands();
    let luau_cmds = rec_l.commands();
    assert_eq!(rust_cmds.len(), 16, "expected 16 ui-menus commands");
    assert_eq!(rust_cmds, luau_cmds, "Rust vs Luau parity mismatch");
}

#[test]
fn api_01_and_02_never_leak_ui_menus_in_luau() {
    for api in ["0.1", "0.2"] {
        let tmp = tempdir().unwrap();
        let luau_pkg = write_p6_package(
            tmp.path(),
            "luau-old",
            api,
            "",
            GuestKind::Luau,
            Some("function on_init() assert(ui_menus == nil, 'ui_menus leaked to old api') end"),
        );
        let (h_l, _, _) = run_pkg(tmp.path(), luau_pkg);
        assert!(is_alive(&h_l, "luau-old"), "luau api {api} failed/leaked");
    }
}

#[test]
fn capability_gating_denies_ui_menus_without_permission() {
    let tmp = tempdir().unwrap();
    let pkg = write_p6_package(
        tmp.path(),
        "no-cap",
        "0.3",
        r#""events""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local p, err = ui_menus.create_panel({
        panel_key = "blocked", x = 0.1, y = 0.1, w = 0.5, h = 0.5,
    })
    assert(p == nil and err ~= nil and err.code == "denied", "expected denied")
end
"#,
        ),
    );
    let (host, rec, _) = run_pkg(tmp.path(), pkg);
    assert!(is_alive(&host, "no-cap"));
    assert!(rec.commands().is_empty());
}

#[test]
fn ui_menu_events_route_strictly_to_owner_and_respect_mask() {
    let tmp = tempdir().unwrap();
    let owner_pkg = write_p6_package(
        tmp.path(),
        "owner-mod",
        "0.3",
        r#""ui.menus", "events""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    events_v03.subscribe("ui-menu")
    local p = assert(ui_menus.create_panel({ panel_key = "p1", x = 0.1, y = 0.1, w = 0.5, h = 0.5 }))
    assert(ui_menus.upsert_widget(p, { widget_id = "btn", kind = "button", label = "Go" }))
end
function on_event_v03(ev)
    if ev.kind == "ui-menu" then
        assert(ev.panel_key == "p1" and ev.widget_id == "btn" and ev.event_kind == "clicked")
        assert(ui_menus.set_widget_value(ev.panel, "btn", { kind = "text", value = "Done" }))
    end
end
"#,
        ),
    );
    let other_pkg = write_p6_package(
        tmp.path(),
        "other-mod",
        "0.3",
        r#""ui.menus", "events""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    events_v03.subscribe("ui-menu")
end
function on_event_v03(ev)
    if ev.kind == "ui-menu" then
        error("cross-mod ui-menu event leak!")
    end
end
"#,
        ),
    );

    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = RecordingPhase3fHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3f_host(Arc::clone(&rec) as Arc<dyn Phase3fHost>)
        .unwrap();
    host.load_package_in_game(&owner_pkg, tmp.path(), None, &mut game)
        .unwrap();
    host.load_package_in_game(&other_pkg, tmp.path(), None, &mut game)
        .unwrap();

    let panel_tok = rec
        .commands()
        .iter()
        .find_map(|c| match c {
            Phase3fCommand::CreatePanel { token, .. } => Some(token.get()),
            _ => None,
        })
        .unwrap();
    rec.push_event(UiMenuEvent {
        target_mod_id: "owner-mod".into(),
        panel_token: panel_tok,
        panel_key: "p1".into(),
        widget_id: "btn".into(),
        kind: UiMenuEventKind::Clicked,
        int_value: 1,
        float_value: 0.0,
        text_value: "Go".into(),
        from_slot: 0,
        to_slot: 0,
    });
    host.drain_phase3f_events(Some(&mut game));
    assert!(is_alive(&host, "owner-mod"));
    assert!(is_alive(&host, "other-mod"));
    assert!(rec
        .commands()
        .iter()
        .any(|c| matches!(c, Phase3fCommand::SetWidgetValue { widget_id, .. } if widget_id == "btn")));
}

#[test]
fn quotas_idempotent_upsert_trap_rollback_and_retire_cleanup() {
    let tmp = tempdir().unwrap();
    let quota_pkg = write_p6_package(
        tmp.path(),
        "quota-mod",
        "0.3",
        r#""ui.menus""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local p = assert(ui_menus.create_panel({ panel_key = "q", x = 0.1, y = 0.1, w = 0.5, h = 0.5 }))
    assert(ui_menus.upsert_widget(p, { widget_id = "p1", kind = "preview-3d", asset_path = "assets/a.glb" }))
    assert(ui_menus.upsert_widget(p, { widget_id = "p2", kind = "preview-3d", asset_path = "assets/b.glb" }))
    assert(ui_menus.upsert_widget(p, { widget_id = "p1", kind = "preview-3d", asset_path = "assets/a.glb", yaw_deg = 45.0 }))
    local ok3, err3 = ui_menus.upsert_widget(p, { widget_id = "p3", kind = "preview-3d", asset_path = "assets/c.glb" })
    assert(ok3 == nil and err3 ~= nil and err3.code == "failed")
    for i = 2, 8 do
        assert(ui_menus.create_panel({ panel_key = "p" .. tostring(i), x = 0.1, y = 0.1, w = 0.4, h = 0.4 }))
    end
    local p9, err9 = ui_menus.create_panel({ panel_key = "p9", x = 0.1, y = 0.1, w = 0.4, h = 0.4 })
    assert(p9 == nil and err9 ~= nil and err9.code == "failed")
end
"#,
        ),
    );
    let trap_pkg = write_p6_package(
        tmp.path(),
        "trap-mod",
        "0.3",
        r#""ui.menus""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    assert(ui_menus.create_panel({ panel_key = "rolled_back", x = 0.1, y = 0.1, w = 0.5, h = 0.5 }))
    error("boom after create_panel")
end
"#,
        ),
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = RecordingPhase3fHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3f_host(Arc::clone(&rec) as Arc<dyn Phase3fHost>)
        .unwrap();
    host.load_package_in_game(&quota_pkg, tmp.path(), None, &mut game)
        .unwrap();
    let _ = host.load_package_in_game(&trap_pkg, tmp.path(), None, &mut game);
    assert!(is_alive(&host, "quota-mod"));
    assert!(!rec.commands().iter().any(|c| matches!(
        c,
        Phase3fCommand::CreatePanel { spec, .. } if spec.panel_key == "rolled_back"
    )));
    host.restore(Default::default()).unwrap();
    assert!(rec.snapshot().iter().any(|a| matches!(
        a,
        Phase3fAction::Scope(ScopeEvent::OwnerRetired { reason: RetireReason::Restore, .. })
    )));
}

#[test]
fn strict_luau_type_and_nan_validation() {
    let tmp = tempdir().unwrap();
    let pkg = write_p6_package(
        tmp.path(),
        "luau-bad",
        "0.3",
        r#""ui.menus""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local ok_nan, err_nan = pcall(function()
        return ui_menus.create_panel({ panel_key = "bad", x = 0/0, y = 0.1, w = 0.5, h = 0.5 })
    end)
    assert(not ok_nan or err_nan == nil, "expected NaN rejection")

    local p = assert(ui_menus.create_panel({ panel_key = "ok", x = 0.1, y = 0.1, w = 0.5, h = 0.5 }))
    local ok_call, res_path, err_path = pcall(function()
        return ui_menus.upsert_widget(p, { widget_id = "badp", kind = "preview-3d", asset_path = "../escape.glb" })
    end)
    assert(not ok_call or (res_path == nil and err_path ~= nil), "expected path traversal rejection")
end
"#,
        ),
    );
    let (host, _, _) = run_pkg(tmp.path(), pkg);
    assert!(is_alive(&host, "luau-bad"));
}

#[test]
fn luau_script_permissions_preflight_rejects_ungranted_ui_menus() {
    let tmp = tempdir().unwrap();
    let mod_dir = tmp.path().join("CodeMods").join("p6-preflight");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("mod.luau"), "function on_init() end\n").unwrap();
    std::fs::write(
        mod_dir.join("codemod.toml"),
        r#"
id = "p6-preflight"
name = "P6 Preflight"
version = "0.3.0"
api = "0.3"
runtime = "luau"
scripts = ["mod.luau"]
authors = ["Test"]
license = "MIT"
description = "Phase 3F script-permissions preflight test"
permissions = ["events"]
script-permissions = ["events", "ui.menus"]
function-prefix = "P6Pre_"
"#,
    )
    .unwrap();
    let pkg = Package::open(&mod_dir).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let err = host
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_err();
    assert!(
        err.to_string().contains("ui.menus"),
        "expected missing ui.menus in preflight error, got: {err:#}"
    );
}
