use super::*;

const TRACK_HANDLER: &str = r#"SetEventHandler "ITR:OnRadioTrackChange" (Begin Function {string_var file, int injected}
PrintC "%z|%g" file injected
End)"#;

#[test]
fn itr_radio_track_reports_decoded_pipboy_tracks_and_resets_after_load() {
    let mut sim = crate::sim::test_world::sim(vec![], vec![]);
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.game.run_source(TRACK_HANDLER, Default::default()).unwrap();

    let station = (FormId(0x801), 0x800);
    let mut playing = HashMap::from([(PIPBOY, playing_line(station.1, 0.5))]);
    let mut want = Want {
        key: PIPBOY, station: station.1, track: Track::Line { info: FormId(1), part: 0 },
        path: "radio/a.wav".into(), level: 0.5, into: 0.0, response: Some((FormId(1), 0, false)),
        at: None,
    };
    let step = |rt: &mut crate::script::Runtime, sim: &mut SimState, tuned, want: &Want, playing: &HashMap<_, _>| {
        let track = active_radio_track(&rt.game, tuned, &HashMap::new(), std::slice::from_ref(want), playing, 1.0, true);
        with_world(rt, sim, |rt| rt.game.report_itr_radio_track(track));
    };
    step(rt, &mut sim, None, &want, &playing);
    assert!(rt.game.console_out.is_empty());
    step(rt, &mut sim, Some(station), &want, &playing);
    step(rt, &mut sim, Some(station), &want, &playing);
    assert_eq!(rt.game.console_out, ["radio/a.wav|0"]);

    want.track = Track::Line { info: FormId(2), part: 0 };
    want.response = Some((FormId(2), 0, false));
    want.path = "radio/b.wav".into();
    let played = playing.get_mut(&PIPBOY).unwrap();
    played.track = want.track.clone();
    played.file.clone_from(&want.path);
    step(rt, &mut sim, Some(station), &want, &playing);
    step(rt, &mut sim, None, &want, &playing);
    step(rt, &mut sim, None, &want, &playing);
    step(rt, &mut sim, Some(station), &want, &playing);
    assert_eq!(&rt.game.console_out[1..], ["radio/b.wav|0", "|0", "radio/b.wav|0"]);

    let ordinary_track = want.track.clone();
    let ordinary_response = want.response.take();
    want.track = Track::Loop(want.path.clone());
    let played = playing.get_mut(&PIPBOY).unwrap();
    played.track = want.track.clone();
    played.injected = true;
    step(rt, &mut sim, Some(station), &want, &playing);
    step(rt, &mut sim, Some(station), &want, &playing);
    assert_eq!(&rt.game.console_out[4..], ["radio/b.wav|1"]);

    want.track = ordinary_track;
    want.response = ordinary_response;
    let played = playing.get_mut(&PIPBOY).unwrap();
    played.track = want.track.clone();
    played.injected = false;

    let mut ambient = Want {
        key: 0x900, station: 0x820, track: want.track.clone(), path: "radio/ambient.wav".into(),
        level: 0.5, into: 0.0, response: want.response, at: Some([0.0; 3]),
    };
    let mut receiver = playing_line(ambient.station, 0.5);
    receiver.track = ambient.track.clone();
    receiver.file.clone_from(&ambient.path);
    playing.insert(ambient.key, receiver);
    let stations = HashMap::from([(ambient.station, 0x821)]);
    assert_eq!(active_radio_track(&rt.game, None, &stations, std::slice::from_ref(&ambient), &playing, 1.0, true), Some((FormId(0x821), FormId(2), "radio/ambient.wav", false)));
    ambient.level = 0.0;
    assert_eq!(active_radio_track(&rt.game, None, &stations, &[ambient], &playing, 1.0, true), None);

    let save = with_world(rt, &mut sim, |rt| rt.game.snapshot());
    rt.restore_save(&mut sim, save).unwrap();
    // Lambda handlers belong to the old game, so register a fresh listener.
    rt.game.run_source(TRACK_HANDLER, Default::default()).unwrap();
    step(rt, &mut sim, Some(station), &want, &playing);
    assert_eq!(rt.game.console_out, ["radio/b.wav|0"]);
}

#[test]
fn itr_radio_track_skips_muted_world_and_table_receivers() {
    let mut sim = crate::sim::test_world::sim(vec![], vec![]);
    for (key, at) in [(0x900, Some([0.0; 3])), (TABLE, None)] {
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        rt.game.run_source(TRACK_HANDLER, Default::default()).unwrap();

        let station = 0x800;
        let receiver = playing_line(station, 0.5);
        let want = Want {
            key, station, track: receiver.track.clone(), path: receiver.file.clone(),
            level: 0.5, into: 0.0, response: Some((FormId(1), 0, false)), at,
        };
        let playing = HashMap::from([(key, receiver)]);
        let stations = HashMap::from([(station, 0x801)]);
        let step = |rt: &mut crate::script::Runtime, sim: &mut SimState, volume| {
            let track = active_radio_track(&rt.game, None, &stations, std::slice::from_ref(&want), &playing, volume, true);
            with_world(rt, sim, |rt| rt.game.report_itr_radio_track(track));
        };

        step(rt, &mut sim, 0.0);
        assert!(rt.game.console_out.is_empty(), "receiver {key:#x}");
        step(rt, &mut sim, 0.5);
        assert_eq!(rt.game.console_out, ["radio/a.wav|0"], "receiver {key:#x}");
        step(rt, &mut sim, 0.0);
        step(rt, &mut sim, 0.0);
        assert_eq!(rt.game.console_out, ["radio/a.wav|0", "|0"], "receiver {key:#x}");
    }
}

/// Play Music off: a song is not the audible programme, talk still is (#8455).
#[test]
fn itr_radio_track_skips_songs_with_play_music_off() {
    let script = ScriptState::over_no_plugins();
    let rt = script.rt.as_ref().unwrap();
    let station = 0x800;
    let stations = HashMap::from([(station, 0x801)]);
    for song in [true, false] {
        let mut receiver = playing_line(station, 0.5);
        receiver.song = song;
        let want = Want {
            key: 0x900, station, track: receiver.track.clone(), path: receiver.file.clone(),
            level: 0.5, into: 0.0, response: Some((FormId(1), 0, song)), at: Some([0.0; 3]),
        };
        let playing = HashMap::from([(0x900, receiver)]);
        let track = |music_on| active_radio_track(&rt.game, None, &stations, std::slice::from_ref(&want), &playing, 1.0, music_on).is_some();
        assert!(track(true), "Play Music on, song {song}");
        assert_eq!(track(false), !song, "Play Music off, song {song}");
    }
}
