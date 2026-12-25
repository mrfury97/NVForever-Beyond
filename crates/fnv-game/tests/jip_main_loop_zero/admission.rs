use super::*;

#[test]
fn rejects_invalid_callable_values_without_affecting_a_valid_registration() {
    let f = fixture();
    let mut g = game(&f);
    let ctx = RunCtx::default();
    g.run_source("SetGameMainLoopCallback OwnedLoopFn 1 1 1", ctx).unwrap();

    for func in [XVal::Ref(0), XVal::Ref(0x00FF_FFFF), XVal::Ref(COUNTER.0), XVal::Str("not a function".into())] {
        let before = g.events.len();
        let warnings = capture_warnings(|| {
            g.event_call(EventCall::MainLoop { func, add: true, delay: 1, flags: 1, on: None }, "").unwrap();
        });
        assert_eq!(script_errors_since(&g, before).len(), 1);
        assert_eq!(warnings.len(), 1);
    }

    let before = g.events.len();
    g.tick();
    assert_eq!(g.world.global(COUNTER).unwrap(), 1.0);
    assert!(script_errors_since(&g, before).is_empty());
}

#[test]
fn callback_is_session_only_and_a_reused_form_id_cannot_rebind_it() {
    let f = fixture();
    let mut g = game(&f);
    g.run_source("SetGameMainLoopCallback OwnedLoopFn 1 1 1", RunCtx::default()).unwrap();
    let snapshot = g.snapshot();
    let session = g.take_session();

    // A fresh game loaded from the save has no active registration.
    let mut from_save = fnv_extender::restore(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), Default::default(), &snapshot).unwrap();
    from_save.tick();
    assert_eq!(from_save.world.global(COUNTER).unwrap(), 0.0);

    // A different plugin has the same callable ID and executable body. It is not the
    // function that registered with the previous session.
    let replacement = fixture_with_plugin("Replacement.esm");
    let mut restored = game(&replacement);
    let warnings = capture_warnings(|| restored.put_session(session));
    assert_eq!(warnings.len(), 1);
    let errors = script_errors_since(&restored, 0);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("original function script is unavailable"));
    let before = restored.events.len();
    restored.tick();
    assert_eq!(restored.world.global(COUNTER).unwrap(), 0.0);
    assert!(script_errors_since(&restored, before).is_empty());
}
