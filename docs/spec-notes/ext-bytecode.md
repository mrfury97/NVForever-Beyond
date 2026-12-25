# Spec note: extender bytecode, as the GECK writes it

What the GECK with xNVSE 6.4.9 loaded writes into `SCDA` for extender syntax, read from
our own test scripts: the 22 compile cases of tools/capture/ext-compile/, compiled by the
owner into a private test plugin (2026-10-25) and lined up statement by statement with
their source (`SCTX`), the same method that named the base game's opcodes
(script-functions.md §3). This is the G2 evidence of the extender plan
([extender-compat.md](../design/extender-compat.md) §4.1 item 3: bytes the editor wrote
for our own scripts). Those editor observations are tagged `[observed: case NN]`;
§6 separately attributes a maintainer's released-plugin counts and the existing schema.
A reading of what a byte *means* beyond the observations is `[hypothesis]`. The
plugin and full hex dumps stay
private (`C:\fnv-private\ext\`); the excerpts here are from our own scripts.

Statement framing is the base game's: opcode u16, body length u16, body; `0x001C` +
u16 is a calling-reference prefix (script-functions.md §3.2).

## 1. Statement opcodes

| Opcode | Statement | Body | Evidence |
|---|---|---|---|
| 0x1539 | `let …` and the let macro (`x = 10`, `x += 1`) | `01`, u16 length, extender expression (§3) | [observed: cases 01–05, 07, 12–14, 16, 18, 19, 21, 23] |
| 0x153B | `while <expr>` | u32 jump, then `01`, u16 length, expression | [observed: cases 07–09] |
| 0x153C | `loop` | empty | [observed: cases 07–11] |
| 0x153D | `foreach <var> <- <expr>` | u32 jump, then `01`, u16 length, expression ending in the `<-` operator | [observed: cases 10, 11] |
| 0x153E | `continue` | empty | [observed: case 09] |
| 0x153F | `break` | empty | [observed: case 09] |
| 0x1541 | `Print <expr>` | `01`, u16 length, expression | [observed: cases 07–09] |
| 0x1545 | `Call …` as a statement | `01`, u16 length, expression (the callee), then the arguments | [observed: cases 18, 19] |
| 0x1546 | `SetFunctionValue <expr>` | `01`, u16 length, expression | [observed: cases 15, 17] |
| 0x154D / 0x154E | emitted right after `Begin _GameMode` / right before its `End` | empty | [observed: case 23] |

- The u16 after `01` counts the bytes that follow **including itself** (case 01: `01 0b
  00` then 9 more bytes) [observed: cases 01, 07]. `01` is [hypothesis: an argument
  count].
- `while`'s and `foreach`'s u32 is a jump size (case 07: 0x54) [hypothesis: bytes to
  skip to after `loop`, as Begin's block length].
- The let macro compiles exactly like `let`: `iA = 10` and `let iA := 10` give the same
  body [observed: cases 01, 03]; `iA += 10` likewise [observed: cases 04, 05].
- **`if eval <expr>`** is the base game's `If` (0x0016) whose ASCII condition holds a call
  of **0x153A** with the extender expression as its argument: ` X 0x153A …` [observed:
  cases 06, 16, 21]. So `eval` is a function (0x153A), not a statement.
- `Begin _GameMode` keeps event code 0 (GameMode); the underscore only adds the
  0x154D/0x154E pair [observed: case 23].
- An inline declaration (`let int iCount := 10`, `int iOther = 10`) adds the variable to
  the script's variable list; the statement is an ordinary 0x1539 [observed: case 14].

## 2. Functions seen as calls

| Opcode | Function | Evidence |
|---|---|---|
| 0x153A | eval | [observed: cases 06, 16, 21] |
| 0x1545 | Call | [observed: case 16, inside an expression] |
| 0x1550 | ar_Size | [observed: case 13] |
| 0x1567 | Ar_List | [observed: cases 10, 13] |
| 0x156E | sv_Length | [observed: case 12] |

All lie in xNVSE's opcode range 0x1400–0x1FFF [documented: GECK wiki "NVSE Opcode
Base"].

## 3. The extender expression

A binary postfix (reverse Polish) stream, unlike the base game's ASCII expressions
[observed: every case above]. Tokens:

| Byte | Token | Layout | Evidence |
|---|---|---|---|
| 0x56 `V` | variable | type byte, u16 0, u16 variable index | [observed: all] |
| 0x42 `B` | small integer literal | one byte | [observed: cases 01–09, 13, 16, 17] |
| 0x52 `R` | reference-list entry | u16 index into the script's references | [observed: cases 10, 11, 13, 16] |
| 0x53 `S` | string literal | u16 length, the characters | [observed: cases 10, 12] |
| 0x58 `X` | function call | u16 calling reference (0 none), u16 opcode, u16 parameter bytes, parameters | [observed: cases 06, 10, 12, 13, 16, 20] |
| 0x46 `F` | lambda | u32 length, then a complete compiled script (§4) | [observed: cases 18, 19] |

The variable token's type byte: **01 number, 02 string, 03 array, 04 ref** [observed:
cases 12 (string), 10 and 13 (array), 11 (ref), the int cases]. Floats: not covered.

Operators, one byte each [observed]:

| Byte | Operator | Case | Byte | Operator | Case |
|---|---|---|---|---|---|
| 00 | `:=` | 01 | 15 | `!` | 06 |
| 01 | `\|\|` | 21 | 18 | subscript `[ ]` | 10, 13 |
| 02 | `&&` | 21 | 1a | `<-` | 10, 11 |
| 06 | `>` | 08 | 1b | `$` | 07 |
| 07 | `<` | 07 | 1c | `+=` | 04, 05 |
| 0e | `+` | 15, 20 | 1d | `*=` | 04 |
|  |  |  | 1e | `/=` | 04 |
|  |  |  | 20 | `-=` | 04, 05 |

What the order shows:
- `iA || iB && iC` → `V V V 02 01`: **`&&` binds tighter than `||`** [observed: case 21].
- `iA := iB := 2` → `V V B 00 00`: **`:=` is right-associative** [observed: case 02].
- `while 5 > (iCount += 1)` → `B5 V B1 1c 06` [observed: case 08].
- `Entry["value"]` → `V S 18` [observed: case 10].

## 4. Lambdas and user functions

- `Begin Function {…}` is event code **0x000D** [observed: cases 15, 17, and inside the
  lambdas of 18 and 19]. Its parameter bytes: `01 02 01 00 01 02 00 01 00` for `{a, b}`
  and `01 00 00` for `{ }` [observed: cases 15, 17]; [hypothesis: `01`, a parameter
  count, then per parameter a u16 variable index and a type byte].
  [observed: Python TES4 `GRUP`/`SCPT` scanner (`struct.unpack_from`, walking `SCDA`
  `0x0010` `Begin` statements with `event == 0x000D` and grouping their `u16`
  parameter-block payloads against `SLSD` indices) across all 1,031 `Begin 0x000D` blocks
  in a 255-plugin TTW load order and all 10 `Begin 0x000D` blocks in Animated
  Ingestibles.esp v4.1 (Nexus mod 70139); no third-party DLL, PDB, or source consulted]: all 1,041 blocks match the exact byte layout `0x01`, `u8` parameter count `n`,
  `n` entries of `(u16 var_index, u8 var_type)` with `var_type` in `0..=4` (`0` float,
  `1` int, `2` string_var, `3` array_var, `4` ref), `u8` trailing local count `m`, and
  `m` `u16` local-variable indices (e.g. `Immersive Hit Reactions.esp` `0x01012FC5` and
  `MigPerkSorter.esp` `0x00000801` have `m > 0`).
- **A lambda is a whole script inside the expression**: `F`, u32 length, then
  ScriptName, a Begin Function block (event 0x0D) with the body, and End, all in the
  ordinary statement framing [observed: case 18, 37 bytes]. `let rCallback := (begin
  function {} … end)` is then `V(ref) F… 00` [observed: case 18]; the one-line form
  `{p} => expr` compiles the same way, its expression becoming a `let` inside the
  embedded script [observed: case 19].

## 5. Inline expressions as base-game arguments

`Player.SetActorValue Health (Player.GetActorValue Health + 50)` keeps the base game's
call (0x100F, its actor-value code 0x0010), and the bracketed argument becomes **`FF FF`,
u16 length, an extender expression** (here a call of 0x100E on reference 1, `B 50`, `+`)
[observed: case 20].

## 6. Variable types in SLSD

| Declared as | SLSD type byte | Evidence |
|---|---|---|
| `int` | 1 (integer) | [observed: all int cases] |
| `ref` | 0 | [observed: cases 10, 11, 18, 19] |
| **`string_var`** | **1**, as an integer | [observed: case 12] |
| **`array_var`** | **0**, as a ref/float | [observed: cases 10, 13] |

For these editor cases, kinds 0 and 1 alone do not distinguish a string_var from an
int, nor an array_var from a ref; their source or expressions' variable tokens
(type 02 / 03) supply that distinction [observed: cases above]. This does not exhaust
the kind bytes found in released plugins.

[observed: LootJunkieAzza's public maintainer review of
PR #2290](https://github.com/LootJunkieAzza/NVForever/pull/2290#issuecomment-6848307721)
reports a scan of SLSD bytes across one 211-plugin list: 46 variables with kind 2,
88 with kind 3 and 714 with kind 4, spread across about 30 plugins. The reported
examples include S6S Base Game Perks Redux, Enhanced Movement and Food Scraps.
These are the maintainer's counts, not a scan performed for this change; they do
not identify which tool or version wrote those variables.

The existing ScriptVariableType definitions in
[common.json](../../schemas/fnv/common.json) name these additional bytes
`String (xNVSE)`, `Array (xNVSE)` and `Ref (xNVSE)` [documented: that schema].

| SLSD type byte | Schema label | Unit-reader representation |
|---|---|---|
| 2 | `String (xNVSE)` | `string_var` |
| 3 | `Array (xNVSE)` | `array_var` |
| 4 | `Ref (xNVSE)` | `FloatOrRef`, as for legacy reference metadata |

[observed: `crates/fnv-script/src/unit.rs` and its authored
`serialized_extender_variable_kinds` regression] The reader preserves these
recognized schema meanings instead of treating the labels as generic types. The
owned SLSD/SCVR fixture also checks unknown-kind preservation, names, indices and
slot order. It is a reader regression, not an independent producer/version survey
or full-mod execution result.

## 7. What the GECK refused (compile messages)

- `let := 5`: "Missing required parameter 'expression' for parameter #'1'." and "Could not
  parse this line." [observed: case 22].
- `$(!-1)`: "Too many operators." [observed: expressions probe 10].
- `int r`: "Invalid variable name 'r'." [observed: an earlier version of the arrays
  probes].
- A `;` inside a string literal starts a comment: "Mismatched quotes." [observed: strings
  probe 03].
- An unknown bare word is taken as a string, with a warning ("Unquoted argument … will
  be treated as string by default") [observed: loops probes 05, 06 before the form list
  existed].

## 8. Open

Float literals (`B` only covers small integers here); the meaning of the `01` prefix and
of `while`'s jump; other operators (`-`, `*`, `/`, `%`, `^`, `==`, `!=`, `<=`, `>=`, bit
operators, `::`, `->`, `#`, unary `-`, box/unbox); more user-function parameter lists.
The expression probes' compiled scripts in the same plugin cover most of these and can be
read the same way.

## Classic extender calls in compiled fallback units

[observed: read-only inspection of Megaton Illuminated TTW v7
(`Megaton Illuminated.esp`) shipped SCPT 0x000808 through the plugin's record
and NVForever's bytecode decoder; no third-party DLL, PDB, or source consulted]
The unit has classic calls with a length-prefixed string followed by tagged
arguments (PrintToConsole, FileExists, AuxiliaryVariableSetFloat,
EditorIDToFormID), two length-prefixed strings (GetINIFloat), and classic tagged
or empty arguments (GetGameLoaded, Update3D, GetCellImageSpace,
SetLightTraitNumeric, SetLightFlag, MoveToCell). Opcode identities are the
corresponding entries in `schemas/script/command_opcodes.json`. These are
compiled game-script records.

[hypothesis] The same layout holds for every extender command; [observed] for
the eleven Megaton calls above.

[design] NVForever chooses to decode classic extender calls with it: the
opcode catalogue supplies the command name and the function catalogue
supplies the string positions. Each declared string is length-prefixed. Other
operands, including additional format arguments, use the classic value tags.
The decoder preserves the raw payload for commands
with axis, actor-value, unknown, other, array or variable operands, whose
classic extender encoding the catalogue does not establish, and
continues to defer SpawnTempParticle's native layout (`ext-itr.md`, #5737).
Decoded arguments go to the
existing named implementations. A classic statement can call an extender that
returns text. A classic numeric expression still applies vanilla value conversion
and cannot consume a text result directly.
Source selection is unchanged. A fallback unit can run its retained bytes even
when its source names a remote variable absent from the target quest. An
unresolved explicit receiver keeps its VM error, an empty explicit receiver
returns zero, and a malformed parameter follows the VM's strict or lenient
policy. An unresolved remote assignment in the source remains a compile error.

[design] NVForever also decodes shipped `0x000D` `Begin Function` blocks whose
parameter payload matches the observed `0x01` layout above (with non-zero,
non-duplicate, non-overlapping indices that are declared in `SLSD` when unit
metadata is supplied via `decode_unit`) into `ir::FUNCTION_BLOCK` (`0x7F00`) and
local `Arg::Var` parameters (`var_type == 1` as `VarLetter::Short`, `0 | 2 | 3 | 4`
as `VarLetter::Float`); any malformed or unvalidated `0x000D` payload (including
empty or `[0, 0]` payloads) explicitly emits `raw_params` (`raw_args += 1`),
preserves the full payload in `Arg::Raw`, and retains `event == 0x000D` so it is
never admitted as a callable UDF.
When a shipped `Begin Function` unit fails source compilation (for example on a
two-line `SetUIString` literal rejected under `script-compiler.md` §1, #8236), its
retained `SCDA` bytecode decodes and executes its `SetUIFloat`/`SetUIString` calls
with the compiled string bytes (including embedded line breaks) intact.
