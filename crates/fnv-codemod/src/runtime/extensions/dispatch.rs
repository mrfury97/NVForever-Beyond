use super::*;

fn id(form: Option<FormId>) -> Option<u32> {
    form.map(|f| f.0)
}

impl Host {
    pub fn gameplay_stage(&mut self, game: &mut Game<'_>, dt: Option<f32>) {
        if !self.call_stack.is_empty() {
            return;
        }
        self.purge_faulted_boxes(Some(game));
        self.begin_frame(super::super::GameTime {
            frame: game.frame,
            in_menu_mode: game.in_menu(),
            ..self.time
        });
        for _ in 0..game_api::MAX_LIFECYCLE_EVENTS_PER_STAGE {
            let Some(event) = game.next_code_mod_lifecycle_event() else {
                break;
            };
            self.deliver_event(game, event);
        }
        let mut remaining = game_api::MAX_QUEUED_GAMEPLAY_EVENTS;
        self.drain_events(game, &mut remaining);
        self.drain_phase2b_events(Some(game));
        self.drain_interop_topic_events(Some(game));
        if let Some(dt) = dt {
            self.deliver_event(game, Event::Tick(dt));
            self.drain_events(game, &mut remaining);
            self.drain_phase2b_events(Some(game));
            self.drain_interop_topic_events(Some(game));
        }
        game.finish_code_mod_stage();
    }

    fn drain_events(&mut self, game: &mut Game<'_>, remaining: &mut usize) {
        while *remaining != 0 {
            let Some(event) = game.next_code_mod_event() else {
                break;
            };
            *remaining -= 1;
            self.deliver_event(game, event);
        }
    }

    pub(in crate::runtime) fn deliver_game_loaded_to(&mut self, game: &mut Game<'_>, id: &str) {
        let Some(index) = self.mods.iter().position(|m| m.id == id) else { return };
        let Some(tier) = self.mods[index].gameplay.as_ref() else { return };
        let (kind, subject, form) = event_key(Event::GameLoaded);
        let data = tier.store.data();
        let interested = tier.on_event.is_some() && data.permissions.contains("events")
            && data.extensions.filters.iter().any(|f| f.kind == kind
                && f.subject.is_none_or(|v| Some(v) == subject)
                && f.form.is_none_or(|v| Some(v) == form));
        if interested {
            let _ = self.run_gameplay(index, Some(game), GuestCall::Event(event_payload(Event::GameLoaded, kind)));
        }
    }

    fn deliver_event(&mut self, game: &mut Game<'_>, event: Event) {
        let (kind, subject, form) = event_key(event);
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event.is_none() {
                continue;
            }
            let data = tier.store.data();
            let interested = match event {
                Event::BoxAnswer { instance_id, .. } => {
                    data.instance_id == instance_id && data.permissions.contains("ui")
                }
                _ => {
                    data.permissions.contains("events")
                        && data.extensions.filters.iter().any(|f| {
                            f.kind == kind
                                && f.subject.is_none_or(|value| Some(value) == subject)
                                && f.form.is_none_or(|value| Some(value) == form)
                        })
                }
            };
            if interested {
                let _ = self.run_gameplay(
                    index,
                    Some(game),
                    GuestCall::Event(event_payload(event, kind)),
                );
            }
        }
    }

    pub fn apply_hook(&mut self, game: &mut Game<'_>, hook: Hook, mut value: f64) -> f64 {
        if !self.call_stack.is_empty() {
            return value;
        }
        self.purge_faulted_boxes(Some(game));
        // Inline hooks can run before the game's end-of-frame stage.
        self.begin_frame(super::super::GameTime {
            frame: game.frame,
            ..self.time
        });
        let kind = hook_kind(hook);
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            let data = tier.store.data();
            if !data.permissions.contains("hooks") || data.extensions.hooks & (1 << kind as u8) == 0
            {
                continue;
            }
            let call = GuestCall::Hook(kind, encode_hook(hook, value));
            if let Ok((GuestOutput::Hook(bytes), _)) = self.run_gameplay(index, Some(game), call) {
                if let Some(result) = decode_hook(kind, &bytes) {
                    value = result;
                }
            }
        }
        value
    }
}

fn event_key(event: Event) -> (events::Kind, Option<u32>, Option<u32>) {
    use events::Kind as K;
    match event {
        Event::GameLoaded => (K::GameLoaded, None, None),
        Event::NewGame => (K::NewGame, None, None),
        Event::BeforeSave => (K::BeforeSave, None, None),
        Event::Cell { cell, attached } => (
            if attached {
                K::CellAttached
            } else {
                K::CellDetached
            },
            None,
            Some(cell.0),
        ),
        Event::Ref3d { reference, loaded } => (
            if loaded { K::Load3d } else { K::Unload3d },
            Some(reference.0),
            None,
        ),
        Event::Equip {
            actor,
            item,
            equipped,
        } => (
            if equipped { K::Equip } else { K::Unequip },
            Some(actor.0),
            Some(item.0),
        ),
        Event::Item {
            holder,
            item,
            count,
            ..
        } => (
            if count > 0 {
                K::ItemAdded
            } else {
                K::ItemRemoved
            },
            Some(holder.0),
            Some(item.0),
        ),
        Event::Hit { target, info } => (K::Hit, Some(target.0), id(info.weapon)),
        Event::Death { actor, .. } => (K::Death, Some(actor.0), None),
        Event::Activate { target, .. } => (K::Activate, Some(target.0), None),
        Event::Combat { actor, started, .. } => (
            if started {
                K::CombatStart
            } else {
                K::CombatEnd
            },
            Some(actor.0),
            None,
        ),
        Event::QuestStage { quest, .. } => (K::QuestStage, None, Some(quest.0)),
        Event::Menu { open, .. } => (if open { K::MenuOpen } else { K::MenuClose }, None, None),
        Event::BoxAnswer { .. } => (K::MessageBoxAnswer, None, None),
        Event::Tick(_) => (K::Tick, None, None),
    }
}

fn event_payload(event: Event, kind: events::Kind) -> events::Event {
    use events::Event as W;
    match event {
        Event::GameLoaded => W::GameLoaded,
        Event::NewGame => W::NewGame,
        Event::BeforeSave => W::BeforeSave,
        Event::Cell { cell, .. } => W::Cell((kind, cell.0)),
        Event::Ref3d {
            reference,
            loaded: true,
        } => W::Load3d(reference.0),
        Event::Ref3d {
            reference,
            loaded: false,
        } => W::Unload3d(reference.0),
        Event::Equip {
            actor,
            item,
            equipped,
        } => {
            let info = events::EquipInfo {
                actor: actor.0,
                item: item.0,
            };
            if equipped {
                W::Equip(info)
            } else {
                W::Unequip(info)
            }
        }
        Event::Item {
            holder,
            item,
            count,
            from,
        } => W::Item(events::ItemInfo {
            holder: holder.0,
            item: item.0,
            count,
            from: id(from),
        }),
        Event::Hit { target, info } => W::Hit(events::HitInfo {
            target: target.0,
            attacker: id(info.attacker),
            weapon: id(info.weapon),
            projectile: id(info.projectile),
            damage: info.damage,
            body_part: info.body_part.map(str::to_owned),
            critical: info.critical,
            sneak: info.sneak,
        }),
        Event::Death { actor, killer } => W::Death(events::DeathInfo {
            actor: actor.0,
            killer: id(killer),
        }),
        Event::Activate { target, by } => W::Activate(events::ActivateInfo {
            target: target.0,
            by: by.0,
        }),
        Event::Combat { actor, target, .. } => W::Combat((kind, actor.0, id(target))),
        Event::QuestStage { quest, stage } => W::QuestStage((quest.0, stage)),
        Event::Menu { code, .. } => W::Menu((kind, game_api::menu_name(code))),
        Event::BoxAnswer { id, button, .. } => W::MessageBoxAnswer((id, button)),
        Event::Tick(dt) => W::Tick(dt),
    }
}

fn hook_kind(hook: Hook) -> hooks::Hook {
    use hooks::Hook as K;
    match hook {
        Hook::Damage { .. } => K::Damage,
        Hook::HitChance { .. } => K::HitChance,
        Hook::BarterPrice { .. } => K::BarterPrice,
        Hook::XpReward { .. } => K::XpReward,
        Hook::LootRoll { .. } => K::LootRoll,
        Hook::FallDamage { .. } => K::FallDamage,
    }
}

fn encode_hook(hook: Hook, value: f64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(crate::DamageInput::ENCODED_BYTES);
    bytes.push(crate::HOOK_PAYLOAD_VERSION);
    bytes.extend(value.to_le_bytes());
    let mut form = |f: FormId| bytes.extend(f.0.to_le_bytes());
    match hook {
        Hook::Damage {
            target,
            attacker,
            weapon,
        } => {
            form(target);
            form(attacker.unwrap_or(FormId(0)));
            form(weapon.unwrap_or(FormId(0)));
        }
        Hook::HitChance { target, weapon } => {
            form(target);
            form(weapon);
        }
        Hook::BarterPrice {
            vendor,
            item,
            buying,
        } => {
            form(vendor);
            form(item);
            bytes.push(u8::from(buying));
        }
        Hook::XpReward { source } => bytes.extend(source.to_le_bytes()),
        Hook::LootRoll { holder, list } => {
            form(holder);
            form(list);
        }
        Hook::FallDamage { actor } => form(actor),
    }
    bytes
}

fn decode_hook(kind: hooks::Hook, bytes: &[u8]) -> Option<f64> {
    let (&crate::HOOK_PAYLOAD_VERSION, data) = bytes.split_first()? else {
        return None;
    };
    let value = f64::from_le_bytes(data.try_into().ok()?);
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    use hooks::Hook as K;
    match kind {
        K::HitChance if value > 100.0 => None,
        K::BarterPrice | K::XpReward if value > f64::from(u32::MAX) => None,
        K::Damage | K::FallDamage if value > f64::from(f32::MAX) => None,
        K::LootRoll if value > 16.0 || value.fract() != 0.0 => None,
        _ => Some(value),
    }
}
