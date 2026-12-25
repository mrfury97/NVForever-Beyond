//! Runtime name-only script functions, separate from the opcode catalogue.

use super::{lookup_alias, lookup_name, Ctx, Kind};
use crate::game::Game;
use fnv_script::{
    table::{FunctionTable, ParamEnc, CONSOLE_OPCODE_BASE},
    vm::{ArgValue, Value, XVal},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SignatureId(u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParamKind {
    Int,
    Number,
    Form,
    Ref,
    Text,
    ActorValue,
    Any,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub optional: bool,
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub params: Vec<Param>,
    pub returns: ParamKind,
}

impl Signature {
    pub fn check_args(&self, args: &[XVal]) -> Result<(), String> {
        if args.len() > self.params.len() {
            return Err("too many arguments".into());
        }
        for (i, param) in self.params.iter().enumerate() {
            match args.get(i) {
                None if param.optional => {}
                Some(value) if param.kind.accepts(value) => {}
                Some(XVal::Ref(0)) if param.optional => {}
                _ => return Err(format!("invalid or missing argument {}", param.name)),
            }
        }
        Ok(())
    }
}

impl ParamKind {
    pub fn accepts(self, value: &XVal) -> bool {
        match (self, value) {
            (Self::Any, XVal::Num(_) | XVal::Ref(_) | XVal::Str(_)) => true,
            (Self::Int, XVal::Num(n)) => {
                n.is_finite()
                    && n.fract() == 0.0
                    && *n >= f64::from(i32::MIN)
                    && *n <= f64::from(i32::MAX)
            }
            (Self::Number, XVal::Num(n)) => n.is_finite(),
            (Self::Form | Self::Ref, XVal::Ref(_)) | (Self::Text, XVal::Str(_)) => true,
            (Self::ActorValue, XVal::Str(name)) => super::av_by_name(name).is_some(),
            _ => false,
        }
    }
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

const MAX_FUNCTIONS_PER_MOD: usize = 64;
const MAX_FUNCTION_PARAMS: usize = 16;
const MAX_IDENTIFIER_BYTES: usize = 64;

/// A code-mod name has no opcode. Static aliases continue to use FunctionTable.
#[derive(Default)]
pub struct Registry {
    by_name: BTreeMap<String, Kind>,
    signatures: BTreeMap<SignatureId, Signature>,
    next_id: u32,
}

impl Registry {
    pub fn by_name(&self, table: &FunctionTable, name: &str) -> Option<Kind> {
        lookup_alias(table, name)
            .copied()
            .or_else(|| self.by_name.get(&name.to_ascii_lowercase()).copied())
    }

    pub fn register(
        &mut self,
        table: &FunctionTable,
        mod_index: usize,
        prefix: &str,
        name: &str,
        signature: Signature,
    ) -> Result<u32, String> {
        if name.len() > MAX_IDENTIFIER_BYTES
            || signature.params.len() > MAX_FUNCTION_PARAMS
            || signature
                .params
                .iter()
                .any(|p| p.name.len() > MAX_IDENTIFIER_BYTES)
        {
            return Err("code-mod function signature exceeds the registration limits".into());
        }
        if self.by_name.values().filter(|kind| {
            matches!(kind, Kind::CodeMod { mod_index: index, .. } if *index == mod_index)
        }).count() >= MAX_FUNCTIONS_PER_MOD {
            return Err("code-mod function registration limit reached".into());
        }
        let lower = name.to_ascii_lowercase();
        if !identifier(prefix)
            || !identifier(name)
            || !lower.starts_with(&prefix.to_ascii_lowercase())
        {
            return Err(
                "function name must be a script identifier starting with the mod's function-prefix"
                    .into(),
            );
        }
        if lookup_name(name).is_some()
            || table.by_name(name).is_some()
            || table.unnumbered.contains_key(&lower)
            || self.by_name.contains_key(&lower)
        {
            return Err(format!("function {name} is already defined"));
        }
        if signature
            .params
            .iter()
            .any(|param| !identifier(&param.name))
        {
            return Err("parameter names must be script identifiers".into());
        }
        let fn_id = self.next_id;
        self.next_id = fn_id.checked_add(1).ok_or("function IDs exhausted")?;
        let sig = SignatureId(fn_id);
        self.signatures.insert(sig, signature);
        self.by_name.insert(
            lower,
            Kind::CodeMod {
                mod_index,
                fn_id,
                sig,
            },
        );
        Ok(fn_id)
    }

    pub fn signature(&self, id: SignatureId) -> Option<&Signature> {
        self.signatures.get(&id)
    }

    pub fn has_mod(&self, index: usize) -> bool {
        self.by_name
            .values()
            .any(|kind| matches!(kind, Kind::CodeMod { mod_index, .. } if *mod_index == index))
    }

    pub fn remove_mod(&mut self, index: usize) {
        self.by_name.retain(|_, kind| {
            if let Kind::CodeMod { mod_index, sig, .. } = kind {
                if *mod_index == index {
                    self.signatures.remove(sig);
                    return false;
                }
            }
            true
        });
    }
}

/// How a runtime's error starts for a name none of its code mods has.
pub const UNKNOWN_FUNCTION: &str = "unknown code-mod function ";

/// An attached runtime services explicit name-only calls from the script VM.
pub trait Runtime: Send + Sync {
    /// Whether a code mod has a function of this name now; `true` when the runtime cannot
    /// tell, so that nothing is reported on a guess.
    fn knows(&self, _game: &Game<'_>, _name: &str) -> bool {
        true
    }

    fn gameplay_stage(&self, _game: &mut Game<'_>, _dt: Option<f32>) {}

    fn hook(&self, _game: &mut Game<'_>, _hook: crate::code_mod::Hook, value: f64) -> f64 {
        value
    }

    fn call(
        &self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> Result<XVal, String>;
}

/// Dispatch a resolved name with the VM's extended values and call context.
/// A code-mod target is delegated to the caller's runtime.
impl Game<'_> {
    pub fn set_code_mod_runtime(&mut self, runtime: Option<std::sync::Arc<dyn Runtime>>) {
        self.scene.track_code_mod_transitions(runtime.is_some());
        self.code_mod_events = runtime.as_ref().map(|_| Default::default());
        self.code_mod_runtime = runtime;
    }

    /// Code mods are installed: one switched on during this game may answer a name that
    /// nothing answers now, so a handler registered by such a name is kept (#9501).
    pub fn expect_code_mods(&mut self) {
        self.code_mods_may_attach = true;
    }

    /// Dispatch extender gameplay operations through the audited in-memory
    /// handlers. The unrestricted legacy dispatcher also has disk and
    /// script-loading commands, so it is outside this API.
    pub fn invoke_gameplay_extender(
        &mut self,
        name: &str,
        ctx: &Ctx,
        args: &[XVal],
    ) -> Option<Result<XVal, String>> {
        let name = name.to_ascii_lowercase();
        let subject = ctx.on.or(ctx.self_ref);
        if let Err(error) = validate_extender_numbers(&self.data.table, &name, args) {
            return Some(Err(error));
        }
        // [design] Admit only the Pip-Boy toggle from this family. Its existing
        // handler updates the menu and queues the engine request together.
        if name == "togglepipboy" && !matches!(args, [] | [XVal::Num(_)]) {
            return Some(Err("TogglePipBoy expects one optional numeric tab".into()));
        }
        (crate::ext_calls::EXTENDER.gameplay_call)(self, &name, subject, args)
    }

    pub fn invoke_named<E>(
        &mut self,
        name: &str,
        kind: Kind,
        ctx: &Ctx,
        args: Vec<XVal>,
        code_mod: impl FnOnce(&mut Self, usize, u32, SignatureId, &Ctx, Vec<XVal>) -> Result<XVal, E>,
    ) -> Result<XVal, E>
    where
        E: From<String>,
    {
        match kind {
            Kind::CodeMod {
                mod_index,
                fn_id,
                sig,
            } => code_mod(self, mod_index, fn_id, sig, ctx, args),
            Kind::NoOp(_) => Ok(XVal::from_value(Value::ZERO)),
            Kind::Stub(_) => Err(format!("{name} is unavailable").into()),
            Kind::Impl(f) => {
                let mut ctx = ctx.clone();
                ctx.opcode = static_opcode(&self.data.table, name).unwrap_or(0);
                if ctx.opcode == 0x1025
                    && args.get(1).is_some_and(|arg| match arg {
                        XVal::Num(n) => !(1.0..=1024.0).contains(n),
                        _ => true,
                    })
                {
                    return Err("placement count must be between 1 and 1024"
                        .to_string()
                        .into());
                }
                let args = args
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| script_arg(&self.data.table, ctx.opcode, i, value))
                    .collect::<Result<Vec<_>, _>>()?;
                let value = super::without_unread(|| f(self, &ctx, &super::Args(&args)));
                value.map(XVal::from_value).map_err(E::from)
            }
        }
    }
}

fn static_opcode(table: &FunctionTable, name: &str) -> Option<u16> {
    table.by_name(name).or_else(|| {
        super::registry()
            .iter()
            .find(|(_, n, _)| n.eq_ignore_ascii_case(name))
            .map(|entry| entry.0)
    })
}

#[derive(Debug, Eq, PartialEq)]
pub enum Capability {
    Gameplay,
    Session,
    Console,
}

/// Resolve aliases before classifying them. Console handlers include entries
/// that have no script implementation and would otherwise appear unknown.
pub fn capability(table: &FunctionTable, name: &str) -> Capability {
    let opcode = static_opcode(table, name);
    let function = opcode.and_then(|op| table.get(op));
    let lower = name.to_ascii_lowercase();
    let canonical = function
        .map(|f| f.name.as_str())
        .or_else(|| table.unnumbered.get(&lower).map(|f| f.name.as_str()))
        .unwrap_or(name)
        .to_ascii_lowercase();
    if matches!(
        opcode,
        Some(0x115E | 0x127B | 0x1217 | 0x11B5 | 0x1270 | 0x10E7)
    ) || matches!(
        canonical.as_str(),
        "autosave"
            | "save"
            | "quicksave"
            | "quickload"
            | "con_save"
            | "con_loadgame"
            | "con_quitgame"
            | "savegame"
            | "load"
            | "loadgame"
            | "quit"
            | "quitgame"
            | "qqq"
            | "exit"
            | "exitgame"
            | "systemsave"
            | "forcesave"
            | "enableloadingmenu"
            | "setinchargen"
    ) {
        return Capability::Session;
    }
    if opcode.is_some_and(|op| op >= CONSOLE_OPCODE_BASE)
        || function.is_some_and(|f| f.console_only)
        || super::lookup_console(&canonical).is_some()
        || super::console::lookup(&canonical).is_some()
        || super::console::ENGINE_WORDS
            .iter()
            .any(|word| word.eq_ignore_ascii_case(&canonical))
        || canonical.starts_with("con_")
        || canonical == "dumplevlist"
    {
        return Capability::Console;
    }
    Capability::Gameplay
}

#[derive(Clone, Copy)]
enum NumberTarget {
    Float,
    Signed,
    SignedByte,
    Unsigned,
    Short,
}

impl NumberTarget {
    fn accepts(self, n: f64) -> bool {
        if !n.is_finite() {
            return false;
        }
        let range = match self {
            Self::Float => return (n as f32).is_finite(),
            Self::SignedByte => f64::from(i8::MIN)..=f64::from(i8::MAX),
            Self::Signed => f64::from(i32::MIN)..=f64::from(i32::MAX),
            Self::Unsigned => 0.0..=f64::from(u32::MAX),
            Self::Short => 0.0..=f64::from(u16::MAX),
        };
        n.fract() == 0.0 && range.contains(&n)
    }
}

fn static_number_target(table: &FunctionTable, opcode: u16, index: usize) -> NumberTarget {
    use NumberTarget::*;
    let function = table.get(opcode);
    let name = function.map_or("", |f| f.name.as_str());
    // These receiving types differ from the catalogue's generic parameter
    // kinds. The original bytecode dispatcher still uses its own conversions.
    match (name, index) {
        ("SetFactionRank" | "AddToFaction", 1) => SignedByte,
        ("GetQuestVariable" | "GetScriptVariable", 1)
        | ("AddItemToLeveledList", 2 | 3)
        | (
            "MenuMode"
            | "GetActorValue"
            | "GetBaseActorValue"
            | "GetPermanentActorValue"
            | "GetIsSex"
            | "GetIsObjectType"
            | "GetPCIsSex"
            | "SexChange"
            | "IsPlayerTagSkill"
            | "SetPlayerTagSkill"
            | "GetPCMiscStat"
            | "ModPCMiscStat"
            | "SetCriticalStage"
            | "IsInCriticalStage"
            | "IsWeaponSkillType"
            | "GetVATSValue"
            | "GetIsAlignment"
            | "GetIsCreatureType",
            0,
        ) => Short,
        (
            "ShowBlackJackMenuParams" | "ShowRouletteMenuParams" | "ShowSlotMachineMenuParams",
            1..=3,
        )
        | ("TriggerScreenSplatter" | "TriggerScreenBlood", 0) => Unsigned,
        ("GetIsUsedItemType", 0) | ("ShowCaravanMenu", 1) | ("RemoveAllItems", 3) => Signed,
        (
            "SetActorValue" | "ModActorValue" | "ForceActorValue" | "DamageActorValue"
            | "RestoreActorValue" | "ModPCMiscStat",
            1,
        ) => Float,
        _ if function
            .and_then(|f| f.params.get(index))
            .is_some_and(|p| p.kind == "int") =>
        {
            Signed
        }
        _ => Float,
    }
}

fn validate_extender_numbers(
    table: &FunctionTable,
    name: &str,
    args: &[XVal],
) -> Result<(), String> {
    use NumberTarget::*;
    let Some(function) = table.unnumbered.get(name) else {
        return Ok(());
    };
    let canonical = function.name.to_ascii_lowercase();
    for (index, value) in args.iter().enumerate() {
        let XVal::Num(n) = value else { continue };
        let target = match (canonical.as_str(), index) {
            ("addnpctoleveledlist", 0 | 1) => Unsigned,
            ("addnpctoleveledlist" | "addcreaturetoleveledlist" | "leveledlistaddform", 2)
            | ("leveledlistaddform", 3)
            | ("setnthlevitemcount" | "setnthlevitemlevel", 2) => Short,
            _ => match function.params.get(index).map(|p| p.kind.as_str()) {
                Some("int") => Signed,
                Some("form" | "reference") => Unsigned,
                _ => Float,
            },
        };
        if !target.accepts(*n) {
            return Err(format!("invalid numeric argument {}", index + 1));
        }
    }
    Ok(())
}

fn script_arg(
    table: &FunctionTable,
    opcode: u16,
    index: usize,
    value: XVal,
) -> Result<ArgValue, String> {
    let target = static_number_target(table, opcode, index);
    if matches!(target, NumberTarget::SignedByte) && !matches!(value, XVal::Num(_)) {
        return Err(format!("invalid argument {}", index + 1));
    }
    match (table.param_enc(opcode, index), value) {
        (ParamEnc::Enum(kind), XVal::Str(name)) => {
            let code = if kind == "actor_value" {
                super::av_by_name(&name)
            } else {
                table.enums.get(&kind).and_then(|values| {
                    values
                        .iter()
                        .find(|(_, value)| value.eq_ignore_ascii_case(&name))
                        .map(|(code, _)| *code)
                })
            };
            code.map(ArgValue::Enum)
                .ok_or_else(|| format!("unknown {kind} {name}"))
        }
        (ParamEnc::Enum(_), XVal::Num(n)) if n.fract() == 0.0 && (0.0..=65535.0).contains(&n) => {
            Ok(ArgValue::Enum(n as u16))
        }
        (ParamEnc::Axis, XVal::Str(axis))
            if axis.len() == 1
                && matches!(axis.as_bytes()[0].to_ascii_uppercase(), b'X'..=b'Z') =>
        {
            Ok(ArgValue::Axis(char::from(
                axis.as_bytes()[0].to_ascii_uppercase(),
            )))
        }
        (ParamEnc::Enum(_) | ParamEnc::Axis, _) => Err(format!("invalid argument {}", index + 1)),
        (_, XVal::Str(s)) => Ok(ArgValue::Str(s)),
        (_, XVal::Num(n)) if target.accepts(n) => Ok(ArgValue::Value(Value::Num(n))),
        (_, XVal::Ref(r)) if !target.accepts(f64::from(r)) => {
            Err(format!("invalid numeric argument {}", index + 1))
        }
        (_, XVal::Ref(r)) => Ok(ArgValue::Value(Value::Ref(r))),
        (_, _) => Err(format!("invalid argument {}", index + 1)),
    }
}
