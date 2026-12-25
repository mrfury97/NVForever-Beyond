//! JIP LN's Script Runner (docs/spec-notes/ext-script-runner.md): script files a mod
//! ships under `Data\NVSE\plugins\scripts\` with no plugin, each run at the moment its
//! file name's prefix names [documented: GECK wiki RegisterSRScript]. A file is a bare
//! script body, statements and inline declarations without `scn` or `Begin` [observed:
//! the 203 files of the owner's mod lists, ext-script-runner.md §1]; it is compiled as a
//! result script is ([`Game::compile_statements`]), once per game, and runs with
//! temporary locals, so its arrays are not freed when it ends [documented: Ar Null,
//! "Should be called on all arrays that were created from Script Runner"].
//!
//! The engine calls [`Game::run_script_runner`] at each moment (`nvf-play` script.rs):
//! [`Moment::Restart`] when the runtime is made, then [`Moment::Load`] after a save's
//! LoadGame events or [`Moment::NewGame`] on the first frame of a run without one (after
//! the main menu's New Game; not behind the main menu, #1548), and [`Moment::Exit`]
//! (via [`Game::run_exit_scripts`]) once when the run exits (`AppExit` in `Last`, before
//! process teardown so cached mod INI/JSON writes flush to disk). A load while playing
//! starts a new run in NVForever, so Restart comes again after every load, as
//! GetGameRestarted does.

use crate::game::{Game, RunCtx};
use crate::data::Compiled;
use fnv_script::vm::XVal;
use std::collections::HashMap;

/// Where CompileScript reads user-defined functions from.
pub const UDF_FOLDER: &str = "nvse\\user_defined_functions";

/// The folder under Data the files are read from [documented: RegisterSRScript, "relative
/// to ..\Data\NVSE\plugins\scripts\"].
pub const FOLDER: &str = "nvse\\plugins\\scripts";

/// Step budget for one-shot Script Runner files (`gr_`, `gl_`, `gn_`, `ln_`, `gx_`)
/// [design: startup/load scripts routinely iterate all 30,000–60,000+ loaded `CELL`,
/// `LIGH`, or item forms in a single finite loop (~160k–1.5M+ VM statements on FNV/TTW),
/// exceeding the 100,000-statement per-frame guard while still bounding runaway infinite
/// loops cleanly].
pub const SCRIPT_RUNNER_MAX_STEPS: u64 = 5_000_000;

/// A file that takes this long to compile and run is named in the log [engineering choice:
/// 219 files of Nuclear Sunset held the loading screen ~80 s on 2026-11-25 (log
/// nvforever-20261125-142835-8120.log), most well under this].
const SLOW_FILE_MS: u128 = 250;

/// When the files run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// The game started (the runtime was made), before any save is in place.
    Restart,
    /// A run that starts without a save.
    NewGame,
    /// A save was loaded.
    Load,
    /// The game is exiting (`gx_` files).
    Exit,
}

impl Moment {
    pub fn name(self) -> &'static str {
        match self {
            Moment::Restart => "game restart",
            Moment::NewGame => "new game",
            Moment::Load => "game load",
            Moment::Exit => "game exit",
        }
    }
}

/// A file name's prefix, which says when it runs (ext-script-runner.md §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    /// `gr_`: game restart [documented: RegisterSRScript, "Game Restart ('gr_' prefix)";
    /// InitExtraMiscStat, a plugin's MenuMode 4 block (the main menu) is a gr_ file's].
    Restart,
    /// `gl_`: a save loaded [hypothesis: the name; the files' own uses, ext-script-runner.md §2].
    Load,
    /// `gn_`: a new game [hypothesis: as gl_].
    NewGame,
    /// `ln_`: a save loaded or a new game [hypothesis: as gl_; the files guard work they
    /// should do once with a flag of their own].
    LoadOrNew,
    /// `gx_`: game exit [hypothesis: MCM Extender's file says "on game exit"; no extender
    /// DLL/source consulted] (ext-script-runner.md §2).
    Exit,
}

impl Prefix {
    /// The prefix of a file name, any case; `None` for a name without a known one.
    pub fn of(file_name: &str) -> Option<Prefix> {
        let n = file_name.to_ascii_lowercase();
        let p = n.get(..3)?;
        Some(match p {
            "gr_" => Prefix::Restart,
            "gl_" => Prefix::Load,
            "gn_" => Prefix::NewGame,
            "ln_" => Prefix::LoadOrNew,
            "gx_" => Prefix::Exit,
            _ => return None,
        })
    }

    pub fn runs_at(self, m: Moment) -> bool {
        matches!(
            (self, m),
            (Prefix::Restart, Moment::Restart)
                | (Prefix::Load, Moment::Load)
                | (Prefix::NewGame, Moment::NewGame)
                | (Prefix::LoadOrNew, Moment::Load | Moment::NewGame)
                | (Prefix::Exit, Moment::Exit)
        )
    }
}

/// One file: its path under [`FOLDER`] as listed (or as RegisterSRScript gave it) and its
/// prefix.
#[derive(Debug, Clone)]
struct SrFile {
    path: String,
    prefix: Prefix,
}

/// One user-defined-function file compiled without running (`Game::compile_udf_files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdfRow {
    pub path: String,
    /// The functions it calls that nothing knows, or what the compiler said.
    pub result: Result<Vec<String>, String>,
}

/// What one file did at a moment, for the engine's log and the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrRun {
    pub path: String,
    /// `Ok(())` when it ran to its end; else what the compiler or the script said.
    pub result: Result<(), String>,
}

/// The Script Runner's state for a game.
#[derive(Default)]
pub struct SrState<'a> {
    /// The folder's files, read once (`None` until then), then the registered ones.
    files: Option<Vec<SrFile>>,
    /// The files RegisterSRScript added; they last for the session.
    registered: Vec<SrFile>,
    /// Each file's unit by lower-case path, or why it did not compile.
    units: HashMap<String, Result<&'a Compiled, String>>,
    /// The moment whose files are running.
    running: Option<Moment>,
    /// Whether `Moment::Exit` (`gx_`) files have already run for this game instance [design:
    /// repeated exit signals must not execute exit scripts twice].
    exit_ran: bool,
    /// While files run: each extender function's calls and time in µs (`Game::ext_call`),
    /// named in the log after the moment's files so a slow call can be found.
    pub(crate) call_times: HashMap<String, (u32, u128)>,
}

impl SrState<'_> {
    /// Whether files are running now (`Game::ext_call` keeps time only then).
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn take_registered(&mut self) -> Vec<String> {
        std::mem::take(&mut self.registered).into_iter().map(|f| f.path).collect()
    }

    pub(crate) fn put_registered(&mut self, paths: Vec<String>) {
        self.registered = paths.into_iter().filter_map(|path| Some(SrFile { prefix: Prefix::of(file_name(&path))?, path })).collect();
    }
}

/// Realtime Pip-Boy Map's Script Runner file [documented: Realtime Pip-Boy Map, installed
/// `Data\NVSE\plugins\scripts\ln_RealtimePipBoyMap.txt`; no DLL or source code consulted].
const REALTIME_PIP_BOY_MAP: &str = "ln_RealtimePipBoyMap.txt";

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

impl<'a> Game<'a> {
    /// Run the Script Runner files of `m`: first the folder's matching `ln_` files, then
    /// its other matching files, case-insensitive by name within each group. Then run
    /// the registered ones in the order
    /// they were registered; a file registered while the Restart files run, with the gr_
    /// prefix, runs after them [hypothesis]. A file that does not compile is skipped and
    /// traced (`Skipped`), as are the errors of one that runs; nothing here stops the game.
    ///
    /// [`Moment::Exit`] is idempotent per [`Game`] instance and returns immediately with no
    /// work when no `gx_` files are discovered or registered [design].
    pub fn run_script_runner(&mut self, m: Moment) -> Vec<SrRun> {
        if m == Moment::Exit {
            if self.sr.exit_ran {
                return Vec::new();
            }
            self.sr.exit_ran = true;
        }
        self.sr_list();
        if !self.sr_has_files_for(m) {
            return Vec::new();
        }
        let mut listed: Vec<_> = self.sr.files.iter().flatten()
            .filter(|f| f.prefix.runs_at(m)).cloned().collect();
        // The list is already alphabetical. Stable sorting moves ln_ ahead of gn_/gl_.
        listed.sort_by_key(|f| f.prefix != Prefix::LoadOrNew);
        let mut listed = listed.into_iter();
        self.sr.running = Some(m);
        let mut runs = Vec::new();
        let mut i = 0;
        loop {
            let file = listed.next().or_else(|| {
                let file = self.sr.registered.get(i).cloned();
                i += 1;
                file
            });
            let Some(file) = file else { break };
            if !file.prefix.runs_at(m) {
                continue;
            }
            if crate::mcm_shim::should_suppress_scriptrunner_file(self.cfg.native_mcm, &file.path) {
                continue;
            }
            if let Some(why) = self.sr_withheld(&file.path) {
                self.emit(crate::trace::EventKind::Skipped { unit: format!("Script Runner {}", file.path), what: why.into() });
                runs.push(SrRun { path: file.path, result: Err(why.into()) });
                continue;
            }
            let started = std::time::Instant::now();
            let unit = self.sr_unit(&file.path);
            let compiled = started.elapsed();
            let result = unit.and_then(|unit| {
                if self.run_statements(unit, RunCtx::default()) {
                    Ok(())
                } else {
                    Err("the script stopped on an error".into())
                }
            });
            // A slow file holds the loading screen (Nuclear Sunset has 219 of them): name it.
            let took = started.elapsed();
            if took.as_millis() >= SLOW_FILE_MS {
                tracing::info!("script runner: {} took {} ms ({} ms to read and compile)", file.path, took.as_millis(), compiled.as_millis());
            }
            if let Err(e) = &result {
                self.emit(crate::trace::EventKind::Skipped { unit: format!("Script Runner {}", file.path), what: e.clone() });
            }
            runs.push(SrRun { path: file.path, result });
        }
        self.sr.running = None;
        let mut calls: Vec<_> = std::mem::take(&mut self.sr.call_times).into_iter().collect();
        calls.sort_by_key(|c| std::cmp::Reverse(c.1 .1));
        let top: Vec<String> = calls.iter().take(8).filter(|(_, (_, us))| *us >= 50_000).map(|(n, (c, us))| format!("{n} {c}x {} ms", us / 1000)).collect();
        if !top.is_empty() {
            tracing::info!("script runner: {} files' slowest functions: {}", m.name(), top.join(", "));
        }
        runs
    }

    /// Run the Script Runner exit files (`gx_*.txt`) once on game shutdown.
    ///
    /// Repeated calls on the same [`Game`] instance are a no-op, and runs with no `gx_`
    /// files return an empty list with no script execution [design].
    pub fn run_exit_scripts(&mut self) -> Vec<SrRun> {
        self.run_script_runner(Moment::Exit)
    }

    /// Why a file is left unrun, when it is: Realtime Pip-Boy Map's file while this tree
    /// withheld the window override it is written for
    /// ([`crate::ui_loading::realtime_pip_boy_map_withheld`]) [design].
    fn sr_withheld(&self, path: &str) -> Option<&'static str> {
        (file_name(path).eq_ignore_ascii_case(REALTIME_PIP_BOY_MAP) && crate::ui_loading::realtime_pip_boy_map_withheld(&self.ui_tree))
            .then_some("Realtime Pip-Boy Map's Modern Minimap override is withheld (Depth Resolve unavailable)")
    }

    /// Whether any discovered or registered Script Runner file matches `m`.
    fn sr_has_files_for(&self, m: Moment) -> bool {
        self.sr.files.iter().flatten().chain(&self.sr.registered).any(|f| f.prefix.runs_at(m))
    }

    /// Compile every file of the folder without running one (`fnvtool ext script-runner`):
    /// each file with `Ok` or what the compiler said.
    pub fn compile_script_runner(&mut self) -> Vec<SrRun> {
        self.sr_list();
        let files: Vec<String> = self.sr.files.iter().flatten().map(|f| f.path.clone()).collect();
        files.into_iter().map(|path| SrRun { result: self.sr_unit(&path).map(|_| ()), path }).collect()
    }

    /// Compile every loose file under `nvse\user_defined_functions` as CompileScript does,
    /// without running any (`fnvtool ext script-runner --udf`): each file with the
    /// functions it calls that nothing knows, or what the compiler said.
    pub fn compile_udf_files(&mut self) -> Vec<UdfRow> {
        let mut rows = Vec::new();
        for rel in crate::mod_files::files_under(UDF_FOLDER) {
            let Some(bytes) = crate::mod_files::read_data_file(&format!("{UDF_FOLDER}\\{rel}")) else {
                rows.push(UdfRow { path: rel, result: Err("the file could not be read".into()) });
                continue;
            };
            let src = std::str::from_utf8(&bytes).map_or_else(|_| fnv_util::text::decode(&bytes), str::to_owned);
            let result = self.compile_statements(&src, &format!("UDF\\{rel}"), "UDF").map(|(_, warnings)| {
                let mut unknown: Vec<String> = Vec::new();
                for w in warnings {
                    if let Some(n) = w.strip_prefix("unknown function: ") {
                        if !unknown.iter().any(|u| u.eq_ignore_ascii_case(n)) {
                            unknown.push(n.to_string());
                        }
                    }
                }
                unknown
            });
            rows.push(UdfRow { path: rel, result });
        }
        rows
    }

    /// The folder's files with a known prefix, by name, read once a game.
    fn sr_list(&mut self) {
        if self.sr.files.is_none() {
            let mut files: Vec<SrFile> = crate::mod_files::data_files(FOLDER)
                .into_iter()
                .filter(|(n, _)| n.to_ascii_lowercase().ends_with(".txt"))
                .filter_map(|(n, _)| Some(SrFile { prefix: Prefix::of(&n)?, path: n }))
                .collect();
            files.sort_by_key(|f| f.path.to_ascii_lowercase());
            self.sr.files = Some(files);
        }
    }

    /// The unit of a file under [`FOLDER`], compiled the first time it is asked for.
    fn sr_unit(&mut self, path: &str) -> Result<&'a Compiled, String> {
        let key = path.to_ascii_lowercase();
        if let Some(u) = self.sr.units.get(&key) {
            return u.clone();
        }
        let u = match crate::mod_files::read_data_file(&format!("{FOLDER}\\{path}")) {
            // UTF-8 when it is, else 8-bit text in this run's code page, as CompileScript's.
            Some(bytes) => {
                let src = std::str::from_utf8(&bytes).map_or_else(|_| fnv_util::text::decode(&bytes), str::to_owned);
                self.compile_statements(&src, &format!("ScriptRunner\\{path}"), "SR").map(|(unit, warnings)| {
                    // The names the compiler added are one line a file (each at debug);
                    // every other warning its own WARN line.
                    let added = AddedNames::of(&warnings);
                    for warning in &warnings {
                        if AddedNames::is_added(warning) {
                            tracing::debug!(script = path, %warning, "script runner: compilation warning");
                        } else {
                            tracing::warn!(script = path, %warning, "script runner: compilation warning");
                        }
                    }
                    if let Some(summary) = added.summary() {
                        tracing::info!(script = path, %summary, "script runner: names the compiler added");
                    }
                    unit
                })
            }
            None => Err("the file could not be read".into()),
        };
        self.sr.units.insert(key, u.clone());
        u
    }

    /// RegisterSRScript `path` (`crate::nvse` dispatch): 1 when the file under [`FOLDER`]
    /// is read and compiles and no file of that name is registered yet, else 0; only
    /// while the Restart files run, else nothing happens [documented: RegisterSRScript].
    /// The path must name a subfolder [documented: "must include at least one
    /// subfolder"] and the file a known prefix [hypothesis: a file no moment runs is
    /// refused].
    fn register_sr_script(&mut self, path: &str) -> bool {
        if self.sr.running != Some(Moment::Restart) {
            return false;
        }
        let path = path.replace('/', "\\").trim_start_matches('\\').to_string();
        if !path.contains('\\') || path.split('\\').any(|c| c.is_empty() || c == "." || c == "..") {
            return false;
        }
        let Some(prefix) = Prefix::of(file_name(&path)) else { return false };
        let name = file_name(&path).to_ascii_lowercase();
        // "A file with the same name was already registered" [documented].
        if self.sr.registered.iter().any(|f| file_name(&f.path).eq_ignore_ascii_case(&name)) {
            return false;
        }
        if self.sr_unit(&path).is_err() {
            return false;
        }
        self.sr.registered.push(SrFile { path, prefix });
        true
    }
}

/// The compiler's notes that a file's source used a name it then added: a reference
/// ("reference added: Form(N) as Name") or a variable ("variable added: name"), as
/// `Game::compile_statements` words them. script-compiler.md §6 counts them as warnings,
/// and its 2026-11-17 note calls them informational, not faults of the file
/// [documented: docs/spec-notes/script-compiler.md]. One log line a file gives their
/// counts and first names [design: about 5,300 such WARN lines at one 300+ plugin list's
/// start hid the other warnings, observed in that run's log].
#[derive(Debug, Default, PartialEq)]
struct AddedNames<'w> {
    refs: Vec<&'w str>,
    vars: Vec<&'w str>,
}

/// How many names of each kind the line shows [design].
const ADDED_SHOWN: usize = 3;
const REF_ADDED: &str = "reference added: ";
const VAR_ADDED: &str = "variable added: ";

impl<'w> AddedNames<'w> {
    fn is_added(warning: &str) -> bool {
        warning.starts_with(REF_ADDED) || warning.starts_with(VAR_ADDED)
    }

    fn of(warnings: &'w [String]) -> Self {
        let mut out = Self::default();
        for w in warnings {
            if let Some(r) = w.strip_prefix(REF_ADDED) {
                out.refs.push(r);
            } else if let Some(v) = w.strip_prefix(VAR_ADDED) {
                out.vars.push(v);
            }
        }
        out
    }

    /// "2 references added (Form(20) as player, ...), 1 variable added (x)", the kinds
    /// with none left out; `None` with neither.
    fn summary(&self) -> Option<String> {
        let part = |names: &[&str], one: &str, many: &str| -> Option<String> {
            if names.is_empty() {
                return None;
            }
            let mut shown = names.iter().take(ADDED_SHOWN).copied().collect::<Vec<_>>().join(", ");
            if names.len() > ADDED_SHOWN {
                shown.push_str(", ...");
            }
            Some(format!("{} {} added ({shown})", names.len(), if names.len() == 1 { one } else { many }))
        };
        let parts: Vec<String> = [part(&self.refs, "reference", "references"), part(&self.vars, "variable", "variables")].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// The Script Runner's script function.
pub fn call(g: &mut Game, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
    match name {
        "registersrscript" => {
            let path = match args.first() {
                Some(XVal::Str(s)) => s.clone(),
                _ => return Some(Err("RegisterSRScript needs a file path".into())),
            };
            Some(Ok(XVal::Num(if g.register_sr_script(&path) { 1.0 } else { 0.0 })))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{AddedNames, Moment, Prefix};

    #[test]
    fn added_names_are_one_summary_and_other_warnings_stay_apart() {
        let warnings: Vec<String> = [
            "reference added: Form(20) as player",
            "variable added: iCount",
            "line too long: 600 characters",
            "reference added: Form(4660) as MadeUpRef",
            "variable added: fTimer",
            "reference added: Form(4661) as OtherRef",
            "reference added: Form(4662) as FourthRef",
        ]
        .map(String::from)
        .to_vec();
        let added = AddedNames::of(&warnings);
        assert_eq!(added.refs, ["Form(20) as player", "Form(4660) as MadeUpRef", "Form(4661) as OtherRef", "Form(4662) as FourthRef"]);
        assert_eq!(added.vars, ["iCount", "fTimer"]);
        // Only the added names are folded into the summary; any other warning is its own line.
        let others: Vec<&String> = warnings.iter().filter(|w| !AddedNames::is_added(w)).collect();
        assert_eq!(others, ["line too long: 600 characters"]);
        assert_eq!(
            added.summary().as_deref(),
            Some("4 references added (Form(20) as player, Form(4660) as MadeUpRef, Form(4661) as OtherRef, ...), 2 variables added (iCount, fTimer)")
        );
        let one = vec!["variable added: x".to_string()];
        assert_eq!(AddedNames::of(&one).summary().as_deref(), Some("1 variable added (x)"));
        let none = vec!["line too long: 600 characters".to_string()];
        assert_eq!(AddedNames::of(&none).summary(), None);
    }

    #[test]
    fn prefixes_and_their_moments() {
        assert_eq!(Prefix::of("gr_P6MeleeWeapons.txt"), Some(Prefix::Restart));
        assert_eq!(Prefix::of("GL_x.txt"), Some(Prefix::Load));
        assert_eq!(Prefix::of("gx_flush.txt"), Some(Prefix::Exit));
        assert_eq!(Prefix::of("GX_FLUSH.TXT"), Some(Prefix::Exit));
        assert_eq!(Prefix::of("readme.txt"), None);
        assert_eq!(Prefix::of("g"), None);
        assert!(Prefix::LoadOrNew.runs_at(Moment::Load) && Prefix::LoadOrNew.runs_at(Moment::NewGame));
        assert!(!Prefix::LoadOrNew.runs_at(Moment::Restart));
        assert!(Prefix::Restart.runs_at(Moment::Restart) && !Prefix::Restart.runs_at(Moment::Load));
        for m in [Moment::Restart, Moment::NewGame, Moment::Load] {
            assert!(!Prefix::Exit.runs_at(m));
        }
        assert!(Prefix::Exit.runs_at(Moment::Exit));
        for p in [Prefix::Restart, Prefix::Load, Prefix::NewGame, Prefix::LoadOrNew] {
            assert!(!p.runs_at(Moment::Exit));
        }
        assert_eq!(Moment::Exit.name(), "game exit");
    }
}
