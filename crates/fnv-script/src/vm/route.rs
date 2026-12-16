//! Which of [`Vm::ext_function`](super::Vm)'s name-decided stages can take a function,
//! found with one lookup instead of a chain of string matches.
//!
//! Every named (extender) call used to be compared with each arm of `string_function`,
//! `quat_function`, the two format tables, `out_params`, `jip_function` (JIP and lutana
//! names) and the VM's own match before the host was asked: about 210 string comparisons
//! for a name none of them builds, GetModelPath and GetVariable among them [observed:
//! 2026-12-12, the script profiler on a 244-plugin load order: extender calls whose body is
//! a field read cost a few µs each, GetModelPath 3 µs × 49 a frame, GetVariable 5 µs]. How
//! much of those µs the comparisons were is [hypothesis]: the profiler times the whole call,
//! host included, not the stages.
//!
//! [`route`] answers with a set of [`Stage`] bits for a lower-case name, from a table built
//! once. `ext_function` still runs its stages in the same order; it only leaves out a stage
//! whose bit is clear, and every such stage answers "not mine" for that name without
//! evaluating an argument (string_function, quat_function and jip_function decide by the
//! name before they touch the call; the format tables and out_params are pure). The Anh
//! and ITR stages are not routed: they are behind their catalogue origin already, and
//! Anh's evaluates the arguments before it decides. Names known only at run time
//! (EvaluateString, a string handed to Call) take the same lookup, so there is no separate
//! slow path to keep in step.
//!
//! The lists below copy the arms of the matches they stand for. The tests hold them to
//! those matches: the source's outer arms, and what each stage takes for every catalogue
//! name.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::OnceLock;

/// A set of stages, one bit each.
pub(super) type Stage = u8;

/// `string_function`: the `sv_*` functions, the string helpers and the version reports.
pub(super) const STRING: Stage = 1 << 0;
/// `quat_function`: the quaternion and vector functions and their `…Ex` forms.
pub(super) const QUAT: Stage = 1 << 1;
/// [`super::format_at`]: a format string the host gets formatted.
pub(super) const FORMAT_AT: Stage = 1 << 2;
/// [`super::formatted_at`]: a format string formatted here, then the host's call.
pub(super) const FORMATTED: Stage = 1 << 3;
/// [`super::out_params`]: results written into script variables.
pub(super) const OUT: Stage = 1 << 4;
/// `jip_function` (for JIP and lutana names only), its variable stores included.
pub(super) const JIP: Stage = 1 << 5;
/// The VM's own match at the end of `ext_function`, the array functions included.
pub(super) const OWN: Stage = 1 << 6;

/// `string_function`'s arms (crates/fnv-script/src/vm.rs).
const STRING_NAMES: &[&str] = &[
    "acos", "asin", "assert", "atan", "atan2", "ceil", "cos", "cosh", "dacos", "dasin", "datan", "datan2", "dcos",
    "debugprint", "debugprintvar", "dprintv", "dsin", "dtan", "exp", "floor", "fmod", "getbaseobject", "getdbmode",
    "getdebugmode", "getformidstring", "getmodindex", "getnumitems", "getnvsebeta", "getnvserevision",
    "getnvseversion", "getobjecttype", "getpluginversion", "getsourcemodindex", "gettype", "inttohex",
    "isformvalid", "isplugininstalled", "isreference", "listgetcount", "log", "log10", "messageboxex", "messageex",
    "numtohex", "pow", "print", "printc", "printd", "printdebug", "printtoconsole", "printv", "printvar", "rand",
    "setdebugmode", "sin", "sinh", "sqrt", "squareroot", "sv_compare", "sv_construct", "sv_count", "sv_destruct",
    "sv_erase", "sv_find", "sv_getchar", "sv_insert", "sv_length", "sv_percentify", "sv_replace", "sv_set",
    "sv_split", "sv_substring", "sv_tolower", "sv_tonumeric", "sv_toupper", "tan", "tanh", "v3length",
];

/// `quat_function`'s names (crates/fnv-script/src/vm/quat.rs): each base name and its
/// `…Ex` form, which that function reads by taking the suffix off a `q…`/`v3…` name.
const QUAT_NAMES: &[&str] = &[
    "qfromeuler", "qmultquatquat", "qnormalize", "qinterpolate", "qfromaxisangle", "qtoeuler", "qmultquatvector3",
    "v3normalize", "v3crossproduct", "qfromeulerex", "qmultquatquatex", "qnormalizeex", "qinterpolateex",
    "qfromaxisangleex", "qtoeulerex", "qmultquatvector3ex", "v3normalizeex", "v3crossproductex",
];

/// [`super::format_at`]'s names.
const FORMAT_AT_NAMES: &[&str] = &[
    "addtilefromtemplate", "settextinputstring", "showtextinputmenu", "setuistringex", "setuistringalt",
    "injectuicomponent", "attachuicomponent", "modelhasblock", "cccsetstring",
];

/// [`super::formatted_at`]'s names.
const FORMATTED_NAMES: &[&str] = &[
    "setformdescription", "messageexalt", "setbipedmodelpathalt", "runscriptsnippet", "setobjectivetext",
    "writestringtofile", "modlogprint",
];

/// [`super::out_params`]'s names.
const OUT_NAMES: &[&str] = &[
    "ar_setfloatsfrom", "getactorvelocityalt", "getakimboweaponsalt", "getangleex", "getanglesbetweenpoints",
    "getangularvelocityalt", "getcalculatedpos", "getcalculatedposalt", "getcameramovement", "getcameratranslation",
    "getcurrentskycolor", "geteditorposition", "getlinearvelocity", "getlinearvelocityalt", "getmousemovement",
    "getmouseposition", "getnifblockrotationalt", "getnifblocktranslationalt", "getpixelfrombmp",
    "getplayercamerarotation", "getpointraycastpos", "getposex", "getreticleposalt", "getstringuidimensions",
    "getsystemcoloralt", "gettfcangleex", "gettfcposex", "gettfcrotex", "getworldmapposmults", "hsvtorgb",
    "rgbtohsv", "worldtoscreen",
];

/// `jip_function`'s arms (crates/fnv-script/src/vm/jip.rs). Its variable stores, by
/// prefix, are added in [`route`].
const JIP_FUNCTION_NAMES: &[&str] = &[
    "ar_cat", "auxiliaryvariableeraseall", "facos", "fasin", "fatan", "fatan2", "fcos", "fsin", "fsqrt", "ftan",
    "getammoprojectile", "getammotraitnumeric", "getarmorclass", "getarmorrct", "getbodypartname",
    "getexplosionflag", "getexplosiontraitform", "getexplosiontraitnumeric", "getformdescription",
    "getformfrommod", "gethit3ddata", "gethitattacker", "gethitbaseweapondamage", "gethitextendedflag",
    "gethitfatiguedamage", "gethithealthdamage", "gethitlimbdamage", "gethitprojectile", "gethitweapon",
    "getimpactdataset", "getjiplnversion", "getlnversion", "getloadscreentexture", "getlocalgravity", "getmaxof",
    "getminof", "getmodname", "getnvseversionfull", "getobjectivetext", "getprojectileexplosion",
    "getprojectileflag", "getprojectilelight", "getprojectilemuzzleflash", "getprojectiletraitnumeric",
    "getrandominrange", "getstringsetting", "getweaponcritflags", "getweaponimpulsedistance",
    "getweaponkillimpulse", "getweaponmodel", "getweapononhitsetting", "getweaponsemiautofiredelay",
    "getweaponvatseffect", "gffm", "lngetname", "messageboxexalt", "reftostring", "setgamemainloopcallback",
    "stringtoactorvalue", "stringtoref", "sv_regexmatch", "sv_regexreplace", "sv_regexsearch", "validatemodindex",
    "validateregex",
];

/// The arms of the VM's own match at the end of `ext_function`. Its `ar_…` and `typeof`
/// arm is added in [`route`].
const OWN_ARM_NAMES: &[&str] = &[
    "asciitochar", "call", "chartoascii", "clearbit", "dispatchevent", "dispatcheventalt", "eval", "getbit",
    "getcallingscript", "getcurrenteventname", "getcurrentscript", "getgameloaded", "getgamerestarted", "inttobin",
    "isactordetected", "isdigit", "isletter", "isprintable", "ispunctuation", "isuppercase", "leftshift", "let",
    "logicaland", "logicalnot", "logicalor", "logicalxor", "removeeventhandler", "rightshift",
    "setbipediconpathex", "setbipedmodelpathex", "setbit", "setclass", "seteventhandler", "seteventhandleralt",
    "setfunctionvalue", "seticonpathex", "setmcmstring", "setmcmstringmass", "setmodelpathex", "setnameex",
    "setnthfactionranknameex", "spawntempparticle", "testexpr", "tolower", "tonumber", "tostring", "toupper",
];

/// Each list with its stage.
const STAGES: [(&[&str], Stage); 7] = [
    (STRING_NAMES, STRING),
    (QUAT_NAMES, QUAT),
    (FORMAT_AT_NAMES, FORMAT_AT),
    (FORMATTED_NAMES, FORMATTED),
    (OUT_NAMES, OUT),
    (JIP_FUNCTION_NAMES, JIP),
    (OWN_ARM_NAMES, OWN),
];

/// FNV-1a over the name's bytes: names are a few bytes long and the table is fixed, so a
/// keyed hash (std's SipHash) only costs time here.
struct NameHasher(u64);

impl Default for NameHasher {
    fn default() -> Self {
        NameHasher(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for NameHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type Routes = HashMap<&'static str, Stage, BuildHasherDefault<NameHasher>>;

/// The table of the lists above, built on first use.
fn routes() -> &'static Routes {
    static ROUTES: OnceLock<Routes> = OnceLock::new();
    ROUTES.get_or_init(|| {
        let mut m = Routes::default();
        for &(names, stage) in &STAGES {
            for &n in names {
                *m.entry(n).or_insert(0) |= stage;
            }
        }
        m
    })
}

/// `SetOn<event>EventHandler`, as jip_function's guard arm reads it.
fn is_jip_event_registration(lname: &str) -> bool {
    lname.starts_with("seton") && lname.ends_with("eventhandler") && lname.len() > 17
}

/// The stages that can take the function `lname` (lower case); a clear bit means that
/// stage answers "not mine" for it.
pub(super) fn route(lname: &str) -> Stage {
    let mut r = routes().get(lname).copied().unwrap_or(0);
    // jip_function's fallback, `jip_store_function`, takes the auxiliary-variable and
    // RefMap functions by prefix.
    if lname.starts_with("auxiliaryvariable") || lname.starts_with("refmaparray") {
        r |= JIP;
    }
    // jip_function's guard arm for JIP's own event registrations (task J6):
    // `SetOn…EventHandler`, any event name between.
    if is_jip_event_registration(lname) {
        r |= JIP;
    }
    // The own match's `n if n.starts_with("ar_") || n == "typeof"` arm.
    if lname.starts_with("ar_") || lname == "typeof" {
        r |= OWN;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::super::{format_at, formatted_at, out_params, ArgValue, Host, RunOpts, Value, Vm};
    use super::*;
    use crate::ir::{FuncId, RefIndex, VarRef, XCall};
    use crate::table::FunctionTable;
    use std::collections::BTreeSet;

    /// A host that answers nothing: enough for a stage to say whether a name is its own.
    struct Probe;

    impl Host for Probe {
        fn get_var(&mut self, _: &VarRef) -> Result<Value, String> {
            Ok(Value::ZERO)
        }
        fn set_var(&mut self, _: &VarRef, _: Value) -> Result<(), String> {
            Ok(())
        }
        fn ref_value(&mut self, _: RefIndex) -> Result<Value, String> {
            Ok(Value::ZERO)
        }
        fn call(&mut self, _: u16, _: Option<Value>, _: &[ArgValue]) -> Result<Value, String> {
            Ok(Value::ZERO)
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Probed {
        String,
        Quat,
        Jip,
    }

    fn table() -> FunctionTable {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        FunctionTable::load(&p).expect("functions.json loads")
    }

    /// Every catalogue name, numbered and not, lower case, with the lists' own names and
    /// a few that no stage builds.
    fn names(table: &FunctionTable) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = table.unnumbered.keys().cloned().collect();
        out.extend(table.functions.values().map(|f| f.name.to_ascii_lowercase()));
        for (list, _) in STAGES {
            out.extend(list.iter().map(|n| (*n).to_string()));
        }
        for extra in [
            "", "getmodelpath", "getvariable", "nvfnosuchfunction", "sv_", "v3lengthex", "qfromeulerexex", "ex",
            "auxiliaryvariablegetall", "refmaparraygetall", "ar_size", "typeof", "q", "v3",
        ] {
            out.insert(extra.to_string());
        }
        out
    }

    /// Whether the stage takes the name: anything but `Ok(None)` for a call without
    /// arguments (an error about the missing argument is the stage's own; a panic too).
    fn takes(table: &FunctionTable, stage: Probed, name: &str) -> bool {
        let call = XCall { on: None, func: FuncId::Name(name.to_string()), args: Vec::new() };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut host = Probe;
            let mut vm = Vm::new(table, &mut host, RunOpts::default());
            let r = match stage {
                Probed::String => vm.string_function(name, &call),
                Probed::Quat => vm.quat_function(name, &call),
                Probed::Jip => vm.jip_function(name, &call),
            };
            !matches!(r, Ok(None))
        }))
        .unwrap_or(true)
    }

    /// Each stage that was asked about every name before: a name it takes has its bit (so
    /// it still reaches it), and every name of its list is one it takes (no stale entry).
    #[test]
    fn every_name_a_stage_takes_is_routed_to_it() {
        let table = table();
        let all = names(&table);
        for (stage, bit, list) in [(Probed::String, STRING, STRING_NAMES), (Probed::Quat, QUAT, QUAT_NAMES), (Probed::Jip, JIP, JIP_FUNCTION_NAMES)] {
            for n in &all {
                let took = takes(&table, stage, n);
                if took {
                    assert_ne!(route(n) & bit, 0, "{stage:?} takes {n:?}, but its route leaves the stage out");
                }
                if list.contains(&n.as_str()) {
                    assert!(took, "{n:?} is listed for {stage:?}, which does not take it");
                }
                if !took {
                    // An unlisted name the stage does not take: only the dynamic rules may
                    // still route it there.
                    let dynamic = matches!(stage, Probed::Jip) && (n.starts_with("auxiliaryvariable") || n.starts_with("refmaparray") || is_jip_event_registration(n));
                    assert!(dynamic || route(n) & bit == 0, "{n:?} is routed to {stage:?}, which does not take it");
                }
            }
        }
    }

    /// The pure tables: routed exactly to the names they answer.
    #[test]
    fn pure_tables_are_routed_exactly() {
        let table = table();
        for n in &names(&table) {
            let r = route(n);
            assert_eq!(format_at(n).is_some(), r & FORMAT_AT != 0, "format_at {n:?}");
            assert_eq!(formatted_at(n).is_some(), r & FORMATTED != 0, "formatted_at {n:?}");
            assert_eq!(out_params(n).is_some(), r & OUT != 0, "out_params {n:?}");
        }
    }

    /// The quoted names of a match's outer arms in `src`, from the first line holding
    /// `begin` to the next holding `end`: lines indented twelve spaces that open with `"`
    /// or `| "`, read up to `=>` or a guard.
    fn arm_names(src: &str, begin: &str, end: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut lines = src.lines().skip_while(|l| !l.contains(begin));
        assert!(lines.next().is_some(), "no line holds {begin:?}");
        for line in lines {
            if line.contains(end) {
                return out;
            }
            let Some(rest) = line.strip_prefix("            ") else { continue };
            if !(rest.starts_with('"') || rest.starts_with("| \"")) {
                continue;
            }
            let pat = rest.split("=>").next().unwrap_or(rest);
            let pat = pat.split(" if ").next().unwrap_or(pat);
            out.extend(pat.split('"').skip(1).step_by(2).map(str::to_string));
        }
        panic!("no line after {begin:?} holds {end:?}");
    }

    /// The lists are the arms of the matches they stand for, names outside the catalogue
    /// included (which the probes above cannot see).
    #[test]
    fn lists_are_the_source_arms() {
        let vm = include_str!("../vm.rs");
        let jip = include_str!("jip.rs");
        let set = |l: &[&str]| l.iter().map(|n| (*n).to_string()).collect::<BTreeSet<_>>();
        assert_eq!(arm_names(vm, "fn string_function(", "_ => return Ok(None),"), set(STRING_NAMES), "string_function");
        assert_eq!(arm_names(jip, "fn jip_function(", "_ => self.jip_store_function(n, c),"), set(JIP_FUNCTION_NAMES), "jip_function");
        assert_eq!(arm_names(vm, "ext-route: the own arms begin", "ext-route: the own arms end"), set(OWN_ARM_NAMES), "own match");
    }

    /// Names no stage builds take no stage; an `ar_…` name the own match only.
    #[test]
    fn unknown_names_take_no_stage() {
        for n in ["getmodelpath", "getvariable", "nvfnosuchfunction", "", "sv_", "v3lengthex"] {
            assert_eq!(route(n), 0, "{n:?}");
        }
        assert_eq!(route("ar_size"), OWN);
        assert_eq!(route("typeof"), OWN);
        assert_eq!(route("ar_setfloatsfrom"), OUT | OWN);
        assert_eq!(route("ar_cat"), JIP | OWN);
        assert_eq!(route("refmaparraygetall"), JIP);
        assert_eq!(route("validateregex"), JIP);
        assert_eq!(route("setonkeydowneventhandler"), JIP);
        assert_eq!(route("setonactorvaluechangeeventhandler"), JIP);
        assert_eq!(route("qtoeulerex"), QUAT);
    }
}
