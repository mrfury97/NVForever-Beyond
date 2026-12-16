//! Behaviour kept by the interpreter's per-statement cost work (`Vm::eval`'s in-place operand
//! stack, the allocation-free string-key order, `ExtStore::release` / `sweep` without a
//! work list per call): deep classic expressions, variable reads and writes, foreach over
//! string maps and lists, string-map keys in any case, and the arrays left afterwards.
//! The harness is the one of `w6d_vm_parity.rs`.

use fnv_script::compile::{compile, Compiled, Env, FormInfo};
use fnv_script::ir::VarSlot;
use fnv_script::vm::{ArgValue, ExtStore, Host, RunOpts, Value, VarKind, Vm, VmError};
use fnv_script::{decode, FunctionTable, Program, RefIndex, VarDecl, VarRef, VarType};
use std::collections::HashMap;

struct NoForms;

impl Env for NoForms {
    fn form(&self, _: &str) -> Option<FormInfo> {
        None
    }
    fn info(&self, _: u32) -> Option<FormInfo> {
        None
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

struct TestHost {
    ext: ExtStore,
    vars: HashMap<u16, Value>,
    kinds: HashMap<u16, VarKind>,
}

impl TestHost {
    fn text(&self, local: u16) -> &str {
        let id = self.vars.get(&local).map_or(0, |v| v.num() as u32);
        self.ext.text(id).unwrap_or("")
    }
    fn num(&self, local: u16) -> f64 {
        self.vars.get(&local).map_or(0.0, |v| v.num())
    }
}

impl Host for TestHost {
    fn var_kind(&mut self, v: &VarRef) -> VarKind {
        match v.var {
            VarSlot::Local { index, .. } => self.kinds.get(&index).copied().unwrap_or(VarKind::Value),
            _ => VarKind::Value,
        }
    }
    fn ext(&mut self) -> Option<&mut ExtStore> {
        Some(&mut self.ext)
    }
    fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
        let VarSlot::Local { index, .. } = var.var else {
            return Ok(Value::Num(0.0));
        };
        Ok(self.vars.get(&index).copied().unwrap_or(Value::Num(0.0)))
    }
    fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
        if let VarSlot::Local { index, .. } = var.var {
            self.vars.insert(index, value);
        }
        Ok(())
    }
    fn ref_value(&mut self, _: RefIndex) -> Result<Value, String> {
        Ok(Value::Ref(0))
    }
    fn call(&mut self, _: u16, _: Option<Value>, _: &[ArgValue]) -> Result<Value, String> {
        Ok(Value::Num(0.0))
    }
}

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

fn build(src: &str, t: &FunctionTable) -> (Compiled, Program) {
    let compiled = compile(src, t, &NoForms, None);
    let errors: Vec<_> = compiled.errors().collect();
    assert!(errors.is_empty(), "compile errors: {errors:?}");
    let dec = decode(&compiled.bytes, t);
    assert!(dec.report.issues.is_empty(), "decode issues: {:?}", dec.report.issues);
    (compiled, dec.program)
}

fn host_for(compiled: &Compiled) -> TestHost {
    let mut host = TestHost { ext: ExtStore::default(), vars: HashMap::new(), kinds: HashMap::new() };
    for v in &compiled.variables {
        let k = match &v.ty {
            VarType::Other(t) if t == "string_var" => VarKind::String,
            VarType::Other(t) if t == "array_var" => VarKind::Array,
            _ => VarKind::Value,
        };
        host.kinds.insert(v.index as u16, k);
    }
    host
}

fn run_strict(src: &str) -> TestHost {
    let t = table();
    let (c, p) = build(src, &t);
    let mut host = host_for(&c);
    Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() })
        .run(&p.blocks[0].body)
        .expect("runs");
    host
}

/// A classic `set` whose postfix stack is deeper than the operands kept in place (twenty
/// operands before the first `+`) gives the same sum, and a shallow one still works.
#[test]
fn deep_classic_expression_keeps_its_value() {
    let deep = "1 + (2 + (3 + (4 + (5 + (6 + (7 + (8 + (9 + (10 + (11 + (12 + (13 + (14 + (15 + (16 + (17 + (18 + (19 + 20))))))))))))))))))";
    let h = run_strict(&format!(
        "float fDeep\nfloat fFlat\nshort iCond\n\
         begin GameMode\n\
         set fDeep to {deep}\n\
         set fFlat to fDeep * 2 - 10\n\
         if {deep} == 210\n\
         set iCond to 1\n\
         endif\n\
         end"
    ));
    assert_eq!(h.num(1), 210.0);
    assert_eq!(h.num(2), 410.0);
    assert_eq!(h.num(3), 1.0, "the deep condition holds");
}

/// Reads and writes of plain variables go through the host unchanged: a later statement
/// sees an earlier one's value, `+=` reads before it writes, and a loop counts exactly.
#[test]
fn variable_reads_and_writes_round_trip() {
    let h = run_strict(
        "float fA\nfloat fB\nint iN\n\
         begin GameMode\n\
         set fA to 1.5\n\
         set fB to fA + fA\n\
         let fB += 0.25\n\
         while iN < 50\n\
         let iN += 1\n\
         loop\n\
         end",
    );
    assert_eq!(h.num(1), 1.5);
    assert_eq!(h.num(2), 3.25);
    assert_eq!(h.num(3), 50.0);
}

/// foreach over a string map visits its keys in order without regard to case, each round's
/// element being a string map with "key" and "value"; afterwards only the source and the
/// loop variable's last element are left (each earlier element was freed when the next
/// replaced it).
#[test]
fn foreach_over_string_map_in_key_order() {
    let h = run_strict(
        "array_var aM\narray_var aEl\nstring_var sKeys\nfloat fSum\n\
         begin GameMode\n\
         let aM := ar_Map \"b\"::2, \"A\"::1, \"c\"::3\n\
         let sKeys := \"\"\n\
         foreach aEl <- aM\n\
         let sKeys := sKeys + aEl[\"key\"]\n\
         let fSum := fSum + aEl[\"value\"]\n\
         loop\n\
         end",
    );
    assert_eq!(h.text(3), "Abc");
    assert_eq!(h.num(4), 6.0);
    assert_eq!(h.ext.arrays.len(), 2, "the source and the last element");
}

/// foreach over a list: keys 0, 1, 2 with their values, `break` leaving early.
#[test]
fn foreach_over_list_and_break() {
    let h = run_strict(
        "array_var aL\narray_var aEl\nfloat fKeys\nfloat fVals\nfloat fUntil\n\
         begin GameMode\n\
         let aL := ar_List 10, 20, 30\n\
         foreach aEl <- aL\n\
         let fKeys := fKeys + aEl[\"key\"]\n\
         let fVals := fVals + aEl[\"value\"]\n\
         loop\n\
         foreach aEl <- aL\n\
         if eval (aEl[\"value\"] == 20)\n\
         break\n\
         endif\n\
         let fUntil := fUntil + aEl[\"value\"]\n\
         loop\n\
         end",
    );
    assert_eq!(h.num(3), 3.0);
    assert_eq!(h.num(4), 60.0);
    assert_eq!(h.num(5), 10.0);
}

/// String-map keys match in any case: reading, replacing (no second entry) and Ar_Find of
/// a string value.
#[test]
fn string_map_keys_and_values_match_without_regard_to_case() {
    let h = run_strict(
        "array_var aM\narray_var aL\nfloat fA\nfloat fB\nfloat fSize\nfloat fFind\nfloat fMiss\n\
         begin GameMode\n\
         let aM := ar_Map \"Alpha\"::1, \"beta\"::2\n\
         let fA := aM[\"ALPHA\"]\n\
         let aM[\"BETA\"] := 5\n\
         let fB := aM[\"beta\"]\n\
         let fSize := ar_Size aM\n\
         let aL := ar_List \"One\", \"two\"\n\
         let fFind := ar_Find \"TWO\" aL\n\
         let fMiss := ar_Find \"three\" aL\n\
         end",
    );
    assert_eq!(h.num(3), 1.0);
    assert_eq!(h.num(4), 5.0);
    assert_eq!(h.num(5), 2.0, "replaced, not added");
    assert_eq!(h.num(6), 1.0);
    assert_eq!(h.num(7), -99999.0, "Ar_BadNumericIndex");
}

/// A missing string key is still an error naming the key.
#[test]
fn missing_string_key_error_is_unchanged() {
    let t = table();
    let (c, p) = build(
        "array_var aM\nfloat fX\nbegin GameMode\nlet aM := ar_Map \"a\"::1\nlet fX := aM[\"zz\"]\nend",
        &t,
    );
    let mut host = host_for(&c);
    let r = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() }).run(&p.blocks[0].body);
    assert!(matches!(r, Err(VmError::MissingElement(ref k)) if k.contains("zz")), "{r:?}");
}

/// `Vm::eval` on hand-built postfix: leftover operands, an empty expression and an operator
/// short of operands give the same errors as with the heap stack, past the in-place part
/// too; an integer literal past i32 still saturates.
#[test]
fn eval_stack_errors_are_unchanged() {
    use fnv_script::ir::{Expr, Op, Token};
    let num = |x: f64| Token::Num { value: x, text: format!("{x}") };
    let t = table();
    let mut host = TestHost { ext: ExtStore::default(), vars: HashMap::new(), kinds: HashMap::new() };
    let mut vm = Vm::new(&t, &mut host, RunOpts { strict: true, ..RunOpts::default() });
    assert_eq!(vm.eval(&Expr(vec![num(1.0), num(2.0)])), Err(VmError::Expression("2 values left on the stack".into())));
    assert_eq!(vm.eval(&Expr((0..40).map(|i| num(f64::from(i))).collect())), Err(VmError::Expression("40 values left on the stack".into())));
    assert_eq!(vm.eval(&Expr(Vec::new())), Err(VmError::Expression("empty".into())));
    assert!(matches!(vm.eval(&Expr(vec![num(1.0), Token::Op { op: Op::Add }])), Err(VmError::Expression(_))));
    // 40 operands then 39 additions: 0 + 1 + … + 39.
    let mut sum: Vec<Token> = (0..40).map(|i| num(f64::from(i))).collect();
    sum.extend((0..39).map(|_| Token::Op { op: Op::Add }));
    assert_eq!(vm.eval(&Expr(sum)), Ok(Value::Num(780.0)));
    let big = Token::Num { value: 3_000_000_000.0, text: "3000000000".into() };
    assert_eq!(vm.eval(&Expr(vec![big])), Ok(Value::Num(2_147_483_647.0)));
}
