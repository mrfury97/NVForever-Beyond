//! Where the last frame went, for a player report's `hitch` event (reports/mod.rs `detect`,
//! docs/design/player-reports.md §4.4; #3043).
//!
//! [design] Nothing here times a system of its own: the marks of the stall watch
//! (`nvf_waits`, `nvf_play::waits`) and the counters other parts keep already add up from the
//! start, and once a frame, in `First`, they are read and the last reading is taken from them.
//! So the main thread's stages add up to the frame's length, and so do the render thread's:
//! both are cut at the same two moments, and the render thread's part of it is what that
//! thread did meanwhile, whichever frame it was drawing. A call that ended in the frame counts
//! in it whole. Read only where reports are on.
//!
//! Everything in the event is a number or one of the fixed names below: nothing of the
//! player's, no file, place or person.

use bevy::prelude::*;
use bevy::render::nvf_waits::{self, Spot, MAIN, RENDER_PART, STAGES};
use nvf_play::waits;
use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

/// The main thread's stages as the event names them (`nvf_waits::main_stage`'s order).
const MAIN_KEYS: [&str; STAGES] = ["start", "first", "pre_update", "fixed", "update", "spawn_scene", "post_update", "last", "render_wait", "extract", "events"];
/// The render thread's (`nvf_waits::render_stage`).
const RENDER_KEYS: [&str; 4] = ["idle", "prepare", "record", "cleanup"];
/// Work of the main thread's `update` and what the render thread waited for.
const TIMED: [(&str, &Spot); 7] = [
    ("scripts", &waits::SCRIPTS),
    ("physics", &waits::PHYSICS),
    ("actors", &waits::ACTORS),
    ("pipeline_wait", &nvf_waits::PIPELINE_WAIT),
    ("acquire", &nvf_waits::ACQUIRE),
    ("present", &nvf_waits::PRESENT),
    ("submit", &nvf_waits::SUBMIT),
];
/// Named in the event when a thread was in them at any time of the frame.
const DURING: [&Spot; 7] = [
    &nvf_waits::SCREENSHOT,
    &waits::SAVE_FILE,
    &waits::SETTINGS_FILE,
    &waits::PIPELINE_CACHE_DATA,
    &waits::PIPELINE_CACHE_FILE,
    &waits::RT_WINDOW,
    &waits::REPORT_FORM,
];

/// The counters at one moment, all since the start.
#[derive(Clone)]
struct Reading {
    at: Instant,
    main: [Duration; STAGES],
    render: [Duration; STAGES],
    timed: [Duration; TIMED.len()],
    during: [u32; DURING.len()],
    pipelines: u32,
    paths: u64,
    path_time: Duration,
    files: fnv_vfs::ReadStats,
    cells: usize,
    actors: usize,
    cpu: Option<f64>,
}

impl Reading {
    fn now(cells: usize) -> Reading {
        Reading {
            at: Instant::now(),
            main: MAIN.spent(),
            render: RENDER_PART.spent(),
            timed: TIMED.map(|(_, spot)| spot.spent()),
            during: DURING.map(Spot::entered),
            pipelines: nvf_waits::PIPELINES_ASKED.entered(),
            paths: fnv_nav::path::probe::searches().0,
            path_time: fnv_nav::path::probe::time(),
            files: fnv_vfs::read_stats(),
            cells,
            actors: crate::readahead::clock().0,
            cpu: crate::profile::process_cpu_secs(),
        }
    }
}

/// One frame, from one `First` to the next.
#[derive(Clone, Default)]
pub struct Parts {
    length: Duration,
    main: [Duration; STAGES],
    render: [Duration; STAGES],
    timed: [Duration; TIMED.len()],
    during: [bool; DURING.len()],
    pipelines: u32,
    paths: u64,
    path_time: Duration,
    files: fnv_vfs::ReadStats,
    cells: usize,
    actors: usize,
    cpu: Option<f64>,
    /// Streaming work on the main thread (stream_pace.rs).
    streaming: Duration,
}

/// `now` less `before`, one by one.
fn since<const N: usize>(now: &[Duration; N], before: &[Duration; N]) -> [Duration; N] {
    std::array::from_fn(|i| now[i].saturating_sub(before[i]))
}

impl Parts {
    fn between(before: &Reading, now: &Reading, inside: [u32; DURING.len()], streaming: Duration) -> Parts {
        Parts {
            length: now.at - before.at,
            main: since(&now.main, &before.main),
            render: since(&now.render, &before.render),
            timed: since(&now.timed, &before.timed),
            during: std::array::from_fn(|i| inside[i] > 0 || now.during[i] != before.during[i]),
            pipelines: now.pipelines.wrapping_sub(before.pipelines),
            paths: now.paths - before.paths,
            path_time: now.path_time.saturating_sub(before.path_time),
            files: now.files.since(&before.files),
            // Another streamer starts its count again.
            cells: now.cells.saturating_sub(before.cells),
            actors: now.actors - before.actors,
            cpu: now.cpu.zip(before.cpu).map(|(now, before)| now - before),
            streaming,
        }
    }

    pub fn ms(&self) -> f32 {
        self.length.as_secs_f32() * 1000.0
    }

    /// The event's fields. A part under half a millisecond and a count of nothing are left
    /// out; `ms`, `main_ms` and `render_ms` are always there.
    pub fn detail(&self) -> Value {
        fn ms(d: Duration) -> u64 {
            (d.as_secs_f64() * 1000.0).round() as u64
        }
        fn named<'a>(parts: impl Iterator<Item = (&'a str, Duration)>) -> Value {
            Value::Object(parts.filter(|(_, d)| ms(*d) > 0).map(|(name, d)| (name.to_string(), json!(ms(d)))).collect::<Map<_, _>>())
        }
        let mut detail = Map::new();
        detail.insert("ms".into(), json!(ms(self.length)));
        detail.insert("main_ms".into(), named(MAIN_KEYS.into_iter().zip(self.main)));
        detail.insert("render_ms".into(), named(RENDER_KEYS.into_iter().zip(self.render)));
        let timed = TIMED.iter().map(|(name, _)| *name).zip(self.timed);
        let work = named(timed.chain([("streaming", self.streaming), ("paths", self.path_time), ("files", Duration::from_nanos(self.files.read_ns))]));
        let megabytes = (self.files.bytes as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0;
        let during: Vec<&str> = DURING.iter().zip(self.during).filter(|(_, was)| *was).map(|(spot, _)| spot.name()).collect();
        let counts = [("cells", self.cells as u64), ("actors_drawn", self.actors as u64), ("paths", self.paths), ("pipelines", u64::from(self.pipelines)), ("files", self.files.files)];
        if work.as_object().is_some_and(|w| !w.is_empty()) {
            detail.insert("work_ms".into(), work);
        }
        detail.extend(counts.into_iter().filter(|(_, n)| *n > 0).map(|(name, n)| (name.to_string(), json!(n))));
        if megabytes > 0.0 {
            detail.insert("files_mb".into(), json!(megabytes));
        }
        if !during.is_empty() {
            detail.insert("during".into(), json!(during));
        }
        if let Some(cpu) = self.cpu {
            detail.insert("cpu_ms".into(), json!((cpu * 1000.0).round() as u64));
        }
        Value::Object(detail)
    }
}

/// The frame that ended as this one began.
#[derive(Resource, Default)]
pub struct LastFrame(pub Parts);

pub fn plugin(app: &mut App) {
    app.init_resource::<LastFrame>().add_systems(First, read.after(crate::stream_pace::follow));
}

fn read(streamer: Option<Res<crate::world::Streamer>>, pace: Option<Res<crate::stream_pace::StreamPace>>, mut before: Local<Option<Reading>>, mut last: ResMut<LastFrame>) {
    let now = Reading::now(streamer.map_or(0, |s| s.stats.cells_loaded));
    if let Some(before) = before.as_ref() {
        last.0 = Parts::between(before, &now, DURING.map(Spot::inside), pace.map_or(Duration::ZERO, |p| p.last_spent()));
    }
    *before = Some(now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_waits::Stage;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn frame() -> Parts {
        let mut p = Parts { length: ms(412), pipelines: 3, paths: 2, path_time: ms(180), cells: 1, actors: 4, cpu: Some(0.5), streaming: ms(20), ..default() };
        p.main[4] = ms(390);
        p.main[8] = ms(22);
        p.render[0] = ms(400);
        p.render[2] = Duration::from_micros(12_400);
        p.timed[2] = ms(300);
        p.during[1] = true;
        p.files = fnv_vfs::ReadStats { files: 7, bytes: 3 * 1024 * 1024 / 2, read_ns: 9_000_000, queued_ns: 0 };
        p
    }

    #[test]
    fn a_long_frame_says_its_parts_and_leaves_out_what_was_nothing() {
        assert_eq!(
            frame().detail(),
            json!({
                "ms": 412,
                "main_ms": { "update": 390, "render_wait": 22 },
                "render_ms": { "idle": 400, "record": 12 },
                "work_ms": { "actors": 300, "streaming": 20, "paths": 180, "files": 9 },
                "cells": 1, "actors_drawn": 4, "paths": 2, "pipelines": 3, "files": 7, "files_mb": 1.5,
                "during": ["writing a save"],
                "cpu_ms": 500,
            })
        );
        assert_eq!(Parts { length: ms(300), ..default() }.detail(), json!({ "ms": 300, "main_ms": {}, "render_ms": {} }));
    }

    /// The store keeps an event's detail whole up to 4,000 characters (NVForever-Data
    /// `shared/anomalies.ts` `DETAIL_MAX`), and an event's own fields must not be written over.
    #[test]
    fn the_largest_event_is_kept_whole_and_hides_no_field_of_the_event() {
        let long = Duration::from_secs(29);
        let all = Parts {
            length: long,
            main: [long; STAGES],
            render: [long; STAGES],
            timed: [long; TIMED.len()],
            during: [true; DURING.len()],
            pipelines: u32::MAX,
            paths: u64::MAX,
            path_time: long,
            files: fnv_vfs::ReadStats { files: u64::MAX, bytes: u64::MAX, read_ns: u64::MAX, queued_ns: 0 },
            cells: usize::MAX,
            actors: usize::MAX,
            cpu: Some(1e6),
            streaming: long,
        }
        .detail();
        assert!(all.to_string().len() < 2_000, "{}", all.to_string().len());
        for own in ["kind", "t_s", "place", "cell", "pos", "hour", "state"] {
            assert!(all.get(own).is_none(), "{own}");
        }
    }

    #[test]
    fn the_keys_are_the_marks_in_their_order() {
        assert_eq!(MAIN.names().len(), MAIN_KEYS.len());
        assert_eq!(MAIN.names()[usize::from(nvf_waits::main_stage::RENDER_WAIT)], "waiting for the render thread");
        assert_eq!(MAIN_KEYS[usize::from(nvf_waits::main_stage::RENDER_WAIT)], "render_wait");
        assert_eq!(MAIN_KEYS[usize::from(nvf_waits::main_stage::EVENTS)], "events");
        assert_eq!(RENDER_PART.names().len(), RENDER_KEYS.len());
        assert_eq!(RENDER_KEYS[usize::from(nvf_waits::render_stage::RECORD)], "record");
    }

    #[test]
    fn a_threads_stages_add_up_to_the_time_between_two_readings() {
        static STAGE: Stage = Stage::new(&["a", "b", "c"]);
        assert_eq!(STAGE.spent(), [Duration::ZERO; STAGES], "not entered yet");
        STAGE.set(1);
        let (t0, before) = (Instant::now(), STAGE.spent());
        std::thread::sleep(ms(30));
        STAGE.set(2);
        std::thread::sleep(ms(10));
        let (after, length) = (STAGE.spent(), t0.elapsed());
        let parts = since(&after, &before);
        assert!(parts[1] >= ms(30) && parts[2] >= ms(10), "the stage it is in counts too: {parts:?}");
        let sum: Duration = parts.iter().sum();
        assert!(sum.abs_diff(length) < ms(5), "{sum:?} of {length:?}");
    }

    #[test]
    fn a_call_counts_in_the_frame_it_ends_in_and_its_entry_is_seen() {
        static SPOT: Spot = Spot::new("a call");
        let inside = SPOT.enter();
        std::thread::sleep(ms(5));
        assert_eq!((SPOT.entered(), SPOT.inside(), SPOT.spent()), (1, 1, Duration::ZERO));
        drop(inside);
        assert_eq!((SPOT.entered(), SPOT.inside()), (1, 0));
        assert!(SPOT.spent() >= ms(5));
    }

    /// The frame before this one, read in `First`, whatever the frame's work was.
    #[test]
    fn a_long_update_is_the_next_frames_last_frame() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).init_resource::<crate::stream_pace::StreamPace>().add_systems(First, crate::stream_pace::follow).add_plugins(plugin);
        app.add_systems(Update, |mut slept: Local<bool>, pace: Res<crate::stream_pace::StreamPace>| {
            if !std::mem::replace(&mut *slept, true) {
                std::thread::sleep(ms(40));
                pace.spent(ms(30));
            }
        });
        app.update();
        app.update();
        let last = &app.world().resource::<LastFrame>().0;
        assert!(last.ms() >= 40.0, "{}", last.ms());
        assert_eq!(last.streaming, ms(30));
        app.update();
        assert_eq!(app.world().resource::<LastFrame>().0.streaming, Duration::ZERO);
    }

    /// What the marks and the reading cost a frame: run by hand,
    /// `cargo test --release -p nvforever --lib frame_parts -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_a_frames_marks() {
        static STAGE: Stage = Stage::new(&["a", "b"]);
        static SPOT: Spot = Spot::new("a call");
        let each = |name: &str, mut f: Box<dyn FnMut()>| {
            let t0 = Instant::now();
            (0..100_000).for_each(|_| f());
            println!("{name}: {:.0} ns", t0.elapsed().as_nanos() as f64 / 1e5);
        };
        each("a stage", Box::new(|| STAGE.set(1)));
        each("a call", Box::new(|| drop(SPOT.enter())));
        let mut before = Reading::now(0);
        each(
            "a reading and its parts",
            Box::new(move || {
                let now = Reading::now(0);
                std::hint::black_box(Parts::between(&before, &now, DURING.map(Spot::inside), Duration::ZERO));
                before = now;
            }),
        );
    }
}
