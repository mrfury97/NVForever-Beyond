//! xNVSE's debug and documentation functions on the game side (docs/handoff/
//! xnvse-remaining.md §3, "debug and docs"): GetCommandOpcode and GetDebugSelection. The
//! VM answers PrintDebug, GetDebugMode, Assert and Ar_DumpID. The file-writing ones
//! (PrintF, PrintDebugF, Ar_DumpF, DecompileScript, DumpDocs, DumpCommandWikiDoc) wait on
//! the owner's decision on where extender files go (owner-review, J9), and CompileScript
//! on reading UDF files from Data\NVSE\user_defined_functions.

use fnv_game::game::Game;
use fnv_script::vm::XVal;
use fnv_game::command_opcodes::opcodes;

/// The functions of this file; `None` for any other name.
pub(crate) fn call(_g: &mut Game, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
    let v = match name {
        // The opcode of a command by name or alias, any case; 0 for no such command (or
        // one of a plugin NVForever does not stand in for) [documented: GetCommandOpcode,
        // Activate 4109; observed: nvse-sixth, opcode.* rows].
        "getcommandopcode" => {
            let n = match args.first() {
                Some(XVal::Str(s)) => s.to_ascii_lowercase(),
                _ => String::new(),
            };
            XVal::Num(f64::from(opcodes().get(&n).copied().unwrap_or(0)))
        }
        // The reference last selected in the console [documented: GetDebugSelection];
        // none when nothing is [observed: nvse-sixth, 00000000]. The selection is the
        // engine's (prid and clicks send it a request), so the game side reads none until
        // the engine tells it.
        "getdebugselection" => XVal::Ref(0),
        _ => return None,
    };
    Some(Ok(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opcode_table_has_the_observed_values() {
        let t = opcodes();
        assert_eq!(t.get("activate"), Some(&4109));
        assert_eq!(t.get("getnvseversion"), Some(&0x1400));
        assert_eq!(t.get("sv_length"), Some(&0x156E));
        assert_eq!(t.get("getlnversion"), Some(&0x2200));
        assert_eq!(t.get("gettype"), t.get("getobjecttype"));
        assert!(!t.contains_key("nvfnosuchcommand"));
    }
}
