use super::*;

#[test]
fn legacy_header_and_body_load_and_code_mods_round_trip() {
    let header = SaveHeader::new(SaveKind::Manual);
    let mut legacy = serde_json::to_value(&header).unwrap();
    legacy.as_object_mut().unwrap().remove("codemods");
    let mut header: SaveHeader = serde_json::from_value(legacy).unwrap();
    assert!(header.codemods.is_empty());

    let body = SaveBody::new(7, EngineSnapshot::new());
    let mut legacy = serde_json::to_value(body).unwrap();
    legacy.as_object_mut().unwrap().remove("codemods");
    let mut body: SaveBody<u32> = serde_json::from_value(legacy).unwrap();
    assert!(body.codemods.is_empty());

    let state = CodeModSaveState {
        version: "1.2.0".into(),
        storage: BTreeMap::from([("counter".into(), vec![0, 19, 255])]),
        rng: CodeModRngState {
            seed: [7; 32],
            stream: 42,
            word_pos: (1_u128 << 66) + 5,
        },
    };
    header
        .codemods
        .push(("disabled-mod".into(), state.version.clone()));
    body.codemods.insert("disabled-mod".into(), state);
    let body_bytes = serde_json::to_vec(&body).unwrap();
    let bytes = encode(&header, &[], &body_bytes);
    let decoded = decode(Path::new("roundtrip.nvfsave"), &bytes, true).unwrap();
    assert_eq!(decoded.header.codemods, header.codemods);
    let restored: SaveBody<u32> = serde_json::from_slice(&decoded.body).unwrap();
    assert_eq!(restored.codemods, body.codemods);
}

#[test]
fn world_place_and_mod_data_round_trip_together() {
    let mut body = SaveBody::new((), EngineSnapshot::new());
    let place = CodeModSaveState {
        version: "1".into(),
        storage: BTreeMap::from([("place_v1".into(), vec![1, 0, 0])]),
        rng: CodeModRngState { seed: [0; 32], stream: 0, word_pos: 0 },
    };
    let mut mod_state = place.clone();
    mod_state.version = "0.4.0".into();
    mod_state.storage = BTreeMap::from([("key:example".into(), b"value".to_vec())]);
    body.codemods.insert("example-mod".into(), mod_state);
    body.codemods.insert("__nvf_world_v04__".into(), place.clone());
    let read = |b: &SaveBody<()>| serde_json::from_slice::<SaveBody<()>>(&serde_json::to_vec(b).unwrap());
    assert_eq!(read(&body).unwrap().codemods, body.codemods);
    body.codemods.insert("__nvf_fake__".into(), place);
    assert!(read(&body).is_err());
    body.codemods.remove("__nvf_fake__");
    body.codemods.get_mut("__nvf_world_v04__").unwrap().storage.clear();
    assert!(read(&body).is_err());
}

#[test]
fn save_body_bounds_code_mod_deserialization() {
    let state = CodeModSaveState {
        version: "1.0.0".into(),
        storage: BTreeMap::new(),
        rng: CodeModRngState {
            seed: [0; 32],
            stream: 0,
            word_pos: 0,
        },
    };
    let round_trip = |records| {
        let mut body = SaveBody::new((), EngineSnapshot::new());
        body.codemods = records;
        serde_json::from_slice::<SaveBody<()>>(&serde_json::to_vec(&body).unwrap())
    };
    let read = |storage| {
        let mut state = state.clone();
        state.storage = storage;
        round_trip(BTreeMap::from([("example".into(), state)]))
    };
    let first = ("x".into(), vec![1; 600_000]);
    let remaining = MAX_CODE_MOD_STORAGE_BYTES - first.1.len() - 2;
    assert!(read(BTreeMap::from([
        first.clone(),
        ("y".into(), vec![2; remaining])
    ]))
    .is_ok());
    let oversized = read(BTreeMap::from([
        first,
        ("y".into(), vec![2; remaining + 1]),
    ]))
    .unwrap_err();
    assert!(oversized
        .to_string()
        .contains("storage exceeds the byte limit"));
    assert!(read(BTreeMap::from([(
        "x".repeat(MAX_CODE_MOD_KEY_BYTES + 1),
        vec![]
    )]))
    .is_err());
    assert!(read(
        (0..=MAX_CODE_MOD_STORAGE_KEYS)
            .map(|i| (format!("{i}"), vec![]))
            .collect()
    )
    .is_err());
    assert!(round_trip(
        (0..=MAX_CODE_MODS)
            .map(|i| (format!("mod-{i}"), state.clone()))
            .collect()
    )
    .is_err());

    let mut invalid_rng = state.clone();
    invalid_rng.rng.word_pos = 1_u128 << 68;
    assert!(round_trip(BTreeMap::from([("unloaded".into(), invalid_rng)])).is_err());
    let mut invalid_version = state;
    invalid_version.version = "v".repeat(MAX_CODE_MOD_VERSION_BYTES + 1);
    assert!(round_trip(BTreeMap::from([("unloaded".into(), invalid_version)])).is_err());
}
