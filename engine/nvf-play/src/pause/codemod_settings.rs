//! Package rows in the Code Mods tab. Only these rows belong to codemods.ini.

use super::*;
use crate::codemods::{self, config_value_text, Launch};
use fnv_codemod::{ConfigKey, ConfigValue};

pub(super) use crate::settings_view::CODE_MODS_TAB as TAB;
pub(super) const SCOPE: SettingsScope = SettingsScope::Tab(TAB);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Panel {
    modal: Option<Modal>,
    status: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Modal {
    Permission {
        id: String,
        permissions: String,
        confirm: bool,
    },
    NetworkApproval {
        id: String,
        hosts: String,
        signature: String,
        confirm: bool,
    },
    Edit {
        id: String,
        key: String,
        value: String,
        confirm: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    id: String,
    key: Option<String>,
    label: String,
    detail: String,
    value: String,
    kind: Kind,
    available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Package { enabled: bool },
    NetworkApproval { approved: bool },
    Bool,
    Text,
    Int,
    Float,
}

fn row_kind(key: &ConfigKey) -> (Kind, &'static str) {
    match key.default {
        ConfigValue::Bool(_) => (Kind::Bool, "Boolean"),
        ConfigValue::Text(_) => (Kind::Text, "Text"),
        ConfigValue::Int(_) => (Kind::Int, "Integer"),
        ConfigValue::Float(_) => (Kind::Float, "Decimal"),
    }
}

pub(super) fn rows(launch: &Launch) -> Vec<Row> {
    let mut rows = Vec::new();
    for (id, package) in launch.packages() {
        let enabled = launch.enabled(id);
        let permissions = codemods::permissions(package);
        let authors = package.manifest.authors.join(", ");
        let shown_permissions = if permissions.is_empty() {
            tr("None")
        } else {
            &permissions
        };
        let mut detail = fnv_util::words::trf(
            "Author: {author}. Permissions: {permissions}.",
            &[("author", &authors), ("permissions", &shown_permissions)],
        );
        if let Some(reason) = launch.disabled_reason(id) {
            detail.push_str(&format!(" {reason}"));
        }
        rows.push(Row {
            id: id.into(),
            key: None,
            label: format!("{id} {}", package.manifest.version),
            detail,
            value: tr(if enabled { "On" } else { "Off" }).into(),
            kind: Kind::Package { enabled },
            available: launch.can_toggle(id),
        });
        if enabled {
            if let Some(hosts) = launch.network_hosts_display(id) {
                let approved = launch.network_approved(id);
                rows.push(Row {
                    id: id.into(),
                    key: None,
                    label: "Network access".into(),
                    detail: format!("Off by default. Allowed hosts: {hosts}"),
                    value: tr(if approved { "On" } else { "Off" }).into(),
                    kind: Kind::NetworkApproval { approved },
                    available: launch.can_toggle(id),
                });
            }
            for (key, setting) in launch
                .schema(id)
                .into_iter()
                .flat_map(|schema| &schema.keys)
            {
                let (kind, name) = row_kind(setting);
                let mut detail = tr(name).to_owned();
                if let Some(min) = &setting.min {
                    detail.push_str(&format!("  {} {}", tr("Minimum"), config_value_text(min)));
                }
                if let Some(max) = &setting.max {
                    detail.push_str(&format!("  {} {}", tr("Maximum"), config_value_text(max)));
                }
                if let Some(description) = &setting.description {
                    detail.push_str(" · ");
                    detail.push_str(description);
                }
                if setting.restart_required {
                    detail.push_str(" · ");
                    detail.push_str(tr("Restart required"));
                }
                let label = setting.label.clone().unwrap_or_else(|| key.clone());
                rows.push(Row {
                    id: id.into(),
                    key: Some(key.clone()),
                    label,
                    detail,
                    value: launch.configurable_value(id, key, setting),
                    kind,
                    available: launch.can_configure(id),
                });
            }
        }
    }
    rows
}

impl Panel {
    pub(super) fn editing(&self) -> bool {
        matches!(self.modal, Some(Modal::Edit { .. }))
    }

    pub(super) fn modal_open(&self) -> bool { self.modal.is_some() }

    pub(super) fn activate_row(&mut self, launch: &Launch, i: usize, commands: &mut Commands) {
        if let Some(row) = rows(launch).get(i).filter(|row| row.available) {
            self.status = None;
            self.activate(launch, row, commands);
        }
    }

    pub(super) fn note(&self, row: &Row) -> String {
        let mut note = row.detail.clone();
        if let Some(status) = self.status {
            note.push('\n');
            note.push_str(tr(status));
        }
        note
    }

    fn activate(&mut self, launch: &Launch, row: &Row, commands: &mut Commands) {
        let id = row.id.clone();
        match row.kind {
            Kind::Package { enabled: false } => {
                let permissions = launch
                    .packages()
                    .find(|(name, _)| *name == id)
                    .map_or_else(String::new, |(_, package)| codemods::permissions(package));
                self.modal = Some(Modal::Permission {
                    id,
                    permissions,
                    confirm: false,
                });
            }
            Kind::Package { enabled: true } => queue_enable(commands, id, None),
            Kind::NetworkApproval { approved: false } => {
                if let (Some(hosts), Some(signature)) = (
                    launch.network_hosts_display(&id),
                    launch.network_approval_signature(&id),
                ) {
                    self.modal = Some(Modal::NetworkApproval {
                        id,
                        hosts,
                        signature,
                        confirm: false,
                    });
                }
            }
            Kind::NetworkApproval { approved: true } => queue_network_approval(commands, id, None),
            Kind::Bool => {
                queue_config(
                    commands,
                    id,
                    row.key.clone().unwrap(),
                    (row.value != "true").to_string(),
                );
            }
            Kind::Text | Kind::Int | Kind::Float => {
                self.modal = Some(Modal::Edit {
                    id,
                    key: row.key.clone().unwrap(),
                    value: row.value.clone(),
                    confirm: true,
                });
            }
        }
    }

    pub(super) fn modal_input(
        &mut self,
        pressed: &Pressed,
        clicked: Option<PauseButton>,
        typed: &[SearchKey],
        commands: &mut Commands,
    ) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        let confirm = match &mut modal {
            Modal::Permission { confirm, .. } | Modal::NetworkApproval { confirm, .. } => confirm,
            Modal::Edit { value, confirm, .. } => {
                for key in typed {
                    match key {
                        SearchKey::Text(text) if value.len() + text.len() <= 4096 => {
                            value.push_str(text)
                        }
                        SearchKey::Backspace => {
                            value.pop();
                        }
                        _ => {}
                    }
                }
                confirm
            }
        };
        let answer = match clicked {
            Some(PauseButton::CodeModsAnswer(answer)) => Some(answer),
            _ if pressed.just(KeyCode::Escape) => Some(false),
            _ if pressed.any([KeyCode::Enter, KeyCode::NumpadEnter]) => Some(*confirm),
            _ if pressed.any([KeyCode::Tab, KeyCode::ArrowLeft, KeyCode::ArrowRight]) => {
                *confirm = !*confirm;
                None
            }
            _ => None,
        };
        match (answer, modal) {
            (None, modal) => self.modal = Some(modal),
            (Some(false), _) => {}
            (
                Some(true),
                Modal::Permission {
                    id, permissions, ..
                },
            ) => queue_enable(commands, id, Some(permissions)),
            (
                Some(true),
                Modal::NetworkApproval { id, signature, .. },
            ) => queue_network_approval(commands, id, Some(signature)),
            (Some(true), Modal::Edit { id, key, value, .. }) => {
                queue_config(commands, id, key, value)
            }
        }
    }
}

fn queue_enable(commands: &mut Commands, id: String, approved: Option<String>) {
    commands.queue(move |world: &mut World| {
        let result = world
            .resource_mut::<Launch>()
            .set_enabled(&id, approved.as_deref());
        let applied = result.is_ok() && codemods::sync_live_session(world);
        let message = if applied {
            "Code mod selection applied."
        } else {
            "Code mod selection applies on the next game load or new game."
        };
        report(world, result, message);
    });
}

pub(super) fn queue_config(commands: &mut Commands, id: String, key: String, value: String) {
    commands.queue(move |world: &mut World| {
        let result = codemods::change_config(world, &id, &key, &value);
        report(world, result, "Code mod setting saved.");
    });
}

fn queue_network_approval(commands: &mut Commands, id: String, signature: Option<String>) {
    commands.queue(move |world: &mut World| {
        let result = world
            .resource_mut::<Launch>()
            .set_network_approved(&id, signature.as_deref());
        report(world, result, "Code mod setting saved.");
    });
}

fn report(world: &mut World, result: std::io::Result<()>, success: &'static str) {
    let status = match result {
        Ok(()) => success,
        Err(error) => {
            warn!("codemod[settings]: {error}");
            "Could not save the code mod change. Check the setting's type and bounds."
        }
    };
    world.resource_mut::<PauseView>().code_mods.status = Some(status);
}

pub(super) fn draw_row(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, row: &Row, i: usize, y: f32, selected: bool) {
    let value = match row.kind {
        Kind::Bool => tr(if row.value == "true" { "On" } else { "Off" }),
        _ => &row.value,
    };
    let value_room = (lb.width * 0.36).max(1.0);
    let value = fit_text(|t| f.entry.font.width(t), value, value_room);
    let label = fit_text(
        |t| f.entry.font.width(t),
        &row.label,
        lb.width - value_room - 32.0,
    );
    let shade = color(if row.available {
        Shade::Bright
    } else {
        Shade::Dim
    });
    let node = boxed(
        from_middle(lb.left, y, lb.width, OPTION_ROW),
        selected,
    );
    root.spawn((Button, PauseButton::Row(RowId::Package(i)), node))
        .with_children(|r| {
            sm_text(r, &f.entry, &label, 10.0, BASE, shade);
            sm_text(
                r,
                &f.entry,
                &value,
                lb.width - 10.0 - f.entry.font.width(&value),
                BASE,
                shade,
            );
        });
}

pub(super) fn draw_prompt(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, panel: &Panel) {
    if let Some(modal) = &panel.modal {
        draw_modal(root, f, lb, modal);
    }
}

fn draw_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, modal: &Modal) {
    let (title, value, verb, confirm) = match modal {
        Modal::Permission {
            id,
            permissions,
            confirm,
        } => (
            fnv_util::words::trf("Allow permissions for {mod}?", &[("mod", id)]),
            if permissions.is_empty() {
                tr("None").to_owned()
            } else {
                permissions.clone()
            },
            tr("Enable code mod"),
            *confirm,
        ),
        Modal::NetworkApproval {
            id,
            hosts,
            confirm,
            ..
        } => (
            fnv_util::words::trf("Allow permissions for {mod}?", &[("mod", id)]),
            format!("Network hosts: {hosts}"),
            tr("Save"),
            *confirm,
        ),
        Modal::Edit {
            key,
            value,
            confirm,
            ..
        } => (key.clone(), format!("{value}|"), tr("Save"), *confirm),
    };
    let width = lb.width.min(640.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 260.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        crate::interface::over_spread_view(full(), crate::interface::MIDDLE, true),
        BackgroundColor(Color::BLACK.with_alpha(0.6)),
        Button,
        GlobalZIndex(112),
    ));
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BorderColor::all(border),
        BackgroundColor(Color::BLACK),
        GlobalZIndex(113),
    ))
    .with_children(|b| {
        let title = fit_text(|t| f.entry.font.width(t), &title, width - 32.0);
        sm_text(b, &f.entry, &title, 16.0, 40.0, color(Shade::Bright));
        for (i, line) in note_wrapped(&f.small.font, &value, width - 32.0)
            .into_iter()
            .take(5)
            .enumerate()
        {
            crate::interface::set_line(
                b,
                &f.small,
                &line,
                16.0,
                78.0 + NOTE_STEP * i as f32,
                color(Shade::Bright),
            );
        }
        let bw = (width - 48.0) / 2.0;
        for (text, answer, x) in [(verb, true, 16.0), (tr("Cancel"), false, width - bw - 16.0)] {
            b.spawn((
                Button,
                PauseButton::CodeModsAnswer(answer),
                boxed(at(x, height - ITEM - 12.0, bw, ITEM), confirm == answer),
            ))
            .with_children(|r| {
                sm_text(
                    r,
                    &f.entry,
                    &fit_text(|t| f.entry.font.width(t), text, bw - 20.0),
                    10.0,
                    BASE,
                    color(Shade::Bright),
                )
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemods::m3b_tests::{discover, installed};
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn pause_two_new_guests_record_callback_event_and_queued_order() {
        use crate::codemods::{self, m3b_tests::script_app, Saved, Session};
        use crate::script::ScriptState;
        use fnv_codemod::modifiers::TierKind;
        use fnv_game::code_mod::Event;
        use fnv_sim::FormId;
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        for (id, callback, loaded, cell) in [
            ("a-survivor", "8", "9", "1"),
            ("b-new", "2", "5", "4"),
            ("c-new", "3", "6", "7"),
        ] {
            let source = include_str!("../codemods/live_order.wat")
                .replace("__OPEN__", "0").replace("__CB__", callback)
                .replace("__EV__", loaded).replace("__CELL__", cell);
            installed(&home, id, &["events", "ui", "config", "save"], &wat::parse_str(source).unwrap());
        }
        let mut launch = discover(&home);
        launch.set_enabled("a-survivor", Some("config, events, save, ui")).unwrap();
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        let globals = rt.game.ui_tree.globals();
        rt.game.ui_tree.set_trait(globals, "x", fnv_ui::Value::Num(0.0));
        rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
        let host = codemods::visual_host(&script).unwrap();
        let survivor = host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay);
        assert!(survivor.is_some(), "{:?}", codemods::console_command(script.rt.as_mut().unwrap(), "codemods", &[]));
        let survivor = survivor.unwrap();
        let mut app = script_app(launch, script);
        app.init_resource::<PauseView>();
        let world = app.world_mut();
        // A previously saved selection and the second selection become one plan.
        world.resource_mut::<Launch>().set_enabled("b-new", Some("config, events, save, ui")).unwrap();
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.queue_code_mod_event(
            Event::Cell { cell: FormId(0x1234), attached: true }
        );
        let click = |world: &mut World, button| {
            world.run_system_once(move |mut view: ResMut<PauseView>, launch: Res<Launch>, mut commands: Commands| {
                let keys = ButtonInput::default();
                let pressed = Pressed { keys: &keys, extra: Vec::new() };
                match button {
                    PauseButton::Row(RowId::Package(i)) => view.code_mods.activate_row(&launch, i, &mut commands),
                    _ => view.code_mods.modal_input(&pressed, Some(button), &[], &mut commands),
                }
            }).unwrap();
        };
        click(world, PauseButton::Row(RowId::Package(2)));
        click(world, PauseButton::CodeModsAnswer(true));
        let script = world.resource::<ScriptState>();
        assert_eq!(script.rt.as_ref().unwrap().game.ui_tree.get_float("globals()/x"), Some(2536.0));
        assert_eq!(host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay), Some(survivor));
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.run_code_mod_stage(None));
        });
        assert_eq!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("globals()/x"), Some(2_536_147.0));
    }

    #[test]
    fn pause_toggle_preserves_other_guest_quest_and_initialized_trunk() {
        use crate::codemods::{self, m3b_tests::script_app, Saved, Session};
        use crate::script::ScriptState;
        use fnv_codemod::modifiers::TierKind;
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase2c1::{Phase2c1Action, Phase2c1Command, Phase2c1Host, QuestSpec};
        use fnv_codemod::phase2d::{DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec};
        use fnv_sim::FormId;

        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        for (id, open) in [("a-survivor", false), ("b-toggle", true)] {
            let wasm = wat::parse_str(include_str!("../codemods/live_shutdown.wat")
                .replace("__OPEN__", if open { "1" } else { "0" })).unwrap();
            let folder = installed(&home, id, &["ui", "events", "config", "save"], &wasm);
            std::fs::write(folder.join("config.toml"), "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n").unwrap();
        }
        let quests = crate::codemod_p2c1::Phase2c1Bridge::new();
        let vehicles = crate::codemod_p2d::Phase2dBridge::new();
        let mut launch = discover(&home);
        launch.set_phase2c1_bridge(quests.clone());
        launch.set_phase2d_bridge(vehicles.clone());
        for id in ["a-survivor", "b-toggle"] {
            launch.set_enabled(id, Some("config, events, save, ui")).unwrap();
        }
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        let globals = rt.game.ui_tree.globals();
        rt.game.ui_tree.set_trait(globals, "x", fnv_ui::Value::Num(1.0));
        rt.game.ui_tree.set_trait_str(globals, "string", "original");
        rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
        assert_eq!(rt.game.boxes.len(), 1);
        let host = codemods::visual_host(&script).unwrap();
        let owner = host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay).unwrap();
        let quest = HandleToken::new(100).unwrap();
        quests.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner.clone(), token: quest,
                spec: QuestSpec { quest_key: "quest".into(), title: "Quest".into(), description: "Test".into(), priority: 50, active: true },
            }),
            Phase2c1Action::Command(Phase2c1Command::SetQuestStage {
                owner: owner.clone(), quest_key: "quest".into(), stage: 10, log_entry: None,
            }),
        ]);
        let vehicle = HandleToken::new(101).unwrap();
        vehicles.apply_actions(&[
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::DefineVehicle {
                spec: VehicleSpec { vehicle_key: "buggy".into(), name: "Buggy".into(), asset: "assets/buggy.glb".into(),
                    drive_kind: DriveKind::Wheeled, mass: 900.0, half_extents: [42.0, 84.0, 14.0],
                    com_offset: [0.0; 3], wheels: vec![], seats: vec![], trunk_capacity: Some(250.0), tuning: None },
            }},
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::SpawnVehicle {
                token: vehicle, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::OpenVehicleTrunk { token: vehicle }},
        ]);
        let mut app = script_app(launch, script);
        app.init_resource::<PauseView>().init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>().insert_resource(vehicles.clone());
        let world = app.world_mut();
        world.run_system_once(crate::codemod_p2d::post_physics_vehicles).unwrap();
        let trunk = vehicles.test_trunk_id(vehicle).unwrap();
        world.resource_mut::<crate::sim::SimState>().world.inventory_mut(FormId(trunk)).unwrap().add(FormId(0x1234), 7);
        let check_state = |world: &World| {
            assert_eq!(quests.quests_snapshot()[0].stage, 10);
            let section = vehicles.build_save_section(world.resource::<crate::sim::SimState>()).unwrap();
            assert_eq!(section.vehicles[0].trunk_items[0].item, 0x1234);
            assert_eq!(section.vehicles[0].trunk_items[0].count, 7);
            let host = codemods::visual_host(world.resource::<ScriptState>()).unwrap();
            assert_eq!(host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay), Some(owner.clone()));
        };
        check_state(world);
        let click = |world: &mut World, button| {
            world.run_system_once(move |mut view: ResMut<PauseView>, launch: Res<Launch>, mut commands: Commands| {
                let keys = ButtonInput::default();
                let pressed = Pressed { keys: &keys, extra: Vec::new() };
                match button {
                    PauseButton::Row(RowId::Package(i)) => view.code_mods.activate_row(&launch, i, &mut commands),
                    _ => view.code_mods.modal_input(&pressed, Some(button), &[], &mut commands),
                }
            }).unwrap();
        };
        click(world, PauseButton::Row(RowId::Package(2)));
        assert!(!world.resource::<Launch>().enabled("b-toggle"));
        check_state(world);
        {
            let script = world.resource::<ScriptState>();
            let rt = script.rt.as_ref().unwrap();
            assert!(rt.game.boxes.is_empty());
            let saved = rt.codemods.as_ref().unwrap().snapshot();
            assert_eq!(saved["b-toggle"].storage["shutdown-count"], [1]);
            assert!(!saved["a-survivor"].storage.contains_key("shutdown-count"));
        }
        click(world, PauseButton::Row(RowId::Package(2)));
        click(world, PauseButton::CodeModsAnswer(true));
        assert!(world.resource::<Launch>().enabled("b-toggle"));
        check_state(world);
        let script = world.resource::<ScriptState>();
        let rt = script.rt.as_ref().unwrap();
        assert_eq!(rt.game.boxes.len(), 1);
        assert_eq!(rt.codemods.as_ref().unwrap().snapshot()["b-toggle"].storage["shutdown-count"], [1]);
    }

    #[test]
    fn code_mod_settings_permission_prompt_requires_acceptance_and_tracks_permission_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        let folder = installed(&home, "new-mod", &["ui"], &[]);
        let prefs = home.root.join("codemods.ini");
        let mut world = World::new();
        world.init_resource::<PauseView>();
        world.insert_resource(discover(&home));
        let click = |world: &mut World, button| {
            world
                .run_system_once(
                    move |mut view: ResMut<PauseView>,
                          launch: Res<Launch>,
                          mut commands: Commands| {
                        let keys = ButtonInput::default();
                        let pressed = Pressed {
                            keys: &keys,
                            extra: Vec::new(),
                        };
                        match button {
                    PauseButton::Row(RowId::Package(i)) => view.code_mods.activate_row(&launch, i, &mut commands),
                    _ => view.code_mods.modal_input(&pressed, Some(button), &[], &mut commands),
                }
                    },
                )
                .unwrap();
        };
        click(&mut world, PauseButton::Row(RowId::Package(0)));
        assert!(matches!(&world.resource::<PauseView>().code_mods.modal,
            Some(Modal::Permission { id, permissions, confirm: false }) if id == "new-mod" && permissions == "ui"));
        assert!(!prefs.exists());
        assert!(!world.resource::<Launch>().enabled("new-mod"));
        click(&mut world, PauseButton::CodeModsAnswer(false));
        assert!(!prefs.exists());

        click(&mut world, PauseButton::Row(RowId::Package(0)));
        click(&mut world, PauseButton::CodeModsAnswer(true));
        assert!(std::fs::read_to_string(&prefs)
            .unwrap()
            .contains("[CodeModPermissions]\nnew-mod=ui"));
        assert!(world.resource::<Launch>().enabled("new-mod"));
        assert!(discover(&home).enabled("new-mod"));

        let manifest = folder.join("codemod.toml");
        let text = std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("[\"ui\"]", "[\"ui\", \"config\"]");
        std::fs::write(&manifest, text).unwrap();
        assert!(!discover(&home).enabled("new-mod"));

        click(&mut world, PauseButton::Row(RowId::Package(0)));
        assert!(!world.resource::<Launch>().enabled("new-mod"));
    }

    #[test]
    fn player_settings_and_packages_share_one_tab() {
        use crate::settings::{add_setting, Setting, Settings};
        use crate::settings_view::{project, Folding, Found, Visibility};

        let mut layout = SettingsLayout::default();
        let stock = settings_rail(layout.refresh(&[]), true, SettingsScope::default());
        assert!(!stock.contains(&RailItem::Tab(TAB)));
        assert!(stock.contains(&RailItem::Defaults));

        let temp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(temp.path());
        installed(&home, "asset-pack", &["ui"], &[]);
        let mut app = App::new();
        app.insert_resource(discover(&home));
        add_setting(&mut app, Setting {
            key: "codemod-asset-budget",
            group: TAB,
            label: "Preset",
            note: "",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        });
        let world = app.world();
        let list = world.resource::<Settings>().list();
        let layout = layout.refresh(list);
        let rail = settings_rail(layout, true, SCOPE);
        assert_eq!(rail.iter().filter(|r| **r == RailItem::Tab(TAB)).count(), 1);
        assert!(!rail.contains(&RailItem::Defaults));
        assert_eq!(layout.placement_of(0).unwrap().heading, Some("Asset budget"));
        let entries = project(
            layout, list, SCOPE, &Visibility::of_world(world), &Found::default(), &Folding::default(),
        );
        let rows: Vec<_> = entries.iter().filter_map(|entry| match entry {
            ViewEntry::Row(row) => Some(*row),
            _ => None,
        }).collect();
        assert_eq!(rows, [RowId::Setting(0), RowId::Package(0)]);
    }

    #[test]
    fn network_approval_defaults_off_and_invalidates_when_allow_hosts_change() {
        let temp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(temp.path());
        let folder = home.root.join("codemods").join("net-bridge-mod");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mod.wasm"), b"\0asm\x01\0\0\0").unwrap();
        let manifest_path = folder.join("codemod.toml");
        let write_manifest = |hosts: &str| {
            std::fs::write(
                &manifest_path,
                format!(
                    r#"id = "net-bridge-mod"
name = "Net Bridge"
version = "1.0.0"
api = "0.4"
component = "mod.wasm"
authors = ["Tester"]
license = "MIT"
description = "Tests Pillar 5 opt-in"
permissions = ["net.localhost", "net.http"]
function-prefix = "nb"

[network]
allow_hosts = [{hosts}]
"#
                ),
            )
            .unwrap();
        };
        write_manifest(r#""127.0.0.1:8080""#);

        let mut launch = discover(&home);
        let bridge = crate::codemod_p4c_bridge::Phase4cBridge::new();
        launch.set_phase4c_bridge(bridge.clone());
        // Enable the mod itself: network access MUST STILL be strictly OFF!
        let perms = codemods::permissions(launch.packages().next().unwrap().1);
        launch.set_enabled("net-bridge-mod", Some(&perms)).unwrap();
        assert!(!launch.network_approved("net-bridge-mod"));
        assert!(!bridge.is_mod_approved("net-bridge-mod"));

        let ui_rows = rows(&launch);
        assert_eq!(ui_rows.len(), 2);
        assert_eq!(ui_rows[1].label, "Network access");
        assert_eq!(ui_rows[1].value, "Off");
        assert!(ui_rows[1].detail.contains("127.0.0.1:8080"));

        // Opt in via the settings UI modal -> approved & synced live to Phase4cBridge.
        let mut world = World::new();
        world.insert_resource(launch);
        world.init_resource::<PauseView>();
        let click = |world: &mut World, button| {
            world
                .run_system_once(
                    move |mut view: ResMut<PauseView>,
                          launch: Res<Launch>,
                          mut commands: Commands| {
                        let keys = ButtonInput::default();
                        let pressed = Pressed {
                            keys: &keys,
                            extra: Vec::new(),
                        };
                        match button {
                            PauseButton::Row(RowId::Package(i)) => {
                                view.code_mods.activate_row(&launch, i, &mut commands)
                            }
                            _ => view
                                .code_mods
                                .modal_input(&pressed, Some(button), &[], &mut commands),
                        }
                    },
                )
                .unwrap();
        };
        click(&mut world, PauseButton::Row(RowId::Package(1)));
        click(&mut world, PauseButton::CodeModsAnswer(true));
        assert!(world.resource::<Launch>().network_approved("net-bridge-mod"));
        assert!(bridge.is_mod_approved("net-bridge-mod"));
        assert!(discover(&home).network_approved("net-bridge-mod"));

        // Mod update changes allow_hosts -> prior approval MUST automatically invalidate!
        write_manifest(r#""127.0.0.1:8080", "api.example.com:443""#);
        let reloaded = discover(&home);
        assert!(!reloaded.network_approved("net-bridge-mod"));
    }
}
