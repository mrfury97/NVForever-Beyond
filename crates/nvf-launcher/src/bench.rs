//! The launcher's Benchmark page (#5085): the command line it gives the engine's benchmark
//! driver (docs/design/benchmark-mode.md), the folders the results go to, the driver's lines
//! it shows, and the one or two runs a press of Run makes. No egui here, so all of it is
//! tested; the page itself is in `app.rs`.
//!
//! A press runs the New Vegas scenes and, when Tale of Two Wastelands is on in the load
//! order, then the TTW scenes, as two driver processes one after the other [design, #5085:
//! the engine runs one selection a process]. Each run names its own result folder.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, SystemTime};

/// The summary the driver writes into a run's folder once every scene finished.
pub const RESULT_FILE: &str = "benchmark.md";
/// The folder under NVForever's home that holds a folder per run (the driver's own default).
pub const RESULTS_DIR: &str = "benchmarks";
/// The other master the TTW scenes need beside `TaleOfTwoWastelands.esm` (engine
/// `benchmark::ttw_loaded`): without both, the driver skips every TTW scene.
pub const FO3_MASTER: &str = "Fallout3.esm";
/// A press's TTW run's folder: the New Vegas run's name with this after it.
const TTW_SUFFIX: &str = "-ttw";
/// The most of a summary the page reads; a real one is a few kilobytes.
const RESULT_CAP: u64 = 1 << 20;

/// Which stock scenes a run measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    /// The base game's scenes (`--benchmark default`).
    NewVegas,
    /// Tale of Two Wastelands' scenes (`--benchmark ttw`).
    Ttw,
}

impl Suite {
    /// The driver's selection.
    pub fn selection(self) -> &'static str {
        match self {
            Suite::NewVegas => "default",
            Suite::Ttw => "ttw",
        }
    }

    /// How many scenes the selection has (engine `benchmark/vanilla.toml`, `ttw.toml`).
    pub fn scenes(self) -> usize {
        match self {
            Suite::NewVegas => 8,
            Suite::Ttw => 3,
        }
    }

    /// The page's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Suite::NewVegas => "New Vegas",
            Suite::Ttw => "Tale of Two Wastelands",
        }
    }

    /// About how long a run takes, in whole minutes, rounded up. New Vegas [observed: stock
    /// suite 2's eight scenes (#5421) took 198 s from start to exit on an RTX 5070 Ti with a
    /// Ryzen 9 7945HX3D, 2026-12-04, with the launcher's command line, `--benchmark default
    /// --benchmark-presets vanilla`; the five of version 1 took 113 s there on 2026-12-02; a
    /// slower PC loads and draws longer]. TTW
    /// [hypothesis: three scenes of the same shape, each an 8 s warm-up, 10 to 16 s of route
    /// and its process's start and load; not measured, no TTW install].
    pub fn minutes(self) -> u64 {
        match self {
            Suite::NewVegas => 4,
            Suite::Ttw => 2,
        }
    }
}

/// The runs one press makes, in order: New Vegas, then TTW when it is on.
pub fn suites(ttw: bool) -> &'static [Suite] {
    if ttw {
        &[Suite::NewVegas, Suite::Ttw]
    } else {
        &[Suite::NewVegas]
    }
}

/// NVForever's two graphics presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Vanilla,
    Enhanced,
}

impl Preset {
    /// The engine's name (`--benchmark-presets`).
    pub fn arg(self) -> &'static str {
        match self {
            Preset::Vanilla => "vanilla",
            Preset::Enhanced => "enhanced",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::Vanilla => "Vanilla",
            Preset::Enhanced => "Enhanced",
        }
    }
}

/// A quality preset of the game folder that a fixed look can run at (engine
/// `--benchmark-quality`, quality.rs `PRESETS`; docs/design/benchmark-mode.md "Quality
/// presets"). The engine's Steam Deck preset is not offered on the page [design, #5085].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Low,
    Medium,
    High,
    VeryHigh,
}

impl Tier {
    /// The four, in the order the Quality preset row lists them.
    pub const ALL: [Tier; 4] = [Tier::Low, Tier::Medium, Tier::High, Tier::VeryHigh];

    /// The engine's value (`--benchmark-quality`).
    pub fn arg(self) -> &'static str {
        match self {
            Tier::Low => "low",
            Tier::Medium => "medium",
            Tier::High => "high",
            Tier::VeryHigh => "very-high",
        }
    }

    /// The name the game's Quality preset row shows (quality.rs `PRESETS`).
    pub fn label(self) -> &'static str {
        match self {
            Tier::Low => "Low",
            Tier::Medium => "Medium",
            Tier::High => "High",
            Tier::VeryHigh => "Very High",
        }
    }

    /// Its file in the game folder (quality.rs `PRESETS`), matched without case.
    pub fn file(self) -> &'static str {
        match self {
            Tier::Low => "low.ini",
            Tier::Medium => "medium.ini",
            Tier::High => "high.ini",
            Tier::VeryHigh => "VeryHigh.ini",
        }
    }
}

/// The engine's test aid for the preset files' folder (quality.rs `PRESETS_ENV`). The driver
/// gets the launcher's environment, so the page reads the same folder the driver will.
pub const QUALITY_ENV: &str = "NVF_PLAY_TEST_QUALITY_PRESETS";

/// The folder the driver reads the preset files from (quality.rs `preset_folder`): the test
/// aid's, else the game folder.
pub fn quality_folder(game_root: &Path) -> PathBuf {
    std::env::var_os(QUALITY_ENV).filter(|d| !d.is_empty()).map_or_else(|| game_root.to_path_buf(), PathBuf::from)
}

/// The tiers whose file is in `dir`, in [`Tier::ALL`]'s order. The driver still reads each
/// file and refuses one it cannot read or that sets no row, and the page then shows why.
pub fn tiers_in(dir: &Path) -> Vec<Tier> {
    Tier::ALL.into_iter().filter(|t| fnv_install::child_ci(dir, t.file()).is_some_and(|p| p.is_file())).collect()
}

/// The tier the page starts on: High when its file is there, else the nearest below it, else
/// Very High; none without files. Not the player's own Quality row: the fixed look is the
/// same on every PC [design, #5085].
pub fn default_tier(found: &[Tier]) -> Option<Tier> {
    [Tier::High, Tier::Medium, Tier::Low, Tier::VeryHigh].into_iter().find(|t| found.contains(t))
}

/// The tier a run uses: the one picked while its file is there, else [`default_tier`].
pub fn chosen_tier(picked: Option<Tier>, found: &[Tier]) -> Option<Tier> {
    picked.filter(|t| found.contains(t)).or_else(|| default_tier(found))
}

/// Where a run's look comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// A preset in the benchmark's own window: the same on every PC. With a quality preset of
    /// the game folder over it, when the folder has one.
    Fixed(Preset, Option<Tier>),
    /// The player's Graphics and Display rows of NVForever.ini, in the player's window.
    Mine,
}

impl Look {
    pub fn label(self) -> String {
        match self {
            Look::Fixed(p, None) => format!("Fixed look: {}", p.label()),
            Look::Fixed(p, Some(t)) => format!("Fixed look: {}, {} quality", p.label(), t.label()),
            Look::Mine => "My settings".to_string(),
        }
    }
}

/// A window size `WxH` as the engine reads one (`window_mode::parse_size`): either `x`,
/// spaces around the numbers, 320×240 to 16384×16384.
pub fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X'])?;
    let (w, h): (u32, u32) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    ((320..=16384).contains(&w) && (240..=16384).contains(&h)).then_some((w, h))
}

/// A switch as the game reads one (`nvf-play` `settings::parse_switch`).
fn switch_on(text: &str) -> bool {
    matches!(text.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

/// The window arguments of a "My settings" run, from the INI `ini` [design, #5085: the
/// player's own window, not the benchmark's 1280×800]. Full screen on (`[Settings]
/// borderless`): `--window borderless`, the display's own size. Else the window part of
/// `[Settings] resolution` (`<window>;<full screen>`) as `--size`. Neither: nothing, the
/// engine's default window, as on a first start.
pub fn window_args(ini: &str) -> Vec<String> {
    if fnv_install::ini_get(ini, "Settings", "borderless").is_some_and(|v| switch_on(&v)) {
        return vec!["--window".into(), "borderless".into()];
    }
    let resolution = fnv_install::ini_get(ini, "Settings", "resolution").unwrap_or_default();
    let window = resolution.split_once(';').map_or(resolution.as_str(), |(w, _)| w);
    match parse_size(window) {
        Some((w, h)) => vec!["--size".into(), format!("{w}x{h}")],
        None => Vec::new(),
    }
}

/// One run of the driver.
pub struct Request<'a> {
    pub suite: Suite,
    pub look: Look,
    /// [`window_args`] for a "My settings" run; not used by a fixed look.
    pub window: &'a [String],
    /// A folder that does not exist yet ([`out_dir`]): the driver makes it and refuses one
    /// that is there.
    pub out: &'a Path,
    /// The player ticked "Send the result": `--benchmark-upload`. The engine decides whether it
    /// can send (reports on for its consent version, its server) and says so in one
    /// `benchmark upload: …` line ([`upload_line`]).
    pub upload: bool,
}

impl Request<'_> {
    /// The driver's arguments. Never `--data` (the player's INI and load order hold, as on
    /// Play), never `--graphics` (it would win over every stored row), no
    /// `--benchmark-process` (each scene in a fresh process, the comparable default).
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["--benchmark".to_string(), self.suite.selection().to_string()];
        match self.look {
            Look::Fixed(p, tier) => {
                a.extend(["--benchmark-presets".to_string(), p.arg().to_string()]);
                if let Some(t) = tier {
                    a.extend(["--benchmark-quality".to_string(), t.arg().to_string()]);
                }
            }
            Look::Mine => {
                a.extend(["--benchmark-settings".to_string(), "stored".to_string()]);
                a.extend(self.window.iter().cloned());
            }
        }
        a.push("--benchmark-out".into());
        a.push(self.out.display().to_string());
        if self.upload {
            a.push("--benchmark-upload".into());
        }
        a
    }
}

/// The result folder of a press's run of `suite`: `<benchmarks>/<id>` for New Vegas and
/// `<benchmarks>/<id>-ttw` for TTW, so the page finds the two of one press together.
pub fn out_dir(benchmarks: &Path, id: &str, suite: Suite) -> PathBuf {
    match suite {
        Suite::NewVegas => benchmarks.join(id),
        Suite::Ttw => benchmarks.join(format!("{id}{TTW_SUFFIX}")),
    }
}

/// Start the driver: `exe` in its own folder with `args` and the enabled mod folders (as
/// `launch::spawn` gives them; the stock New Vegas scenes leave them out, TTW uses them).
/// Its stdout goes nowhere (the summary is in the folder); its stderr, which the scene
/// processes share, is read by a thread that passes on the `benchmark…` lines and reads
/// past the rest, so the pipe never fills.
pub fn spawn(exe: &Path, args: &[String], mod_layers: &[PathBuf]) -> std::io::Result<(Child, Receiver<String>)> {
    crate::launch::check_command_line(exe, args, mod_layers, cfg!(windows))?;
    let mut c = Command::new(exe);
    c.args(args);
    if mod_layers.is_empty() {
        c.arg("--no-mod-layers");
    } else {
        for layer in mod_layers {
            c.arg("--mod-layer");
            c.arg(layer);
        }
    }
    if let Some(dir) = exe.parent() {
        c.current_dir(dir);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let (tx, rx) = channel();
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(err);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        // The scenes' log lines need not be UTF-8.
                        let line = String::from_utf8_lossy(&buf);
                        let line = line.trim_end();
                        if keep_line(line) {
                            // The page gone: keep reading so the driver never blocks.
                            let _ = tx.send(line.to_string());
                        }
                    }
                }
            }
        });
    }
    Ok((child, rx))
}

/// Whether a line of the driver's stderr is the driver's own (`benchmark: …`,
/// `benchmark complete: …`) rather than a scene process's log line.
pub fn keep_line(line: &str) -> bool {
    line.starts_with("benchmark")
}

fn said(line: &str) -> Option<&str> {
    line.strip_prefix("benchmark: ")
}

/// The `<preset> / <scene ids>` of the driver's line before each scene process.
pub fn progress(line: &str) -> Option<&str> {
    let rest = said(line)?;
    let (preset, ids) = rest.split_once(" / ")?;
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    (word(preset) && !ids.trim().is_empty()).then_some(rest)
}

/// The driver's lines that say how it runs, not why it stopped: among them the quality preset
/// it found (`quality preset <name> from <folder>`).
fn notice(rest: &str) -> bool {
    ["graphics and display settings from ", "no engine home", "torture scenes ", "battle scenes ", "scene-folder scenes "].iter().any(|n| rest.starts_with(n))
        || rest.contains(" skipped. ")
        || rest.strip_prefix("quality preset ").is_some_and(|r| {
            // Only a preset's name before " from ": not a reason whose folder holds the word.
            Tier::ALL.iter().map(|t| t.label()).chain(["Steam Deck"]).any(|l| r.strip_prefix(l).is_some_and(|f| f.starts_with(" from ")))
        })
}

/// Why the run stopped, from the lines after the last progress line: a scene process's own
/// `benchmark: <reason>` (engine `benchmark::exit_status`) rather than the driver's
/// `<label> exited with …` that follows it; that one when the scene said nothing. Progress
/// lines and notices are never the reason.
pub fn failure(lines: &[String]) -> Option<&str> {
    let from = lines.iter().rposition(|l| progress(l).is_some()).map_or(0, |i| i + 1);
    let reasons: Vec<&str> = lines[from..].iter().filter_map(|l| said(l).filter(|rest| !notice(rest))).collect();
    reasons.iter().rev().find(|r| !r.contains(" exited with ")).or(reasons.last()).copied()
}

/// Whether `reason` is the driver failing to read a scene's capture (a hidden
/// `.<preset>-<scene>.json` in the run's folder `out`): the scene process ended without
/// writing it, which is what closing the benchmark's window does (benchmark-mode.md "Run
/// it"; the driver's `report::read_json` says `<path>: <error>`).
pub fn window_closed(reason: &str, out: &Path) -> bool {
    let Some(end) = reason.find(".json: ") else { return false };
    let file = Path::new(&reason[..end + ".json".len()]);
    let hidden = file.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
    hidden && file.parent().and_then(Path::file_name).is_some_and(|d| Some(d) == out.file_name())
}

/// The page's words for why a run stopped: the window closed in our words, else the
/// driver's reason.
pub fn stop_reason(reason: &str, out: &Path) -> String {
    if window_closed(reason, out) {
        "its window was closed before the scene finished".to_string()
    } else {
        reason.to_string()
    }
}

/// The scenes a run skipped and why (`benchmark: <id> skipped. <why>`, a TTW scene whose
/// masters are not in the load order).
pub fn skipped(lines: &[String]) -> Vec<(&str, &str)> {
    lines.iter().filter_map(|l| said(l)?.split_once(" skipped. ")).filter(|(id, _)| !id.contains(' ')).collect()
}

/// The message when every run of a press wrote its result: with the scenes it skipped, if any
/// (each reason said once), so a run of skipped scenes is not a plain "finished".
pub fn finished_message(skips: &[(String, String)]) -> String {
    if skips.is_empty() {
        return "Benchmark finished.".to_string();
    }
    let ids: Vec<&str> = skips.iter().map(|(id, _)| id.as_str()).collect();
    let mut why: Vec<&str> = Vec::new();
    for (_, w) in skips {
        let w = w.trim().trim_end_matches('.');
        if !why.contains(&w) {
            why.push(w);
        }
    }
    format!("Benchmark finished, but it skipped {}: {}.", ids.join(", "), why.join("; "))
}

/// How long a run that ended may wait for the last of its lines (the reader stops at the
/// pipe's end; a process left holding the pipe would keep it open).
pub const DRAIN: Duration = Duration::from_secs(1);

/// Whether an ended run is done reading its lines: the reader has stopped (`disconnected`),
/// or [`DRAIN`] has passed since it ended.
pub fn drained(disconnected: bool, since_end: Duration) -> bool {
    disconnected || since_end >= DRAIN
}

/// The engine's line on sending a run's result (`--benchmark-upload`, engine
/// `benchmark::upload::after_run`): sent with its reference, kept for a later start, or not
/// sent and why. The last one, as the driver prints one a run.
pub fn upload_line(lines: &[String]) -> Option<&str> {
    lines.iter().rev().find_map(|l| l.strip_prefix(UPLOAD_PREFIX)).map(str::trim)
}

/// The start of the engine's upload line.
const UPLOAD_PREFIX: &str = "benchmark upload: ";

/// What a press does after a run ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Start this run next.
    Run(Suite),
    /// Every run wrote its result.
    Finished,
    /// This run did not finish (it failed, or the player closed its window): the press ends
    /// and no later run is started.
    Stopped(Suite),
}

/// The runs of one press of Run and which one is going.
#[derive(Clone, Debug)]
pub struct Chain {
    suites: &'static [Suite],
    at: usize,
}

impl Chain {
    pub fn new(ttw: bool) -> Chain {
        Chain { suites: suites(ttw), at: 0 }
    }

    /// The run going now.
    pub fn suite(&self) -> Suite {
        self.suites[self.at.min(self.suites.len() - 1)]
    }

    /// The run going now (from 1) and how many the press has.
    pub fn position(&self) -> (usize, usize) {
        (self.at.min(self.suites.len() - 1) + 1, self.suites.len())
    }

    pub fn total(&self) -> usize {
        self.suites.len()
    }

    /// The run going now ended; `finished` when it wrote its result.
    pub fn ended(&mut self, finished: bool) -> Next {
        let suite = self.suite();
        if !finished {
            return Next::Stopped(suite);
        }
        self.at += 1;
        match self.suites.get(self.at) {
            Some(&next) => Next::Run(next),
            None => Next::Finished,
        }
    }
}

/// The page's line while a run goes: which run of the press (when it has two), what is
/// being measured and how long it has been going.
pub fn running_line(chain: &Chain, progress: Option<&str>, elapsed: Duration) -> String {
    let (at, of) = chain.position();
    let lead = if of > 1 { format!("Run {at} of {of}, {}", chain.suite().name()) } else { chain.suite().name().to_string() };
    let what = match progress {
        Some(p) => format!("measuring {p}…"),
        None => "starting…".to_string(),
    };
    format!("{lead}: {what}  {} min", elapsed.as_secs() / 60)
}

/// Why a run ended without its result when the driver said nothing: its exit.
pub fn exit_reason(code: Option<i32>, success: bool) -> String {
    match code {
        _ if success => "it ended without writing a result".to_string(),
        Some(c) if !(-255..=255).contains(&c) => format!("it ended with exit code 0x{:08X}", c as u32),
        Some(c) => format!("it ended with exit code {c}"),
        None => "it ended with no exit code".to_string(),
    }
}

/// The message when a press stops in `suite`'s run of a press of `total` runs. `kept`: the
/// run's folder when the driver made it (finished scenes stay there).
pub fn stopped_message(suite: Suite, total: usize, reason: &str, kept: Option<&Path>) -> String {
    let reason = reason.trim().trim_end_matches('.');
    let mut m = match (total > 1, suite) {
        (true, Suite::NewVegas) => format!("The benchmark stopped in its New Vegas run, so the Tale of Two Wastelands run was not started: {reason}."),
        (true, Suite::Ttw) => format!("The benchmark stopped in its Tale of Two Wastelands run (the New Vegas result is kept): {reason}."),
        (false, _) => format!("The benchmark stopped: {reason}."),
    };
    if let Some(dir) = kept {
        m.push_str(&format!(" Finished scenes are kept in {}.", dir.display()));
    }
    m
}

/// A run's result found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub suite: Suite,
    pub dir: PathBuf,
    /// When its summary was written.
    pub when: SystemTime,
}

fn found(dir: PathBuf) -> Option<Found> {
    let when = std::fs::metadata(dir.join(RESULT_FILE)).ok().filter(|m| m.is_file())?.modified().ok()?;
    let ttw = dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(TTW_SUFFIX));
    Some(Found { suite: if ttw { Suite::Ttw } else { Suite::NewVegas }, dir, when })
}

/// The newest press's results in `benchmarks`: the newest folder with a summary, and when it
/// is a TTW run, its press's New Vegas run before it. A folder without a summary (a run that
/// stopped) is passed over.
pub fn last_press(benchmarks: &Path) -> Vec<Found> {
    let Ok(rd) = std::fs::read_dir(benchmarks) else { return Vec::new() };
    let Some(newest) = rd.flatten().filter_map(|e| found(e.path())).max_by_key(|f| f.when) else { return Vec::new() };
    let partner = (newest.suite == Suite::Ttw)
        .then(|| newest.dir.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(TTW_SUFFIX)).map(|id| benchmarks.join(id)))
        .flatten()
        .and_then(found);
    partner.into_iter().chain([newest]).collect()
}

/// A run's summary, at most 1 MiB of it.
pub fn read_result(dir: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(dir.join(RESULT_FILE)).ok()?.take(RESULT_CAP).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// How long ago `when` was, in our own words.
pub fn age(now: SystemTime, when: SystemTime) -> String {
    let secs = now.duration_since(when).map_or(0, |d| d.as_secs());
    let plural = |n: u64, one: &str| if n == 1 { format!("1 {one} ago") } else { format!("{n} {one}s ago") };
    match secs {
        0..60 => "just now".to_string(),
        60..3600 => plural(secs / 60, "minute"),
        3600..86400 => plural(secs / 3600, "hour"),
        _ => plural(secs / 86400, "day"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out() -> PathBuf {
        PathBuf::from("home").join("benchmarks").join("id")
    }

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// #5085: a fixed look is the preset in the benchmark's window, for both suites; never
    /// `--data`, `--graphics` or `--benchmark-process`.
    #[test]
    fn args_fixed() {
        let o = out();
        let r = Request { suite: Suite::NewVegas, look: Look::Fixed(Preset::Vanilla, None), window: &strings(&["--size", "1920x1080"]), out: &o, upload: false };
        let mut want = strings(&["--benchmark", "default", "--benchmark-presets", "vanilla", "--benchmark-out"]);
        want.push(o.display().to_string());
        assert_eq!(r.args(), want);
        let r = Request { suite: Suite::Ttw, look: Look::Fixed(Preset::Enhanced, None), window: &[], out: &o, upload: false };
        let mut want = strings(&["--benchmark", "ttw", "--benchmark-presets", "enhanced", "--benchmark-out"]);
        want.push(o.display().to_string());
        assert_eq!(r.args(), want);
        for suite in [Suite::NewVegas, Suite::Ttw] {
            for look in [Look::Fixed(Preset::Vanilla, None), Look::Fixed(Preset::Enhanced, None), Look::Mine] {
                let a = Request { suite, look, window: &[], out: &o, upload: false }.args();
                assert!(a.iter().all(|x| x != "--data" && x != "--graphics" && x != "--benchmark-process"), "{a:?}");
            }
        }
    }

    /// #5085: `--benchmark-upload` only when the player chose it, for both suites and both
    /// looks; the rest of the line is the same.
    #[test]
    fn args_upload() {
        let o = out();
        for suite in [Suite::NewVegas, Suite::Ttw] {
            for look in [Look::Fixed(Preset::Vanilla, None), Look::Mine] {
                let without = Request { suite, look, window: &[], out: &o, upload: false }.args();
                let with = Request { suite, look, window: &[], out: &o, upload: true }.args();
                assert!(!without.iter().any(|a| a == "--benchmark-upload"), "{without:?}");
                assert_eq!(with.iter().filter(|a| *a == "--benchmark-upload").count(), 1, "{with:?}");
                assert_eq!(with[..with.len() - 1], without[..]);
            }
        }
    }

    /// #5085: "My settings" reads the INI's rows and keeps the player's window; no preset.
    #[test]
    fn args_mine() {
        let o = out();
        let window = strings(&["--window", "borderless"]);
        for suite in [Suite::NewVegas, Suite::Ttw] {
            let a = Request { suite, look: Look::Mine, window: &window, out: &o, upload: false }.args();
            let mut want = strings(&["--benchmark", suite.selection(), "--benchmark-settings", "stored", "--window", "borderless", "--benchmark-out"]);
            want.push(o.display().to_string());
            assert_eq!(a, want);
            assert!(!a.iter().any(|x| x == "--benchmark-presets"));
        }
        let a = Request { suite: Suite::NewVegas, look: Look::Mine, window: &[], out: &o, upload: false }.args();
        assert_eq!(&a[..4], ["--benchmark", "default", "--benchmark-settings", "stored"]);
        assert_eq!(a.len(), 6);
    }

    /// #5085: a fixed look with a quality preset ends its look part with the tier; without one
    /// the line is as before; "My settings" never gets one (the engine refuses it with stored
    /// settings).
    #[test]
    fn args_quality() {
        let o = out();
        for (tier, arg) in [(Tier::Low, "low"), (Tier::Medium, "medium"), (Tier::High, "high"), (Tier::VeryHigh, "very-high")] {
            let a = Request { suite: Suite::NewVegas, look: Look::Fixed(Preset::Vanilla, Some(tier)), window: &[], out: &o, upload: false }.args();
            let mut want = strings(&["--benchmark", "default", "--benchmark-presets", "vanilla", "--benchmark-quality", arg, "--benchmark-out"]);
            want.push(o.display().to_string());
            assert_eq!(a, want);
        }
        let without = Request { suite: Suite::Ttw, look: Look::Fixed(Preset::Enhanced, None), window: &[], out: &o, upload: false }.args();
        assert!(!without.iter().any(|a| a == "--benchmark-quality"), "{without:?}");
        let with = Request { suite: Suite::Ttw, look: Look::Fixed(Preset::Enhanced, Some(Tier::High)), window: &[], out: &o, upload: true }.args();
        assert_eq!(with.iter().filter(|a| *a == "--benchmark-quality").count(), 1, "{with:?}");
        assert!(with.ends_with(&["--benchmark-upload".to_string()]));
        let mine = Request { suite: Suite::NewVegas, look: Look::Mine, window: &[], out: &o, upload: false }.args();
        assert!(!mine.iter().any(|a| a == "--benchmark-quality"), "{mine:?}");

        assert_eq!(Look::Fixed(Preset::Vanilla, None).label(), "Fixed look: Vanilla");
        assert_eq!(Look::Fixed(Preset::Vanilla, Some(Tier::High)).label(), "Fixed look: Vanilla, High quality");
        assert_eq!(Look::Fixed(Preset::Enhanced, Some(Tier::VeryHigh)).label(), "Fixed look: Enhanced, Very High quality");
        assert_eq!(Look::Mine.label(), "My settings");
    }

    /// #5085: the tiers are the files in the folder, found without case; the page starts on
    /// High, else the nearest below, else Very High; a pick holds while its file is there.
    #[test]
    fn quality_tiers() {
        let dir = std::env::temp_dir().join(format!("nvf-bench-quality-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(tiers_in(&dir).is_empty(), "no folder");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(tiers_in(&dir).is_empty());
        std::fs::write(dir.join("LOW.INI"), "[Display]\n").unwrap();
        std::fs::write(dir.join("veryhigh.ini"), "[Display]\n").unwrap();
        // A folder by a file's name is not the file.
        std::fs::create_dir_all(dir.join("medium.ini")).unwrap();
        assert_eq!(tiers_in(&dir), [Tier::Low, Tier::VeryHigh]);
        std::fs::write(dir.join("High.ini"), "[Display]\n").unwrap();
        assert_eq!(tiers_in(&dir), [Tier::Low, Tier::High, Tier::VeryHigh]);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(default_tier(&Tier::ALL), Some(Tier::High));
        assert_eq!(default_tier(&[Tier::Low, Tier::Medium, Tier::VeryHigh]), Some(Tier::Medium));
        assert_eq!(default_tier(&[Tier::Low, Tier::VeryHigh]), Some(Tier::Low));
        assert_eq!(default_tier(&[Tier::VeryHigh]), Some(Tier::VeryHigh));
        assert_eq!(default_tier(&[]), None);
        assert_eq!(chosen_tier(None, &Tier::ALL), Some(Tier::High));
        assert_eq!(chosen_tier(Some(Tier::Low), &Tier::ALL), Some(Tier::Low));
        // The picked tier's file went (another game folder): the default of what is there.
        assert_eq!(chosen_tier(Some(Tier::VeryHigh), &[Tier::Low, Tier::High]), Some(Tier::High));
        assert_eq!(chosen_tier(Some(Tier::Low), &[]), None);
    }

    /// #5085: the driver's line naming the quality preset it found is a notice, never why a
    /// run stopped; its refusal of a missing file is the reason.
    #[test]
    fn quality_lines() {
        let lines = strings(&["benchmark: quality preset Very High from C:\\Games\\FNV", "benchmark: vanilla / goodsprings-day", "benchmark complete: C:\\b\\abc"]);
        assert_eq!(failure(&lines), None);
        assert_eq!(failure(&lines[..1]), None);
        assert_eq!(progress(&lines[0]), None);
        let refused = strings(&["benchmark: --benchmark-quality medium: medium.ini not found in C:\\Games\\FNV"]);
        assert_eq!(failure(&refused), Some("--benchmark-quality medium: medium.ini not found in C:\\Games\\FNV"));
        // Not the driver's line: a reason like any other.
        assert_eq!(failure(&strings(&["benchmark: quality preset Low not found in C:\\x"])), Some("quality preset Low not found in C:\\x"));
        // A reason whose folder has " from " in it is still a reason.
        let odd = "quality preset Low not found in D:\\Copied from old PC";
        assert_eq!(failure(&strings(&[format!("benchmark: {odd}").as_str()])), Some(odd));
        assert_eq!(failure(&strings(&["benchmark: quality preset Steam Deck from C:\\Games\\FNV"])), None);
    }

    /// #5085: the window of a "My settings" run, from the INI as the game keeps it.
    #[test]
    fn window_from_ini() {
        let ini = |rows: &str| format!("[Game]\nPath=F:\\FNV\n\n[Settings]\n{rows}\n");
        assert_eq!(window_args(&ini("resolution=1920x1080;desktop\nborderless=0")), ["--size", "1920x1080"]);
        assert_eq!(window_args(&ini("resolution=1600x900;2560x1440")), ["--size", "1600x900"]);
        assert_eq!(window_args(&ini("resolution=1920X1080")), ["--size", "1920x1080"]);
        assert_eq!(window_args(&ini("resolution= 1280 x 720 ;desktop")), ["--size", "1280x720"]);
        assert_eq!(window_args(&ini("resolution=1920x1080;desktop\nborderless=1")), ["--window", "borderless"]);
        assert_eq!(window_args(&ini("borderless=on")), ["--window", "borderless"]);
        for rows in ["resolution=Desktop", "resolution=abc", "resolution=100x100", "resolution=99999x1080", "", "borderless=0"] {
            assert!(window_args(&ini(rows)).is_empty(), "{rows}");
        }
        assert!(window_args("").is_empty());
        // Another section's row is not the window.
        assert!(window_args("[Launcher]\nresolution=1920x1080\nborderless=1\n").is_empty());
    }

    /// #5085: one press runs New Vegas, then TTW when it is on; each in a folder of its own.
    #[test]
    fn suites_and_folders() {
        assert_eq!(suites(false), [Suite::NewVegas]);
        assert_eq!(suites(true), [Suite::NewVegas, Suite::Ttw]);
        let b = Path::new("home").join("benchmarks");
        assert_eq!(out_dir(&b, "abc", Suite::NewVegas), b.join("abc"));
        assert_eq!(out_dir(&b, "abc", Suite::Ttw), b.join("abc-ttw"));
        assert_eq!((Suite::NewVegas.selection(), Suite::Ttw.selection()), ("default", "ttw"));
    }

    /// #5085: the chain goes on only after a run wrote its result, and stops at the first
    /// that did not.
    #[test]
    fn chain_stops_at_the_first_run_that_does_not_finish() {
        let mut c = Chain::new(false);
        assert_eq!((c.suite(), c.position()), (Suite::NewVegas, (1, 1)));
        assert_eq!(c.ended(true), Next::Finished);
        let mut c = Chain::new(false);
        assert_eq!(c.ended(false), Next::Stopped(Suite::NewVegas));

        let mut c = Chain::new(true);
        assert_eq!((c.suite(), c.position()), (Suite::NewVegas, (1, 2)));
        assert_eq!(c.ended(true), Next::Run(Suite::Ttw));
        assert_eq!((c.suite(), c.position()), (Suite::Ttw, (2, 2)));
        assert_eq!(c.ended(true), Next::Finished);

        // New Vegas stopped: TTW is never started.
        let mut c = Chain::new(true);
        assert_eq!(c.ended(false), Next::Stopped(Suite::NewVegas));
        assert_eq!(c.position(), (1, 2));

        let mut c = Chain::new(true);
        assert_eq!(c.ended(true), Next::Run(Suite::Ttw));
        assert_eq!(c.ended(false), Next::Stopped(Suite::Ttw));
    }

    #[test]
    fn lines_and_messages() {
        assert!(keep_line("benchmark: vanilla / goodsprings-day"));
        assert!(keep_line("benchmark complete: C:\\x"));
        assert!(!keep_line("2026-12-02T10:00:00.000Z  INFO nvforever::benchmark: start"));
        assert!(!keep_line("\u{1b}[2m2026-12-02\u{1b}[0m benchmark: x"));
        assert_eq!(progress("benchmark: vanilla / goodsprings-day"), Some("vanilla / goodsprings-day"));
        assert_eq!(progress("benchmark: enhanced / a, b"), Some("enhanced / a, b"));
        assert_eq!(progress("benchmark: graphics and display settings from /home/a / b.ini (read only)"), None);
        assert_eq!(progress("benchmark: vanilla-strip exited with exit code: 1"), None);
        assert_eq!(progress("benchmark complete: x / y"), None);

        let lines = strings(&[
            "benchmark: graphics and display settings from C:\\NVForever.ini (read only; a fresh install's where it holds none)",
            "benchmark: vanilla / goodsprings-day",
            "benchmark: the window closed",
            "benchmark: vanilla / strip",
            "benchmark: vanilla-strip exited with exit code: 1",
            "benchmark: ttw-dc-ruins skipped. TTW requires Fallout3.esm and TaleOfTwoWastelands.esm in the active load order",
        ]);
        // No scene reason after the last progress line: the driver's.
        assert_eq!(failure(&lines), Some("vanilla-strip exited with exit code: 1"));
        assert_eq!(failure(&lines[..2]), None);
        assert_eq!(failure(&strings(&["benchmark: vanilla / a", "benchmark complete: x"])), None);
        // The scene's own reason wins over the driver's line after it; a line before the last
        // progress line is not this scene's reason.
        let scene = strings(&[
            "benchmark: vanilla / a",
            "benchmark: old reason",
            "benchmark: vanilla / strip",
            "benchmark: benchmark start cell loading timed out",
            "benchmark: vanilla-strip exited with exit code: 1",
        ]);
        assert_eq!(failure(&scene), Some("benchmark start cell loading timed out"));
        // The driver's battle line (engine `benchmark::run`, the stock suite's battle scene,
        // #5421) says how it runs, before any progress line: never the reason.
        let battle = strings(&[
            "benchmark: battle scenes run one process each, in the play mode, with actors whatever --benchmark-actors says",
            "benchmark: no new output directory",
        ]);
        assert_eq!(failure(&battle), Some("no new output directory"));
        assert_eq!(failure(&battle[..1]), None);
        // So is the scene folder's (`--benchmark custom`, #5088).
        assert_eq!(failure(&strings(&["benchmark: scene-folder scenes run one process per scene"])), None);

        // The window closed: the scene wrote no capture, the driver could not read it.
        let out = Path::new("home").join("benchmarks").join("abc");
        let closed = format!("{}: The system cannot find the file specified. (os error 2)", out.join(".vanilla-goodsprings-day.json").display());
        let lines = vec!["benchmark: vanilla / goodsprings-day".to_string(), format!("benchmark: {closed}")];
        assert_eq!(failure(&lines), Some(closed.as_str()));
        assert!(window_closed(&closed, &out));
        assert_eq!(stop_reason(&closed, &out), "its window was closed before the scene finished");
        // Another run's folder, a file that is not hidden, or another reason: as the driver said.
        assert!(!window_closed(&closed, &out.with_file_name("other")));
        let plain = format!("{}: x", out.join("vanilla.json").display());
        assert!(!window_closed(&plain, &out));
        assert_eq!(stop_reason("a scene timed out", &out), "a scene timed out");

        // Skipped scenes are said at the end.
        let ttw = strings(&[
            "benchmark: vanilla / ttw-dc-ruins",
            "benchmark: ttw-dc-ruins skipped. TTW requires Fallout3.esm and TaleOfTwoWastelands.esm in the active load order",
            "benchmark: vanilla / ttw-megaton-night",
            "benchmark: ttw-megaton-night skipped. TTW requires Fallout3.esm and TaleOfTwoWastelands.esm in the active load order",
        ]);
        let skips: Vec<(String, String)> = skipped(&ttw).into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(skips.len(), 2);
        assert_eq!(finished_message(&[]), "Benchmark finished.");
        assert_eq!(
            finished_message(&skips),
            "Benchmark finished, but it skipped ttw-dc-ruins, ttw-megaton-night: TTW requires Fallout3.esm and TaleOfTwoWastelands.esm in the active load order."
        );
        assert!(skipped(&strings(&["benchmark: vanilla / a", "benchmark complete: x"])).is_empty());
        // The engine's upload line, the last of a run.
        let up = strings(&[
            "benchmark: vanilla / goodsprings-day",
            "benchmark complete: C:\\b\\abc",
            "benchmark upload: sent to https://example.invalid, reference B-1234; a copy is in C:\\r\\sent\\benchmark-1.json",
        ]);
        assert_eq!(upload_line(&up), Some("sent to https://example.invalid, reference B-1234; a copy is in C:\\r\\sent\\benchmark-1.json"));
        assert_eq!(upload_line(&up[..2]), None);
        assert_eq!(upload_line(&strings(&["benchmark upload: not sent: uploads need reports turned on"])), Some("not sent: uploads need reports turned on"));
        // Neither a progress line nor a stop reason.
        assert_eq!(progress(&up[2]), None);
        assert_eq!(failure(&up), None);
        assert!(!drained(false, Duration::from_millis(200)) && drained(true, Duration::ZERO) && drained(false, DRAIN));

        let c = Chain::new(true);
        assert_eq!(running_line(&c, Some("vanilla / goodsprings-day"), Duration::from_secs(130)), "Run 1 of 2, New Vegas: measuring vanilla / goodsprings-day…  2 min");
        assert_eq!(running_line(&Chain::new(false), None, Duration::from_secs(5)), "New Vegas: starting…  0 min");

        assert_eq!(stopped_message(Suite::NewVegas, 1, "a scene timed out.", None), "The benchmark stopped: a scene timed out.");
        let m = stopped_message(Suite::NewVegas, 2, "x", Some(Path::new("d")));
        assert!(m.contains("New Vegas run, so the Tale of Two Wastelands run was not started: x.") && m.ends_with("kept in d."), "{m}");
        assert!(stopped_message(Suite::Ttw, 2, "x", None).contains("the New Vegas result is kept"));
        assert!(!stopped_message(Suite::NewVegas, 1, "x", None).contains("Tale of Two"));
        assert_eq!(exit_reason(Some(1), false), "it ended with exit code 1");
        assert_eq!(exit_reason(Some(-1073741819), false), "it ended with exit code 0xC0000005");
        assert_eq!(exit_reason(Some(0), true), "it ended without writing a result");

        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(age(t, t), "just now");
        assert_eq!(age(t + Duration::from_secs(60), t), "1 minute ago");
        assert_eq!(age(t + Duration::from_secs(7300), t), "2 hours ago");
        assert_eq!(age(t + Duration::from_secs(3 * 86400), t), "3 days ago");
        assert_eq!(age(t, t + Duration::from_secs(9)), "just now");
    }

    /// #5085: the result card shows the newest press: one run, or New Vegas and TTW together;
    /// a run that stopped (no summary) is passed over.
    #[test]
    fn last_press_on_disk() {
        let root = std::env::temp_dir().join(format!("nvf-bench-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&root);
        let b = root.join(RESULTS_DIR);
        assert!(last_press(&b).is_empty());
        let write = |name: &str, md: bool| {
            let d = b.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if md {
                std::fs::write(d.join(RESULT_FILE), format!("# {name}\n")).unwrap();
            }
            // Distinct modified times, oldest first.
            std::thread::sleep(Duration::from_millis(30));
            d
        };
        let older = write("older", true);
        assert_eq!(last_press(&b).iter().map(|f| (&f.dir, f.suite)).collect::<Vec<_>>(), [(&older, Suite::NewVegas)]);
        let nv = write("press", true);
        write("stopped", false);
        let found = last_press(&b);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].dir, nv);
        let ttw = write("press-ttw", true);
        let found = last_press(&b);
        assert_eq!(found.iter().map(|f| (&f.dir, f.suite)).collect::<Vec<_>>(), [(&nv, Suite::NewVegas), (&ttw, Suite::Ttw)]);
        assert_eq!(read_result(&ttw).as_deref(), Some("# press-ttw\n"));
        // A newer New Vegas run alone (its TTW run stopped): only it.
        let alone = write("alone", true);
        write("alone-ttw", false);
        let found = last_press(&b);
        assert_eq!(found.iter().map(|f| &f.dir).collect::<Vec<_>>(), [&alone]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The engine still takes what this module gives it and says what it reads. A renamed
    /// flag, preset, suite, line or INI row fails here.
    #[test]
    fn engine_still_takes_these() {
        let engine = concat!(env!("CARGO_MANIFEST_DIR"), "/../../engine/");
        let read = |p: &str| std::fs::read_to_string(format!("{engine}{p}")).unwrap_or_else(|e| panic!("{p}: {e}")).replace("\r\n", "\n");
        let main = read("nvforever/src/main.rs");
        for flag in ["benchmark: Option<String>", "#[arg(long = \"mod-layer\")]\n    mod_layers: Vec<PathBuf>","window: window_mode::WindowChoice,", "benchmark_presets: Vec<graphics::Preset>", "benchmark_out: Option<PathBuf>", "benchmark_settings: Option<benchmark::SettingsSource>", "#[arg(long, default_value = \"1280x800\")]"] {
            assert!(main.contains(flag), "main.rs: {flag}");
        }
        let bench = read("nvforever/src/benchmark/mod.rs");
        for s in [
            "Preset::Vanilla => \"vanilla\"",
            "Preset::Enhanced => \"enhanced\"",
            "\"ttw\" | ",
            "fn ttw_loaded(",
            "[\"Fallout3.esm\", \"TaleOfTwoWastelands.esm\"]",
            "    Stored,",
            "eprintln!(\"benchmark: {name} / {}\", ids.join(\", \"))",
            "eprintln!(\"benchmark complete: {}\", out.display())",
            "\"benchmark: graphics and display settings from {}",
            "eprintln!(\"benchmark: {} skipped. {TTW_REQUIRED}\", scene.scene.id)",
            "out.join(\"benchmark.md\")",
            ".join(\"benchmarks\")",
            "benchmark requires a new output directory",
        ] {
            assert!(bench.contains(s), "benchmark/mod.rs: {s}");
        }
        assert!(read("nvforever/src/benchmark/path.rs").contains("matches!(selection, \"default\" | \"all\" | \"torture\")"));
        assert!(read("nvforever/src/benchmark/report.rs").contains("File::open(path).map_err(|e| format!(\"{}: {e}\", path.display()))"));
        assert!(bench.contains("report::read_json(&scene.report)?") && bench.contains("report: out.join(format!(\".{}.json\", stem(scene)))"));
        // --benchmark-upload, after the summary, and its one line.
        assert!(main.contains("benchmark_upload: bool"));
        let after = bench.split_once("eprintln!(\"benchmark complete: {}\", out.display())").map(|(_, a)| a).unwrap_or_default();
        assert!(after.contains("if args.benchmark_upload {"));
        let upload = read("nvforever/src/benchmark/upload.rs");
        assert!(upload.contains("eprintln!(\"{}\", upload(report") && upload.contains("format!(\"benchmark upload: not sent: {why}\")"));
        let line = read("nvforever/src/reports/bench_upload.rs");
        assert!(line.contains("format!(\"benchmark upload: sent to {endpoint}, reference {r}\")") && line.contains("format!(\"benchmark upload: not sent to {endpoint} ({})\", a.why)"));
        assert_eq!(UPLOAD_PREFIX, "benchmark upload: ");
        assert!(read("nvforever/src/benchmark/runtime.rs").contains("eprintln!(\"benchmark: {e}\")"));
        for (file, suite) in [("vanilla.toml", Suite::NewVegas), ("ttw.toml", Suite::Ttw)] {
            let text = read(&format!("nvforever/src/benchmark/{file}"));
            assert_eq!(text.lines().filter(|l| l.trim() == "[[scenes]]").count(), suite.scenes(), "{file}");
        }
        let settings = read("nvforever/src/settings.rs");
        for row in ["(\"resolution\", \"the window is the benchmark's own (--size)\")", "(\"borderless\", \"the window is the benchmark's own (--size)\")"] {
            assert!(settings.contains(row), "settings.rs: {row}");
        }
        assert!(settings.contains("key: \"resolution\"") && settings.contains("key: \"borderless\""));
        let window = read("nvforever/src/window_mode.rs");
        assert!(window.contains("format!(\"{};{full}\", world.resource::<Args>().size)"));
        assert!(window.contains("split_once(['x', 'X'])") && window.contains("s.x >= 320 && s.y >= 240 && s.x <= 16384 && s.y <= 16384"));
        assert!(window.contains("Borderless"));
        let play = read("nvf-play/src/settings.rs");
        // The words a switch reads as on are the layout crate's since the launcher reads them
        // too (`nvf_settings_layout::parse_switch`); nvf-play hands its own `parse_switch` on to it.
        let layout = read("../crates/nvf-settings-layout/src/lib.rs");
        assert!(play.contains("pub const SECTION: &str = \"Settings\";") && play.contains("nvf_settings_layout::parse_switch(v)"));
        assert!(layout.contains("\"1\" | \"true\" | \"on\" | \"yes\" => Some(true)"));
    }

    /// The engine still takes each tier the page offers, under the same name and file, from the
    /// same folder, and says so in the line the page treats as a notice. A renamed value,
    /// label, file or line fails here.
    #[test]
    fn engine_still_takes_these_tiers() {
        let engine = concat!(env!("CARGO_MANIFEST_DIR"), "/../../engine/");
        let read = |p: &str| std::fs::read_to_string(format!("{engine}{p}")).unwrap_or_else(|e| panic!("{p}: {e}")).replace("\r\n", "\n");
        assert!(read("nvforever/src/main.rs").contains("benchmark_quality: Option<benchmark::QualityArg>,"));
        let bench = read("nvforever/src/benchmark/mod.rs");
        assert!(bench.contains("#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]\npub(crate) enum QualityArg {"));
        for (i, t) in Tier::ALL.into_iter().enumerate() {
            let variant = format!("{t:?}");
            assert!(bench.contains(&format!("Self::{variant} => \"{}\",", t.arg())), "QualityArg::arg: {variant}");
            assert!(bench.contains(&format!("Self::{variant} => crate::quality::PRESETS[{i}].0,")), "QualityArg::label: {variant}");
        }
        assert!(bench.contains("\"benchmark: quality preset {} from {}\","));
        assert!(bench.contains("&crate::quality::preset_folder(&install.root),"));
        let quality = read("nvforever/src/quality.rs");
        let presets: Vec<String> = Tier::ALL.iter().map(|t| format!("(\"{}\", \"{}\")", t.label(), t.file())).collect();
        assert!(quality.contains(&format!("pub const PRESETS: [(&str, &str); 4] = [{}];", presets.join(", "))), "quality.rs PRESETS");
        assert!(quality.contains(&format!("pub const PRESETS_ENV: &str = \"{QUALITY_ENV}\";")));
        assert!(quality.contains("pub fn preset_folder(root: &Path) -> PathBuf {\n    aid_folder().unwrap_or_else(|| root.to_path_buf())"));
        assert!(quality.contains("std::env::var_os(PRESETS_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)"));
        assert!(quality.contains("fnv_install::child_ci(dir, file).filter(|p| p.is_file())"));
    }
}
