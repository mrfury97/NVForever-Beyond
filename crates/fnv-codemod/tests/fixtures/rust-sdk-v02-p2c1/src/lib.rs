use nvforever_codemod::v02::{
    events_v02, quests_world, rpg_economy, status_effects, CodeModV02, CraftingStation,
    EffectAvMod, EffectCategory, EventKindV02, EventV02, MapMarkerSpec, NoteSpec, ObjectiveState,
    ObjectiveTarget, QuestSpec, RecipeItem, RecipeSpec, StatusEffectSpec, TerminalEntry,
    TerminalSpec, VendorItem, VendorSpec,
};
use nvforever_codemod::{log, types::Vec3};
use std::cell::RefCell;

thread_local! {
    static EVENTS_LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct P2c1Fixture;

impl CodeModV02 for P2c1Fixture {
    fn init() -> Result<(), String> {
        let _ = events_v02::subscribe(EventKindV02::TerminalChoice);
        let _ = events_v02::subscribe(EventKindV02::EffectTick);
        let _ = events_v02::subscribe(EventKindV02::EffectEnd);

        let _ = quests_world::register_quest(&QuestSpec {
            quest_key: "q_bounty".into(),
            title: "Goodsprings Bounty".into(),
            description: "Inspect the bounty board.".into(),
            priority: 60,
            active: true,
        });
        let _ = quests_world::set_quest_stage("q_bounty", 10, Some("Started bounty."));
        let _ = quests_world::set_quest_objective(
            "q_bounty",
            1,
            "Check the terminal",
            ObjectiveTarget::WorldPos((
                0xDA726,
                Vec3 {
                    x: -94500.0,
                    y: 22400.0,
                    z: 7300.0,
                },
            )),
            ObjectiveState::Active,
        );
        let _ = quests_world::register_map_marker(&MapMarkerSpec {
            marker_key: "m_camp".into(),
            worldspace: 0xDA726,
            position: Vec3 {
                x: -94500.0,
                y: 22400.0,
                z: 7300.0,
            },
            name: "Mojave Bounty Camp".into(),
            icon_kind: 4,
            discovered: true,
            fast_travel_enabled: true,
        });

        let _ = rpg_economy::define_recipe(&RecipeSpec {
            recipe_key: "r_stim".into(),
            name: "Bounty Stimpak".into(),
            station: CraftingStation::Workbench,
            ingredients: vec![RecipeItem {
                item: 0x253B5,
                count: 2,
            }],
            output: RecipeItem {
                item: 0x15169,
                count: 1,
            },
            required_skill: Some((39, 20)),
            required_perk: None,
        });
        let _ = rpg_economy::register_vendor(&VendorSpec {
            npc: 0x104E83,
            stock: vec![VendorItem {
                item: 0x15169,
                count: 5,
            }],
            caps: 500,
            restock_hours: 48.0,
        });
        let _ = rpg_economy::open_barter(0x104E83);
        let _ = rpg_economy::define_note(&NoteSpec {
            note_key: "n_brief".into(),
            title: "Bounty Briefing".into(),
            text: "Eliminate the target.".into(),
            audio_asset: Some("assets/audio/brief.wav".into()),
        });
        if let Ok(term) = rpg_economy::open_terminal(&TerminalSpec {
            page_id: "root".into(),
            title: "BOUNTY BOARD".into(),
            header: "GOODSPRINGS".into(),
            body: "Choose an option.".into(),
            entries: vec![TerminalEntry {
                id: "accept".into(),
                label: "Accept Contract".into(),
                locked_label: None,
                enabled: true,
            }],
        }) {
            let _ = rpg_economy::close_terminal(term);
        }

        let _ = status_effects::define_effect(&StatusEffectSpec {
            effect_key: "e_overdrive".into(),
            name: "Mojave Overdrive".into(),
            category: EffectCategory::Buff,
            icon: None,
            tint: Some(0x44FF88FF),
            modifiers: vec![EffectAvMod {
                av: 17,
                delta: 15.0,
            }],
            tick_interval_secs: Some(5.0),
        });
        let _ = status_effects::apply_effect(0x14, "e_overdrive", 60.0, 1.0);
        let _ = status_effects::clear_effect(0x14, "e_overdrive");
        Ok(())
    }

    fn on_event_v02(event: EventV02) {
        let entry = match event {
            EventV02::TerminalChoice(i) => format!("term:{}:{}", i.page_id, i.choice_id),
            EventV02::EffectTick(i) => format!("tick:{}:{}", i.actor, i.effect_key),
            EventV02::EffectEnd(i) => format!("end:{}:{}", i.actor, i.effect_key),
            _ => return,
        };
        log::write(log::Level::Info, &entry);
        EVENTS_LOG.with(|l| l.borrow_mut().push(entry));
    }
}

nvforever_codemod::export_codemod_v02!(P2c1Fixture);
