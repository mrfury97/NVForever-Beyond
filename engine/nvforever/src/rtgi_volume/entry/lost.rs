//! A room whose bounce light lost the graphics device (#7974) [design]: the next start lights it with
//! the stock light rather than lose the device there again on every load.
//!
//! A lost device cannot be given back to the game: the run ends (crash.rs). What can be done is not
//! to lose it again. While the entry's worker has GPU work of a room on the queue ([`on_gpu`], from
//! the structures' build until the queue has done the last of it: [`OnGpu::until`], #8069), the
//! room is noted here, and for [`GRACE`] after the queue's done notice; if the device is lost
//! meanwhile, crash.rs calls [`device_lost`], which adds the room's cell to [`FILE`] in this build's cache folder, with the build that wrote it. A later start of the same build refuses the entry in
//! those rooms before anything of them is taken ([`marked`]), one line a visit, the stock light
//! there; every other room keeps the bounce light. A new build (an update) reads none of the old
//! lines: it may carry the fix, so it tries the room again.
//!
//! An admitted room stays noted past its worker too ([`UntilShown`], #8069): from the worker's
//! result until the render world has drawn the visit's volume, each frame handed to the surface,
//! steadily for [`SHOWN_SECS`] ([`Run`], [`Present`]), or until the visit is left, refused or its
//! light ended (entry.rs drops it then). The loss's line says which kind of guard held the room.
//!
//! Only a run that keeps a cache folder writes or reads the file (pipeline_disk_cache.rs
//! `cache_root`): a test aid's unattended run without a home of its own never marks the player's
//! rooms. The developer aid [`AID`] marks cells as if the file named them (for the smoke).

use super::super::Place;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The file of rooms whose bounce light lost the device, in the cache folder.
pub(crate) const FILE: &str = "rtgi-lost-rooms.txt";
/// Developer aid: cells (hex, comma-separated) marked as if [`FILE`] named them for this build.
pub(crate) const AID: &str = "NVF_PLAY_DEBUG_RTGI_LOST_ROOMS";
/// [design, #8069] How long an admitted room's volume must be drawn steadily, each frame handed to
/// the surface and none more than [`STALL`] after the one before, before the room's guard is let go
/// ([`UntilShown`]); at least [`SHOWN`] frames too.
///
/// [observed, 14 Dec 2026, Radeon 780M, AMD driver 26.11.2, Prospector Saloon] The room was admitted,
/// then the hang began with the finished volume's first draws: frames of 5 to 8 s, then no swap
/// chain texture ("Timeout") each second, the device ended about 20 s later; at most about 4 frames
/// were drawn in that time. [observed, 14 Dec 2026 22:44 UTC, the same machine, Vulkan, the exe of
/// this rule's first form (30 frames in a row), default present] The driver drew a few hundred good
/// frames first: admitted late at 13.02 s, 30 frames at 13.29 s (the guard let go), the fade-in done
/// at 14.52 s, a slowest frame of 5128.6 ms in the 5 s ending at 20.90 s (so the hang began about 2
/// to 3 s after admission), "Couldn't get swap chain texture: Timeout" each second from 21.9 s, the
/// device lost at 36.13 s (23 s after admission), the room not marked. 15 s is five times the 2 to
/// 3 s that hang waited, and it still lets a healthy visit's guard go a quarter of a minute in. A
/// hang in progress never lets go: its frames come more than [`STALL`] apart, and each such gap
/// starts the stretch again. Real time measured between presented frames only (no clock of its own
/// in [`Run`]), so a slow but healthy machine lets go too, as long as its frames come.
pub(crate) const SHOWN_SECS: Duration = Duration::from_secs(15);
/// [design, #8069] The longest gap between two presented frames of a steady stretch: a longer one
/// (a hang's 5 to 8 s frames [observed, above], the window minimised, the world not drawn for a
/// while) starts the stretch again at the next presented frame. 2 s is well under the hang's frames
/// and well over a slow machine's (10 fps: 0.1 s) or an ordinary hitch.
pub(crate) const STALL: Duration = Duration::from_secs(2);
/// [design, #8069] The fewest presented frames in the stretch, beside [`SHOWN_SECS`] (at least 2 a
/// second at the longest gap allowed; the first form of this rule counted these alone, which the
/// observation above showed too short). What starts the stretch again ([`Run::after`]): on Bevy's
/// own present path, a frame without the volume's draw (no swap chain texture: no view is drawn
/// then; no view; nothing of the room drawn); on a presenter thread's path (deferred present, frame
/// generation), where the frame is drawn into a stand-in whatever the surface does, that too, and
/// any take of an image that gave none (the hang's "Timeout"), and there a drawn frame counts only
/// with an image presented since the last frame ([`Present`]); on both, a gap over [`STALL`].
pub(crate) const SHOWN: u32 = 30;

/// The cells whose entry has GPU work on the queue now, or whose admitted volume is not yet drawn in
/// steadily for [`SHOWN_SECS`]: one for each [`OnGpu`] not yet dropped.
static ON_GPU: Mutex<Queued> = Mutex::new(Queued::new());
/// How long a room stays noted after the queue said its work was done ([`OnGpu::done`]) [design,
/// #8134 review]. wgpu-core runs the done notices whenever the fence reads past their submission,
/// and on DX12 a removed device's fence reads `UINT64_MAX`, so the notices of a room whose work the
/// loss interrupted can run before the loss is reported (rtgi-entry.md). A loss this soon after is
/// counted as the room's; one later is not.
const GRACE: Duration = Duration::from_secs(5);
/// The cells marked for this build, read once: the file's, and the aid's.
static MARKED: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut cells = folder().map(|f| read(&f.join(FILE), &this_build())).unwrap_or_default();
    cells.extend(crate::dev_aids::var(AID).map(|v| cells_of(&v)).unwrap_or_default());
    cells
});

/// What a guard holds its cell for: work on the queue ([`on_gpu`]), or an admitted volume not yet
/// drawn steadily for [`SHOWN_SECS`] ([`until_shown`]). The loss's line says which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Queue,
    Shown,
}

/// Why a loss marks a cell ([`Queued::why`]), for its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Noted {
    /// A guard of its work on the queue is held.
    Queue,
    /// Only its admitted volume, not yet drawn steadily for [`SHOWN_SECS`].
    Shown,
    /// Neither: the queue said its work was done less than [`GRACE`] before.
    Done,
}

/// The cells with entry work on the queue or a volume not yet shown, one for each guard held, with
/// its kind [design]. Mostly one; a second room's worker may start while the first room's last
/// work is still queued (#8069: a worker that gave up leaves its submitted work behind), and a loss
/// then marks both. Beside them, the cells the queue said were done, with when, kept for [`GRACE`]
/// (queue guards alone: a volume drawn steadily long enough lets go at once).
struct Queued {
    held: Vec<(u32, Kind)>,
    done: Vec<(u32, Instant)>,
}

impl Queued {
    const fn new() -> Self {
        Queued { held: Vec::new(), done: Vec::new() }
    }

    fn armed(&mut self, cell: u32, kind: Kind) {
        self.held.push((cell, kind));
    }

    /// One guard of the cell, of that kind, let go; the cell's other guards, and other cells, stay.
    fn retired(&mut self, cell: u32, kind: Kind) {
        if let Some(i) = self.held.iter().position(|g| *g == (cell, kind)) {
            self.held.remove(i);
        }
    }

    /// One guard of the cell let go by the queue's done notice at `at`: kept as done for [`GRACE`].
    fn finished(&mut self, cell: u32, kind: Kind, at: Instant) {
        self.retired(cell, kind);
        self.done.retain(|(_, t)| at.saturating_duration_since(*t) < GRACE);
        self.done.push((cell, at));
    }

    /// The cells held, each once, in the order they were armed.
    fn cells(&self) -> Vec<u32> {
        once_each(self.held.iter().map(|(c, _)| *c).collect())
    }

    /// Whether the cell has work on the queue (else only a volume not yet shown).
    fn on_queue(&self, cell: u32) -> bool {
        self.held.contains(&(cell, Kind::Queue))
    }

    /// The cells a loss at `now` marks: those held, then those done less than [`GRACE`] before;
    /// each once.
    fn lost_at(&self, now: Instant) -> Vec<u32> {
        let recent = self.done.iter().filter(|(_, t)| now.saturating_duration_since(*t) < GRACE).map(|(c, _)| *c);
        once_each(self.cells().into_iter().chain(recent).collect())
    }

    /// Why a cell of [`Queued::lost_at`] is marked: work on the queue first, then an admitted volume
    /// not yet shown, else done within the grace.
    fn why(&self, cell: u32) -> Noted {
        if self.on_queue(cell) {
            Noted::Queue
        } else if self.held.iter().any(|(c, _)| *c == cell) {
            Noted::Shown
        } else {
            Noted::Done
        }
    }
}

/// The cells, each once, in their order.
fn once_each(mut cells: Vec<u32>) -> Vec<u32> {
    let mut seen = Vec::with_capacity(cells.len());
    cells.retain(|c| {
        let new = !seen.contains(c);
        seen.push(*c);
        new
    });
    cells
}

/// While held, the cell's entry has GPU work on the queue, or (`Kind::Shown`) an admitted volume
/// not yet drawn steadily for [`SHOWN_SECS`].
pub(super) struct OnGpu {
    cell: u32,
    kind: Kind,
    queued: &'static Mutex<Queued>,
}

impl Drop for OnGpu {
    fn drop(&mut self) {
        self.queued.lock().unwrap_or_else(PoisonError::into_inner).retired(self.cell, self.kind);
    }
}

impl OnGpu {
    /// The guard for the worker's whole span, however it ends (a result, a refusal, cancelled, the
    /// give-up limit): on its end, `hand` is given the guard to hold until the queue has done the
    /// work submitted so far (entry.rs hands it to `on_submitted_work_done`) [design, #8069]. A
    /// worker that gave up has returned while its last waves may still be on the queue; a device
    /// lost behind them is still this room's.
    pub(super) fn until<H: FnOnce(OnGpu)>(self, hand: H) -> UntilDone<H> {
        UntilDone { guard: Some(self), hand: Some(hand) }
    }

    /// Let go by the queue's done notice (entry.rs, in `on_submitted_work_done`): the cell stays
    /// noted for [`GRACE`], since the notice may come from a lost device's fence (rtgi-entry.md).
    pub(super) fn done(self) {
        self.done_at(Instant::now());
    }

    fn done_at(self, at: Instant) {
        let guard = std::mem::ManuallyDrop::new(self);
        guard.queued.lock().unwrap_or_else(PoisonError::into_inner).finished(guard.cell, guard.kind, at);
    }
}

/// An [`OnGpu`] handed on when dropped ([`OnGpu::until`]).
pub(super) struct UntilDone<H: FnOnce(OnGpu)> {
    guard: Option<OnGpu>,
    hand: Option<H>,
}

impl<H: FnOnce(OnGpu)> Drop for UntilDone<H> {
    fn drop(&mut self) {
        if let (Some(guard), Some(hand)) = (self.guard.take(), self.hand.take()) {
            hand(guard);
        }
    }
}

/// The cell's entry puts work on the queue until the guard is dropped.
pub(super) fn on_gpu(cell: u32) -> OnGpu {
    on_gpu_in(&ON_GPU, cell)
}

fn on_gpu_in(queued: &'static Mutex<Queued>, cell: u32) -> OnGpu {
    guard_in(queued, cell, Kind::Queue)
}

fn guard_in(queued: &'static Mutex<Queued>, cell: u32, kind: Kind) -> OnGpu {
    queued.lock().unwrap_or_else(PoisonError::into_inner).armed(cell, kind);
    OnGpu { cell, kind, queued }
}

/// How the window's image went since the last frame, for [`Run::after`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Present {
    /// Bevy's own path: the frame was drawn into the image `prepare_windows` took from the surface
    /// and is presented by the render thread; where none was taken (a "Couldn't get swap chain
    /// texture" frame) no view is drawn, so no draw of the volume is said.
    Own,
    /// A presenter thread's (deferred present, frame generation: bevy_render `DeferredSwapchain`):
    /// the frame was drawn into a stand-in whatever the surface does, and the presenter takes the
    /// image and presents later. `presented`, the images handed to the surface since the last frame;
    /// `missed`, the takes that gave none (a timeout, occluded, lost, outdated), from bevy_render's
    /// `SWAPCHAIN_WAITS`.
    Deferred { presented: u64, missed: u64 },
}

/// A steady stretch of a visit's presented frames with its volume drawn ([`Run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stretch {
    place: Place,
    /// Its first presented frame, and its last.
    since: Instant,
    last: Instant,
    frames: u32,
}

impl Stretch {
    /// Long enough to let the room go: [`SHOWN_SECS`] from its first frame to its last, and at
    /// least [`SHOWN`] frames.
    fn done(&self) -> bool {
        self.frames >= SHOWN && self.last.saturating_duration_since(self.since) >= SHOWN_SECS
    }
}

/// The steady stretch in which a watched reader drew a visit's solved volume, each frame handed to
/// the surface and none more than [`STALL`] after the one before (device.rs `heard`, once a frame in
/// the render world, with the time it reads there), kept once it is long enough ([`Stretch::done`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Run(Option<Stretch>);

impl Run {
    /// After a frame at `now`: `drawn`, the visit whose solved volume a watched reader's issued draw
    /// was bound with in it; none for a frame without such a draw (no swap chain texture on Bevy's
    /// own path, no view, nothing of the room drawn), which ends the stretch. The same visit's draw
    /// goes on with the stretch, or begins it again where its last frame was more than [`STALL`]
    /// before; another visit's begins its own. On a presenter thread's path ([`Present::Deferred`])
    /// a take that gave no image ends the stretch too, and a drawn frame counts only once an image
    /// was presented since the last frame (the presenter's present lags its frame; a frame with none
    /// yet keeps the stretch as it is). A stretch long enough is kept (its draws are no longer
    /// watched) until another visit's volume is drawn.
    pub(crate) fn after(self, drawn: Option<Place>, present: Present, now: Instant) -> Run {
        if let Some(s) = self.0 {
            if s.done() && drawn.is_none_or(|d| d == s.place) {
                return self;
            }
        }
        let Some(d) = drawn else { return Run(None) };
        let prior = self.0.filter(|s| s.place == d);
        match present {
            Present::Deferred { missed, .. } if missed > 0 => return Run(None),
            Present::Deferred { presented: 0, .. } => return Run(prior),
            Present::Own | Present::Deferred { .. } => {}
        }
        Run(Some(match prior {
            Some(s) if now.saturating_duration_since(s.last) <= STALL => Stretch { last: now, frames: s.frames + 1, ..s },
            _ => Stretch { place: d, since: now, last: now, frames: 1 },
        }))
    }

    /// Whether `place`'s volume was drawn steadily long enough ([`Stretch::done`]).
    pub(crate) fn shown(self, place: Place) -> bool {
        self.0.is_some_and(|s| s.place == place && s.done())
    }

    /// The visit whose stretch is long enough, if any: what the render world tells the main world
    /// (device.rs `heard` locks the link only when it changes).
    pub(crate) fn finished(self) -> Option<Place> {
        self.0.filter(Stretch::done).map(|s| s.place)
    }

    /// `place`'s stretch: its frames and its length, for the release's line.
    pub(crate) fn stretch(self, place: Place) -> Option<(u32, Duration)> {
        self.0.filter(|s| s.place == place).map(|s| (s.frames, s.last.saturating_duration_since(s.since)))
    }
}

/// An admitted room's guard past its worker [design, #8069]: armed by the worker as it hands on its
/// result (before its own guard goes to the queue, so the cell is never left unnoted in between),
/// held by the entry (entry.rs) until [`UntilShown::shown`], or dropped there when the visit is left,
/// refused or its light ended, or with a result that is not published. The hang it covers comes
/// with the finished volume's first draws, after the worker's work is done. It lets go at once,
/// with no [`GRACE`]: frames presented are the sign the room is fine, and a visit left is not the
/// room's any more; the grace is the queue's done notice's alone ([`OnGpu::done`]).
pub(super) struct UntilShown {
    place: Place,
    _guard: OnGpu,
}

impl UntilShown {
    pub(super) fn place(&self) -> Place {
        self.place
    }

    /// Whether `run` lets it go: its visit's volume drawn steadily for [`SHOWN_SECS`].
    pub(super) fn shown(&self, run: Run) -> bool {
        run.shown(self.place)
    }
}

/// The visit's room noted until its volume was drawn steadily for [`SHOWN_SECS`].
pub(super) fn until_shown(place: Place) -> UntilShown {
    until_shown_in(&ON_GPU, place)
}

fn until_shown_in(queued: &'static Mutex<Queued>, place: Place) -> UntilShown {
    UntilShown { place, _guard: guard_in(queued, place.cell, Kind::Shown) }
}

/// How many guards of any kind hold `cell` in [`ON_GPU`] now: the entry's tests, each with a cell
/// of its own, check the global note with it.
#[cfg(test)]
pub(super) fn held(cell: u32) -> usize {
    ON_GPU.lock().unwrap_or_else(PoisonError::into_inner).held.iter().filter(|(c, _)| *c == cell).count()
}

/// Whether the bounce light lost the device in this cell under this build.
pub(super) fn marked(cell: u32) -> bool {
    MARKED.contains(&cell)
}

/// Why a marked cell keeps the stock light, for its visit's line.
pub(super) fn why() -> String {
    "a run of this build lost the graphics device during this room's bounce light (#7974); the stock light here until the next update".to_string()
}

/// The device is lost (crash.rs, once). Where the entry had GPU work of a room on the queue (or the
/// queue said it was done less than [`GRACE`] before), or an admitted room's volume not yet drawn
/// steadily for [`SHOWN_SECS`], the room is marked for the next start. Never waits: a lock held now is the entry's own, and a loss that
/// comes then is noted by the next call (crash.rs calls it from more than one place).
pub(crate) fn device_lost() {
    let Some(folder) = folder() else { return };
    lost_in(&ON_GPU, &folder.join(FILE), &this_build());
}

/// The cells held in `queued`, and those done within [`GRACE`], marked in the file at `path` for
/// `build`, a line each (saying why: on the queue, admitted and not yet shown, or done on the queue
/// within the grace); the cells.
fn lost_in(queued: &Mutex<Queued>, path: &Path, build: &str) -> Vec<u32> {
    lost_in_at(queued, path, build, Instant::now())
}

fn lost_in_at(queued: &Mutex<Queued>, path: &Path, build: &str, now: Instant) -> Vec<u32> {
    // Copied out first: the lock is not held while the file is written.
    let Some(noted) = queued.try_lock().ok().map(|q| q.lost_at(now).into_iter().map(|c| (c, q.why(c))).collect::<Vec<_>>()) else { return Vec::new() };
    for &(cell, why) in &noted {
        let what = match why {
            Noted::Queue => "on the queue".to_string(),
            Noted::Shown => format!("admitted and not yet drawn steadily for {} s", SHOWN_SECS.as_secs()),
            Noted::Done => format!("done on the queue within the last {} s", GRACE.as_secs()),
        };
        match mark(path, build, cell) {
            Ok(true) => bevy::log::warn!("rtgi entry: the graphics device was lost with {cell:08X}'s bounce light {what}; the next start of this build gives that room the stock light ({FILE} in the cache folder)"),
            Ok(false) => {}
            Err(e) => bevy::log::warn!("rtgi entry: the graphics device was lost with {cell:08X}'s bounce light {what}; {FILE} could not be written: {e}"),
        }
    }
    noted.into_iter().map(|(cell, _)| cell).collect()
}

/// This build's cache folder, where it keeps one (pipeline_disk_cache.rs).
fn folder() -> Option<PathBuf> {
    crate::pipeline_disk_cache::cache_root()
}

/// This build, as its lines in the file say it.
fn this_build() -> String {
    nvf_build::describe().to_string()
}

/// The cells of a comma-separated list of hex numbers (an `0x` before each allowed); others skipped.
fn cells_of(text: &str) -> Vec<u32> {
    text.split(',').filter_map(|c| u32::from_str_radix(c.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()).collect()
}

/// The cells the file names for `build`: each line `<cell hex> <build>`; lines of other builds, and
/// lines that are not such, left out. No file: none.
fn read(path: &Path, build: &str) -> Vec<u32> {
    std::fs::read_to_string(path).map(|text| of_build(&text, build)).unwrap_or_default()
}

fn of_build(text: &str, build: &str) -> Vec<u32> {
    text.lines()
        .filter_map(|line| line.trim().split_once(' '))
        .filter(|(_, b)| b.trim() == build)
        .filter_map(|(cell, _)| u32::from_str_radix(cell, 16).ok())
        .collect()
}

/// Adds the cell for `build` to the file, keeping this build's other lines and dropping older
/// builds'; whether it was not there yet.
fn mark(path: &Path, build: &str, cell: u32) -> std::io::Result<bool> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut cells = of_build(&old, build);
    if cells.contains(&cell) {
        return Ok(false);
    }
    cells.push(cell);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text: String = cells.iter().map(|c| format!("{c:08X} {build}\n")).collect();
    std::fs::write(path, text)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cell is marked for the build that lost the device there; a new build reads none of the old
    /// lines, and its own mark drops them.
    #[test]
    fn rooms_are_marked_for_their_build_alone() {
        let dir = std::env::temp_dir().join(format!("nvf-rtgi-lost-{}", std::process::id()));
        let path = dir.join(FILE);
        let _ = std::fs::remove_file(&path);
        assert!(read(&path, "0.9.2+nightly.1").is_empty(), "no file: no room");
        assert!(mark(&path, "0.9.2+nightly.1", 0x0010_3DF9).unwrap());
        assert!(!mark(&path, "0.9.2+nightly.1", 0x0010_3DF9).unwrap(), "once");
        assert!(mark(&path, "0.9.2+nightly.1", 0x0001_0000).unwrap());
        assert_eq!(read(&path, "0.9.2+nightly.1"), vec![0x0010_3DF9, 0x0001_0000]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "00103DF9 0.9.2+nightly.1\n00010000 0.9.2+nightly.1\n");
        assert!(read(&path, "0.9.2+nightly.2").is_empty(), "an update tries the rooms again");
        assert!(mark(&path, "0.9.2+nightly.2", 0x0002_0000).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "00020000 0.9.2+nightly.2\n", "the old build's lines dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_aid_takes_hex_cells() {
        assert_eq!(cells_of("00103DF9, 0x10A400 ,nope,"), vec![0x0010_3DF9, 0x0010_A400]);
        assert_eq!(of_build("garbage\n00103DF9 b\n00103DF9\nzz b\n", "b"), vec![0x0010_3DF9]);
    }

    /// The guard notes the cell while held and clears it when dropped; a loss with nothing on the
    /// queue marks nothing.
    #[test]
    fn the_guard_holds_the_cell_while_on_the_queue() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let path = scratch("held").join(FILE);
        {
            let _g = on_gpu_in(&Q, 0x0010_3DF9);
            assert_eq!(Q.lock().unwrap().cells(), vec![0x0010_3DF9]);
        }
        assert!(Q.lock().unwrap().cells().is_empty());
        assert!(lost_in(&Q, &path, "b").is_empty(), "nothing on the queue: nothing marked");
        assert!(!path.exists());
    }

    fn scratch(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nvf-rtgi-lost-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// #8069: a worker that gives up (or is cancelled, or refused) returns while its last waves may
    /// still be on the queue. The guard goes with them to the queue, not away: a loss before the
    /// queue has done them marks the room; the queue done, the guard is let go.
    #[test]
    fn a_give_up_with_work_queued_keeps_the_room_until_the_queue_is_done() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("give-up");
        let path = dir.join(FILE);
        // What the queue still holds: here the guards handed to it (entry.rs: on_submitted_work_done).
        let mut queue: Vec<OnGpu> = Vec::new();
        {
            let _on_gpu = on_gpu_in(&Q, 0x0010_6185).until(|g| queue.push(g));
            // The worker past the give-up limit: it returns, its last waves still queued.
        }
        assert_eq!(queue.len(), 1, "handed to the queue on the worker's return");
        assert_eq!(Q.lock().unwrap().cells(), vec![0x0010_6185], "given up with work queued: still held");
        assert_eq!(lost_in(&Q, &path, "b"), vec![0x0010_6185], "a loss meanwhile is the room's");
        assert_eq!(read(&path, "b"), vec![0x0010_6185], "and the room marked");
        drop(queue); // the queue has done the work
        assert!(Q.lock().unwrap().cells().is_empty(), "the queue done: let go");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The queue done with the room's work, a loss afterwards is not the room's (here the guard
    /// dropped outright; the done notice's grace is the test below).
    #[test]
    fn the_queue_done_releases_the_room() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let path = scratch("drained").join(FILE);
        let mut queue: Vec<OnGpu> = Vec::new();
        drop(on_gpu_in(&Q, 0x0010_6185).until(|g| queue.push(g)));
        queue.clear();
        assert!(Q.lock().unwrap().cells().is_empty());
        assert!(lost_in(&Q, &path, "b").is_empty(), "nothing marked");
        assert!(!path.exists());
    }

    /// A room admitted: held from the build through the worker as before, a loss in that span marks
    /// it; its result handed on and the queue done, it is let go.
    #[test]
    fn an_admitted_room_behaves_as_before() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("admitted");
        let path = dir.join(FILE);
        let mut queue: Vec<OnGpu> = Vec::new();
        {
            let _on_gpu = on_gpu_in(&Q, 0x0010_3DF9).until(|g| queue.push(g));
            assert!(read(&path, "b").is_empty());
            assert_eq!(Q.lock().unwrap().cells(), vec![0x0010_3DF9], "held while the worker is at work");
        }
        queue.clear();
        assert!(Q.lock().unwrap().cells().is_empty());
        assert!(lost_in(&Q, &path, "b").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A second room's worker armed while the first room's work is still queued: each guard lets go
    /// of its own cell alone, and a loss with both on the queue marks both.
    #[test]
    fn rooms_on_the_queue_together_are_each_kept() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("two");
        let path = dir.join(FILE);
        let mut queue: Vec<OnGpu> = Vec::new();
        drop(on_gpu_in(&Q, 0x0000_0001).until(|g| queue.push(g)));
        let second = on_gpu_in(&Q, 0x0000_0002);
        assert_eq!(Q.lock().unwrap().cells(), vec![1, 2]);
        assert_eq!(lost_in(&Q, &path, "b"), vec![1, 2]);
        assert_eq!(read(&path, "b"), vec![1, 2]);
        queue.clear();
        assert_eq!(Q.lock().unwrap().cells(), vec![2], "the first room's queue done: the second still held");
        drop(second);
        assert!(Q.lock().unwrap().cells().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The review of #8134, finding 3: on DX12 a removed device's fence reads `UINT64_MAX`, so the
    /// queue's done notice may let a room go just before the loss is reported. A loss within the
    /// grace still marks the room; one after it does not, and old done notes are dropped.
    #[test]
    fn a_done_notice_just_before_the_loss_still_marks_the_room() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("grace");
        let path = dir.join(FILE);
        let t0 = Instant::now();
        let mut queue: Vec<OnGpu> = Vec::new();
        drop(on_gpu_in(&Q, 0x0010_6185).until(|g| queue.push(g)));
        queue.pop().unwrap().done_at(t0); // the notice runs (the fence read past the work)
        assert!(Q.lock().unwrap().cells().is_empty(), "off the queue");
        assert_eq!(lost_in_at(&Q, &path, "b", t0 + GRACE + Duration::from_secs(1)), Vec::<u32>::new(), "a loss long after: not the room's");
        assert!(!path.exists());
        assert_eq!(lost_in_at(&Q, &path, "b", t0 + Duration::from_millis(20)), vec![0x0010_6185], "the loss reported just after: the room's");
        assert_eq!(read(&path, "b"), vec![0x0010_6185], "and the room marked");
        // A second room done later drops the first's note once the grace is past.
        on_gpu_in(&Q, 0x0000_0002).done_at(t0 + GRACE);
        assert_eq!(Q.lock().unwrap().done.iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn room(cell: u32, travels: u64) -> Place {
        Place { cell, travels, game: Some(7) }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Frames drawn with `place`'s volume on Bevy's own path, at `from` and every `every` after it
    /// up to `until` (inclusive).
    fn steady(mut run: Run, place: Place, from: Instant, every: Duration, until: Instant) -> Run {
        let mut t = from;
        while t <= until {
            run = run.after(Some(place), Present::Own, t);
            t += every;
        }
        run
    }

    /// The time of the first frame, of frames every `every` from `t0`, at which `place`'s run is
    /// shown; none within `most`.
    fn shown_at(place: Place, t0: Instant, every: Duration, most: Duration) -> Option<Duration> {
        let (mut run, mut t) = (Run::default(), t0);
        while t <= t0 + most {
            run = run.after(Some(place), Present::Own, t);
            if run.shown(place) {
                return Some(t - t0);
            }
            t += every;
        }
        None
    }

    /// #8069, after the worker: the room admitted, the worker's queue guard gone, the cell stays
    /// noted while its volume is drawn; a loss before the stretch is long enough marks the room.
    #[test]
    fn a_loss_after_admission_before_the_frames_marks_the_room() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("shown-lost");
        let path = dir.join(FILE);
        let saloon = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let mut queue: Vec<OnGpu> = Vec::new();
        let shown = {
            let _on_gpu = on_gpu_in(&Q, saloon.cell).until(|g| queue.push(g));
            // Armed as the worker hands on its result, while its own guard is still held.
            until_shown_in(&Q, saloon)
        };
        assert!(Q.lock().unwrap().on_queue(saloon.cell), "its work still on the queue");
        queue.clear(); // the worker's work done on the queue
        assert_eq!(Q.lock().unwrap().cells(), vec![saloon.cell], "admitted: still held");
        assert!(!Q.lock().unwrap().on_queue(saloon.cell), "admitted and not yet shown");
        let run = steady(Run::default(), saloon, t0, ms(16), t0 + ms(64));
        assert!(!shown.shown(run), "a few frames drawn");
        assert_eq!(lost_in(&Q, &path, "b"), vec![saloon.cell], "a loss now is the room's");
        assert_eq!(read(&path, "b"), vec![saloon.cell], "and the room marked");
        drop(shown);
        assert!(Q.lock().unwrap().cells().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [observed, 14 Dec 2026 22:44 UTC, Radeon 780M, Prospector Saloon] replayed: admitted at 0,
    /// good frames (here 60 a second) up to 2.5 s, then frames of 5 s, then none; the loss at 23 s.
    /// The first form of the rule (30 frames in a row) let the room go at 0.28 s; this one keeps it,
    /// and the loss marks the room.
    #[test]
    fn the_observed_hang_keeps_the_room_and_the_loss_marks_it() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("shown-hang");
        let path = dir.join(FILE);
        let saloon = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let shown = until_shown_in(&Q, saloon);
        let mut run = steady(Run::default(), saloon, t0, ms(16), t0 + ms(2500));
        assert!(run.stretch(saloon).is_some_and(|(n, _)| n >= SHOWN), "a few hundred good frames, as observed");
        assert!(!shown.shown(run), "2.5 s of good frames: held");
        for t in [7500, 12_500, 17_500] {
            run = run.after(Some(saloon), Present::Own, t0 + ms(t));
            assert!(!shown.shown(run), "a hang's 5 s frame at {t} ms: held");
            assert_eq!(run.stretch(saloon).map(|(n, _)| n), Some(1), "each 5 s gap starts the stretch again");
        }
        // Then no frame at all (no swap chain texture: no heard frame draws the room) up to the loss.
        assert!(!shown.shown(run.after(None, Present::Own, t0 + ms(21_900))));
        assert_eq!(lost_in_at(&Q, &path, "b", t0 + ms(23_000)), vec![saloon.cell], "the loss at 23 s is the room's");
        assert_eq!(read(&path, "b"), vec![saloon.cell], "and the room marked");
        drop(shown);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A healthy visit lets go once its volume was drawn steadily for `SHOWN_SECS`; a slow but
    /// healthy machine (10 frames a second) too, at the same time; frames too sparse for `SHOWN`
    /// in that time (one each 1.9 s) do not, and the guard is let go as the run says.
    #[test]
    fn a_steady_stretch_releases_the_room_at_its_length() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let path = scratch("shown-released").join(FILE);
        let saloon = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let fast = shown_at(saloon, t0, ms(17), Duration::from_secs(60)).expect("60 fps lets go");
        assert!(fast >= SHOWN_SECS && fast < SHOWN_SECS + ms(17), "at {fast:?}");
        assert_eq!(shown_at(saloon, t0, ms(100), Duration::from_secs(60)), Some(SHOWN_SECS), "10 fps lets go too");
        assert_eq!(shown_at(saloon, t0, ms(1900), Duration::from_secs(60)), Some(Duration::from_millis(1900 * 29)), "sparse frames: only once SHOWN frames are there");
        let mut shown = Some(until_shown_in(&Q, saloon));
        let mut run = steady(Run::default(), saloon, t0, ms(100), t0 + SHOWN_SECS - ms(100));
        assert!(!shown.as_ref().unwrap().shown(run), "one frame short");
        assert_eq!(Q.lock().unwrap().cells(), vec![saloon.cell]);
        run = run.after(Some(saloon), Present::Own, t0 + SHOWN_SECS);
        // What entry.rs `presented` does with it.
        if shown.as_ref().is_some_and(|s| s.shown(run)) {
            shown = None;
        }
        assert!(shown.is_none(), "the stretch long enough");
        assert_eq!(run.finished(), Some(saloon));
        assert_eq!(run.stretch(saloon), Some((151, SHOWN_SECS)));
        assert!(Q.lock().unwrap().cells().is_empty(), "let go");
        assert!(lost_in(&Q, &path, "b").is_empty(), "a loss afterwards marks nothing");
        assert!(!path.exists());
    }

    /// A pause neither lets go early nor holds for ever: frames not drawn (the world hidden, the
    /// window minimised: no swap chain texture) end the stretch, frames not coming at all (no
    /// frame rendered while minimised) leave a gap over `STALL` that starts it again; either way
    /// `SHOWN_SECS` of steady frames after it let go. A hitch under `STALL` keeps the stretch.
    #[test]
    fn a_pause_neither_releases_early_nor_holds_for_ever() {
        let p = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let before = steady(Run::default(), p, t0, ms(16), t0 + Duration::from_secs(10));
        // Frames that do not draw the room for a minute.
        let hidden = before.after(None, Present::Own, t0 + Duration::from_secs(11));
        assert_eq!(hidden, Run::default(), "a frame without the draw ends the stretch");
        // No frames at all for a minute, then frames again.
        let back = t0 + Duration::from_secs(70);
        let resumed = before.after(Some(p), Present::Own, back);
        assert!(!resumed.shown(p), "70 s after the first frame, but a 60 s gap: not early");
        assert_eq!(resumed.stretch(p), Some((1, Duration::ZERO)), "begun again");
        assert!(!steady(resumed, p, back, ms(16), back + SHOWN_SECS - ms(16)).shown(p));
        assert!(steady(resumed, p, back, ms(16), back + SHOWN_SECS + ms(16)).shown(p), "not for ever: 15 s of frames after it");
        // A 1.5 s hitch in the middle keeps the stretch.
        let hitch = before.after(Some(p), Present::Own, t0 + Duration::from_millis(11_500));
        let hitch = steady(hitch, p, t0 + ms(11_516), ms(16), t0 + SHOWN_SECS + ms(16));
        assert!(hitch.shown(p), "a hitch under STALL");
    }

    /// On a presenter thread's path (deferred present, frame generation) the stand-in is drawn
    /// whatever the surface does: a drawn frame counts only with an image presented since the last
    /// frame, a take that gave none (the hang's "Timeout") ends the stretch, and a frame whose
    /// present has not come yet neither counts nor ends it.
    #[test]
    fn a_presenter_path_counts_only_presented_frames() {
        let p = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let presented = Present::Deferred { presented: 1, missed: 0 };
        let timed_out = Present::Deferred { presented: 0, missed: 1 };
        let pending = Present::Deferred { presented: 0, missed: 0 };
        let mut run = Run::default();
        for i in 0..2000 {
            run = run.after(Some(p), timed_out, t0 + ms(16 * i));
        }
        assert!(!run.shown(p), "drawn into the stand-in for 32 s, no image taken: never let go");
        assert_eq!(run, Run::default());
        run = run.after(Some(p), presented, t0).after(Some(p), pending, t0 + ms(16));
        assert_eq!(run.stretch(p), Some((1, Duration::ZERO)), "a frame whose present is still to come keeps the stretch");
        run = run.after(Some(p), Present::Deferred { presented: 2, missed: 0 }, t0 + ms(32));
        assert_eq!(run.stretch(p), Some((2, ms(32))), "two presents since (frame generation's pair, or a late one) count one frame");
        run = run.after(Some(p), Present::Deferred { presented: 1, missed: 1 }, t0 + ms(48));
        assert_eq!(run, Run::default(), "a take that gave no image ends the stretch");
        let mut t = t0 + ms(64);
        let start = t;
        while !run.shown(p) && t < start + Duration::from_secs(60) {
            run = run.after(Some(p), presented, t);
            t += ms(16);
        }
        assert!(run.shown(p) && t - start >= SHOWN_SECS, "presented steadily for {SHOWN_SECS:?}");
        assert_eq!(run.after(Some(p), timed_out, t), run, "once there, kept");
        assert_eq!(run.after(None, pending, t), run);
    }

    /// Leaving the room (or its refusal, or its light ended) before the stretch is long enough
    /// drops the guard: a loss later, elsewhere, does not mark the room left.
    #[test]
    fn leaving_before_the_frames_releases_the_room() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let path = scratch("shown-left").join(FILE);
        let saloon = room(0x0010_4E85, 0);
        let t0 = Instant::now();
        let shown = until_shown_in(&Q, saloon);
        let run = steady(Run::default(), saloon, t0, ms(16), t0 + Duration::from_secs(5));
        assert!(!shown.shown(run));
        drop(shown); // entry.rs: `Do::Forget`, `Do::Stock`, the render world's end
        assert!(Q.lock().unwrap().cells().is_empty());
        assert!(lost_in(&Q, &path, "b").is_empty(), "the room left is not marked");
        assert!(!path.exists());
    }

    /// What can be held at once: the first room's work left on the queue by a worker that gave up
    /// (handed to the queue, #8069), while the next room's volume, admitted, is not yet shown. A
    /// loss marks both; each guard lets go of its own cell alone, the shown one on its own visit's
    /// frames.
    #[test]
    fn a_queued_room_and_a_shown_room_stay_independent() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("shown-two");
        let path = dir.join(FILE);
        let (first, second) = (room(0x0000_0001, 0), room(0x0000_0002, 1));
        let t0 = Instant::now();
        let mut queue: Vec<OnGpu> = Vec::new();
        drop(on_gpu_in(&Q, first.cell).until(|g| queue.push(g)));
        let shown = until_shown_in(&Q, second);
        assert_eq!(Q.lock().unwrap().cells(), vec![1, 2]);
        assert_eq!(lost_in(&Q, &path, "b"), vec![1, 2], "a loss with both held marks both");
        assert_eq!(read(&path, "b"), vec![1, 2]);
        let run = steady(Run::default(), first, t0, ms(16), t0 + SHOWN_SECS + ms(16));
        assert!(!shown.shown(run), "another visit's frames");
        queue.clear();
        assert_eq!(Q.lock().unwrap().cells(), vec![2], "the first room's queue done: the second still held");
        let later = t0 + Duration::from_secs(20);
        let run = steady(run, second, later, ms(16), later + SHOWN_SECS + ms(16));
        assert!(shown.shown(run));
        drop(shown);
        assert!(Q.lock().unwrap().cells().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The stretch: one visit's frames, begun again on another visit's draw (a travel into the
    /// same cell is another visit), kept once long enough.
    #[test]
    fn the_run_follows_one_visits_frames() {
        let (p, again) = (room(0x0010_3DF9, 0), room(0x0010_3DF9, 1));
        let t0 = Instant::now();
        assert_eq!(Run::default().after(None, Present::Own, t0), Run::default());
        assert_eq!(Run::default().after(Some(p), Present::Own, t0).stretch(p), Some((1, Duration::ZERO)));
        let three = steady(Run::default(), p, t0, ms(16), t0 + ms(32));
        let other = three.after(Some(again), Present::Own, t0 + ms(48));
        assert_eq!((other.stretch(p), other.stretch(again)), (None, Some((1, Duration::ZERO))), "another visit of the same cell");
        let full = steady(Run::default(), p, t0, ms(16), t0 + SHOWN_SECS + ms(32));
        assert_eq!(full.finished(), Some(p));
        let end = t0 + SHOWN_SECS + ms(48);
        assert_eq!(full.after(None, Present::Own, end), full, "no longer watched: kept");
        assert_eq!(full.after(Some(p), Present::Own, end + Duration::from_secs(60)), full, "kept, whatever comes after");
        assert!(full.shown(p) && !full.shown(again));
        assert_eq!(full.after(Some(again), Present::Own, end).stretch(again), Some((1, Duration::ZERO)));
    }

    /// The loss's line says why each room is marked: work on the queue, an admitted volume not yet
    /// shown, or work the queue said was done within the grace; a shown guard let go has no grace.
    #[test]
    fn the_loss_says_why_each_room_is_marked() {
        static Q: Mutex<Queued> = Mutex::new(Queued::new());
        let dir = scratch("why");
        let path = dir.join(FILE);
        let t0 = Instant::now();
        let queued = on_gpu_in(&Q, 1);
        let shown = until_shown_in(&Q, room(2, 0));
        on_gpu_in(&Q, 3).done_at(t0);
        {
            let q = Q.lock().unwrap();
            assert_eq!(q.lost_at(t0), vec![1, 2, 3]);
            assert_eq!([q.why(1), q.why(2), q.why(3)], [Noted::Queue, Noted::Shown, Noted::Done]);
        }
        assert_eq!(lost_in_at(&Q, &path, "b", t0), vec![1, 2, 3]);
        assert_eq!(read(&path, "b"), vec![1, 2, 3]);
        drop(shown); // its frames presented, or its visit left
        assert_eq!(Q.lock().unwrap().lost_at(t0), vec![1, 3], "the shown guard lets go at once, no grace");
        drop(queued);
        assert_eq!(Q.lock().unwrap().lost_at(t0), vec![3], "a queue guard dropped outright: at once too");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_queued_cells_count_each_guard() {
        let mut q = Queued::new();
        q.armed(5, Kind::Queue);
        q.armed(5, Kind::Queue);
        q.armed(7, Kind::Queue);
        assert_eq!(q.cells(), vec![5, 7], "each cell once");
        q.retired(5, Kind::Queue);
        assert_eq!(q.cells(), vec![5, 7], "one guard of 5 left");
        q.retired(5, Kind::Queue);
        q.retired(9, Kind::Queue);
        assert_eq!(q.cells(), vec![7]);
        // A cell held both ways: each guard lets go of its own kind alone.
        q.armed(7, Kind::Shown);
        assert!(q.on_queue(7));
        q.retired(7, Kind::Queue);
        assert_eq!(q.cells(), vec![7], "still held until shown");
        assert!(!q.on_queue(7), "admitted and not yet shown");
        q.retired(7, Kind::Queue);
        assert_eq!(q.cells(), vec![7], "a queue guard's release takes no shown guard");
        q.retired(7, Kind::Shown);
        assert!(q.cells().is_empty());
    }
}
