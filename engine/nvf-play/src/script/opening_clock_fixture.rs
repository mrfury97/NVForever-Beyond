//! An authored quest fixture for the wrapper's scheduled New Game clock tests.
use super::*;
use fnv_game::{data::Compiled, quest::QuestDef};
use fnv_script::{
    ScriptKind, ScriptUnit, UnitOwner,
    compile::{Env, FormInfo},
    unit::VarDecl,
};
use std::sync::LazyLock;

const HOUR: FormId = FormId(0x800);
const DAYS: FormId = FormId(0x801);
const QUEST: FormId = FormId(0x802);
const SCRIPT: FormId = FormId(0x803);
const GLOBALS: [(FormId, &str, f32); 2] = [(HOUR, "GameHour", 6.0), (DAYS, "GameDaysPassed", 5.0)];

struct ClockGlobals;
impl Env for ClockGlobals {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        let (id, _, _) = GLOBALS
            .iter()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(editor_id))?;
        self.info(id.0)
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        matches!(FormId(form), HOUR | DAYS).then_some(FormInfo {
            form,
            sig: *b"GLOB",
        })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        GLOBALS
            .iter()
            .find(|(id, _, _)| id.0 == form)
            .map(|(_, name, _)| (*name).into())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

pub fn opening_clock_app(clock: Option<NewGameClock>, packages: bool) -> App {
    static LO: LazyLock<fnv_esm::LoadOrder<'static>> =
        LazyLock::new(|| fnv_esm::LoadOrder::new(&[]).unwrap());
    static SCHEMA: LazyLock<fnv_esm::Schema> = LazyLock::new(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv");
        fnv_esm::Schema::load_dir(root).unwrap()
    });
    static INDEX: LazyLock<fnv_world::WorldIndex> = LazyLock::new(fnv_world::WorldIndex::default);
    static REFS: LazyLock<RefTable> = LazyLock::new(RefTable::default);
    static FORMS: LazyLock<fnv_sim::FormStore> = LazyLock::new(|| {
        let mut forms = fnv_sim::FormStore::default();
        for (id, name, value) in GLOBALS {
            forms.edids.insert(name.to_ascii_lowercase(), id);
            forms.globals.insert(id, value);
        }
        forms
    });
    static DATA: LazyLock<GameData> = LazyLock::new(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/script/functions.json");
        let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut data = GameData::build(
            &LO,
            &SCHEMA,
            FunctionTable::load(&path).unwrap(),
            &json,
            &REFS,
        );
        let source = "scn OwnedOpeningClock\nBegin MenuMode 1013\nset GameHour to 23\nset GameDaysPassed to 5.75\nEnd\n";
        let compiled = fnv_script::compile::compile(source, &data.table, &ClockGlobals, None);
        assert!(compiled.errors().next().is_none(), "{:?}", compiled.diags);
        let decoded = fnv_script::decode(&compiled.bytes, &data.table);
        let unit = ScriptUnit {
            plugin: "OwnedOpeningClock.esm".into(),
            owner: UnitOwner::Script { form: SCRIPT.0 },
            kind: ScriptKind::Quest,
            header: Default::default(),
            variables: compiled.variables,
            refs: compiled.refs,
            has_scda: true,
            bytes: compiled.bytes,
            source: Some(source.into()),
        };
        data.scripts.insert(SCRIPT, data.units.len());
        data.units.push(Compiled::new(
            unit,
            decoded.program,
            decoded.report.raw_total(),
        ));
        data.quests.insert(
            QUEST,
            QuestDef {
                form: QUEST,
                script: Some(SCRIPT),
                ..Default::default()
            },
        );
        data.edids.insert("vcg00".into(), QUEST);
        data.edid_of.insert(QUEST, "VCG00".into());
        data
    });

    let mut state = ScriptState::over_plugins(&[]);
    let rt = state.rt.as_mut().unwrap();
    rt.game = fnv_extender::new_game(&DATA, World::new(&FORMS, &REFS, default()), default());
    rt.opening_pending = true;
    let mut app = App::new();
    app.insert_resource(state)
        .insert_resource(SimState {
            forms: &FORMS,
            refs: &REFS,
            world: World::new(&FORMS, &REFS, default()),
        })
        .insert_resource(PlayWorld(crate::PlayData {
            lo: &LO,
            schema: &SCHEMA,
            index: &INDEX,
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages,
        }))
        .insert_resource(Location {
            world: 0,
            interior: None,
        })
        .insert_resource(crate::loading::Loading::starting_for_test(false))
        .init_resource::<Time>()
        .init_resource::<crate::pause::PlayClock>()
        .init_resource::<crate::pause::Paused>()
        .init_resource::<crate::pause::Page>()
        .init_resource::<crate::tiles::mods::ModsPage>()
        .init_resource::<PhysState>()
        .init_resource::<ScriptHud>()
        .init_resource::<crate::corner_messages::CornerMessages>()
        .init_resource::<crate::quest_messages::QuestMessages>()
        .add_message::<RefChanged>()
        .add_message::<crate::fade::RefFade>()
        .add_message::<crate::RefRepose>()
        .add_message::<TravelRequest>()
        .add_message::<OpenContainer>()
        .add_message::<ItemUsed>()
        .add_message::<crate::furniture::UseFurniture>()
        .add_message::<crate::terminal::OpenTerminal>()
        .add_message::<crate::lockpick::OpenLockpick>()
        .add_message::<crate::save::LoadRefused>()
        .add_systems(Update, run_scripts.in_set(PlaySet::Scripts));
    if let Some(clock) = clock {
        app.insert_resource(clock);
    }
    let _ = app
        .world_mut()
        .resource_mut::<PhysState>()
        .place_player([0.0; 3], 60.0, 1000.0);
    app
}
