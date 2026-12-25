//! The shipped play schedule, built (#7899): Bevy's default plugins as the game takes them,
//! without a window, a GPU or a sound device, then [`nvf_play::PlayPlugin`] over a stub
//! load order of one small plugin made here (no game data), then every schedule of the
//! app initialized as the first frame would. A build error (a cycle, a set ordered against
//! itself, a system added twice where others order against it) fails here instead of at
//! a player's start. So does a pair of systems with no order between them, one of them
//! writing, that both touch combat ([`nvf_play::combat::Combat`]) or the player's moves
//! ([`nvf_play::player::MoveIntent`]), or the script runtime
//! ([`nvf_play::script::ScriptState`]) where one of the pair is a script system (see
//! [`fails`]). Such a pair runs in whichever order the executor picks, which can change
//! when an unrelated system is added. The pairs are the ones Bevy's ambiguity detection
//! reports, which the schedule works out whatever its `ambiguity_detection` level
//! [documented: bevy_ecs 0.20 `ScheduleGraph::conflicting_systems`]; the test reads them for
//! these three resources only, as the rest of the game's pairs are not ordered yet.
//!
//! nvforever's own plugins (rendering, streaming, its world systems) are not here: the
//! binary builds them from its arguments and the install. Nothing is run: no system reads
//! or writes the player's files (settings, key bindings, saves), as the play mode's start
//! would.

use bevy::ecs::component::ComponentId;
use bevy::prelude::*;
use fnv_esm::raw::{write_subrecords, Subrecord};
use std::any::TypeId;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}

/// A record as the plugin format lays it out (docs/spec-notes/esm-format.md): signature,
/// data size, flags, FormID, version control info, form version 15, then the subrecords.
fn record(sig: &[u8; 4], flags: u32, id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}

fn group(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
}

/// The stub load order: one master with its header and the player's base record.
fn stub_data() -> nvf_play::PlayData {
    let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    let player = record(b"NPC_", 0, fnv_sim::FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let plugin = fnv_esm::Plugin::parse(&[header, group(b"NPC_", &player)].concat(), "ScheduleStub.esm".into()).unwrap();
    let plugins = Box::leak(vec![plugin].into_boxed_slice());
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap()));
    nvf_play::PlayData {
        lo,
        schema,
        index: Box::leak(Box::default()),
        world: 0,
        interior: None,
        eye: [0.0; 3],
        heading_deg: 0.0,
        pitch_deg: 0.0,
        auto_walk: 0.0,
        start_at_cell_spot: false,
        packages: false,
    }
}

/// The app as nvforever's `--play` builds it, as far as this crate can: Bevy's default
/// plugins with nvforever's choices (engine/nvforever/src/main.rs), less what needs a
/// window, a GPU or a sound device, then the play mode's plugins.
fn play_app() -> App {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .build()
            // No GPU: the renderer's plugins are built, without a render world.
            .set(bevy::render::RenderPlugin {
                render_creation: bevy::render::settings::WgpuSettings { backends: None, ..default() }.into(),
                ..default()
            })
            .set(WindowPlugin { primary_window: None, exit_condition: bevy::window::ExitCondition::DontExit, close_when_requested: false, ..default() })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            // As nvforever: its own sound output, and the parts of Bevy the game never uses.
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::sprite::SpritePlugin>()
            .disable::<bevy::world_serialization::WorldSerializationPlugin>()
            .disable::<bevy::animation::AnimationPlugin>()
            .disable::<bevy::clipboard::ClipboardPlugin>()
            .disable::<bevy::ui_widgets::ButtonPlugin>()
            .disable::<bevy::ui_widgets::CheckboxPlugin>()
            .disable::<bevy::ui_widgets::TextInputPlugin>()
            .disable::<bevy::ui_widgets::ListBoxPlugin>()
            .disable::<bevy::ui_widgets::MenuPlugin>()
            .disable::<bevy::ui_widgets::DialogPlugin>()
            .disable::<bevy::ui_widgets::ModalDialogPlugin>()
            .disable::<bevy::ui_widgets::popover::PopoverPlugin>()
            .disable::<bevy::ui_widgets::RadioGroupPlugin>()
            .disable::<bevy::ui_widgets::ScrollAreaPlugin>()
            .disable::<bevy::ui_widgets::ScrollbarPlugin>()
            .disable::<bevy::ui_widgets::SliderPlugin>()
            .disable::<bevy::ui_widgets::TabPlugin>()
            .disable::<bevy::input_focus::pointer_focus::PointerFocusPlugin>(),
    );
    app.add_plugins(nvf_play::PlayPlugin(stub_data())).add_plugins(nvf_play::doors::DoorsPlugin);
    app.finish();
    app.cleanup();
    app
}

/// The resources whose unordered pairs fail the test (#7899).
fn watched(world: &World) -> Vec<(ComponentId, &'static str)> {
    let id = |t: TypeId| world.components().get_id(t);
    [
        (id(TypeId::of::<nvf_play::script::ScriptState>()), "ScriptState"),
        (id(TypeId::of::<nvf_play::combat::Combat>()), "Combat"),
        (id(TypeId::of::<nvf_play::player::MoveIntent>()), "MoveIntent"),
    ]
    .into_iter()
    .filter_map(|(c, n)| Some((c?, n)))
    .collect()
}

/// The systems in `set`, directly or through the sets in it.
fn in_set(schedule: &Schedule, set: impl SystemSet) -> std::collections::HashSet<bevy::ecs::schedule::SystemKey> {
    use bevy::ecs::schedule::NodeId;
    let graph = schedule.graph();
    let mut found = std::collections::HashSet::new();
    let Some(key) = graph.system_sets.get_key(set.intern()) else { return found };
    let mut todo = vec![NodeId::Set(key)];
    while let Some(n) = todo.pop() {
        for child in graph.hierarchy().graph().neighbors(n) {
            match child {
                NodeId::System(s) => {
                    found.insert(s);
                }
                NodeId::Set(_) => todo.push(child),
            }
        }
    }
    found
}

/// Whether an unordered pair fails the test: any pair on [`Combat`] or [`MoveIntent`]; on the
/// script runtime, a pair with a system of [`PlaySet::Scripts`] or of `nvf_play::script_input`
/// (the systems that hand state between the scripts and the rest of the game, #7899). The
/// other pairs on the script runtime alone (systems outside the play sets that read it)
/// are counted and printed, not failed: ordering them is follow-up work.
///
/// [`Combat`]: nvf_play::combat::Combat
/// [`MoveIntent`]: nvf_play::player::MoveIntent
/// [`PlaySet::Scripts`]: nvf_play::PlaySet::Scripts
fn fails(on: &[&str], in_scripts: bool, names: [&str; 2]) -> bool {
    on.iter().any(|n| *n != "ScriptState") || in_scripts || names.iter().any(|n| n.starts_with("nvf_play::script_input::"))
}

#[test]
fn the_play_schedule_builds_and_orders_what_scripts_combat_and_moves_share() {
    let mut app = play_app();
    let world = app.world_mut();
    let labels: Vec<_> = world.resource::<Schedules>().iter().map(|(_, s)| s.label()).collect();
    let mut errors = Vec::new();
    let mut pairs = Vec::new();
    let mut others = 0;
    let mut systems = 0;
    for label in labels {
        world.schedule_scope(label, |world, schedule| {
            // A set placed twice in the same hierarchy is an error here, not a warning the
            // game logs at its start.
            let settings = schedule.get_build_settings();
            schedule.set_build_settings(bevy::ecs::schedule::ScheduleBuildSettings { hierarchy_detection: bevy::ecs::schedule::LogLevel::Error, ..settings });
            if let Err(e) = schedule.initialize(world) {
                errors.push(format!("{label:?}: {}", e.to_string(schedule.graph(), world)));
                return;
            }
            systems += schedule.systems_len();
            let watched = watched(world);
            let scripts = in_set(schedule, nvf_play::PlaySet::Scripts);
            // Built, the schedule holds its systems in the executable, not the graph.
            let names: std::collections::HashMap<_, _> = schedule.systems().unwrap().map(|(k, s)| (k, s.name().to_string())).collect();
            for (a, b, on) in schedule.graph().conflicting_systems().iter() {
                let on: Vec<&str> = watched.iter().filter(|(id, _)| on.contains(id)).map(|(_, n)| *n).collect();
                if on.is_empty() {
                    continue;
                }
                let (a_name, b_name) = (names.get(a).cloned().unwrap_or_default(), names.get(b).cloned().unwrap_or_default());
                if fails(&on, scripts.contains(a) || scripts.contains(b), [&a_name, &b_name]) {
                    pairs.push(format!("{label:?}: {a_name} / {b_name} on {}", on.join(", ")));
                } else {
                    others += 1;
                }
            }
        });
    }
    assert!(errors.is_empty(), "schedules that do not build:\n{}", errors.join("\n"));
    // The play mode's systems are there (a stub that dropped them would pass anything).
    assert!(systems > 1000, "only {systems} systems");
    eprintln!("{systems} systems; {others} other unordered pairs on the script runtime alone (not failed)");
    pairs.sort();
    assert!(pairs.is_empty(), "{} pairs with no order between them:\n{}", pairs.len(), pairs.join("\n"));
}
