use super::{
    bridge,
    nvforever::api::{actors, forms, globals, inventory, quests, refs, script, storage},
    persistence,
    types::{self, ErrorCode},
    Data, Game,
};
use fnv_game::{
    functions::{
        self,
        codemod::{Param, ParamKind, Signature},
        Args, Ctx, Kind,
    },
    game::InstKey,
};
use fnv_script::vm::{ArgValue, Value};
use fnv_sim::{world::SimError, FormId};
use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
};

type GuestResult<T> = Result<T, types::Error>;
type HostResult<T> = wasmtime::Result<T>;

pub(super) fn error(code: ErrorCode, message: impl Into<String>) -> types::Error {
    types::Error {
        code,
        message: message.into(),
    }
}

fn fail(message: impl std::fmt::Display) -> types::Error {
    error(ErrorCode::Failed, message.to_string())
}

fn world_error(value: SimError) -> types::Error {
    let code = match value {
        SimError::UnknownRef(_) | SimError::UnknownForm(_) | SimError::MissingGlobal(_) => {
            ErrorCode::NotFound
        }
        SimError::NoInventory(_) | SimError::NotAnItem(_) | SimError::NoActorValues(_) => {
            ErrorCode::WrongType
        }
        SimError::UnknownActorValue(_) | SimError::BadCount(_) => ErrorCode::InvalidArg,
        _ => ErrorCode::Failed,
    };
    error(code, value.to_string())
}

pub(super) fn trap(e: types::Error) -> wasmtime::Error {
    wasmtime::Error::msg(format!("{:?}: {}", e.code, e.message))
}

impl Data {
    pub(super) fn check_permission(&self, permission: &str) -> GuestResult<()> {
        if !self.permissions.contains(permission) {
            return Err(error(
                ErrorCode::Denied,
                format!("permission {permission} is required"),
            ));
        }
        Ok(())
    }

    pub(super) fn permit(&self, permission: &str) -> GuestResult<()> {
        self.check_permission(permission)?;
        if permission == "game.write" && self.in_hook {
            return Err(error(
                ErrorCode::WrongStage,
                "gameplay writes cannot run in a hook",
            ));
        }
        if self.visual_log.is_some() {
            return Err(error(
                ErrorCode::WrongStage,
                "gameplay API called from the visual tier",
            ));
        }
        Ok(())
    }

    async fn inspect<T: Send + 'static>(
        &mut self,
        call: impl FnOnce(&Game<'_>) -> GuestResult<T> + Send + 'static,
    ) -> GuestResult<T> {
        self.game("game.read", move |game| call(game)).await
    }

    pub(super) async fn game<T: Send + 'static>(
        &mut self,
        permission: &str,
        call: impl FnOnce(&mut Game<'_>) -> GuestResult<T> + Send + 'static,
    ) -> GuestResult<T> {
        self.permit(permission)?;
        self.bridge
            .request(move |_, game| {
                let game = game
                    .ok_or_else(|| error(ErrorCode::NotLoaded, "no game attached to this call"))?;
                call(game)
            })
            .await
    }
}

fn context(unit: impl Into<Arc<str>>, on: Option<u32>) -> Ctx {
    Ctx {
        unit: unit.into(),
        opcode: 0,
        on: on.map(FormId),
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    }
}

fn verb(game: &mut Game<'_>, name: &str, on: Option<u32>, args: &[ArgValue]) -> GuestResult<Value> {
    let Some(Kind::Impl(f)) = functions::lookup_name(name) else {
        return Err(error(
            ErrorCode::Failed,
            format!("unknown gameplay verb {name}"),
        ));
    };
    let mut ctx = context("codemod", on);
    ctx.opcode = game.data.table.by_name(name).unwrap_or(0);
    let result = functions::without_unread(|| f(game, &ctx, &Args(args)));
    result.map_err(fail)
}

fn form(id: u32) -> ArgValue {
    ArgValue::Value(Value::Ref(id))
}

fn number(n: impl Into<f64>) -> ArgValue {
    ArgValue::Value(Value::Num(n.into()))
}

fn count_arg(n: i32) -> GuestResult<ArgValue> {
    if n <= 0 {
        return Err(error(ErrorCode::InvalidArg, "count must be positive"));
    }
    Ok(number(n))
}

fn finite(n: f64) -> GuestResult<ArgValue> {
    if !n.is_finite() || !(n as f32).is_finite() {
        return Err(error(ErrorCode::InvalidArg, "expected a finite number"));
    }
    Ok(number(n))
}

fn vec3([x, y, z]: [f32; 3]) -> types::Vec3 {
    types::Vec3 { x, y, z }
}

fn quest_var(game: &Game<'_>, q: u32, name: &str) -> GuestResult<(InstKey, FormId, u16)> {
    let quest = FormId(q);
    let script = game
        .data
        .quests
        .get(&quest)
        .and_then(|q| q.script)
        .ok_or_else(|| error(ErrorCode::NotFound, "quest has no script"))?;
    let index = game
        .data
        .script(script)
        .and_then(|c| c.var_index(name))
        .ok_or_else(|| error(ErrorCode::NotFound, "unknown quest variable"))?;
    Ok((InstKey::Quest { quest }, script, index))
}

fn known_quest(game: &Game<'_>, q: u32) -> GuestResult<FormId> {
    let id = FormId(q);
    if !game.data.is_quest(id) {
        return Err(error(ErrorCode::NotFound, "unknown quest"));
    }
    Ok(id)
}

fn actor(game: &Game<'_>, r: u32) -> GuestResult<FormId> {
    let id = FormId(r);
    if !matches!(
        functions::base_of(game, id)
            .and_then(|base| game.data.sig(base))
            .as_ref(),
        Some(b"NPC_" | b"CREA")
    ) {
        return Err(error(ErrorCode::WrongType, "reference is not an actor"));
    }
    Ok(id)
}

fn av(game: &Game<'_>, name: &str) -> GuestResult<u16> {
    functions::av_code(game, name).map_err(|message| error(ErrorCode::InvalidArg, message))
}

fn ref_pose(game: &Game<'_>, id: u32) -> GuestResult<(Option<FormId>, [f32; 3], [f32; 3])> {
    let id = FormId(id);
    if let Some(r) = game.world.peek(id) {
        Ok((r.cell, r.pos, r.rot))
    } else if let Some(r) = game.world.placed.get(id) {
        Ok((r.cell, r.pos, r.rot))
    } else {
        Err(world_error(SimError::UnknownRef(id)))
    }
}

const MAX_BULK_RESULTS: usize = 1024;

impl forms::Host for Data {
    async fn resolve(&mut self, plugin: String, local_id: u32) -> HostResult<GuestResult<u32>> {
        Ok(self
            .inspect(move |g| {
                if local_id > 0xFFFFFF {
                    return Err(error(
                        ErrorCode::InvalidArg,
                        "local form ID exceeds 24 bits",
                    ));
                }
                let index = g
                    .data
                    .load_order
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(&plugin))
                    .filter(|i| *i < 255)
                    .ok_or_else(|| error(ErrorCode::NotLoaded, "plugin is not loaded"))?;
                let id = FormId(((index as u32) << 24) | local_id);
                g.data
                    .sig(id)
                    .or_else(|| g.world.forms.get(id).map(|f| f.sig))
                    .map(|_| id.0)
                    .ok_or_else(|| error(ErrorCode::NotFound, "unknown form"))
            })
            .await)
    }
    async fn by_editor_id(&mut self, edid: String) -> HostResult<Option<u32>> {
        self.inspect(move |g| Ok(g.data.by_edid(&edid).map(|id| id.0)))
            .await
            .map_err(trap)
    }
    async fn form_type(&mut self, f: u32) -> HostResult<GuestResult<String>> {
        Ok(self
            .inspect(move |g| {
                let id = FormId(f);
                g.data
                    .sig(id)
                    .or_else(|| g.world.forms.get(id).map(|form| form.sig))
                    .map(|sig| String::from_utf8_lossy(&sig).into_owned())
                    .ok_or_else(|| error(ErrorCode::NotFound, "unknown form"))
            })
            .await)
    }
    async fn editor_id(&mut self, f: u32) -> HostResult<Option<String>> {
        self.inspect(move |g| {
            Ok(g.data
                .edid_of
                .get(&FormId(f))
                .cloned()
                .or_else(|| g.world.forms.get(FormId(f))?.edid.clone()))
        })
        .await
        .map_err(trap)
    }
    async fn name(&mut self, f: u32) -> HostResult<Option<String>> {
        self.inspect(move |g| {
            Ok(g.data
                .full_names
                .get(&FormId(f))
                .cloned()
                .or_else(|| g.world.forms.get(FormId(f))?.name.clone()))
        })
        .await
        .map_err(trap)
    }
    async fn value(&mut self, f: u32) -> HostResult<Option<i32>> {
        self.inspect(move |g| {
            Ok(g.world
                .resolve_item(FormId(f))
                .and_then(|item| item.value.or(item.money)))
        })
        .await
        .map_err(trap)
    }
    async fn weight(&mut self, f: u32) -> HostResult<Option<f32>> {
        self.inspect(move |g| Ok(g.world.effective_weight(FormId(f))))
            .await
            .map_err(trap)
    }
    async fn model_path(&mut self, f: u32) -> HostResult<Option<String>> {
        self.inspect(move |g| {
            let id = FormId(f);
            Ok(g.data
                .record_all(id, "MODL")
                .into_iter()
                .find_map(|record| {
                    record
                        .as_str()
                        .or_else(|| record.get("path")?.as_str())
                        .map(str::to_owned)
                }))
        })
        .await
        .map_err(trap)
    }
    async fn keywords_or_flags(&mut self, f: u32) -> HostResult<Vec<String>> {
        self.inspect(move |g| {
            let id = FormId(f);
            let mut flags = BTreeSet::new();
            if g.world.is_quest_item(id) {
                flags.insert("Quest Item".into());
            }
            if g.world.effective_non_playable(id) {
                flags.insert("Non-Playable".into());
            }
            if g.world.effective_power_armor(id) {
                flags.insert("Power Armor".into());
            }
            Ok(flags.into_iter().collect())
        })
        .await
        .map_err(trap)
    }
}

impl refs::Host for Data {
    async fn base(&mut self, r: u32) -> HostResult<GuestResult<u32>> {
        Ok(self
            .inspect(move |g| {
                let id = FormId(r);
                g.world
                    .peek(id)
                    .map(|r| r.base)
                    .or_else(|| g.world.placed.get(id).map(|r| r.base))
                    .or_else(|| (id == FormId::PLAYER_REF).then_some(FormId::PLAYER_BASE))
                    .map(|base| base.0)
                    .ok_or_else(|| world_error(SimError::UnknownRef(id)))
            })
            .await)
    }
    async fn position(&mut self, r: u32) -> HostResult<GuestResult<types::Vec3>> {
        Ok(self.inspect(move |g| Ok(vec3(ref_pose(g, r)?.1))).await)
    }
    async fn angle(&mut self, r: u32) -> HostResult<GuestResult<types::Vec3>> {
        Ok(self.inspect(move |g| Ok(vec3(ref_pose(g, r)?.2))).await)
    }
    async fn cell(&mut self, r: u32) -> HostResult<GuestResult<u32>> {
        Ok(self
            .inspect(move |g| {
                ref_pose(g, r)?
                    .0
                    .map(|id| id.0)
                    .ok_or_else(|| error(ErrorCode::NotLoaded, "reference has no cell"))
            })
            .await)
    }
    async fn is_disabled(&mut self, r: u32) -> HostResult<bool> {
        self.inspect(move |g| Ok(g.world.is_enabled(FormId(r)).is_ok_and(|enabled| !enabled)))
            .await
            .map_err(trap)
    }
    async fn is_3d_loaded(&mut self, r: u32) -> HostResult<bool> {
        self.inspect(move |g| {
            let r = FormId(r);
            Ok(g.present(r) && g.cell_of(r).is_some_and(|c| g.loaded_cells.contains(&c)))
        })
        .await
        .map_err(trap)
    }
    async fn distance(&mut self, a: u32, b: u32) -> HostResult<GuestResult<f32>> {
        Ok(self
            .inspect(move |g| {
                let (cell_a, a, _) = ref_pose(g, a)?;
                let (cell_b, b, _) = ref_pose(g, b)?;
                let space =
                    |cell: Option<FormId>| cell.map(|c| g.world.placed.world_of(c).unwrap_or(c));
                if cell_a.is_none() || space(cell_a) != space(cell_b) {
                    return Ok(f32::MAX);
                }
                Ok((0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt())
            })
            .await)
    }
    async fn move_to(
        &mut self,
        r: u32,
        target: u32,
        offset: types::Vec3,
    ) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                verb(
                    g,
                    "MoveTo",
                    Some(r),
                    &[
                        form(target),
                        finite(offset.x.into())?,
                        finite(offset.y.into())?,
                        finite(offset.z.into())?,
                    ],
                )?;
                Ok(())
            })
            .await)
    }
    async fn set_position(&mut self, r: u32, p: types::Vec3) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                if ![p.x, p.y, p.z].into_iter().all(f32::is_finite) {
                    return Err(error(ErrorCode::InvalidArg, "position must be finite"));
                }
                g.set_ref_position_by_script(FormId(r), [p.x, p.y, p.z])
                    .map_err(fail)
            })
            .await)
    }
    async fn enable(&mut self, r: u32, fade: bool) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                verb(g, "Enable", Some(r), &[number(u8::from(fade))]).map(|_| ())
            })
            .await)
    }
    async fn disable(&mut self, r: u32, fade: bool) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                verb(g, "Disable", Some(r), &[number(u8::from(fade))]).map(|_| ())
            })
            .await)
    }
    async fn place_at(&mut self, base: u32, at: u32, count: i32) -> HostResult<GuestResult<u32>> {
        Ok(self
            .game("game.write", move |g| {
                if !(1..=1024).contains(&count) {
                    return Err(error(
                        ErrorCode::InvalidArg,
                        "placement count must be between 1 and 1024",
                    ));
                }
                verb(g, "PlaceAtMe", Some(at), &[form(base), number(count)])?
                    .as_form()
                    .ok_or_else(|| error(ErrorCode::Failed, "no reference placed"))
            })
            .await)
    }
    async fn player(&mut self) -> HostResult<u32> {
        self.inspect(move |_| Ok(FormId::PLAYER_REF.0))
            .await
            .map_err(trap)
    }
}

impl super::v031::actor_query::Host for Data {
    async fn get_position(&mut self, r: u32) -> HostResult<GuestResult<types::Vec3>> {
        Ok(self.inspect(move |g| {
            actor(g, r)?;
            Ok(vec3(ref_pose(g, r)?.1))
        }).await)
    }

    async fn get_heading(&mut self, r: u32) -> HostResult<GuestResult<f32>> {
        Ok(self.inspect(move |g| {
            actor(g, r)?;
            Ok(ref_pose(g, r)?.2[2].to_degrees().rem_euclid(360.0))
        }).await)
    }

    async fn get_equipped_weapon(&mut self, r: u32) -> HostResult<GuestResult<Option<u32>>> {
        Ok(self.inspect(move |g| {
            let id = actor(g, r)?;
            Ok(g.world.inspect_inventory(id).ok().and_then(|inv| {
                inv.equipped_iter().find(|&w| g.data.sig(w).as_ref() == Some(b"WEAP")).map(|w| w.0)
            }))
        }).await)
    }
}

impl actors::Host for Data {
    async fn get_av(&mut self, a: u32, name: String) -> HostResult<GuestResult<f64>> {
        Ok(self
            .inspect(move |g| {
                let id = actor(g, a)?;
                functions::inspect_actor_value(g, id, av(g, &name)?).map_err(fail)
            })
            .await)
    }
    async fn get_base_av(&mut self, a: u32, name: String) -> HostResult<GuestResult<f64>> {
        Ok(self
            .inspect(move |g| {
                let id = actor(g, a)?;
                functions::inspect_actor_value_base(g, id, av(g, &name)?).map_err(fail)
            })
            .await)
    }
    async fn is_dead(&mut self, a: u32) -> HostResult<bool> {
        self.inspect(move |g| Ok(g.is_dead(FormId(a))))
            .await
            .map_err(trap)
    }
    async fn level(&mut self, a: u32) -> HostResult<GuestResult<u16>> {
        Ok(self
            .inspect(move |g| Ok(g.actor_level(actor(g, a)?).round() as u16))
            .await)
    }
    async fn race(&mut self, a: u32) -> HostResult<GuestResult<u32>> {
        Ok(self
            .inspect(move |g| {
                let id = actor(g, a)?;
                g.actor_race(id)
                    .map(|r| r.0)
                    .ok_or_else(|| error(ErrorCode::NotFound, "actor has no race"))
            })
            .await)
    }
    async fn is_female(&mut self, a: u32) -> HostResult<GuestResult<bool>> {
        Ok(self
            .inspect(move |g| {
                let id = actor(g, a)?;
                Ok(g.actor_female(id))
            })
            .await)
    }
    async fn faction_rank(&mut self, a: u32, f: u32) -> HostResult<Option<i8>> {
        self.inspect(move |g| {
            let rank = functions::faction_rank(g, FormId(a), FormId(f));
            Ok(i8::try_from(rank).ok().filter(|rank| *rank >= 0))
        })
        .await
        .map_err(trap)
    }
    async fn equipped(&mut self, a: u32) -> HostResult<Vec<u32>> {
        self.inspect(move |g| {
            Ok(g.world
                .inspect_inventory(FormId(a))
                .ok()
                .map(|i| i.equipped_iter().map(|id| id.0).collect())
                .unwrap_or_default())
        })
        .await
        .map_err(trap)
    }
    async fn in_combat(&mut self, a: u32) -> HostResult<bool> {
        self.inspect(move |g| {
            let a = FormId(a);
            Ok(if a == FormId::PLAYER_REF {
                g.player_in_combat()
            } else {
                g.awareness.state(a).in_combat()
            })
        })
        .await
        .map_err(trap)
    }
    async fn combat_target(&mut self, a: u32) -> HostResult<Option<u32>> {
        self.inspect(move |g| Ok(g.combat_target_of(FormId(a)).map(|id| id.0)))
            .await
            .map_err(trap)
    }
    async fn set_av(&mut self, a: u32, name: String, value: f64) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                let code = ArgValue::Enum(av(g, &name)?);
                verb(g, "SetActorValue", Some(a), &[code, finite(value)?]).map(|_| ())
            })
            .await)
    }
    async fn mod_av(&mut self, a: u32, name: String, value: f64) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                let code = ArgValue::Enum(av(g, &name)?);
                verb(g, "ModActorValue", Some(a), &[code, finite(value)?]).map(|_| ())
            })
            .await)
    }
    async fn damage_av(&mut self, a: u32, name: String, value: f64) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                let code = ArgValue::Enum(av(g, &name)?);
                verb(g, "DamageActorValue", Some(a), &[code, finite(value)?]).map(|_| ())
            })
            .await)
    }
    async fn restore_av(
        &mut self,
        a: u32,
        name: String,
        value: f64,
    ) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                let code = ArgValue::Enum(av(g, &name)?);
                verb(g, "RestoreActorValue", Some(a), &[code, finite(value)?]).map(|_| ())
            })
            .await)
    }
    async fn equip(&mut self, a: u32, item: u32, silent: bool) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                verb(
                    g,
                    "EquipItem",
                    Some(a),
                    &[form(item), number(0), number(u8::from(silent))],
                )
                .map(|_| ())
            })
            .await)
    }
    async fn unequip(&mut self, a: u32, item: u32, silent: bool) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                verb(
                    g,
                    "UnequipItem",
                    Some(a),
                    &[form(item), number(0), number(u8::from(silent))],
                )
                .map(|_| ())
            })
            .await)
    }
    async fn kill(&mut self, a: u32, killer: Option<u32>) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                verb(g, "KillActor", Some(a), &[form(killer.unwrap_or(0))]).map(|_| ())
            })
            .await)
    }
    async fn start_combat(&mut self, a: u32, target: u32) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                actor(g, a)?;
                actor(g, target)?;
                verb(g, "StartCombat", Some(a), &[form(target)]).map(|_| ())
            })
            .await)
    }
}

impl inventory::Host for Data {
    async fn count(&mut self, holder: u32, item: u32) -> HostResult<i32> {
        self.inspect(move |g| {
            Ok(g.world
                .inspect_inventory(FormId(holder))
                .map_or(0, |i| i.count(FormId(item))))
        })
        .await
        .map_err(trap)
    }
    async fn items(&mut self, holder: u32) -> HostResult<Vec<inventory::Stack>> {
        self.inspect(move |g| {
            Ok(g.world
                .inspect_inventory(FormId(holder))
                .ok()
                .map(|i| {
                    i.iter()
                        .take(MAX_BULK_RESULTS)
                        .map(|(id, count)| inventory::Stack { item: id.0, count })
                        .collect()
                })
                .unwrap_or_default())
        })
        .await
        .map_err(trap)
    }
    async fn add(
        &mut self,
        holder: u32,
        item: u32,
        count: i32,
        silent: bool,
    ) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                verb(
                    g,
                    "AddItem",
                    Some(holder),
                    &[form(item), count_arg(count)?, number(u8::from(silent))],
                )
                .map(|_| ())
            })
            .await)
    }
    async fn remove(
        &mut self,
        holder: u32,
        item: u32,
        count: i32,
        silent: bool,
    ) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                verb(
                    g,
                    "RemoveItem",
                    Some(holder),
                    &[form(item), count_arg(count)?, number(u8::from(silent))],
                )
                .map(|_| ())
            })
            .await)
    }
}

impl quests::Host for Data {
    async fn stage(&mut self, q: u32) -> HostResult<GuestResult<u16>> {
        Ok(self
            .inspect(move |g| {
                let id = known_quest(g, q)?;
                u16::try_from(g.quest_state(id).stage()).map_err(fail)
            })
            .await)
    }
    async fn is_stage_done(&mut self, q: u32, stage: u16) -> HostResult<bool> {
        self.inspect(move |g| {
            Ok(g.quest_state(FormId(q))
                .stages_done
                .contains(&i32::from(stage)))
        })
        .await
        .map_err(trap)
    }
    async fn is_running(&mut self, q: u32) -> HostResult<bool> {
        self.inspect(move |g| Ok(g.quest_state(FormId(q)).running))
            .await
            .map_err(trap)
    }
    async fn variable(&mut self, q: u32, name: String) -> HostResult<GuestResult<types::Value>> {
        Ok(self
            .inspect(move |g| {
                let (key, _, index) = quest_var(g, q, &name)?;
                bridge::to_wit(super::XVal::from_value(g.var(key, index)), ParamKind::Any)
                    .map_err(Into::into)
            })
            .await)
    }
    async fn set_stage(&mut self, q: u32, stage: u16) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                let id = known_quest(g, q)?;
                if !g.set_stage(id, i32::from(stage)) {
                    return Err(error(ErrorCode::InvalidArg, "quest stage was not set"));
                }
                Ok(())
            })
            .await)
    }
    async fn set_variable(
        &mut self,
        q: u32,
        name: String,
        value: types::Value,
    ) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                let (key, script, index) = quest_var(g, q, &name)?;
                let v = match value {
                    types::Value::None => Value::NONE,
                    types::Value::Form(id) => Value::Ref(id),
                    types::Value::Int(n) => Value::Num(n.into()),
                    types::Value::Number(n) if n.is_finite() => Value::Num(n),
                    _ => {
                        return Err(error(
                            ErrorCode::WrongType,
                            "expected a finite number or form",
                        ));
                    }
                };
                g.store(key, Some(script), index, v, "codemod", false);
                Ok(())
            })
            .await)
    }
    async fn start(&mut self, q: u32) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                let id = known_quest(g, q)?;
                g.start_quest(id);
                Ok(())
            })
            .await)
    }
    async fn stop(&mut self, q: u32) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |g| {
                let id = known_quest(g, q)?;
                g.stop_quest(id);
                Ok(())
            })
            .await)
    }
}

impl globals::Host for Data {
    async fn get(&mut self, id: u32) -> HostResult<GuestResult<f32>> {
        Ok(self
            .inspect(move |game| game.world.global(FormId(id)).map_err(world_error))
            .await)
    }
    async fn set(&mut self, id: u32, v: f32) -> HostResult<GuestResult<()>> {
        Ok(self
            .game("game.write", move |game| {
                finite(v.into())?;
                game.set_global_by_script(FormId(id), v)
                    .map_err(world_error)
            })
            .await)
    }
}

fn param_kind(kind: script::ParamType) -> ParamKind {
    match kind {
        script::ParamType::Int => ParamKind::Int,
        script::ParamType::Number => ParamKind::Number,
        script::ParamType::Form => ParamKind::Form,
        script::ParamType::Ref => ParamKind::Ref,
        script::ParamType::Text => ParamKind::Text,
        script::ParamType::ActorValue => ParamKind::ActorValue,
        script::ParamType::Any => ParamKind::Any,
    }
}

impl script::Host for Data {
    async fn register(
        &mut self,
        name: String,
        params: Vec<script::Param>,
        returns: script::ParamType,
    ) -> HostResult<GuestResult<u32>> {
        if let Err(e) = self.permit("script.functions") {
            return Ok(Err(e));
        }
        if !self.init {
            return Ok(Err(error(
                ErrorCode::WrongStage,
                "script.register is only available during init",
            )));
        }
        let prefix = self.prefix.clone();
        let index = self.mod_index;
        let sig = Signature {
            params: params
                .into_iter()
                .map(|p| Param {
                    name: p.name,
                    kind: param_kind(p.kind),
                    optional: p.optional,
                })
                .collect(),
            returns: param_kind(returns),
        };
        Ok(self
            .bridge
            .request(move |host, game| {
                static TABLE: OnceLock<fnv_script::table::FunctionTable> = OnceLock::new();
                let table = game.map(|g| &g.data.table).unwrap_or_else(|| {
                    TABLE.get_or_init(|| {
                        fnv_script::table::FunctionTable::from_json(
                            include_str!("../../../../schemas/script/functions.json"),
                            fnv_script::table::ENCODINGS_JSON,
                        )
                        .expect("bundled script catalogue is valid")
                    })
                });
                host.registry
                    .register(table, index, &prefix, &name, sig)
                    .map_err(|e| error(ErrorCode::InvalidArg, e))
            })
            .await)
    }

    async fn call(
        &mut self,
        name: String,
        on: Option<u32>,
        args: Vec<types::Value>,
    ) -> HostResult<GuestResult<types::Value>> {
        if let Err(e) = self.permit("game.write") {
            return Ok(Err(e));
        }
        let ctx = context(format!("codemod[{}]", self.id), on);
        Ok(self
            .bridge
            .request(move |host, game| {
                let game = game
                    .ok_or_else(|| error(ErrorCode::NotLoaded, "no game attached to this call"))?;
                let args = args.into_iter().map(bridge::from_wit).collect();
                let kind = match host.registry.by_name(&game.data.table, &name) {
                    Some(Kind::CodeMod { sig, .. }) => host
                        .registry
                        .signature(sig)
                        .map_or(ParamKind::Any, |sig| sig.returns),
                    _ => ParamKind::Any,
                };
                let value = host.call_function(game, &name, &ctx, args)?;
                bridge::to_wit(value, kind).map_err(Into::into)
            })
            .await)
    }
}

impl storage::Host for Data {
    fn get(&mut self, key: String) -> HostResult<Option<Vec<u8>>> {
        self.permit("save").map_err(trap)?;
        Ok(self.storage.get(&key).cloned())
    }

    fn set(&mut self, key: String, data: Vec<u8>) -> HostResult<GuestResult<()>> {
        if let Err(e) = self.permit_mutation("save") {
            return Ok(Err(e));
        }
        if key.len() > fnv_save::MAX_CODE_MOD_KEY_BYTES
            || (self.storage.len() >= fnv_save::MAX_CODE_MOD_STORAGE_KEYS
                && !self.storage.contains_key(&key))
        {
            return Ok(Err(error(
                ErrorCode::InvalidArg,
                "code-mod storage key limit exceeded",
            )));
        }
        let retained = persistence::storage_size(&self.storage)
            .saturating_sub(self.storage.get(&key).map_or(0, |v| key.len() + v.len()));
        if retained
            .saturating_add(key.len())
            .saturating_add(data.len())
            > persistence::MAX_STORAGE_BYTES
        {
            return Ok(Err(error(
                ErrorCode::InvalidArg,
                "code-mod save storage limit exceeded",
            )));
        }
        self.storage.insert(key, data);
        Ok(Ok(()))
    }

    fn remove(&mut self, key: String) -> HostResult<GuestResult<()>> {
        if let Err(e) = self.permit_mutation("save") {
            return Ok(Err(e));
        }
        self.storage.remove(&key);
        Ok(Ok(()))
    }

    fn keys(&mut self) -> HostResult<Vec<String>> {
        self.permit("save").map_err(trap)?;
        Ok(self
            .storage
            .keys()
            .take(MAX_BULK_RESULTS)
            .cloned()
            .collect())
    }
}
