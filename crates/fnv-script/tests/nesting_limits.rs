//! Scripts nested past `fnv_script::MAX_NESTING` (#7909): the compilers refuse them with
//! `nested_too_deep`, the decoder leaves the blocks past it undecoded, and the VM stops a
//! run that nests too deep, each instead of the process ending with a stack overflow. Every
//! test here runs on the test harness's own thread (2 MiB of stack unless `RUST_MIN_STACK`
//! says otherwise), as small a stack as the game's script threads have.

use fnv_script::compile::{compile, Compiled, Env, FormInfo};
use fnv_script::ir::VarSlot;
use fnv_script::vm::{ArgValue, ExtStore, Host, RunOpts, Value, VarKind, Vm, VmError};
use fnv_script::{decode, Arm, Expr, FunctionTable, Op, RefIndex, Stmt, Token, VarDecl, VarLetter, VarRef, VarType, MAX_NESTING};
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

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

fn too_deep(c: &Compiled) -> bool {
    c.errors().any(|d| d.kind == "nested_too_deep")
}

/// A unit with `body` as its one GameMode line, in the extender's grammar (`let`).
fn let_unit(expr: &str) -> String {
    format!("scn DeepTest\nint iX\nbegin GameMode\nlet iX := {expr}\nend\n")
}

// ------------------------------------------------------------- the first grammar's compiler

#[test]
fn a_hundred_thousand_brackets_fail_to_compile() {
    let n = 100_000;
    let src = let_unit(&format!("{}1{}", "(".repeat(n), ")".repeat(n)));
    let c = compile(&src, &table(), &NoForms, None);
    assert!(too_deep(&c), "diags: {:?}", c.diags.iter().map(|d| d.kind).collect::<Vec<_>>());
    assert_eq!(c.errors().filter(|d| d.kind == "nested_too_deep").count(), 1, "one error for the line");
}

#[test]
fn a_hundred_thousand_subscripts_and_signs_fail_to_compile() {
    let n = 100_000;
    for expr in [format!("{}1", "-".repeat(n)), format!("iX{}", "[0]".repeat(n))] {
        let c = compile(&let_unit(&expr), &table(), &NoForms, None);
        assert!(too_deep(&c), "{}…: {:?}", &expr[..8], c.diags.iter().map(|d| d.kind).collect::<Vec<_>>());
    }
}

#[test]
fn a_long_left_leaning_chain_fails_to_compile() {
    // `1 + 1 + …` deepens the tree without the parser recursing: counted all the same.
    let src = let_unit(&vec!["1"; 100_000].join(" + "));
    let c = compile(&src, &table(), &NoForms, None);
    assert!(too_deep(&c));
}

#[test]
fn nesting_within_the_limit_compiles_and_decodes() {
    // Forty brackets and a forty-term sum: far beyond the fixtures (about five), well
    // inside the limit.
    let t = table();
    for expr in [format!("{}1{}", "(".repeat(40), ")".repeat(40)), vec!["1"; 40].join(" + ")] {
        let c = compile(&let_unit(&expr), &t, &NoForms, None);
        assert!(c.errors().next().is_none(), "{:?}", c.errors().collect::<Vec<_>>());
        let d = decode(&c.bytes, &t);
        assert!(d.report.issues.is_empty(), "{:?}", d.report.issues);
    }
}

#[test]
fn deeply_nested_blocks_fail_to_compile_and_the_decoder_keeps_them_flat() {
    let n = 100_000;
    let mut src = String::from("scn DeepTest\nint iX\nbegin GameMode\n");
    for _ in 0..n {
        src.push_str("if iX == 0\n");
    }
    src.push_str("set iX to 1\n");
    for _ in 0..n {
        src.push_str("endif\n");
    }
    src.push_str("end\n");
    let t = table();
    let c = compile(&src, &t, &NoForms, None);
    assert!(too_deep(&c));
    // The bytes are written all the same (so the markers pair up); a plugin can ship such
    // bytes too. The decoder rebuilds `MAX_NESTING` levels and leaves the rest one raw
    // statement, so the tree it returns can be walked and dropped.
    let d = decode(&c.bytes, &t);
    assert!(d.report.issues.iter().any(|i| i.kind == "nested_too_deep"), "{:?}", &d.report.issues[..d.report.issues.len().min(3)]);
    assert_eq!(d.report.raw_statements, 1);
    let mut depth = 0;
    let mut body = &d.program.blocks[0].body;
    while let [Stmt::If { arms, .. }] = body.as_slice() {
        depth += 1;
        body = &arms[0].body;
    }
    assert_eq!(depth, MAX_NESTING);
    assert!(matches!(body.as_slice(), [Stmt::Raw { .. }]), "{body:?}");
}

#[test]
fn blocks_at_the_limit_compile_and_decode() {
    let mut src = String::from("scn DeepTest\nint iX\nbegin GameMode\n");
    for _ in 0..MAX_NESTING {
        src.push_str("if iX == 0\n");
    }
    for _ in 0..MAX_NESTING {
        src.push_str("endif\n");
    }
    src.push_str("end\n");
    let t = table();
    let c = compile(&src, &t, &NoForms, None);
    assert!(c.errors().next().is_none(), "{:?}", c.errors().collect::<Vec<_>>());
    let d = decode(&c.bytes, &t);
    assert!(d.report.issues.is_empty(), "{:?}", d.report.issues);
}

// ------------------------------------------------------------------ NVSEScript's compiler

#[test]
fn nvsescript_nested_past_the_limit_fails_to_compile() {
    let n = 100_000;
    let cases = [
        format!("name Deep;\nfn () {{\n  int i = {}1{};\n}}\n", "(".repeat(n), ")".repeat(n)),
        format!("name Deep;\nfn () {{\n  {}\n  {}\n}}\n", "{".repeat(n), "}".repeat(n)),
        format!("name Deep;\nfn () {{\n  {} int i = 1;\n}}\n", "if (1) ".repeat(n)),
        format!("name Deep;\nfn () {{\n  int i = {};\n}}\n", vec!["1"; n].join(" + ")),
        format!("name Deep;\nfn () {{\n  int i = {}1{};\n}}\n", "[".repeat(n), "]".repeat(n)),
        format!("name Deep;\nfn () {{\n  string s = {}1{};\n}}\n", "\"${".repeat(n), "}\"".repeat(n)),
    ];
    for src in cases {
        let c = compile(&src, &table(), &NoForms, None);
        assert!(too_deep(&c), "{}…: {:?}", &src[..40], c.diags.iter().map(|d| (d.kind, &d.detail)).collect::<Vec<_>>());
    }
}

#[test]
fn nvsescript_within_the_limit_compiles() {
    let src = format!("name Deep;\nfn () {{\n  int i = {}1{};\n  {} i = 2;\n}}\n", "(".repeat(40), ")".repeat(40), "if (i) ".repeat(20));
    let c = compile(&src, &table(), &NoForms, None);
    assert!(c.errors().next().is_none(), "{:?}", c.errors().collect::<Vec<_>>());
}

// ---------------------------------------------------------------------------------- the VM

struct TestHost {
    ext: ExtStore,
    vars: HashMap<u16, Value>,
    kinds: HashMap<u16, VarKind>,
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
        let VarSlot::Local { index, .. } = var.var else { return Ok(Value::Num(0.0)) };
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

fn host() -> TestHost {
    TestHost { ext: ExtStore::default(), vars: HashMap::new(), kinds: HashMap::new() }
}

/// A tree of `If`s `depth` deep, built by hand as no compiler or decoder would let it be.
fn nested_ifs(depth: usize) -> Vec<Stmt> {
    let x = VarRef { on: None, var: VarSlot::Local { index: 1, letter: VarLetter::Short } };
    let mut body = vec![Stmt::Set { target: x, expr: Expr(vec![Token::Num { value: 1.0, text: "1".into() }]) }];
    for _ in 0..depth {
        let cond = Expr(vec![Token::Num { value: 1.0, text: "1".into() }, Token::Num { value: 1.0, text: "1".into() }, Token::Op { op: Op::Eq }]);
        body = vec![Stmt::If { arms: vec![Arm { cond, body }], otherwise: None }];
    }
    body
}

#[test]
fn the_vm_stops_a_run_nested_too_deep() {
    let t = table();
    let deep = nested_ifs(fnv_script::vm::VM_NESTING + 10);
    let mut h = host();
    let r = Vm::new(&t, &mut h, RunOpts::default()).run(&deep);
    assert!(matches!(r, Err(VmError::TooDeep(_))), "{r:?}");
    // What the decoder lets through runs.
    let ok = nested_ifs(MAX_NESTING);
    let mut h = host();
    Vm::new(&t, &mut h, RunOpts::default()).run(&ok).expect("runs");
    assert_eq!(h.vars.get(&1).map(|v| v.num()), Some(1.0));
}

/// Run `src` (one GameMode block) strictly; the run's result.
fn run(src: &str) -> Result<(), VmError> {
    let t = table();
    let c = compile(src, &t, &NoForms, None);
    assert!(c.errors().next().is_none(), "{:?}", c.errors().collect::<Vec<_>>());
    let d = decode(&c.bytes, &t);
    assert!(d.report.issues.is_empty(), "{:?}", d.report.issues);
    let mut h = host();
    for v in &c.variables {
        if matches!(&v.ty, VarType::Other(t) if t == "array_var") {
            h.kinds.insert(v.index as u16, VarKind::Array);
        } else if matches!(&v.ty, VarType::Other(t) if t == "string_var") {
            h.kinds.insert(v.index as u16, VarKind::String);
        }
    }
    let opts = RunOpts { strict: true, max_steps: 1_000_000 };
    Vm::new(&t, &mut h, opts).run(&d.program.blocks[0].body).map(|_| ())
}

/// `aA` built `levels` deep by `step` (`aB` the level below).
fn arrays(levels: usize, step: &str, then: &str) -> String {
    format!(
        "scn DeepArrays\narray_var aA\narray_var aB\narray_var aC\nstring_var sS\nint iI\nint iE\n\
         begin GameMode\nlet aA := ar_List 0\nwhile iI < {levels}\nlet aB := aA\n{step}\nlet iI += 1\nloop\n{then}\nend\n"
    )
}

#[test]
fn a_forty_level_diamond_is_refused_not_copied_two_to_the_forty_times() {
    // `aA = [aB, aB]`, `aB = [aC, aC]`, …: forty levels, 2^40 paths.
    let diamond = |then: &str| arrays(40, "let aA := ar_List aB, aB", then);
    let started = std::time::Instant::now();
    for then in ["let aC := Ar_DeepCopy aA", "let sS := $aA"] {
        let r = run(&diamond(then));
        assert!(matches!(r, Err(VmError::TooDeep(_))), "{then}: {r:?}");
    }
    // Ar_DeepEquals meets each pair once, so the diamond compares at once.
    run(&diamond("let iE := Ar_DeepEquals aA aA")).expect("compares");
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "took {:?}", started.elapsed());
}

#[test]
fn arrays_nested_past_the_limit_are_refused() {
    let levels = fnv_script::vm::MAX_ARRAY_NESTING + 10;
    let chain = |then: &str| arrays(levels, "let aA := ar_List aB", then);
    for then in ["let aC := Ar_DeepCopy aA", "let sS := $aA", "let aC := Ar_DeepCopy aA\nlet iE := Ar_DeepEquals aA aC"] {
        let r = run(&chain(then));
        assert!(matches!(r, Err(VmError::TooDeep(_))), "{then}: {r:?}");
    }
    // A few levels less than the limit are walked.
    let ok = |then: &str| arrays(fnv_script::vm::MAX_ARRAY_NESTING - 10, "let aA := ar_List aB", then);
    run(&ok("let aC := Ar_DeepCopy aA\nlet iE := Ar_DeepEquals aA aC\nlet sS := $aA")).expect("walks");
}
