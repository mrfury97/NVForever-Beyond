// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::{
    combat_pipeline, events_v02, hud_overlay, mod_scope, CodeModV02, DamageDecision, EventKindV02,
    EventV02, HudBarSpec, HudIconSpec, HudRectSpec, HudTextSpec, PreDamageEvent, ProjectileSpec,
    ProjectileVisual, RadialEntry, RadialMenuSpec, Rgba, TextAlign,
};
use nvforever_codemod::{export_codemod_v02, log};

struct P2b1Fixture;

impl CodeModV02 for P2b1Fixture {
    fn init() -> Result<(), String> {
        let sp = hud_overlay::world_to_screen(Vec3 {
            x: 100.0,
            y: 200.0,
            z: 50.0,
        })
        .ok_or("world_to_screen returned none")?;
        if !sp.on_screen {
            return Err("expected on_screen".into());
        }

        let rect = hud_overlay::draw_rect(HudRectSpec {
            x: 0.05,
            y: 0.05,
            w: 0.25,
            h: 0.12,
            fill: Rgba { r: 0.05, g: 0.08, b: 0.12, a: 0.8 },
            border_width: 2.0,
            border_color: Rgba { r: 1.0, g: 0.78, b: 0.2, a: 1.0 },
            z_order: 1,
            ttl_secs: None,
        })
        .map_err(|e| e.message)?;

        hud_overlay::update_rect(
            rect,
            HudRectSpec {
                x: 0.05,
                y: 0.05,
                w: 0.28,
                h: 0.12,
                fill: Rgba { r: 0.05, g: 0.08, b: 0.12, a: 0.85 },
                border_width: 2.0,
                border_color: Rgba { r: 1.0, g: 0.78, b: 0.2, a: 1.0 },
                z_order: 1,
                ttl_secs: None,
            },
        )
        .map_err(|e| e.message)?;

        let bar = hud_overlay::draw_bar(&HudBarSpec {
            x: 0.06,
            y: 0.11,
            w: 0.22,
            h: 0.03,
            value: 0.75,
            fill: Rgba { r: 0.2, g: 0.9, b: 0.4, a: 1.0 },
            bg: Rgba { r: 0.1, g: 0.1, b: 0.1, a: 0.8 },
            border_color: Rgba { r: 1.0, g: 0.85, b: 0.3, a: 1.0 },
            label: Some("SHIELD 75%".into()),
            z_order: 2,
            ttl_secs: None,
        })
        .map_err(|e| e.message)?;

        hud_overlay::update_bar(
            bar,
            &HudBarSpec {
                x: 0.06,
                y: 0.11,
                w: 0.22,
                h: 0.03,
                value: 0.85,
                fill: Rgba { r: 0.2, g: 0.9, b: 0.4, a: 1.0 },
                bg: Rgba { r: 0.1, g: 0.1, b: 0.1, a: 0.8 },
                border_color: Rgba { r: 1.0, g: 0.85, b: 0.3, a: 1.0 },
                label: Some("SHIELD 85%".into()),
                z_order: 2,
                ttl_secs: None,
            },
        )
        .map_err(|e| e.message)?;

        let text = hud_overlay::draw_text(&HudTextSpec {
            x: 0.06,
            y: 0.06,
            text: "PARRY ACTIVE".into(),
            font_size: 20.0,
            color: Rgba { r: 1.0, g: 0.9, b: 0.5, a: 1.0 },
            align: TextAlign::Left,
            shadow: true,
            z_order: 3,
            ttl_secs: Some(30.0),
        })
        .map_err(|e| e.message)?;

        hud_overlay::update_text(
            text,
            &HudTextSpec {
                x: 0.06,
                y: 0.06,
                text: "PARRY READY".into(),
                font_size: 20.0,
                color: Rgba { r: 1.0, g: 0.9, b: 0.5, a: 1.0 },
                align: TextAlign::Left,
                shadow: true,
                z_order: 3,
                ttl_secs: Some(30.0),
            },
        )
        .map_err(|e| e.message)?;

        let _icon = hud_overlay::draw_icon(&HudIconSpec {
            asset: "assets/emblem.png".into(),
            x: 0.27,
            y: 0.06,
            w: 0.04,
            h: 0.06,
            tint: Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            z_order: 4,
            ttl_secs: None,
        })
        .map_err(|e| e.message)?;

        let radial = hud_overlay::draw_radial_menu(&RadialMenuSpec {
            center_x: 0.5,
            center_y: 0.5,
            inner_radius: 0.06,
            outer_radius: 0.20,
            entries: vec![
                RadialEntry {
                    id: "parry".into(),
                    label: "Parry Stance".into(),
                    icon: None,
                    color: Rgba { r: 0.15, g: 0.35, b: 0.55, a: 0.85 },
                },
                RadialEntry {
                    id: "plasma".into(),
                    label: "Arc Bolt".into(),
                    icon: None,
                    color: Rgba { r: 0.55, g: 0.25, b: 0.15, a: 0.85 },
                },
            ],
            z_order: 10,
        })
        .map_err(|e| e.message)?;

        events_v02::subscribe(EventKindV02::RadialSelect).map_err(|e| e.message)?;
        combat_pipeline::subscribe_pre_damage().map_err(|e| e.message)?;

        let _proj = combat_pipeline::spawn_projectile(&ProjectileSpec {
            visual: ProjectileVisual::Asset("procedural:sphere".into()),
            origin: Vec3 { x: 0.0, y: 120.0, z: 80.0 },
            direction: Vec3 { x: 0.0, y: 1.0, z: 0.2 },
            speed: 600.0,
            gravity_scale: 0.5,
            homing_target: None,
            homing_turn_rate: 0.0,
            max_bounces: 2,
            damage: 40.0,
            shooter: Some(0x14),
            impact_radius: 120.0,
            impact_color: Rgba { r: 0.2, g: 0.9, b: 1.0, a: 1.0 },
            lifetime_secs: 6.0,
        })
        .map_err(|e| e.message)?;

        // Release radial menu handle to verify mod-scope cleanup works on HudElement too.
        let _ = mod_scope::release_handle(radial);
        Ok(())
    }

    fn on_event_v02(event: EventV02) {
        if let EventV02::RadialSelect(info) = event {
            log::write(
                log::Level::Info,
                &format!("radial:{}:{}", info.handle, info.entry_id),
            );
        }
    }

    fn on_pre_damage(event: PreDamageEvent) -> DamageDecision {
        if event.is_headshot {
            DamageDecision {
                scale: 1.0,
                flat_delta: 0.0,
                cancel: true,
                reflect_to_attacker: 12.0,
            }
        } else {
            DamageDecision {
                scale: 0.5,
                flat_delta: -5.0,
                cancel: false,
                reflect_to_attacker: 10.0,
            }
        }
    }
}

export_codemod_v02!(P2b1Fixture);
