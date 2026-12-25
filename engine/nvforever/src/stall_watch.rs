//! When the main loop stops drawing frames (#5370). A player's game froze for 30 s near
//! Goodsprings and was then closed from Windows' "not responding" prompt (exit code
//! 0xCFFFFFFF); its run log only showed a 30 s gap, with nothing to say what the main thread
//! was doing.
//!
//! A thread of its own watches the frame count the main loop raises each frame ([`frame`],
//! in `Last`). When it has not moved for the applicable timeout, the thread logs once that the main
//! loop has drawn no frame since, and, once a run, asks the exit watcher (exit_watch.rs, a
//! process of its own) for a minidump of the game: it writes `<run log>.hang`, holding the
//! dump's path. The watcher writes the dump from outside, as native_crash.rs names a native
//! crash's (`crash-<stamp>-<pid>.dmp`), so a run the player then ends sends it as a native
//! end sends its dump (reports/mod.rs `finish_earlier`; only with reports on). When frames
//! come again, the thread logs how long they stopped.
//!
//! Out of process because a dump written by a thread of the game suspends every other
//! thread first, and the stalled one may hold a lock the dump writer then waits on (the
//! heap's, the loader's): a stall the game would have come out of would become a hang of
//! its own making [documented: Microsoft, "MiniDumpWriteDump": "MiniDumpWriteDump should be
//! called from a separate process if at all possible"]. Writing the request file and the
//! log line can wait on such a lock too; then only this thread waits.
//!
//! [design] Save restoration and scripts can take more than ten seconds at startup.
//! Start watching only once the first frame arrives. Allow a minute after frames
//! one and two and while loading is active.
//!
//! A run that dumped on a stall and later crashes natively has one dump file for both (the
//! same `crash-<stamp>-<pid>.dmp` path): the crash's wins. native_crash.rs opens the path
//! with `File::create`, which empties the stall's dump and writes the crash's over it; the
//! exit watcher writes only to a path that is not there yet (exit_watch.rs `may_dump`,
//! `File::create_new`) and once a run, so it never writes over a crash's dump. When the
//! crash's dump cannot be written after the file was opened, the stall's is lost with it.
//!
//! **What it was in** (#9254) [design]. A player's game drew no frame for 13 to 18 s, eight
//! times in 28 minutes, and the log said nothing of why; the dump of a run that came out of
//! its stall and ended as usual is not sent. So while no frame has come for [`QUIET_SECS`],
//! the watch looks each half second at where the main and the render thread are and which of
//! the calls that can hold a frame up are under way (bevy_render `nvf_waits.rs`,
//! nvf_play::waits), and a second line, beside the one that says the stall and again beside
//! the one that says its end, tells how many of the looks found each:
//!
//! `stall: in 18 looks over 9.0 s: main thread: waiting for the render thread 18; render
//! thread, sets open: PrepareViews 18; under way: pipelines not ready 18 (up to 5), …; processor s: main
//! 0.0, render 0.0, pipelines 16.2; files read 0 (0 MB), 0 under way; process private …`
//!
//! How to read it: a thread that used no processor time was waiting, one that used about the
//! whole time was working. A set of the render schedule is open from its
//! first system's start until a system after it has seen its end. Several can be open at once,
//! as the sets are ordered only where they share data, and one may be open because it waits
//! for a system of another: the frame is held by one of those named, not surely by the first.
//! The names are fixed texts: no path, no name and nothing typed is in it.
//! While frames come it costs a dozen atomic stores a frame; the processor times and the
//! memory are read only in a stall, by this thread.
//!
//! Test aid `NVF_PLAY_TEST_STALL=<seconds>:<length>`: the main thread sleeps `length`
//! seconds once, `seconds` after the first frame, as a frozen main loop would. With
//! `:render` after the length the render thread sleeps, in its `Prepare` set, and the main
//! thread waits for it.

use crate::profile::{threads_cpu, threads_secs, ThreadCpu};
use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
use bevy::prelude::*;
use bevy::render::nvf_waits::{self, main_stage, Spot, MAIN, RENDER};
use bevy::render::{Render, RenderApp, RenderSystems};
use nvf_play::mem_status::MemNow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Seconds without a frame before reporting a stall during normal gameplay.
pub const STALL_SECS: f32 = 10.0;

/// [design] Allow a minute after frames one and two or during an active load.
const LOAD_STALL_SECS: f32 = 60.0;

/// [design] Seconds without a frame from which the watch looks at what the threads are in.
const QUIET_SECS: f32 = 1.0;

/// Publish the count and loading flag together so the watch sees one complete frame.
/// Only the main loop writes this. The low bit records the loading screen.
static HEARTBEAT: AtomicU64 = AtomicU64::new(0);

/// The request file's name for a run log: `<run log>.hang`.
pub fn request_path(log: &Path) -> PathBuf {
    let mut s = log.as_os_str().to_owned();
    s.push(".hang");
    PathBuf::from(s)
}

/// Start the watch for this run: `log` is its run log, `dump` where a dump of it goes.
pub fn install(log: &Path, dump: PathBuf) {
    if std::env::var("NVF_EXIT_WATCH").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let request = request_path(log);
    let _ = std::thread::Builder::new().name("nvf-stall-watch".into()).spawn(move || watch(&request, &dump));
}

/// What the watch says when frames stop and when they come again, by the frame count.
#[derive(Debug, Default)]
struct Watch {
    seen: u64,
    since: Option<Instant>,
    stalled: bool,
    asked: bool,
}

/// What happened this look: a stall began (seconds since the last frame), or ended
/// (seconds it lasted).
#[derive(Debug, PartialEq)]
enum Turn {
    Stalled(f32),
    Over(f32),
}

impl Watch {
    fn look(&mut self, frames: u64, loading: bool, now: Instant) -> Option<Turn> {
        if frames != self.seen {
            self.seen = frames;
            let lasted = self.since.replace(now).map(|t| now.duration_since(t).as_secs_f32());
            return std::mem::take(&mut self.stalled).then(|| Turn::Over(lasted.unwrap_or(0.0)));
        }
        // The first observed frame starts the clock.
        let since = self.since?;
        let limit = if frames <= 2 || loading { LOAD_STALL_SECS } else { STALL_SECS };
        let gap = now.duration_since(since).as_secs_f32();
        (!self.stalled && gap >= limit).then(|| {
            self.stalled = true;
            Turn::Stalled(gap)
        })
    }

    /// Whether no frame has come for [`QUIET_SECS`].
    fn quiet(&self, now: Instant) -> bool {
        self.since.is_some_and(|t| now.duration_since(t).as_secs_f32() >= QUIET_SECS)
    }
}

/// One look at the threads.
struct Look {
    main: &'static str,
    render: Vec<&'static str>,
    /// The spots somebody is in, with how many are.
    under_way: Vec<(&'static str, u32)>,
}

impl Look {
    fn now() -> Look {
        let spots = nvf_waits::SPOTS.iter().chain(&nvf_play::waits::SPOTS);
        Look { main: MAIN.name(), render: RENDER.open(), under_way: under_way(spots) }
    }
}

fn under_way<'a>(spots: impl Iterator<Item = &'a &'static Spot>) -> Vec<(&'static str, u32)> {
    spots.map(|s| (s.name(), s.inside())).filter(|&(_, inside)| inside > 0).collect()
}

/// How many looks found a name, and the most found inside at once.
#[derive(Default)]
struct Tally(Vec<(&'static str, u32, u32)>);

impl Tally {
    fn add(&mut self, name: &'static str, inside: u32) {
        match self.0.iter_mut().find(|(n, ..)| *n == name) {
            Some((_, looks, most)) => {
                *looks += 1;
                *most = (*most).max(inside);
            }
            None => self.0.push((name, 1, inside)),
        }
    }
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            return f.write_str("nothing");
        }
        for (i, (name, looks, most)) in self.0.iter().enumerate() {
            let comma = if i > 0 { ", " } else { "" };
            write!(f, "{comma}{name} {looks}")?;
            if *most > 1 {
                write!(f, " (up to {most})")?;
            }
        }
        Ok(())
    }
}

/// What the looks since the last frame found (module notes).
struct Looks {
    since: Instant,
    looks: u32,
    main: Tally,
    render: Tally,
    under_way: Tally,
    threads: Option<Vec<ThreadCpu>>,
    files: fnv_vfs::ReadStats,
}

impl Looks {
    fn start(now: Instant) -> Looks {
        Looks { since: now, looks: 0, main: Tally::default(), render: Tally::default(), under_way: Tally::default(), threads: threads_cpu(), files: fnv_vfs::read_stats() }
    }

    fn add(&mut self, look: Look) {
        self.looks += 1;
        self.main.add(look.main, 1);
        for set in look.render {
            self.render.add(set, 1);
        }
        for (name, inside) in look.under_way {
            self.under_way.add(name, inside);
        }
    }

    fn line(&self, now: Instant) -> String {
        let cpu = self.threads.as_ref().zip(threads_cpu()).map_or_else(|| "unknown".to_string(), |(before, after)| threads_secs(before, &after));
        let files = fnv_vfs::read_stats().since(&self.files);
        format!(
            "stall: in {} looks over {:.1} s: main thread: {}; render thread, sets open: {}; under way: {}; processor s: {cpu}; files read {} ({} MB), {} under way; {}",
            self.looks,
            now.duration_since(self.since).as_secs_f32(),
            self.main,
            self.render,
            self.under_way,
            files.files,
            files.bytes / (1024 * 1024),
            fnv_vfs::reads_under_way(),
            MemNow::read()
        )
    }
}

fn watch(request: &Path, dump: &Path) {
    let mut w = Watch::default();
    let mut looks: Option<Looks> = None;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let heartbeat = HEARTBEAT.load(Ordering::Relaxed);
        let frames = heartbeat >> 1;
        let now = Instant::now();
        let turn = w.look(frames, heartbeat & 1 != 0, now);
        if w.quiet(now) {
            looks.get_or_insert_with(|| Looks::start(now)).add(Look::now());
        }
        match turn {
            Some(Turn::Stalled(gap)) => {
                let ask = cfg!(windows) && !std::mem::replace(&mut w.asked, true);
                let asked = ask && std::fs::write(request, dump.as_os_str().to_string_lossy().as_bytes()).is_ok();
                warn!(
                    "stall: the main loop has drawn no frame for {gap:.0} s (after frame {frames}){}",
                    if asked { format!("; the exit watcher is asked for a dump of the game ({})", dump.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()) } else { String::new() }
                );
                if let Some(l) = &looks {
                    warn!("{}", l.line(now));
                }
            }
            Some(Turn::Over(lasted)) => {
                // Not taken yet: no dump wanted of a game that runs again.
                let _ = std::fs::remove_file(request);
                warn!("stall: frames again after {lasted:.1} s without one");
                if let Some(l) = &looks {
                    warn!("{}", l.line(now));
                }
            }
            None => {}
        }
        if !w.quiet(now) {
            looks = None;
        }
    }
}

/// The sets marked, as `nvf_waits::RENDER` names them.
const RENDER_SETS: [RenderSystems; 10] = {
    use RenderSystems as R;
    [R::ExtractCommands, R::PrepareAssets, R::CreateViews, R::Specialize, R::PrepareViews, R::Queue, R::PhaseSort, R::Prepare, R::Render, R::Cleanup]
};

/// Marks the main thread's stage as each of its schedules begins.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Entered(u8);

/// The marks the watch reads: a schedule of one store before each main schedule, and for each
/// set of the render schedule a condition as it begins and after it a system nothing waits
/// for (`nvf_waits::Sets`).
pub fn plugin(app: &mut App) {
    fn before(app: &mut App, schedule: impl ScheduleLabel, stage: u8) {
        let mut mark = Schedule::new(Entered(stage));
        mark.set_executor(SingleThreadedExecutor::new());
        mark.add_systems(move || MAIN.set(stage));
        app.add_schedule(mark);
        app.world_mut().resource_mut::<MainScheduleOrder>().insert_before(schedule, Entered(stage));
    }
    before(app, First, main_stage::FIRST);
    before(app, PreUpdate, main_stage::PRE_UPDATE);
    before(app, RunFixedMainLoop, main_stage::FIXED);
    before(app, Update, main_stage::UPDATE);
    before(app, SpawnScene, main_stage::SPAWN_SCENE);
    before(app, PostUpdate, main_stage::POST_UPDATE);
    before(app, Last, main_stage::LAST);
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    for (i, set) in RENDER_SETS.into_iter().enumerate() {
        let i = i as u8;
        // A set's conditions are asked once a frame, as its first system is about to run, and
        // one that reads nothing orders nothing.
        render.configure_sets(
            Render,
            set.clone().run_if(move || {
                RENDER.begin(i);
                true
            }),
        );
        render.add_systems(Render, (move || RENDER.end(i)).after_ignore_deferred(set));
    }
    if let Some((after, length, true)) = test_stall() {
        let mut first: Option<Instant> = None;
        let mut slept = false;
        render.add_systems(
            Render,
            (move || {
                if !slept && first.get_or_insert_with(Instant::now).elapsed().as_secs_f32() >= after {
                    slept = true;
                    warn!("test aid NVF_PLAY_TEST_STALL: the render thread sleeps {length} s");
                    std::thread::sleep(Duration::from_secs_f32(length.max(0.0)));
                }
            })
            .in_set(RenderSystems::Prepare),
        );
    }
}

/// The test aid's (seconds, length, whether the render thread sleeps).
pub(crate) fn test_stall() -> Option<(f32, f32, bool)> {
    parse_stall(&std::env::var("NVF_PLAY_TEST_STALL").ok()?)
}

fn parse_stall(text: &str) -> Option<(f32, f32, bool)> {
    let mut parts = text.split(':').map(str::trim);
    let (after, length) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let render = match parts.next() {
        None => false,
        Some("render") => true,
        Some(_) => return None,
    };
    parts.next().is_none().then_some((after, length, render))
}

/// One frame drawn in Last, and the test aid's sleep.
pub fn frame(
    screen: Option<Res<nvf_play::loading::Loading>>,
    state: Option<Res<State<nvf_play::PlayState>>>,
    mut aid: Local<Option<Option<(f32, f32)>>>,
    mut first: Local<Option<Instant>>,
) {
    let loading = screen.is_some_and(|s| s.active()) || state.is_some_and(|s| *s.get() == nvf_play::PlayState::Loading);
    let frames = (HEARTBEAT.load(Ordering::Relaxed) >> 1) + 1;
    HEARTBEAT.store((frames << 1) | u64::from(loading), Ordering::Relaxed);
    let start = *first.get_or_insert_with(Instant::now);
    let at = aid.get_or_insert_with(|| test_stall().filter(|(.., render)| !render).map(|(after, length, _)| (after, length)));
    if let Some((after, length)) = *at {
        if start.elapsed().as_secs_f32() >= after {
            warn!("test aid NVF_PLAY_TEST_STALL: the main thread sleeps {length} s");
            *aid = Some(None);
            std::thread::sleep(Duration::from_secs_f32(length.max(0.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_start_has_no_timeout_before_the_first_frame() {
        let start = Instant::now();
        let mut w = Watch::default();
        assert_eq!(w.look(0, false, start), None);
        assert_eq!(w.look(0, false, start + Duration::from_secs(120)), None);
        assert_eq!(w.look(1, false, start + Duration::from_secs(121)), None);
    }

    #[test]
    fn startup_and_loading_allow_slow_frames_but_report_hard_hangs() {
        let start = Instant::now();
        for (frames, loading) in [(1, false), (2, false), (80, true)] {
            let mut w = Watch::default();
            assert_eq!(w.look(frames, loading, start), None);
            assert_eq!(w.look(frames, loading, start + Duration::from_secs(11)), None);
            assert_eq!(w.look(frames, loading, start + Duration::from_secs(59)), None);
            assert_eq!(w.look(frames, loading, start + Duration::from_secs(61)), Some(Turn::Stalled(61.0)));
        }
    }

    #[test]
    fn gameplay_restores_the_ten_second_limit_when_loading_ends() {
        let start = Instant::now();
        let mut w = Watch::default();
        assert_eq!(w.look(20, true, start), None);
        assert_eq!(w.look(20, true, start + Duration::from_secs(11)), None);
        assert_eq!(w.look(21, false, start + Duration::from_secs(12)), None);
        assert_eq!(w.look(21, false, start + Duration::from_secs(23)), Some(Turn::Stalled(11.0)));
    }

    #[test]
    fn a_stall_is_told_once_and_its_end_with_its_length() {
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut w = Watch::default();
        assert_eq!(w.look(0, false, at(30.0)), None, "before the first frame: the start's loading");
        assert_eq!(w.look(3, false, at(31.0)), None);
        assert_eq!(w.look(3, false, at(31.0 + STALL_SECS - 0.5)), None, "not yet");
        assert_eq!(w.look(3, false, at(31.0 + STALL_SECS)), Some(Turn::Stalled(STALL_SECS)));
        assert_eq!(w.look(3, false, at(60.0)), None, "told once");
        assert_eq!(w.look(4, false, at(61.0)), Some(Turn::Over(30.0)));
        assert_eq!(w.look(5, false, at(61.1)), None, "frames as usual");
    }

    #[test]
    fn looks_say_what_the_threads_were_in_and_how_often() {
        static COMPILING: Spot = Spot::new("compiling");
        static NOBODY: Spot = Spot::new("nobody");
        let start = Instant::now();
        let mut l = Looks::start(start);
        assert_eq!(under_way([&COMPILING, &NOBODY].iter()), []);
        for (i, main) in ["Update", "waiting", "waiting"].into_iter().enumerate() {
            let _inside: Vec<_> = (0..i).map(|_| COMPILING.enter()).collect();
            l.add(Look { main, render: vec!["PrepareAssets", "Prepare"], under_way: under_way([&COMPILING, &NOBODY].iter()) });
        }
        let line = l.line(start + Duration::from_secs(9));
        let head = "stall: in 3 looks over 9.0 s: main thread: Update 1, waiting 2; render thread, sets open: PrepareAssets 3, Prepare 3; under way: compiling 2 (up to 2); processor s: ";
        assert!(line.starts_with(head), "{line}");
        assert!(line.contains("; files read ") && line.contains("process private"), "{line}");
        assert_eq!(Tally::default().to_string(), "nothing");
    }

    #[test]
    fn looks_begin_after_a_second_without_a_frame_and_end_with_one() {
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        let mut w = Watch::default();
        assert!(!w.quiet(at(5.0)), "no frame yet: the start");
        w.look(3, false, at(5.0));
        assert!(!w.quiet(at(5.5)));
        assert!(w.quiet(at(6.0)));
        w.look(4, false, at(6.5));
        assert!(!w.quiet(at(6.5)));
    }

    /// The main thread's marks run in the frame's order and the watch reads the last one.
    #[test]
    fn each_main_schedule_marks_its_stage() {
        #[derive(Resource, Default)]
        struct Seen(Vec<&'static str>);
        let see = |mut s: ResMut<Seen>| s.0.push(MAIN.name());
        let mut app = App::new();
        app.init_resource::<Seen>().add_plugins(plugin);
        app.add_systems(First, see).add_systems(PreUpdate, see).add_systems(Update, see).add_systems(PostUpdate, see).add_systems(Last, see);
        app.update();
        assert_eq!(app.world().resource::<Seen>().0, ["First", "PreUpdate", "Update", "PostUpdate", "Last"]);
    }

    #[test]
    fn the_test_aid_names_the_thread() {
        assert_eq!(parse_stall("6:13"), Some((6.0, 13.0, false)));
        assert_eq!(parse_stall(" 6 : 13 : render"), Some((6.0, 13.0, true)));
        for bad in ["6", "6:x", "6:13:main", "6:13:render:1"] {
            assert_eq!(parse_stall(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_spot_counts_who_is_inside_and_a_panic_leaves_it() {
        static SPOT: Spot = Spot::new("a test");
        let first = SPOT.enter();
        let second = SPOT.enter();
        assert_eq!((SPOT.name(), SPOT.inside()), ("a test", 2));
        drop(first);
        drop(second);
        let _ = std::panic::catch_unwind(|| {
            let _inside = SPOT.enter();
            panic!("inside");
        });
        assert_eq!(SPOT.inside(), 0);
    }

    #[test]
    fn every_stage_has_a_name() {
        assert_eq!(MAIN.names().len(), usize::from(main_stage::EVENTS) + 1);
        let sets: Vec<String> = RENDER_SETS.iter().map(|s| format!("{s:?}")).collect();
        assert_eq!(RENDER.names(), sets, "each marked set by its own name");
        static STAGE: nvf_waits::Stage = nvf_waits::Stage::new(&["a", "b"]);
        STAGE.set(1);
        assert_eq!(STAGE.name(), "b");
        STAGE.set(9);
        assert_eq!(STAGE.name(), "?");
    }

    #[test]
    fn every_set_begun_and_not_ended_is_open() {
        static SETS: nvf_waits::Sets = nvf_waits::Sets::new(&["a", "b", "c"]);
        assert_eq!(SETS.open(), ["none, waiting for the main thread"]);
        SETS.begin_frame();
        assert_eq!(SETS.open(), ["none"]);
        SETS.begin(2);
        SETS.begin(0);
        assert_eq!(SETS.open(), ["a", "c"], "b has not begun");
        SETS.end(0);
        assert_eq!(SETS.open(), ["c"]);
        SETS.end_frame();
        assert_eq!(SETS.open(), ["none, waiting for the main thread"]);
    }

    /// A system of Prepare that touches no data starts with the frame, and an exclusive system
    /// of PrepareAssets waits for it: the first set not ended is not the one that holds the
    /// frame up. Both are open, and a set that has not begun is not.
    #[test]
    fn a_render_system_that_holds_the_frame_has_its_set_named() {
        use bevy::ecs::schedule::MultiThreadedExecutor;
        use std::sync::mpsc;
        bevy::tasks::ComputeTaskPool::get_or_init(|| bevy::tasks::TaskPoolBuilder::new().num_threads(4).build());
        let mut app = App::new();
        let mut render = SubApp::new();
        let mut schedule = Render::base_schedule();
        schedule.set_executor(MultiThreadedExecutor::new());
        render.add_schedule(schedule);
        let (seen, open) = mpsc::channel();
        let seen = std::sync::Mutex::new(seen);
        render.add_systems(
            Render,
            (
                (move || {
                    std::thread::sleep(Duration::from_millis(200));
                    seen.lock().unwrap().send(RENDER.open()).unwrap();
                })
                .in_set(RenderSystems::Prepare),
                (|_: &mut World| {}).in_set(RenderSystems::PrepareAssets),
                (|_: &mut World| {}).in_set(RenderSystems::Render),
            ),
        );
        app.insert_sub_app(RenderApp, render);
        plugin(&mut app);
        RENDER.begin_frame();
        app.sub_app_mut(RenderApp).world_mut().run_schedule(Render);
        let open = open.recv().unwrap();
        assert!(open.contains(&"Prepare"), "{open:?}");
        assert!(!open.contains(&"Render"), "it has not begun: {open:?}");
        assert_eq!(RENDER.open(), ["none"], "every set that began has ended");
        RENDER.end_frame();
    }

    #[test]
    fn the_request_sits_beside_the_run_log() {
        assert_eq!(request_path(Path::new("logs/nvforever-1-7.log")), PathBuf::from("logs/nvforever-1-7.log.hang"));
    }
}
