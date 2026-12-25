//! Compiled scripts (Layer 5, format side): reading script units out of records,
//! decoding their bytecode into the IR of docs/design/layer5.md §3.2, the function table,
//! and a canonical decompiler used for validation. The byte format is described in
//! docs/spec-notes/scripts.md §1–3; this crate knows the bytecode, not what any function
//! does (that is `fnv-game`).
//!
//! - [`unit`]: `ScriptUnit` from SCPT, QUST stages, INFO, PACK, TERM, PERK, REFR patrols
//! - [`ir`]: the decoded tree (`Program`, `Stmt`, `Expr`, `Call`, `Arg`, `VarRef`)
//! - [`decode`]: bytes → IR, with a report of everything not understood
//! - [`table`]: the function table from `schemas/script/functions.json`
//! - [`decompile`]: IR → canonical text
//! - [`compile`]: source text → compiled bytes, variables and references (the editor's job)
//! - [`check`]: consistency checks between a unit and its decoded program
//! - [`resolve`]: which script a form runs and its variables (for `ref.var`)
//! - [`vm`]: the interpreter over the IR, against a `Host` (docs/spec-notes/scripts.md §4)

pub mod check;
pub mod compile;
pub mod decode;
pub mod decompile;
pub mod float_json;
pub mod ir;
pub mod keys;
pub mod resolve;
pub mod table;
pub mod unit;
pub mod vm;

/// How deep a script may nest: brackets and operators in one expression (as a tree's
/// depth), blocks (`If`, `While`, `ForEach`, NVSEScript's braces) inside each other, and
/// lambdas inside lambdas. A unit nested deeper fails to compile with a `nested_too_deep`
/// error, the decoder keeps statements past it undecoded, and the VM stops a run that
/// reaches it, instead of the process ending with a stack overflow (#7909).
///
/// 128 [decision: #7909]: the deepest nesting in this repository's script fixtures is
/// about 5 brackets and 7 blocks. An expression is held to a tree under 128 levels: the
/// decoder reads an extended expression back from JSON, and serde_json stops reading at
/// 128 levels [observed: #7909, a chain of 127 `XExpr::Unary` reads back, one of 128 does
/// not], so a deeper one never decoded anyway.
pub const MAX_NESTING: usize = 128;

pub use decode::{decode, decode_unit, Decoded, Issue, Report};
pub use ir::{Arg, Arm, Block, Call, Expr, Marker, Op, Program, RefIndex, Stmt, Token, VarLetter, VarRef, VarSlot};
pub use table::{FunctionTable, ParamEnc};
pub use unit::{ScriptKind, ScriptUnit, UnitOwner, VarDecl, VarType};
