use fnv_script::ir::{RefIndex, VarRef, XCall};
use fnv_script::vm::{ArgValue, Host, RunOpts, Value, Vm, VmError, XVal};
use fnv_script::FunctionTable;

#[derive(Default)]
struct HostState {
    refs: Vec<u32>,
    loaded: bool,
    value: Value,
    calls: Vec<(Option<Value>, Vec<XVal>)>,
    call_names: Vec<String>,
    no_ref_calls: Vec<String>,
    fail_ext: bool,
    skips: Vec<String>,
}

impl Host for HostState {
    fn get_var(&mut self, _: &VarRef) -> Result<Value, String> {
        Ok(self.value)
    }

    fn set_var(&mut self, _: &VarRef, value: Value) -> Result<(), String> {
        self.value = value;
        Ok(())
    }

    fn ref_value(&mut self, reference: RefIndex) -> Result<Value, String> {
        self.refs.get(usize::from(reference.0) - 1).copied().map(Value::Ref).ok_or_else(|| "missing reference".into())
    }

    fn call(&mut self, _: u16, _: Option<Value>, _: &[ArgValue]) -> Result<Value, String> {
        panic!("the classic extender call must use its named handler")
    }

    fn game_loaded(&mut self, restarted: bool) -> bool {
        assert!(!restarted);
        !std::mem::replace(&mut self.loaded, true)
    }

    fn ext_call(&mut self, name: &str, on: Option<Value>, args: &[XVal]) -> Option<Result<XVal, String>> {
        if self.fail_ext {
            return Some(Err("extender host failure".into()));
        }
        self.call_names.push(name.to_owned());
        self.calls.push((on, args.to_vec()));
        Some(Ok(match name {
            "getinistring" => XVal::Str("fixture text".into()),
            "setinifloat" => XVal::Num(0.0),
            _ => XVal::Ref(0x1234),
        }))
    }

    fn no_reference_call(&mut self, name: &str, _on: Option<Value>, _call: &XCall) {
        self.no_ref_calls.push(name.to_string());
    }

    fn skipped(&mut self, error: &VmError) {
        self.skips.push(error.to_string());
    }
}

fn table() -> FunctionTable {
    FunctionTable::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json")).unwrap()
}

fn run_with(table: &FunctionTable, host: &mut HostState, bytes: &[u8], strict: bool) -> Result<(), VmError> {
    let decoded = fnv_script::decode(bytes, table);
    let mut vm = Vm::new(table, host, RunOpts { strict, ..RunOpts::default() });
    vm.run(&decoded.program.top).map(|_| ())
}

fn run(table: &FunctionTable, host: &mut HostState, bytes: &[u8]) -> Result<(), VmError> {
    run_with(table, host, bytes, true)
}

#[test]
fn classic_extender_values_reach_the_existing_load_and_editor_id_handlers() {
    let table = table();
    let mut host = HostState::default();
    // Two Set statements containing classic GetGameLoaded and EditorIDToFormID expressions.
    let loaded = b"\x15\0\x0b\0s\x01\0\x06\0 X\xac\x14\0\0";
    run(&table, &mut host, loaded).unwrap();
    assert_eq!(host.value, Value::Num(1.0));
    run(&table, &mut host, loaded).unwrap();
    assert_eq!(host.value, Value::Num(0.0));

    let editor_id = b"\x15\0\x18\0f\x01\0\x13\0 X\x28\x31\x0d\0\x01\0\x09\0TestLight";
    run(&table, &mut host, editor_id).unwrap();
    assert_eq!(host.value, Value::Ref(0x1234));
    assert_eq!(host.call_names, ["editoridtoformid"]);
    assert_eq!(host.calls, [(None, vec![XVal::Str("TestLight".into())])]);
}

#[test]
fn catalogue_strings_decode_at_each_position_with_optional_operands() {
    let table = table();
    let mut host = HostState::default();
    // GetINIString with its optional filename omitted, then SetINIFloat with
    // key, tagged float (2.5), and the filename after the value.
    let get = b"\x7b\x22\x07\0\x01\0\x03\0K:X";
    let set = b"\x7c\x22\x14\0\x03\0\x03\0K:Xz\0\0\0\0\0\0\x04\x40\x02\0ab";
    run(&table, &mut host, get).unwrap();
    run(&table, &mut host, set).unwrap();
    assert_eq!(host.call_names, ["getinistring", "setinifloat"]);
    assert_eq!(host.calls, [
        (None, vec![XVal::Str("K:X".into())]),
        (None, vec![XVal::Str("K:X".into()), XVal::Num(2.5), XVal::Str("ab".into())]),
    ]);

    let truncated_suffix = b"\x7c\x22\x13\0\x03\0\x03\0K:Xz\0\0\0\0\0\0\x04\x40\x02\0a";
    assert!(matches!(run(&table, &mut host, truncated_suffix), Err(VmError::Raw("parameter"))));
    assert_eq!(host.calls.len(), 2);
}

#[test]
fn classic_numeric_expression_keeps_the_strict_and_lenient_text_result_rules() {
    let table = table();
    // Set a numeric variable to the result of GetINIString.
    let script = b"\x15\0\x12\0s\x01\0\x0d\0 X\x7b\x22\x07\0\x01\0\x03\0K:X";
    let mut host = HostState { value: Value::Num(17.0), ..Default::default() };
    assert!(matches!(run(&table, &mut host, script), Err(VmError::Type(_))));
    assert_eq!(host.value, Value::Num(17.0));
    assert!(host.skips.is_empty());

    run_with(&table, &mut host, script, false).unwrap();
    assert_eq!(host.value, Value::ZERO);
    assert_eq!(host.skips.len(), 1);
    assert_eq!(host.call_names, ["getinistring", "getinistring"]);
}

#[test]
fn unsupported_classic_axis_payload_stays_raw_and_does_not_dispatch() {
    let table = table();
    let mut host = HostState::default();
    let bytes = b"\xdb\x28\x03\0\x01\0X"; // GetActorTiltAngle with an untagged axis.
    assert_eq!(table.ext_name(0x28DB), Some("GetActorTiltAngle"));
    let report = fnv_script::decode(bytes, &table).report;
    assert_eq!(report.raw_args, 1);
    assert!(matches!(run(&table, &mut host, bytes), Err(VmError::UnknownOpcode(0x28DB))));
    assert!(host.calls.is_empty());
}

#[test]
fn classic_extender_params_of_unplaceable_kinds_stay_raw_and_do_not_dispatch() {
    let table = table();
    // Catalogue examples, one per kind the catalogue cannot place: GetAttackDamage
    // (`unknown`), ActorHasEffect (`other`), Ar_Copy (`array`), DebugPrintVar
    // (`variable`). Each takes that single param, encoded here as one raw byte
    // after the one-operand parameter block, as in the axis case above.
    let cases: [(u16, &str); 4] = [
        (0x140F, "GetAttackDamage"),
        (0x2321, "ActorHasEffect"),
        (0x1560, "Ar_Copy"),
        (0x165C, "DebugPrintVar"),
    ];
    for (opcode, name) in cases {
        let mut host = HostState::default();
        let mut bytes = opcode.to_le_bytes().to_vec();
        bytes.extend_from_slice(b"\x03\0\x01\0X");
        assert_eq!(table.ext_name(opcode), Some(name), "{name}");
        let report = fnv_script::decode(&bytes, &table).report;
        assert_eq!(report.raw_args, 1, "{name}");
        assert!(
            matches!(run(&table, &mut host, &bytes), Err(VmError::UnknownOpcode(op)) if op == opcode),
            "{name}"
        );
        assert!(host.calls.is_empty(), "{name}");
        assert!(host.call_names.is_empty(), "{name}");
    }
}

#[test]
fn classic_extender_parameters_and_receivers_keep_the_vm_admission_rules() {
    let table = table();
    let mut host = HostState::default();
    let malformed = b"\x28\x31\x05\0\x01\0\x09\0A";
    assert!(matches!(run(&table, &mut host, malformed), Err(VmError::Raw("parameter"))));

    let on = b"\x1c\0\x01\0\x28\x31\x0d\0\x01\0\x09\0TestLight";
    assert!(matches!(run(&table, &mut host, on), Err(VmError::Host(_))));
    host.refs.push(0);
    run(&table, &mut host, on).unwrap();
    assert!(host.calls.is_empty());
    assert_eq!(host.no_ref_calls, ["editoridtoformid"]);

    host.refs[0] = 0x14;
    run(&table, &mut host, on).unwrap();
    assert_eq!(host.calls, [(Some(Value::Ref(0x14)), vec![XVal::Str("TestLight".into())])]);
}

#[test]
fn classic_extender_errors_recover_in_lenient_mode_and_propagate_in_strict_mode() {
    let table = table();
    // Standalone EditorIDToFormID call followed by `Set var to GetGameLoaded`.
    let script = b"\x28\x31\x0d\0\x01\0\x09\0TestLight\x15\0\x0b\0s\x01\0\x06\0 X\xac\x14\0\0";

    let mut strict_host = HostState { fail_ext: true, ..Default::default() };
    assert!(matches!(run_with(&table, &mut strict_host, script, true), Err(VmError::Host(_))));
    assert!(!strict_host.loaded);
    assert!(strict_host.skips.is_empty());

    let mut lenient_host = HostState { fail_ext: true, ..Default::default() };
    run_with(&table, &mut lenient_host, script, false).unwrap();
    assert_eq!(lenient_host.skips.len(), 1);
    assert!(lenient_host.loaded);
    assert_eq!(lenient_host.value, Value::Num(1.0));
}

#[test]
fn shipped_begin_function_decodes_and_dispatches_set_ui_string_with_crlf() {
    let table = table();
    let mut host = HostState::default();

    let s = |text: &str| {
        let mut out = (text.len() as u16).to_le_bytes().to_vec();
        out.extend_from_slice(text.as_bytes());
        out
    };
    let st = |opcode: u16, body: &[u8]| {
        let mut out = opcode.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
        out
    };
    let mut set_str_body = 2u16.to_le_bytes().to_vec();
    set_str_body.extend_from_slice(&s("ExampleMenu/Panel/Tip/string"));
    set_str_body.extend_from_slice(&s("Line one.\r\n"));
    let set_str = st(0x14A6, &set_str_body);

    let mut set_flt_body = 2u16.to_le_bytes().to_vec();
    set_flt_body.extend_from_slice(&s("ExampleMenu/Panel/Opt/value"));
    set_flt_body.push(b'z');
    set_flt_body.extend_from_slice(&3.5f64.to_le_bytes());
    let set_flt = st(0x14A5, &set_flt_body);

    let end = st(0x0011, &[]);
    let block_len = (set_str.len() + set_flt.len() + end.len()) as u32;
    let mut begin_body = 0x000Du16.to_le_bytes().to_vec();
    begin_body.extend_from_slice(&block_len.to_le_bytes());
    begin_body.extend_from_slice(&[1, 2, 1, 0, 1, 2, 0, 1, 0]);
    let mut script = st(0x001D, &[]);
    script.extend_from_slice(&st(0x0010, &begin_body));
    script.extend_from_slice(&set_str);
    script.extend_from_slice(&set_flt);
    script.extend_from_slice(&end);

    let decoded = fnv_script::decode(&script, &table);
    assert_eq!(decoded.report.raw_total(), 0, "{:?}", decoded.report.issues);
    assert_eq!(decoded.program.blocks.len(), 1);
    assert_eq!(decoded.program.blocks[0].event, fnv_script::ir::FUNCTION_BLOCK);
    assert_eq!(decoded.program.blocks[0].params.as_ref().map(Vec::len), Some(2));

    let mut vm = Vm::new(&table, &mut host, RunOpts { strict: true, ..RunOpts::default() });
    vm.run(&decoded.program.blocks[0].body).unwrap();
    assert_eq!(host.call_names, ["setuistring", "setuifloat"]);
    assert_eq!(
        host.calls,
        [
            (None, vec![XVal::Str("ExampleMenu/Panel/Tip/string".into()), XVal::Str("Line one.\r\n".into())]),
            (None, vec![XVal::Str("ExampleMenu/Panel/Opt/value".into()), XVal::Num(3.5)]),
        ]
    );
}
