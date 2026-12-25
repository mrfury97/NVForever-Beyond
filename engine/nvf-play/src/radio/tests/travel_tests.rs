//! The Pip-Boy radio through a travel's loading screen (#8039): [`play`] run over the real
//! [`LoadingPlugin`] and the sound output without a device.

use super::*;
use crate::loading::{CoverRequest, Loading, LoadingPlugin, TravelRequest, Uncover};
use crate::sfx::PcmSound;
use crate::{PlayData, PlaySet, Travel};
use bevy::time::TimeUpdateStrategy;

const WORLD: u32 = 0x3C;
const ROOM: u32 = 0x500;
/// The Pip-Boy's station (base, placed reference), and another.
const OURS: (u32, u32) = (0x800, 0x801);
const OTHER: (u32, u32) = (0x810, 0x811);
/// Receivers in the room of the two stations.
const OURS_PLACED: u32 = 0x900;
const OTHER_PLACED: u32 = 0x901;
/// Where our station broadcasts from, far outside where the room's coordinates are.
const MAST: [f32; 3] = [100_000.0, 0.0, 0.0];

/// A data folder of loose files, removed when dropped.
struct Files(std::path::PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Sixty seconds of silence: 8 kHz, mono, 8 bits.
fn minute() -> Vec<u8> {
    let n = 60 * 8000u32;
    let mut v = b"RIFF".to_vec();
    v.extend((36 + n).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data");
    v.extend(n.to_le_bytes());
    v.resize(v.len() + n as usize, 128);
    v
}

fn line(info: u32, parts: &[(&str, f64)]) -> Programme {
    let part = |(response, &(file, seconds)): (usize, &(&str, f64))| {
        let path = Some(format!("sound\\{file}.wav"));
        Part { response, path: path.clone(), stereo: path, seconds, song: true, gain: 1.0 }
    };
    Programme { on_air: Some(OnAir { info: FormId(info), parts: parts.iter().enumerate().map(part).collect(), part: 0, started: 0.0 }), ..Default::default() }
}

/// The player arrives as physics puts them there: the body's eye is still the place left's
/// in that frame.
fn arrive(mut travels: MessageReader<Travel>, mut player: ResMut<Player>, mut loc: ResMut<Location>) {
    let Some(t) = travels.read().last() else {
        player.body_eye = None;
        return;
    };
    player.body_eye = Some(player.eye());
    (player.feet, *loc) = (t.feet, t.destination(*loc));
}

/// The player in the room, the Pip-Boy on our station (a line of two parts of 20 s), both
/// receivers playing.
fn app() -> (App, Files) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = Files(std::env::temp_dir().join(format!("nvf-radio-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))));
    std::fs::create_dir_all(dir.0.join("sound")).unwrap();
    for f in ["one", "two", "other"] {
        std::fs::write(dir.0.join("sound").join(format!("{f}.wav")), minute()).unwrap();
    }
    let vfs = Arc::new(fnv_vfs::Vfs::open(&dir.0, &[]).unwrap());
    let schema = fnv_nif::Schema::load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap();

    let mut places = RadioPlaces::default();
    for ((base, placed), receiver, exterior) in [(OURS, OURS_PLACED, MAST), (OTHER, OTHER_PLACED, [0.0; 3])] {
        places.forms.stations.insert(base, radio::Station { form_id: base, flags: 0x4002_0000, ..Default::default() });
        places.forms.receivers.insert(
            receiver + 0x100,
            radio::ReceiverBase { form_id: receiver + 0x100, edid: None, name: None, station: base, template: None, script: None, destructible: false },
        );
        places.receivers.entry(Space::Interior(ROOM)).or_default().push(Receiver {
            ref_id: receiver,
            base: receiver + 0x100,
            station: base,
            cell: ROOM,
            position: [0.0; 3],
            initially_disabled: false,
            enable_parent: None,
        });
        places.station_ref.insert(base, placed);
        let broadcast = Broadcast { range: radio::BroadcastRange::Radius, radius: 5000.0, static_percent: 0.0, cell: 1, world: Some(WORLD), exterior: Some((WORLD, exterior)) };
        places.sites.insert(placed, Site { base, initially_disabled: false, broadcast: Some(broadcast) });
    }
    let mut script = ScriptState::over_no_plugins();
    let pip = &mut script.rt.as_mut().unwrap().game.radio.pipboy;
    (pip.on, pip.station) = (true, Some(FormId(OURS.1)));
    let programmes = HashMap::from([(OURS.0, line(1, &[("one", 20.0), ("two", 20.0)])), (OTHER.0, line(2, &[("other", 60.0)]))]);

    let mut voice = VoiceState::default();
    voice.bank = Some(Arc::new(fnv_voice::VoiceBank::new(Default::default(), vfs.clone())));

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default(), bevy::state::app::StatesPlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .insert_resource(Location { world: WORLD, interior: Some(ROOM) })
        .init_state::<PlayState>()
        .add_message::<Travel>()
        .configure_sets(Update, (PlaySet::Input, PlaySet::Physics, PlaySet::Scripts, PlaySet::Sync).chain())
        .add_plugins(LoadingPlugin)
        .insert_resource(PlayWorld(PlayData {
            lo: Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).unwrap())),
            schema: Box::leak(Box::default()),
            index: Box::leak(Box::default()),
            world: WORLD,
            interior: Some(ROOM),
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
        .insert_resource(nvf_assets::GameData::new(vfs, Arc::new(schema)))
        .insert_resource(voice)
        .insert_resource(Sfx::new(Default::default()))
        .insert_resource(places)
        .insert_resource(script)
        .insert_resource(SimState::over_placed([]))
        .insert_resource(Radio { programmes, outdoors: Some((WORLD, MAST)), ..Default::default() })
        .init_resource::<SfxSettings>()
        .init_resource::<TableStation>()
        .init_resource::<Paused>()
        .init_asset::<PcmSound>()
        .add_audio_source::<RadioSound>()
        .add_audio_source::<Panned<RadioSound>>()
        .add_systems(Update, arrive.in_set(PlaySet::Physics))
        .add_systems(Update, play.after(PlaySet::Scripts));
    crate::audio_out::test_output::<PcmSound>(&mut app);
    until(&mut app, "all three play", |w| [PIPBOY, OURS_PLACED, OTHER_PLACED].iter().all(|k| paused(w, *k) == Some(false)));
    step(&mut app, 0.1, 10);
    (app, dir)
}

/// Frames of no length until `done` (files are read on their own thread).
fn until(app: &mut App, what: &str, done: impl Fn(&World) -> bool) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    let t = std::time::Instant::now();
    loop {
        app.update();
        if done(app.world()) {
            return;
        }
        assert!(t.elapsed().as_secs() < 20, "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn step(app: &mut App, seconds: f64, frames: usize) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(seconds)));
    for _ in 0..frames {
        app.update();
    }
}

/// Whether what `key` plays is paused; `None`: it plays nothing (or has no sink yet).
fn paused(w: &World, key: u32) -> Option<bool> {
    let e = w.resource::<Radio>().playing.get(&key)?.entity;
    w.get::<AudioSink>(e).map(|s| s.is_paused())
}

fn entity(app: &App, key: u32) -> Option<Entity> {
    app.world().resource::<Radio>().playing.get(&key).map(|p| p.entity)
}

fn clock(app: &App) -> f64 {
    app.world().resource::<Radio>().clock
}

/// Seconds into the line `station` is saying, its earlier parts counted out.
fn into(app: &App, station: u32) -> f64 {
    let r = app.world().resource::<Radio>();
    r.clock - r.programmes[&station].on_air.as_ref().expect("on the air").started
}

fn state(app: &App) -> PlayState {
    *app.world().resource::<State<PlayState>>().get()
}

/// A travel's screen up and staying up: `interior`, else outdoors at the mast.
fn travel(app: &mut App, interior: Option<u32>) {
    app.world_mut().resource_mut::<Loading>().render_busy = true;
    let feet = if interior.is_some() { [0.0; 3] } else { MAST };
    app.world_mut().write_message(TravelRequest(Travel { world: Some(WORLD), interior, feet, heading_deg: 0.0, pitch_deg: None }));
    step(app, 0.1, 2);
    assert_eq!(state(app), PlayState::Loading);
}

fn screen_down(app: &mut App) {
    app.world_mut().resource_mut::<Loading>().render_busy = false;
    for _ in 0..30 {
        step(app, 0.1, 1);
        if state(app) == PlayState::Playing {
            return;
        }
    }
    panic!("the screen never came down");
}

/// Out of the room: the very sound that played goes on, in every frame, and the clock with
/// it; the frame the player arrives in too, when the body's eye is still inside.
#[test]
fn the_pipboys_song_goes_on_through_a_door() {
    let (mut app, _files) = app();
    let (song, from) = (entity(&app, PIPBOY), clock(&app));
    travel(&mut app, None);
    for _ in 0..20 {
        step(&mut app, 0.1, 1);
        assert_eq!((entity(&app, PIPBOY), paused(app.world(), PIPBOY)), (song, Some(false)));
        assert!(app.world().resource::<Radio>().pipboy_playing, "the place's music stays down under it");
    }
    assert_eq!(app.world().resource::<Location>().interior, None, "arrived");
    screen_down(&mut app);
    step(&mut app, 0.1, 1);
    assert_eq!((entity(&app, PIPBOY), paused(app.world(), PIPBOY)), (song, Some(false)));
    // Every frame since counted once: the radio is where its sound is.
    let real = app.world().resource::<Time<Real>>().elapsed_secs_f64();
    assert!((clock(&app) - real).abs() < 1e-6, "{} of {real}", clock(&app));
    assert!(clock(&app) > from + 2.0);
    // The aids' times leave the loading screen out.
    assert!(app.world().resource::<Radio>().aid_clock < clock(&app) - 2.0);
}

/// A travel within one place: another station's radio is held where it is and goes on from
/// there; one on the Pip-Boy's station stops and joins it where it has got to.
#[test]
fn placed_radios_are_held_through_a_travel() {
    let (mut app, _files) = app();
    let other = entity(&app, OTHER_PLACED);
    travel(&mut app, Some(ROOM));
    let held_at = into(&app, OTHER.0);
    step(&mut app, 0.1, 20);
    assert_eq!((entity(&app, OTHER_PLACED), paused(app.world(), OTHER_PLACED)), (other, Some(true)));
    assert_eq!(entity(&app, OURS_PLACED), None);
    assert!((into(&app, OTHER.0) - held_at).abs() < 1e-6, "its programme stands still");
    screen_down(&mut app);
    assert!((into(&app, OTHER.0) - held_at).abs() < 0.11, "it goes on from there");
    until(&mut app, "our station's radio plays again", |w| paused(w, OURS_PLACED) == Some(false));
    assert_eq!((entity(&app, OTHER_PLACED), paused(app.world(), OTHER_PLACED)), (other, Some(false)));
}

/// A line's next response follows behind the screen; the line's end (its script, the next
/// line) waits for the screen to come down, and the clock with it.
#[test]
fn a_line_ending_behind_the_screen_waits_for_the_world() {
    let (mut app, _files) = app();
    travel(&mut app, None);
    step(&mut app, 1.0, 25);
    let part = |app: &App| app.world().resource::<Radio>().programmes[&OURS.0].on_air.as_ref().map(|on| on.part);
    assert_eq!(part(&app), Some(1));
    until(&mut app, "the second response plays", |w| {
        w.resource::<Radio>().playing.get(&PIPBOY).is_some_and(|p| p.file.ends_with("two.wav")) && paused(w, PIPBOY) == Some(false)
    });
    step(&mut app, 1.0, 60);
    assert_eq!(part(&app), Some(1), "not ended behind the screen");
    assert!((clock(&app) - 40.0).abs() < 1e-6, "the clock stops at the line's end: {}", clock(&app));
    screen_down(&mut app);
    let p = &app.world().resource::<Radio>().programmes[&OURS.0];
    assert!(p.on_air.is_none(), "ended once the world goes on");
    assert!((p.wait_until - (40.0 + GAP)).abs() < 1e-6, "the next line comes after the usual gap, none of it skipped");
}

/// A save loading or the return to the main menu (a cover, a travel's screen turned into
/// one), and the Esc menu, hold the Pip-Boy as they hold every radio.
#[test]
fn a_cover_and_the_pause_menu_hold_the_pipboy() {
    let (mut app, _files) = app();
    travel(&mut app, Some(ROOM));
    app.world_mut().write_message(CoverRequest { to: None });
    step(&mut app, 0.1, 2);
    let held_at = clock(&app);
    step(&mut app, 0.1, 10);
    assert_eq!(paused(app.world(), PIPBOY), Some(true));
    assert_eq!(clock(&app), held_at);
    assert!(!app.world().resource::<Radio>().pipboy_playing);
    app.world_mut().write_message(Uncover);
    step(&mut app, 0.1, 3);
    assert_eq!(paused(app.world(), PIPBOY), Some(false));
    app.insert_resource(Paused(true));
    step(&mut app, 0.1, 1);
    let held_at = clock(&app);
    step(&mut app, 0.1, 10);
    assert_eq!((paused(app.world(), PIPBOY), clock(&app)), (Some(true), held_at));
}

/// Where the station is not received any more it falls silent, behind the screen too.
#[test]
fn a_station_lost_on_the_way_falls_silent() {
    let (mut app, _files) = app();
    travel(&mut app, None);
    step(&mut app, 0.1, 5);
    assert_eq!(app.world().resource::<Location>().interior, None, "arrived");
    assert!(entity(&app, PIPBOY).is_some());
    app.world_mut().resource_mut::<Player>().feet = [0.0; 3];
    step(&mut app, 0.1, 1);
    let held_at = clock(&app);
    step(&mut app, 0.1, 5);
    assert_eq!((entity(&app, PIPBOY), clock(&app)), (None, held_at));
}
