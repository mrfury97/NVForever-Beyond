// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::{
    ai_patrols, content, dialogue_audio, events_v02, ActivatorTarget, BlendMode, CodeModV02,
    DialogueCheck, DialogueChoice, DialogueChoiceEvent, DialogueResponse, DialogueTarget,
    EventKindV02, EventV02, FactionDef, FactionDisposition, FactionRelation, FormLayerPatch,
    LayerSpec, MoveSpeed, NpcDef, NpcFactionRank, NpcItem, SpawnRefSpec, WeaponDef,
    WorldObjectDef, WorldObjectKind,
};

struct Phase2cParityMod;

impl CodeModV02 for Phase2cParityMod {
    fn init() -> Result<(), String> {
        events_v02::subscribe(EventKindV02::CustomActivate).map_err(|e| e.message)?;

        let fac = content::define_faction(&FactionDef {
            key: "parity_rangers".into(),
            name: "Parity Rangers".into(),
            hidden: false,
            relations: vec![FactionRelation {
                other: 0x0001_B2A4,
                disposition: FactionDisposition::Ally,
            }],
        })
        .map_err(|e| e.message)?;

        let rifle = content::define_weapon(&WeaponDef {
            key: "parity_plasma".into(),
            clone_from: Some(0x0000_4344),
            name: "Parity Plasma Carbine".into(),
            model: Some("assets/beacon.glb".into()),
            damage: Some(48.0),
            fire_rate: Some(3.5),
            spread: Some(0.5),
            clip_size: Some(24),
            ammo: None,
            value: Some(900),
            weight: Some(6.5),
        })
        .map_err(|e| e.message)?;

        let npc = content::define_npc(&NpcDef {
            key: "parity_companion".into(),
            clone_from: Some(0x0010_4C51),
            name: "Scout Vera".into(),
            race: None,
            female: true,
            level: 12,
            health: Some(260.0),
            factions: vec![NpcFactionRank {
                faction: fac.form_id,
                rank: 1,
            }],
            inventory: vec![NpcItem {
                item: rifle.form_id,
                count: 1,
                equip: true,
            }],
        })
        .map_err(|e| e.message)?;

        let beacon = content::define_world_object(&WorldObjectDef {
            key: "parity_beacon".into(),
            clone_from: None,
            kind: WorldObjectKind::Activator,
            name: "Camp Supply Beacon".into(),
            model: Some("assets/beacon.glb".into()),
            light_radius: Some(320.0),
            light_color: Some(0xFFAA44),
        })
        .map_err(|e| e.message)?;

        let spawned_npc = content::spawn_world_ref(SpawnRefSpec {
            base: npc.form_id,
            cell: None,
            position: Vec3 {
                x: 100.0,
                y: 200.0,
                z: 10.0,
            },
            rotation: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            scale: 1.0,
        })
        .map_err(|e| e.message)?;

        let spawned_beacon = content::spawn_world_ref(SpawnRefSpec {
            base: beacon.form_id,
            cell: None,
            position: Vec3 {
                x: 160.0,
                y: 200.0,
                z: 10.0,
            },
            rotation: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            scale: 1.0,
        })
        .map_err(|e| e.message)?;

        let _lv = content::inject_leveled_item(0x0002_0001, rifle.form_id, 5, 1)
            .map_err(|e| e.message)?;

        content::patch_form_layer(
            0x0000_4344,
            &LayerSpec {
                name: "balance-pass".into(),
                priority: 10,
                weight: 1.0,
                mode: BlendMode::Override,
            },
            &FormLayerPatch {
                name: None,
                damage: Some(55.0),
                fire_rate: None,
                spread: None,
                dt: None,
                dr: None,
                value: None,
                weight: None,
                npc_health: None,
                npc_level: None,
                npc_outfit: None,
                model: Some("assets/beacon.glb".into()),
            },
        )
        .map_err(|e| e.message)?;

        ai_patrols::set_companion(spawned_npc.ref_id, true).map_err(|e| e.message)?;
        let _patrol = ai_patrols::order_patrol(
            spawned_npc.ref_id,
            &[
                Vec3 {
                    x: 100.0,
                    y: 200.0,
                    z: 10.0,
                },
                Vec3 {
                    x: 300.0,
                    y: 200.0,
                    z: 10.0,
                },
            ],
            true,
            MoveSpeed::Jog,
            2.0,
        )
        .map_err(|e| e.message)?;

        let _dlg = dialogue_audio::register_dialogue_root(
            DialogueTarget::ActorRef(spawned_npc.ref_id),
            "root",
            "Perimeter is clear, Courier.",
            &[
                DialogueChoice {
                    id: "speech_join".into(),
                    text: "Join my squad.".into(),
                    check: Some(DialogueCheck::Skill((43, 50))),
                    goodbye: false,
                },
                DialogueChoice {
                    id: "caps_supply".into(),
                    text: "Share your spare cells.".into(),
                    check: Some(DialogueCheck::Caps(200)),
                    goodbye: false,
                },
                DialogueChoice {
                    id: "bye".into(),
                    text: "Stay sharp.".into(),
                    check: None,
                    goodbye: true,
                },
            ],
        )
        .map_err(|e| e.message)?;

        let _prompt = dialogue_audio::register_activator_prompt(
            ActivatorTarget::WorldRef(spawned_beacon.ref_id),
            "Camp Supply Beacon",
            "Tune Beacon",
        )
        .map_err(|e| e.message)?;

        dialogue_audio::say_line(
            spawned_npc.ref_id,
            "Systems online.",
            Some("assets/vera_hello.wav"),
            2.5,
        )
        .map_err(|e| e.message)?;

        Ok(())
    }

    fn on_event_v02(_event: EventV02) {}

    fn on_dialogue_choice(event: DialogueChoiceEvent) -> DialogueResponse {
        if event.choice_id == "speech_join" && event.check_passed {
            DialogueResponse {
                next_node_id: "joined".into(),
                text: "You've got a deal, Courier.".into(),
                choices: vec![DialogueChoice {
                    id: "bye".into(),
                    text: "Let's move.".into(),
                    check: None,
                    goodbye: true,
                }],
                close: false,
                audio_asset: Some("assets/vera_hello.wav".into()),
                duration_secs: 2.0,
            }
        } else {
            DialogueResponse {
                next_node_id: "end".into(),
                text: "Not right now.".into(),
                choices: Vec::new(),
                close: true,
                audio_asset: None,
                duration_secs: 1.5,
            }
        }
    }
}

nvforever_codemod::export_codemod_v02!(Phase2cParityMod);
