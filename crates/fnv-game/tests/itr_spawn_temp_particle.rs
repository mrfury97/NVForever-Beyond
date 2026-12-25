use fnv_esm::{LoadOrder, Schema};
use fnv_game::game::{GameConfig, RunCtx};
use fnv_game::{mod_files, GameData};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

#[test]
fn spawn_temp_particle_checks_the_caller_path_and_numbers() {
    mod_files::set_roots(mod_files::Roots {
        lookup: Some(std::sync::Arc::new(|path| u8::from(path == "meshes\\nvf-temp-test.nif"))),
        ..Default::default()
    });

    let schema_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let lo = LoadOrder::new(&[]).unwrap();
    let schema = Schema::load_dir(schema_root.join("fnv")).unwrap();
    let catalogue = schema_root.join("script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&catalogue).unwrap()).unwrap();
    let table = FunctionTable::load(&catalogue).unwrap();
    assert!(table.get(0x40DE).is_none());
    assert!(table.by_name("SpawnTempParticle").is_none());
    let function = &table.unnumbered["spawntempparticle"];
    assert_eq!(function.name, "SpawnTempParticle");
    assert_eq!(function.params.len(), 10);
    assert!(function.params[9].optional);
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    let world = || World::new(&forms, &refs, Default::default());
    let mut game = fnv_extender::new_game(&data, world(), GameConfig::default());
    let query = |expression: &str| format!("ref caller\nBegin Function {{}}\nSetFunctionValue ({expression})\nEnd");
    let command = r#"SpawnTempParticle "nvf-temp-test.nif" 1 2 3 0 0 1 2 3"#;
    let err = "SpawnTempParticle: missing or null calling reference";
    assert_eq!(game.run_query(&query(command), Default::default()).unwrap_err(), err);
    let ctx = RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() };
    assert_eq!(game.run_query(&query(&format!("caller.{command}")), ctx).unwrap_err(), err);
    let standalone = format!("ref caller\nBegin Function {{}}\ncaller.{command}\nSetFunctionValue 1\nEnd");
    assert_eq!(game.run_query(&standalone, ctx).unwrap_err(), err);
    assert!(game.take_temp_particle_requests().is_empty());

    for path in ["", "no-such-file.nif", "../nvf-temp-test.nif"] {
        let expression = format!(r#"player.SpawnTempParticle "{path}" 1 2 3 0 0 1 2 3"#);
        assert_eq!(game.run_query(&query(&expression), Default::default()).unwrap(), XVal::Num(0.0));
    }
    let bad_args = [XVal::Str("nvf-temp-test.nif".into()), XVal::Num(f64::INFINITY), XVal::Num(2.0),
        XVal::Num(3.0), XVal::Num(0.0), XVal::Num(0.0), XVal::Num(1.0), XVal::Num(2.0), XVal::Num(3.0)];
    assert_eq!(fnv_extender::nvse::call(&mut game, &ctx, "spawntempparticle", None, &bad_args), Some(Ok(XVal::Num(0.0))));
    assert!(game.take_temp_particle_requests().is_empty());
    assert_eq!(game.run_query(&query(&format!("player.{command} 0.5")), Default::default()).unwrap(), XVal::Num(1.0));

    let mut next = fnv_extender::new_game(&data, world(), GameConfig::default());
    next.put_session(game.take_session());
    assert!(game.take_temp_particle_requests().is_empty());
    let queued = next.take_temp_particle_requests();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].nif_path, "meshes\\nvf-temp-test.nif");
    assert_eq!(queued[0].position, [1.0, 2.0, 3.0]);
    assert_eq!(queued[0].normal, [0.0, 0.0, 1.0]);
    assert_eq!((queued[0].scale, queued[0].duration), (2.0, 3.0));
    assert!(next.take_temp_particle_requests().is_empty());

    let standalone = format!("Begin Function {{}}\nplayer.{command}\nEnd");
    next.run_query(&standalone, Default::default()).unwrap();
    assert_eq!(next.take_temp_particle_requests().len(), 1);
}

#[test]
fn spawn_temp_particle_keeps_unverified_native_parameters_opaque() {
    use fnv_script::ir::{Arg, Stmt};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let table = FunctionTable::load(&path).unwrap();
    // Authored bytes resembling a tagged numeric argument, with no native-layout claim.
    let payload = [1, 0, b'n', 5, 0, 0, 0];
    let mut bytes = vec![0xDE, 0x40, payload.len() as u8, 0];
    bytes.extend(payload);
    let decoded = fnv_script::decode(&bytes, &table);
    let [Stmt::Call { call }] = decoded.program.top.as_slice() else {
        panic!("expected an opaque call");
    };
    assert_eq!(call.opcode, 0x40DE);
    assert!(matches!(call.args.as_slice(), [Arg::Raw(raw)] if raw.as_slice() == payload));
    assert_eq!(decoded.report.raw_args, 1);
}
