// SPDX-License-Identifier: MIT OR Apache-2.0
use mlua::{Error, IntoLua, Lua, MultiValue, Result, Value as LuaValue};
use nvforever_codemod::{events, script::CallCtx, Hook, HookInput, Value};

macro_rules! names {
    ($kind:ty, $name_fn:ident, $parse_fn:ident, {$($variant:ident => $name:literal),+ $(,)?}) => {
        fn $name_fn(kind: $kind) -> &'static str {
            match kind { $(<$kind>::$variant => $name,)+ }
        }

        pub fn $parse_fn(name: &str) -> Result<$kind> {
            match name {
                $($name => Ok(<$kind>::$variant),)+
                _ => Err(Error::runtime(format!("unknown {} {name:?}", stringify!($kind)))),
            }
        }
    };
}

names!(events::Kind, event_name, event_kind, {
    GameLoaded => "game-loaded", NewGame => "new-game", BeforeSave => "before-save",
    CellAttached => "cell-attached", CellDetached => "cell-detached", Load3d => "load-3d",
    Unload3d => "unload-3d", Equip => "equip", Unequip => "unequip", ItemAdded => "item-added",
    ItemRemoved => "item-removed", Hit => "hit", Death => "death", Activate => "activate",
    CombatStart => "combat-start", CombatEnd => "combat-end", QuestStage => "quest-stage",
    MenuOpen => "menu-open", MenuClose => "menu-close", MessageBoxAnswer => "message-box-answer",
    Tick => "tick",
});

names!(Hook, hook_name, hook_kind, {
    Damage => "damage", HitChance => "hit-chance", BarterPrice => "barter-price",
    XpReward => "xp-reward", LootRoll => "loot-roll", FallDamage => "fall-damage",
});

pub fn filter(name: &str, subject: Option<u32>, form: Option<u32>) -> Result<events::Filter> {
    Ok(events::Filter {
        kind: event_kind(name)?,
        subject,
        form,
    })
}

pub fn lua_value(lua: &Lua, value: Value) -> Result<LuaValue> {
    Ok(match value {
        Value::None => LuaValue::Nil,
        Value::Int(value) => value.into_lua(lua)?,
        Value::Number(value) => value.into_lua(lua)?,
        Value::Form(value) => {
            let table = lua.create_table()?;
            table.set("form", value)?;
            LuaValue::Table(table)
        }
        Value::Text(value) => LuaValue::String(lua.create_string(&value)?),
    })
}

pub fn script_value(_lua: &Lua, value: LuaValue) -> Result<Value> {
    Ok(match value {
        LuaValue::Nil => Value::None,
        LuaValue::Integer(n) => Value::Int(n),
        LuaValue::Number(n) if n.is_finite() => {
            if n.fract() == 0.0 && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX) {
                Value::Int(n as i32)
            } else {
                Value::Number(n)
            }
        }
        LuaValue::String(s) => Value::Text(
            std::str::from_utf8(s.as_bytes().as_ref())
                .map_err(Error::external)?
                .into(),
        ),
        LuaValue::Table(t) => Value::Form(t.get::<u32>("form")?),
        _ => {
            return Err(Error::runtime(
                "expected nil, a finite number, UTF-8 string or {form = id}",
            ));
        }
    })
}

pub fn call(lua: &Lua, id: u32, args: Vec<Value>, call_ctx: CallCtx) -> Result<MultiValue> {
    let values = lua.create_table()?;
    values.set("n", args.len())?;
    for (index, arg) in args.into_iter().enumerate() {
        values.set(index + 1, lua_value(lua, arg)?)?;
    }
    let info = lua.create_table()?;
    info.set("calling_ref", call_ctx.calling_ref)?;
    info.set("self_ref", call_ctx.self_ref)?;
    info.set("unit", call_ctx.unit)?;
    Ok(MultiValue::from_iter([
        id.into_lua(lua)?,
        LuaValue::Table(values),
        LuaValue::Table(info),
    ]))
}

pub fn event(lua: &Lua, event: events::Event) -> Result<MultiValue> {
    use events::{Event as E, Kind as K};

    let data = lua.create_table()?;
    let kind = match event {
        E::GameLoaded => K::GameLoaded,
        E::NewGame => K::NewGame,
        E::BeforeSave => K::BeforeSave,
        E::Cell((kind, cell)) => {
            data.set("cell", cell)?;
            kind
        }
        E::Load3d(reference) | E::Unload3d(reference) => {
            data.set("reference", reference)?;
            if matches!(event, E::Load3d(_)) {
                K::Load3d
            } else {
                K::Unload3d
            }
        }
        E::Equip(ref item) | E::Unequip(ref item) => {
            data.set("actor", item.actor)?;
            data.set("item", item.item)?;
            if matches!(event, E::Equip(_)) {
                K::Equip
            } else {
                K::Unequip
            }
        }
        E::Item(info) => {
            data.set("holder", info.holder)?;
            data.set("item", info.item)?;
            data.set("count", info.count)?;
            data.set("from", info.from)?;
            if info.count < 0 {
                K::ItemRemoved
            } else {
                K::ItemAdded
            }
        }
        E::Hit(info) => {
            data.set("target", info.target)?;
            data.set("attacker", info.attacker)?;
            data.set("weapon", info.weapon)?;
            data.set("projectile", info.projectile)?;
            data.set("damage", info.damage)?;
            data.set("body_part", info.body_part)?;
            data.set("critical", info.critical)?;
            data.set("sneak", info.sneak)?;
            K::Hit
        }
        E::Death(info) => {
            data.set("actor", info.actor)?;
            data.set("killer", info.killer)?;
            K::Death
        }
        E::Activate(info) => {
            data.set("target", info.target)?;
            data.set("by", info.by)?;
            K::Activate
        }
        E::Combat((kind, actor, target)) => {
            data.set("actor", actor)?;
            data.set("target", target)?;
            kind
        }
        E::QuestStage((quest, stage)) => {
            data.set("quest", quest)?;
            data.set("stage", stage)?;
            K::QuestStage
        }
        E::Menu((kind, name)) => {
            if crate::is_v031_or_newer() {
                data.set("code", nvforever_codemod::v031::render_ext::menu_code(&name))?;
            }
            data.set("name", name)?;
            kind
        }
        E::MessageBoxAnswer((id, answer)) => {
            data.set("id", id)?;
            data.set("answer", answer)?;
            K::MessageBoxAnswer
        }
        E::Tick(dt) => {
            data.set("dt", dt)?;
            K::Tick
        }
    };
    Ok(MultiValue::from_iter([
        LuaValue::String(lua.create_string(event_name(kind))?),
        LuaValue::Table(data),
    ]))
}

pub fn hook(lua: &Lua, kind: Hook, bytes: &[u8]) -> Result<MultiValue> {
    let input =
        HookInput::decode(kind, bytes).ok_or_else(|| Error::runtime("invalid hook payload"))?;
    let data = lua.create_table()?;
    match input {
        HookInput::Damage(input) => {
            data.set("base", input.base)?;
            data.set("target", input.target.raw())?;
            data.set("attacker", input.attacker.map(|id| id.raw()))?;
            data.set("weapon", input.weapon.map(|id| id.raw()))?;
        }
        HookInput::HitChance(input) => {
            data.set("base", input.base)?;
            data.set("target", input.target.raw())?;
            data.set("weapon", input.weapon.raw())?;
        }
        HookInput::BarterPrice(input) => {
            data.set("base", input.base)?;
            data.set("vendor", input.vendor.raw())?;
            data.set("item", input.item.raw())?;
            data.set("buying", input.buying)?;
        }
        HookInput::XpReward(input) => {
            data.set("base", input.base)?;
            data.set("source", input.source)?;
        }
        HookInput::LootRoll(input) => {
            data.set("base", input.base)?;
            data.set("holder", input.holder.raw())?;
            data.set("list", input.list.raw())?;
        }
        HookInput::FallDamage(input) => {
            data.set("base", input.base)?;
            data.set("actor", input.actor.raw())?;
        }
    }
    Ok(MultiValue::from_iter([
        LuaValue::String(lua.create_string(hook_name(kind))?),
        LuaValue::Table(data),
    ]))
}
