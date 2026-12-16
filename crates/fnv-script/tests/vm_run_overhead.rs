//! Behaviour kept by the per-run and per-call cost work: a classic call's arguments (now in
//! place up to eight, `Vm::call`) reach the host in order and whole, past eight too; an
//! unreadable argument still skips the call or stops a strict run; the step count of a call
//! is unchanged; number literals (now read in one pass, `vm::literal`) keep their
//! saturation through `Vm::eval`.

use fnv_script::ir::{Arg, Call, Expr, Stmt, Token, VarLetter, VarSlot};
use fnv_script::vm::{ArgValue, Exit, Host, RunOpts, Value, Vm, VmError};
use fnv_script::{FunctionTable, RefIndex, VarRef};
use std::collections::HashMap;

/// GetDistance: an opcode of the table, so the call reaches the host.
const OPCODE: u16 = 0x1001;
const REF_FORM: u32 = 0x0001_2345;

#[derive(Default)]
struct RecordingHost {
    vars: HashMap<u16, Value>,
    calls: Vec<(u16, Option<Value>, Vec<ArgValue>)>,
    skips: Vec<VmError>,
}

impl Host for RecordingHost {
    fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
        let VarSlot::Local { index, .. } = var.var else { return Ok(Value::ZERO) };
        Ok(self.vars.get(&index).copied().unwrap_or_default())
    }
    fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
        if let VarSlot::Local { index, .. } = var.var {
            self.vars.insert(index, value);
        }
        Ok(())
    }
    fn ref_value(&mut self, _: RefIndex) -> Result<Value, String> {
        Ok(Value::Ref(REF_FORM))
    }
    fn call(&mut self, opcode: u16, on: Option<Value>, args: &[ArgValue]) -> Result<Value, String> {
        self.calls.push((opcode, on, args.to_vec()));
        Ok(Value::Num(args.len() as f64))
    }
    fn skipped(&mut self, what: &VmError) {
        self.skips.push(what.clone());
    }
}

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

fn local(index: u16) -> VarRef {
    VarRef { on: None, var: VarSlot::Local { index, letter: VarLetter::Float } }
}

fn call_stmt(on: Option<RefIndex>, args: Vec<Arg>) -> Stmt {
    Stmt::Call { call: Call { on, opcode: OPCODE, has_params: true, args } }
}

/// Every kind of argument, in order: eight (all in place), nine (past the room in place)
/// and twelve plain integers, each call with what the host got for it.
#[test]
fn classic_call_hands_every_argument_kind_in_order() {
    let t = table();
    let mut host = RecordingHost::default();
    host.vars.insert(1, Value::Num(6.5));
    let eight = vec![
        Arg::Int(3),
        Arg::Float(2.5),
        Arg::Ref(RefIndex(1)),
        Arg::Var(local(1)),
        Arg::Enum(7),
        Arg::Axis('Z'),
        Arg::String("hello".into()),
        Arg::FormatVars(vec![Arg::Int(1), Arg::Var(local(1)), Arg::Enum(4)]),
    ];
    let eight_got = vec![
        ArgValue::Value(Value::Num(3.0)),
        ArgValue::Value(Value::Num(2.5)),
        ArgValue::Value(Value::Ref(REF_FORM)),
        ArgValue::Value(Value::Num(6.5)),
        ArgValue::Enum(7),
        ArgValue::Axis('Z'),
        ArgValue::Str("hello".into()),
        ArgValue::Vars(vec![Value::Num(1.0), Value::Num(6.5), Value::Num(4.0)]),
    ];
    let nine = [eight.clone(), vec![Arg::Int32(9)]].concat();
    let nine_got = [eight_got.clone(), vec![ArgValue::Int32(9)]].concat();
    let twelve: Vec<Arg> = (0..12).map(Arg::Int).collect();
    let twelve_got: Vec<ArgValue> = (0..12).map(|i| ArgValue::Value(Value::Num(f64::from(i)))).collect();
    let stmts = vec![call_stmt(None, Vec::new()), call_stmt(Some(RefIndex(1)), eight), call_stmt(None, nine), call_stmt(None, twelve)];
    let exit = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() }).run(&stmts).expect("runs");
    assert_eq!(exit, Exit::Finished);
    assert_eq!(host.calls.len(), 4);
    assert_eq!(host.calls[0], (OPCODE, None, Vec::new()));
    assert_eq!(host.calls[1], (OPCODE, Some(Value::Ref(REF_FORM)), eight_got));
    assert_eq!(host.calls[2], (OPCODE, None, nine_got));
    assert_eq!(host.calls[3], (OPCODE, None, twelve_got));
    assert!(host.skips.is_empty());
}

/// An argument the decoder could not read, in place or past the room in place: the call
/// is skipped (0, the host not called, one skip told) and the script goes on; a strict run
/// stops with the same error.
#[test]
fn classic_call_with_an_unreadable_argument_is_skipped_or_stops() {
    let t = table();
    for count in [3usize, 11] {
        let mut args: Vec<Arg> = (0..count as i32).map(Arg::Int).collect();
        args[count - 2] = Arg::Raw(vec![0xAB]);
        let stmts = vec![
            Stmt::Set { target: local(2), expr: Expr(vec![Token::Call { call: Call { on: None, opcode: OPCODE, has_params: true, args } }]) },
            call_stmt(None, vec![Arg::Int(1)]),
        ];
        let mut host = RecordingHost::default();
        host.vars.insert(2, Value::Num(99.0));
        let exit = Vm::new(&t, &mut host, RunOpts::default()).run(&stmts).expect("runs");
        assert_eq!(exit, Exit::Finished);
        assert_eq!(host.vars.get(&2), Some(&Value::Num(0.0)), "{count}: the skipped call gives 0");
        assert_eq!(host.skips, vec![VmError::Raw("parameter")], "{count}");
        assert_eq!(host.calls, vec![(OPCODE, None, vec![ArgValue::Value(Value::Num(1.0))])], "{count}: only the next statement's call");

        let mut host = RecordingHost::default();
        let r = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() }).run(&stmts);
        assert_eq!(r, Err(VmError::Raw("parameter")), "{count}");
        assert!(host.calls.is_empty(), "{count}");
    }
}

/// A call statement counts the statement and the call; a `Set` whose expression calls
/// counts the same two; plain arithmetic counts one.
#[test]
fn classic_call_step_count_is_unchanged() {
    let t = table();
    let call = Call { on: None, opcode: OPCODE, has_params: true, args: vec![Arg::Int(1), Arg::Int(2)] };
    let cases: [(Vec<Stmt>, u64); 3] = [
        (vec![call_stmt(None, vec![Arg::Int(1), Arg::Int(2)])], 2),
        (vec![Stmt::Set { target: local(1), expr: Expr(vec![Token::Call { call }]) }], 2),
        (vec![Stmt::Set { target: local(1), expr: Expr(vec![Token::Num { value: 1.0, text: "1".into() }]) }], 1),
    ];
    for (stmts, steps) in cases {
        let mut host = RecordingHost::default();
        let mut vm = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() });
        vm.run(&stmts).expect("runs");
        assert_eq!(vm.steps(), steps);
    }
}

/// Number literals through `Vm::eval`: an integer literal saturates at 2147483647 (also
/// past a `u64`), one with a point keeps its value, and text that is not plain digits keeps
/// the decoded value, a `+` before overflowing digits included.
#[test]
fn number_literals_keep_their_saturation_through_eval() {
    let t = table();
    let mut host = RecordingHost::default();
    let mut vm = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() });
    let num = |text: &str, value: f64| Expr(vec![Token::Num { value, text: text.into() }]);
    let cases = [
        ("3000000000", 3e9, 2_147_483_647.0),
        ("99999999999999999999999", 1e23, 2_147_483_647.0),
        ("3000000000.5", 3_000_000_000.5, 3_000_000_000.5),
        ("19.50", 19.5, 19.5),
        ("+12", 12.0, 12.0),
        ("+99999999999999999999999", 1e23, 1e23),
        ("1e5", 100_000.0, 100_000.0),
        ("42", 42.0, 42.0),
    ];
    for (text, value, want) in cases {
        assert_eq!(vm.eval(&num(text, value)), Ok(Value::Num(want)), "{text}");
    }
}
