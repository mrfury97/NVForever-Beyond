use crate::game::Game;
use fnv_sim::FormId;
use std::collections::{BTreeMap, VecDeque};

pub const MAX_EVENTS_PER_STAGE: usize = 1024;
// Each lifecycle kind and the frame tick has a dedicated delivery slot.
pub const MAX_LIFECYCLE_EVENTS_PER_STAGE: usize = 3;
pub const MAX_QUEUED_GAMEPLAY_EVENTS: usize =
    MAX_EVENTS_PER_STAGE - MAX_LIFECYCLE_EVENTS_PER_STAGE - 1;
pub const MAX_PENDING_BOXES_PER_MOD: usize = 8;
pub const MAX_UI_TEXT_BYTES: usize = 4096;
pub const MAX_UI_BUTTONS: usize = 8;
pub const MAX_UI_BUTTON_BYTES: usize = 256;

#[derive(Clone, Copy, Debug)]
pub enum Event {
    GameLoaded,
    NewGame,
    BeforeSave,
    Cell {
        cell: FormId,
        attached: bool,
    },
    Ref3d {
        reference: FormId,
        loaded: bool,
    },
    Equip {
        actor: FormId,
        item: FormId,
        equipped: bool,
    },
    Item {
        holder: FormId,
        item: FormId,
        count: i32,
        from: Option<FormId>,
    },
    Hit {
        target: FormId,
        info: Hit,
    },
    Death {
        actor: FormId,
        killer: Option<FormId>,
    },
    Activate {
        target: FormId,
        by: FormId,
    },
    Combat {
        actor: FormId,
        target: Option<FormId>,
        started: bool,
    },
    QuestStage {
        quest: FormId,
        stage: u16,
    },
    Menu {
        code: u16,
        open: bool,
    },
    BoxAnswer {
        instance_id: u64,
        id: u32,
        button: u32,
    },
    Tick(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub attacker: Option<FormId>,
    pub weapon: Option<FormId>,
    pub projectile: Option<FormId>,
    pub damage: f32,
    pub body_part: Option<&'static str>,
    pub critical: bool,
    pub sneak: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Hook {
    Damage {
        target: FormId,
        attacker: Option<FormId>,
        weapon: Option<FormId>,
    },
    HitChance {
        target: FormId,
        weapon: FormId,
    },
    BarterPrice {
        vendor: FormId,
        item: FormId,
        buying: bool,
    },
    XpReward {
        source: u32,
    },
    LootRoll {
        holder: FormId,
        list: FormId,
    },
    FallDamage {
        actor: FormId,
    },
}

#[derive(Default)]
pub(crate) struct State {
    events: VecDeque<Event>,
    lifecycle: VecDeque<Event>,
    pub(crate) boxes: BTreeMap<u64, PendingBox>,
    unanswered_boxes: usize,
    next_box: u32,
}

pub(crate) struct PendingBox {
    instance_id: u64,
    id: u32,
    answered: bool,
}

impl State {
    fn gameplay_slot_available(&self) -> bool {
        self.events.len() + self.unanswered_boxes < MAX_QUEUED_GAMEPLAY_EVENTS
    }

    pub(crate) fn reserve_box(&mut self, instance_id: u64, serial: u64) -> Option<u32> {
        if !self.gameplay_slot_available() {
            return None;
        }
        let pending = self
            .boxes
            .values()
            .filter(|entry| entry.instance_id == instance_id && !entry.answered)
            .count();
        let answered = self
            .events
            .iter()
            .filter(|event| matches!(event, Event::BoxAnswer { instance_id: id, .. } if *id == instance_id))
            .count();
        if pending + answered >= MAX_PENDING_BOXES_PER_MOD {
            return None;
        }
        self.next_box = self.next_box.checked_add(1)?;
        self.boxes.insert(
            serial,
            PendingBox {
                instance_id,
                id: self.next_box,
                answered: false,
            },
        );
        self.unanswered_boxes += 1;
        Some(self.next_box)
    }

    /// Replaces the box's reserved slot with its reply, including on a full queue.
    pub(crate) fn answer_box(&mut self, serial: u64, button: u32) -> bool {
        let Some(entry) = self.boxes.get_mut(&serial) else {
            return false;
        };
        if !entry.answered {
            entry.answered = true;
            self.unanswered_boxes -= 1;
            self.events.push_back(Event::BoxAnswer {
                instance_id: entry.instance_id,
                id: entry.id,
                button,
            });
        }
        true
    }

    pub(crate) fn remove_box(&mut self, serial: u64) {
        if self
            .boxes
            .remove(&serial)
            .is_some_and(|entry| !entry.answered)
        {
            self.unanswered_boxes -= 1;
        }
    }

    pub(crate) fn purge_instance(&mut self, instance_id: u64) -> Vec<u64> {
        self.events.retain(|event| {
            !matches!(event, Event::BoxAnswer { instance_id: id, .. } if *id == instance_id)
        });
        let mut serials = Vec::new();
        self.boxes.retain(|&serial, entry| {
            if entry.instance_id != instance_id {
                return true;
            }
            self.unanswered_boxes -= usize::from(!entry.answered);
            serials.push(serial);
            false
        });
        serials
    }

    fn queue(&mut self, event: Event) {
        match event {
            Event::GameLoaded | Event::NewGame | Event::BeforeSave => {
                let kind = std::mem::discriminant(&event);
                if !self
                    .lifecycle
                    .iter()
                    .any(|queued| std::mem::discriminant(queued) == kind)
                {
                    self.lifecycle.push_back(event);
                }
            }
            // These have their own producers and capacity reservations.
            Event::Tick(_) | Event::BoxAnswer { .. } => {}
            _ if self.gameplay_slot_available() => self.events.push_back(event),
            _ => {}
        }
    }
}

pub fn menu_name(code: u16) -> String {
    fnv_ui::value::MENU_CLASSES
        .iter()
        .find(|(_, id)| *id == code)
        .map_or_else(|| code.to_string(), |(name, _)| (*name).to_owned())
}

impl Game<'_> {
    pub fn queue_code_mod_event(&mut self, event: Event) {
        if let Some(state) = &mut self.code_mod_events {
            state.queue(event);
        }
    }

    pub fn next_code_mod_lifecycle_event(&mut self) -> Option<Event> {
        self.code_mod_events.as_mut()?.lifecycle.pop_front()
    }

    pub fn next_code_mod_event(&mut self) -> Option<Event> {
        self.code_mod_events.as_mut()?.events.pop_front()
    }

    pub fn finish_code_mod_stage(&mut self) {
        if let Some(state) = &mut self.code_mod_events {
            state
                .events
                .retain(|event| matches!(event, Event::BoxAnswer { .. }));
        }
    }

    pub fn run_code_mod_stage(&mut self, dt: Option<f32>) {
        for (reference, loaded) in self.scene.take_code_mod_transitions() {
            self.code_mod_ref_3d(reference, loaded);
        }
        if let Some(runtime) = self.code_mod_runtime.clone() {
            runtime.gameplay_stage(self, dt);
        }
    }

    pub fn code_mod_hook(&mut self, hook: Hook, value: f64) -> f64 {
        self.code_mod_runtime
            .clone()
            .map_or(value, |runtime| runtime.hook(self, hook, value))
    }

    /// Crate-level barter quote for a computed buy or sell price in caps.
    pub fn barter_quote(&mut self, vendor: FormId, item: FormId, buying: bool, caps: f64) -> f64 {
        self.code_mod_hook(
            Hook::BarterPrice {
                vendor,
                item,
                buying,
            },
            caps,
        )
    }

    /// The crate-level landing calculation uses the actor's existing multiplier.
    pub fn landing_damage(&mut self, actor: FormId, damage: f64) -> f64 {
        let base = damage * self.fall_damage_mult(actor);
        self.code_mod_hook(Hook::FallDamage { actor }, base)
    }

    pub fn vats_hit_chance(
        &mut self,
        shot: crate::vats::VatsShot,
        raw: f32,
        max_chance: f32,
    ) -> f32 {
        let perks = self.vats_hit_perks(shot);
        let chance = (perks.apply(f64::from(raw)) as f32)
            .max(0.0)
            .min(max_chance.max(0.0));
        self.code_mod_hook(
            Hook::HitChance {
                target: shot.target,
                weapon: shot.weapon,
            },
            f64::from(chance),
        ) as f32
    }

    /// Called after save state is restored and the session's code mods are attached.
    pub fn code_mod_game_loaded(&mut self) {
        self.queue_code_mod_event(Event::GameLoaded);
        self.run_code_mod_stage(None);
    }

    /// Called on the main gameplay thread immediately before taking the save snapshot.
    pub fn code_mod_before_save(&mut self) {
        self.queue_code_mod_event(Event::BeforeSave);
        self.run_code_mod_stage(None);
    }

    /// Records actual 3D transitions supplied by the scene owner.
    pub fn code_mod_ref_3d(&mut self, reference: FormId, loaded: bool) {
        self.queue_code_mod_event(Event::Ref3d { reference, loaded });
    }
}

/// How a non-serialized Code Mods 0.2 actor-value override layer combines with the
/// accumulated value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvLayerMode {
    Add,
    Multiply,
    Override,
}

/// One active non-serialized Code Mods 0.2 actor-value override layer on `Game`.
#[derive(Clone, Debug, PartialEq)]
pub struct AvLayer {
    pub priority: i32,
    pub load_ordinal: usize,
    pub mod_id: String,
    pub name: String,
    pub weight: f32,
    pub mode: AvLayerMode,
    pub value: f32,
}

/// Fold ordered non-serialized actor-value layers onto `base` and clamp into `0.0..=max_val`.
pub fn fold_av_layers(base: f64, layers: &[AvLayer], max_val: f32) -> f64 {
    let mut cur = base as f32;
    for layer in layers {
        cur = match layer.mode {
            AvLayerMode::Add => cur + layer.weight * layer.value,
            AvLayerMode::Multiply => cur * (1.0 + layer.weight * (layer.value - 1.0)),
            AvLayerMode::Override => cur + layer.weight * (layer.value - cur),
        };
    }
    f64::from(cur.round().clamp(0.0, max_val))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_style_session_tests::{fixture, game};
    use crate::game::{menus, GameSnapshot};
    use crate::GameData;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_sim::{FormStore, RefTable, World};
    #[test]
    fn message_box_save_restore_keeps_the_pipboy_and_any_vanilla_box() {
        let fixture = fixture();
        for vanilla_box in [None, Some(FormId(0x820))] {
            let mut game = game(&fixture);
            game.code_mod_events = Some(State::default());
            game.open_menu(menus::STATS);
            assert!(game
                .code_mod_show_box(1, "Mod message".into(), vec!["OK".into()])
                .is_some());
            if let Some(message) = vanilla_box {
                game.show_box_buttons(message, 2);
            }
            assert_eq!(game.open_menu_code(), Some(menus::MESSAGE));
            assert_eq!(game.pipboy_under_message(), Some(menus::STATS));

            let bytes = serde_json::to_vec(&game.checked_snapshot().unwrap()).unwrap();
            let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
            let expected_menu = Some(vanilla_box.map_or(menus::STATS, |_| menus::MESSAGE));
            let expected_under = vanilla_box.map(|_| menus::STATS);
            assert_eq!(snapshot.menu, expected_menu);
            assert_eq!(snapshot.menu_under, expected_under);
            assert_eq!(snapshot.boxes.as_slice(), vanilla_box.as_slice());
            assert_eq!(snapshot.queued.len(), vanilla_box.as_slice().len());

            let world = World::restore(&fixture.forms, &fixture.refs, &snapshot.sim).unwrap();
            let mut restored = Game::restore(&fixture.data, world, game.cfg, &snapshot).unwrap();
            assert_eq!(restored.open_menu_code(), expected_menu);
            assert_eq!(restored.menu_under, expected_under);
            assert!(restored.menu_open(menus::PIPBOY));
            assert_eq!(restored.boxes.as_slice(), vanilla_box.as_slice());
            if vanilla_box.is_some() {
                assert_eq!(restored.close_menu(), Some(menus::MESSAGE));
                assert_eq!(restored.open_menu_code(), Some(menus::STATS));
                assert_eq!(restored.menu_under, None);
            }
        }
    }

    #[test]
    fn box_slots_bound_gameplay_admission_and_keep_lifecycle_capacity() {
        let mut state = State::default();
        assert_eq!(state.reserve_box(11, 101), Some(1));
        assert_eq!(state.reserve_box(22, 102), Some(2));
        for _ in 0..MAX_EVENTS_PER_STAGE {
            state.queue(Event::Cell {
                cell: FormId(1),
                attached: true,
            });
        }
        assert_eq!(state.events.len(), MAX_QUEUED_GAMEPLAY_EVENTS - 2);
        assert_eq!(state.reserve_box(33, 103), None);
        assert!(state.answer_box(101, 0));
        assert!(state.answer_box(102, 1));
        assert_eq!(state.events.len(), MAX_QUEUED_GAMEPLAY_EVENTS);
        for event in [
            Event::BeforeSave,
            Event::NewGame,
            Event::GameLoaded,
            Event::BeforeSave,
        ] {
            state.queue(event);
        }
        assert_eq!(state.lifecycle.len(), MAX_LIFECYCLE_EVENTS_PER_STAGE);
        assert_eq!(
            state.lifecycle.len() + state.events.len() + 1,
            MAX_EVENTS_PER_STAGE
        );

        assert_eq!(state.purge_instance(11), [101]);
        assert!(matches!(
            state.events.back(),
            Some(Event::BoxAnswer {
                instance_id: 22,
                ..
            })
        ));
        assert_eq!(state.events.len(), MAX_QUEUED_GAMEPLAY_EVENTS - 1);
        assert_eq!(state.reserve_box(33, 103), Some(3));
        assert_eq!(state.purge_instance(33), [103]);
        assert_eq!(state.unanswered_boxes, 0);
    }

    struct ActorFixture {
        data: GameData,
        forms: FormStore,
        refs: RefTable,
    }

    const LAYER_NPC_BASE: FormId = FormId(0x200);
    const LAYER_BOONE_BASE: FormId = FormId(0x201);
    const LAYER_CELL: FormId = FormId(0x300);
    const LAYER_NPC_REF: FormId = FormId(0x400);
    const LAYER_BOONE_REF: FormId = FormId(0x401);

    const CREATURE: FormId = FormId(0x00ee_1122);

    fn actor_fixture() -> ActorFixture {
        use crate::common::{group, record, sub, tes4, top, z};

        let aidt = |agg: u8, conf: u8| {
            let mut d = vec![agg, conf, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            d.extend(0i32.to_le_bytes());
            sub(b"AIDT", d)
        };
        let npcs = [
            record(
                b"NPC_",
                0,
                0x7,
                &[sub(b"EDID", z("Player")), aidt(0, 2)],
            ),
            record(
                b"NPC_",
                0,
                LAYER_NPC_BASE.0,
                &[sub(b"EDID", z("LayerTestNpc")), aidt(1, 2)],
            ),
            record(
                b"NPC_",
                0,
                LAYER_BOONE_BASE.0,
                &[sub(b"EDID", z("BooneTestNpc")), aidt(1, 3)],
            ),
        ]
        .concat();
        let cell = record(
            b"CELL",
            0,
            LAYER_CELL.0,
            &[sub(b"EDID", z("LayerTestCell"))],
        );
        let placed = |fid: FormId, base: FormId| {
            record(
                b"ACHR",
                0,
                fid.0,
                &[
                    sub(b"NAME", base.0.to_le_bytes().to_vec()),
                    sub(b"DATA", vec![0; 24]),
                ],
            )
        };
        let refs = [
            placed(LAYER_NPC_REF, LAYER_NPC_BASE),
            placed(LAYER_BOONE_REF, LAYER_BOONE_BASE),
        ]
        .concat();
        let children = group(
            LAYER_CELL.0.to_le_bytes(),
            6,
            &group(LAYER_CELL.0.to_le_bytes(), 9, &refs),
        );
        let bytes = [
            tes4(),
            top(b"NPC_", &npcs),
            top(b"CREA", &record(b"CREA", 0, CREATURE.0, &[sub(b"EDID", z("TestCreature")), aidt(2, 2)])),
            top(
                b"CELL",
                &group(
                    0i32.to_le_bytes(),
                    2,
                    &group(0i32.to_le_bytes(), 3, &[cell, children].concat()),
                ),
            ),
        ]
        .concat();

        let plugins = [Plugin::parse(&bytes, "CodeModActorLayers.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(
            &lo,
            &schema,
            fnv_script::FunctionTable::load(&path).unwrap(),
            &catalogue,
            &refs,
        );
        ActorFixture { data, forms, refs }
    }

    #[test]
    fn spawned_creature_hostility_tracks_live_aggression_during_detection() {
        use crate::actor_values::AGGRESSION;
        use crate::functions::actor::actor_value;
        use crate::game::{GameConfig, RunCtx};

        let f = actor_fixture();
        let mut g = Game::new(
            &f.data,
            World::new(&f.forms, &f.refs, fnv_sim::SimConfig::default()),
            GameConfig { strict: true, ..Default::default() },
        );
        let actor = g.create_at(CREATURE, Some(LAYER_CELL), [0.; 3], [0.; 3]).unwrap();
        g.world.mark_transient_reference(actor).unwrap();
        let player = FormId::PLAYER_REF;
        g.begin_detection_round();
        g.prepare_round_hostility(&[actor, player]);
        assert_eq!(g.aggression_of(actor), 2.0);
        assert!(g.would_attack(actor, player));
        g.set_codemod_av_layers(actor, AGGRESSION, vec![AvLayer {
            priority: 0,
            load_ordinal: 0,
            mod_id: "test".into(),
            name: "calm".into(),
            weight: 1.0,
            mode: AvLayerMode::Override,
            value: 0.0,
        }]);
        assert_eq!(actor_value(&mut g, actor, AGGRESSION).unwrap(), 0.0);
        assert_eq!(g.aggression_of(actor), 0.0);
        assert!(!g.would_attack(actor, player));
        assert!(g.hostility_reason(actor, player).is_none());
        assert_eq!(g.round_hostility(actor, player), Some(false));

        g.set_codemod_av_layers(actor, AGGRESSION, Vec::new());
        assert!(g.would_attack(actor, player));
        g.run_query(
            "Begin Function { }
SetActorValue Aggression 0
End
",
            RunCtx { self_ref: Some(actor), ..Default::default() },
        ).unwrap();
        assert_eq!(actor_value(&mut g, actor, AGGRESSION).unwrap(), 0.0);
        assert!(!g.would_attack(actor, player));
        assert_eq!(g.aggression_of(actor), 0.0);
        g.end_detection_round();
        assert!(!g.would_attack(actor, player));
    }

    #[test]
    fn nonpersistent_av_layers_preserve_vanilla_base_and_later_vanilla_edits_across_save_restore() {
        use crate::actor_values::{AGGRESSION, CONFIDENCE};
        use crate::functions::actor::{
            actor_value, inspect_actor_value, inspect_actor_value_base,
        };
        use crate::game::{GameConfig, RunCtx};

        let f = actor_fixture();
        let mut g = Game::new(
            &f.data,
            World::new(&f.forms, &f.refs, fnv_sim::SimConfig::default()),
            GameConfig {
                strict: true,
                ..Default::default()
            },
        );
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 1.0);
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, CONFIDENCE).unwrap(), 2.0);
        assert_eq!(g.aggression_of(LAYER_NPC_REF), 1.0);

        // Stack two overlapping Aggression layers (`Override 3` + `Add -1` -> 2) and a Confidence layer.
        g.set_codemod_av_layers(
            LAYER_NPC_REF,
            AGGRESSION,
            vec![
                AvLayer {
                    priority: 0,
                    load_ordinal: 0,
                    mod_id: "mod-a".into(),
                    name: "base_override".into(),
                    weight: 1.0,
                    mode: AvLayerMode::Override,
                    value: 3.0,
                },
                AvLayer {
                    priority: 1,
                    load_ordinal: 1,
                    mod_id: "mod-b".into(),
                    name: "calm".into(),
                    weight: 1.0,
                    mode: AvLayerMode::Add,
                    value: -1.0,
                },
            ],
        );
        g.set_codemod_av_layers(
            LAYER_NPC_REF,
            CONFIDENCE,
            vec![AvLayer {
                priority: 0,
                load_ordinal: 0,
                mod_id: "mod-a".into(),
                name: "brave".into(),
                weight: 1.0,
                mode: AvLayerMode::Override,
                value: 4.0,
            }],
        );
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 2.0);
        assert_eq!(actor_value(&mut g, LAYER_NPC_REF, AGGRESSION).unwrap(), 2.0);
        assert_eq!(g.aggression_of(LAYER_NPC_REF), 2.0);
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, CONFIDENCE).unwrap(), 4.0);
        // Vanilla base AV and RefExtra remain untouched.
        assert_eq!(inspect_actor_value_base(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 1.0);
        assert_eq!(inspect_actor_value_base(&g, LAYER_NPC_REF, CONFIDENCE).unwrap(), 2.0);
        assert!(g
            .extra
            .get(&LAYER_NPC_REF)
            .and_then(|e| e.actor_values.get(&AGGRESSION))
            .is_none());

        // A vanilla ForceAV writes against the native current value under both overlays.
        g.run_query(
            "Begin Function { }\nForceActorValue Aggression 3\nForceActorValue Confidence 3\nEnd\n",
            RunCtx { self_ref: Some(LAYER_NPC_REF), ..Default::default() },
        )
        .unwrap();
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 2.0);
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, CONFIDENCE).unwrap(), 4.0);
        let forced = g.checked_snapshot().unwrap();
        let world = World::restore(&f.forms, &f.refs, &forced.sim).unwrap();
        let mut restored = Game::restore(&f.data, world, g.cfg, &forced).unwrap();
        assert_eq!(actor_value(&mut restored, LAYER_NPC_REF, AGGRESSION).unwrap(), 3.0);
        assert_eq!(actor_value(&mut restored, LAYER_NPC_REF, CONFIDENCE).unwrap(), 3.0);

        // Switch to an additive layer, then let a vanilla script run SetActorValue Aggression 0.
        g.set_codemod_av_layers(
            LAYER_NPC_REF,
            AGGRESSION,
            vec![AvLayer {
                priority: 0,
                load_ordinal: 0,
                mod_id: "mod-b".into(),
                name: "bump".into(),
                weight: 1.0,
                mode: AvLayerMode::Add,
                value: 1.0,
            }],
        );
        let ctx = RunCtx {
            self_ref: Some(LAYER_NPC_REF),
            ..Default::default()
        };
        g.run_query(
            "Begin Function { }\nSetActorValue Aggression 0\nEnd\n",
            ctx,
        )
        .unwrap();
        assert_eq!(inspect_actor_value_base(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 0.0);
        assert_eq!(inspect_actor_value(&g, LAYER_NPC_REF, AGGRESSION).unwrap(), 3.0);

        // Save and restore without re-attaching any code mods: mod layers disappear, vanilla edit survives.
        let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
        let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
        let mut restored = Game::restore(&f.data, world, g.cfg, &snapshot).unwrap();
        assert_eq!(
            inspect_actor_value(&restored, LAYER_NPC_REF, AGGRESSION).unwrap(),
            2.0
        );
        assert_eq!(
            actor_value(&mut restored, LAYER_NPC_REF, CONFIDENCE).unwrap(),
            3.0
        );
        assert_eq!(restored.aggression_of(LAYER_NPC_REF), 2.0);
    }

    #[test]
    fn mod_companion_preserves_vanilla_companion_and_never_persists_mod_recruit() {
        use crate::companion_wheel::{Command, Outcome};
        use crate::game::{GameConfig, RunCtx};
        use fnv_script::vm::XVal;

        let f = actor_fixture();
        let mut g = Game::new(
            &f.data,
            World::new(&f.forms, &f.refs, fnv_sim::SimConfig::default()),
            GameConfig {
                strict: true,
                ..Default::default()
            },
        );

        // Boone starts as a persistent vanilla companion.
        g.extra.entry(LAYER_BOONE_REF).or_default().teammate = true;
        assert!(g.is_teammate(LAYER_BOONE_REF));
        assert!(!g.is_teammate(LAYER_NPC_REF));

        // Mod registers both Boone and a mod-only NPC recruit.
        g.set_mod_companion(LAYER_BOONE_REF, true);
        g.set_mod_companion(LAYER_NPC_REF, true);
        assert!(g.is_teammate(LAYER_BOONE_REF));
        assert!(g.is_teammate(LAYER_NPC_REF));
        assert!(g.has_teammate_flag(LAYER_NPC_REF));
        assert_eq!(g.teammates(), vec![LAYER_NPC_REF, LAYER_BOONE_REF]);
        assert!(g.has_companion_wheel(LAYER_NPC_REF));
        assert!(g.has_companion_wheel(LAYER_BOONE_REF));

        let npc_ctx = RunCtx {
            self_ref: Some(LAYER_NPC_REF),
            ..Default::default()
        };
        assert_eq!(
            g.run_query(
                "Begin Function { }\nSetFunctionValue (GetPlayerTeammate)\nEnd\n",
                npc_ctx,
            )
            .unwrap(),
            XVal::Num(1.0)
        );
        assert_eq!(
            g.run_query(
                "Begin Function { }\nSetFunctionValue (GetPlayerTeammateCount)\nEnd\n",
                RunCtx::default(),
            )
            .unwrap(),
            XVal::Num(2.0)
        );

        // Mod-only recruit uses the synthetic mod wheel, while vanilla Boone keeps authored topics.
        g.wheel_command_on(LAYER_NPC_REF, Command::StayFollow).unwrap();
        assert!(g.companions.mod_companions[&LAYER_NPC_REF].waiting);
        assert!(!g.extra.get(&LAYER_NPC_REF).is_some_and(|e| e.teammate));
        assert_eq!(g.wheel_command_on(LAYER_BOONE_REF, Command::StayFollow), Ok(Outcome::Refused));
        assert!(!g.companions.mod_companions[&LAYER_BOONE_REF].waiting);

        // Unregistering must restore mod-only NPC to non-companion and leave Boone as vanilla companion.
        g.set_mod_companion(LAYER_BOONE_REF, false);
        g.set_mod_companion(LAYER_NPC_REF, false);
        assert!(g.is_teammate(LAYER_BOONE_REF));
        assert!(g.extra[&LAYER_BOONE_REF].teammate);
        assert!(!g.is_teammate(LAYER_NPC_REF));
        assert_eq!(g.teammates(), vec![LAYER_BOONE_REF]);

        // Re-enable mod companion before save; restore without mod must NOT persist teammate on NPC.
        g.set_mod_companion(LAYER_NPC_REF, true);
        let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
        let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
        let restored = Game::restore(&f.data, world, g.cfg, &snapshot).unwrap();
        assert!(restored.is_teammate(LAYER_BOONE_REF));
        assert!(!restored.is_teammate(LAYER_NPC_REF));
        assert!(!restored.has_teammate_flag(LAYER_NPC_REF));
        assert!(restored.companions.mod_companions.is_empty());

        // Death clears mod-companion status immediately.
        assert!(g.kill(LAYER_NPC_REF, None));
        assert!(g.is_dead(LAYER_NPC_REF));
        assert!(!g.companions.mod_companions.contains_key(&LAYER_NPC_REF));
        assert!(!g.is_teammate(LAYER_NPC_REF));
    }
}
