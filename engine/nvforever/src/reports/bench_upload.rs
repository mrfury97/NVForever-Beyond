//! Sending a finished benchmark result by hand (#5090; docs/design/player-reports.md §3.4),
//! the reports' side: who may send it and where, writing it to the reports folder, one
//! attempt at sending it, and the results an earlier attempt kept. The payload itself is
//! made by the benchmark (`crate::benchmark::upload`).
//!
//! - **Consent** [owner, #5219 answer 1]: reports must be on (`[Reports] Send=1` for the
//!   current [`super::CONSENT_VERSION`], with an install ID and delete token): the result
//!   carries the install ID and the server refuses one without it. `--benchmark-upload` is
//!   the opt-in for that one result. Under the test switch `NVF_REPORTS=1` it sends only to
//!   `NVF_REPORTS_ENDPOINT`, as the home's install if reports are on there, else under an
//!   identity made for that one send and kept nowhere; it stores no choice (a game's start
//!   under the switch does, `super::choose`).
//! - **Where it goes**: as a hand report ([`super::hand_destination`]): `NVF_REPORTS_ENDPOINT`;
//!   nothing from a developer or test run without it; `[Reports] Endpoint`; else the
//!   project's server, from any build: one that is not official sends too, marked by the
//!   result's `build.official: false` [[owner 2026-12-01, relayed by a contributor]; #5219 answer 3: accepted and
//!   marked as modified, and kept out of the totals]. Hand reports and automatic sending
//!   keep the official-build gate. `NVF_REPORTS=0` sends nothing, endpoint or not.
//! - **On disk first**: `<home>\reports\pending\benchmark-<UTC time>-<pid>.json`, the JSON
//!   as it is sent (before gzip). Accepted: moved to `reports\sent\`; when the move fails it
//!   is deleted from `pending`, and when that fails too the file naming its server is
//!   deleted or emptied, so no later start sends it again (if even that fails, the line says
//!   so). Two starts at once can still both send the same kept result, as they can a
//!   session. Refused (`400`, `403`, `410`, `413`):
//!   deleted. No answer, `429`, `5xx`, or the server not taking results (`kill`, `503`,
//!   `benchmark: false`): kept for a later start, with the server it was made for beside it
//!   (`benchmark-<time>-<pid>.endpoint`, not sent) — unless that server came from
//!   `NVF_REPORTS_ENDPOINT` or the run is one that never sends on its own (`--data`, a test
//!   aid, split screen's player 2), or the build's own reports' sender, which sends kept
//!   results, never runs (a build that is not official with neither `[Reports] Endpoint`
//!   nor `NVF_REPORTS_PRODUCTION=1`, `super::choose`): such a result is deleted, so a
//!   developer's run never reaches the project's server at a later start (§8). A kept
//!   result may be sent at a later start [owner 2026-12-01, relayed by a contributor]: the reports' sender sends it
//!   with reports on, only to the same server (a start sending to another server leaves it
//!   as it is) and under the same install ID (upload.rs); turning reports off or "Delete my
//!   reports" deletes it.
//! - **The wire** (#5219, the maintainer's answer 4): `GET /v1/config` first; then
//!   `POST /v1/benchmark`, multipart with one part `result` (`result.json.gz`, gzip JSON),
//!   the headers `X-NVF-Build` and `X-NVF-Delete-Token`; `202 {id, ref}`. One attempt: the
//!   two requests each have the uploader's timeout. The result is private like every report
//!   [owner, #5219 answer 2]: the `ref` names it for the project, it is no public page.

use super::upload::{self, Outcome};
use fnv_install::reports::Reports;
use fnv_install::EngineHome;
use std::path::{Path, PathBuf};

/// The payload's schema (#5219).
pub const SCHEMA: &str = "nvf-benchmark/1";
/// The largest result sent, compressed (#5219).
pub const MAX_COMPRESSED: usize = 256 * 1024;
/// The route.
pub const ROUTE: &str = "/v1/benchmark";
/// Why nothing is sent for a player without reports on, and where to turn them on.
pub const REPORTS_OFF: &str = "uploads need reports turned on (Settings > Gameplay > Bug Reports)";
/// The extension of the file beside a kept result that names its server.
pub const ENDPOINT_EXT: &str = "endpoint";

/// Who a result is sent as and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub install_id: String,
    pub delete_token: String,
    pub endpoint: String,
    /// A result the server did not take may wait for a later start: false when the server
    /// came from `NVF_REPORTS_ENDPOINT`, the run never sends on its own, or the build's own
    /// reports' sender never runs (module notes).
    pub keep_for_later: bool,
}

/// What the decision reads: the INI's `[Reports]` and this run's environment.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub send: Option<bool>,
    pub consent_version: Option<u32>,
    pub install_id: Option<String>,
    pub delete_token: Option<String>,
    /// `[Reports] Endpoint`.
    pub ini_endpoint: Option<String>,
    /// `NVF_REPORTS=1`.
    pub test_on: bool,
    /// `NVF_REPORTS=0`.
    pub env_off: bool,
    /// `NVF_REPORTS_ENDPOINT`.
    pub endpoint_env: Option<String>,
    /// Why this run holds reports back (`super::forced_off`: `--data`, a test aid, ...).
    pub forced_off: Option<&'static str>,
    pub official: bool,
    /// `NVF_REPORTS_PRODUCTION=1`.
    pub production: bool,
    /// This build's channel: a profiler build never uploads a result [design: #8602].
    pub channel: nvf_build::Channel,
}

/// What the benchmark's destination passes as the hand report's official-build step: met
/// for every build. A build that is not official may send a benchmark result to the
/// project's server, marked by the result's own `build.official` (the build's
/// `super::OFFICIAL_BUILD`, never this) [owner 2026-12-01, relayed by a contributor]; #5219 answer 3: accepted and
/// marked as modified, and kept out of the totals. Every other step holds (a run
/// `forced_off` reaches only `NVF_REPORTS_ENDPOINT`); hand reports (form.rs) and automatic
/// sending keep the official-build gate.
pub const ANY_BUILD_MAY_SEND: bool = true;

/// Whether a result may be sent and where (module notes); the reason when not, in words a
/// line of the log can carry.
pub fn decide(i: &Inputs) -> Result<Sender, String> {
    if i.channel == nvf_build::Channel::Profiler {
        return Err("profiler builds do not upload benchmark results".into());
    }
    if i.env_off {
        return Err("reports are off for this run (NVF_REPORTS=0)".into());
    }
    if !i.test_on && (i.send != Some(true) || i.consent_version.unwrap_or(0) < super::CONSENT_VERSION) {
        return Err(REPORTS_OFF.into());
    }
    let (Some(install_id), Some(delete_token)) = (&i.install_id, &i.delete_token) else {
        return Err(format!("{REPORTS_OFF}; [Reports] has no InstallId or DeleteToken"));
    };
    let endpoint_env = i.endpoint_env.as_deref().filter(|e| !e.trim().is_empty());
    if i.test_on && endpoint_env.is_none() {
        return Err("NVF_REPORTS=1 sends only to NVF_REPORTS_ENDPOINT, never to the project's server".into());
    }
    let endpoint = super::hand_destination(endpoint_env, i.forced_off, i.ini_endpoint.as_deref(), ANY_BUILD_MAY_SEND, i.production)?;
    // The build's own reports' sender runs (`super::choose`): an official build, or one with
    // a server of its own or `NVF_REPORTS_PRODUCTION=1`. Without it a kept result would
    // never be sent or pruned by this build.
    let sender_runs = i.official || i.ini_endpoint.as_deref().is_some_and(|e| !e.trim().is_empty()) || i.production;
    Ok(Sender {
        install_id: install_id.clone(),
        delete_token: delete_token.clone(),
        endpoint,
        keep_for_later: endpoint_env.is_none() && i.forced_off.is_none() && !i.test_on && sender_runs,
    })
}

/// The environment [`sender_in`] reads.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `NVF_REPORTS=1`.
    pub test_on: bool,
    /// `NVF_REPORTS=0`.
    pub env_off: bool,
    /// `NVF_REPORTS_ENDPOINT`.
    pub endpoint_env: Option<String>,
}

/// [`decide`] for this run. `developer_data`: `--data` / `NVFOREVER_DATA` was given.
pub fn sender(developer_data: bool) -> Result<Sender, String> {
    if cfg!(target_os = "android") {
        return Err("this platform sends no reports".into());
    }
    let home = EngineHome::user().ok_or("no engine home to read [Reports] from")?;
    let flag = |v: &str| std::env::var("NVF_REPORTS").is_ok_and(|s| s.trim() == v);
    let env = Env {
        test_on: flag("1"),
        env_off: flag("0"),
        endpoint_env: std::env::var("NVF_REPORTS_ENDPOINT").ok().filter(|e| !e.trim().is_empty()),
    };
    sender_in(&home, &env, super::forced_off(developer_data))
}

/// [`decide`] for `home` and `env`. It reads the INI and writes nothing: under the test
/// switch with a test server, a home without reports on sends under an identity made for
/// that one send and kept nowhere (a test server takes any).
pub fn sender_in(home: &EngineHome, env: &Env, forced_off: Option<&'static str>) -> Result<Sender, String> {
    sender_in_for(home, env, forced_off, nvf_build::channel())
}

/// [`sender_in`] for a given build channel (the tests pick one whatever they are built as).
pub fn sender_in_for(home: &EngineHome, env: &Env, forced_off: Option<&'static str>, channel: nvf_build::Channel) -> Result<Sender, String> {
    let r = Reports::load(home);
    let reports_on = r.send == Some(true) && r.install_id.is_some() && r.delete_token.is_some();
    let (install_id, delete_token) = if env.test_on && env.endpoint_env.is_some() && !reports_on {
        (Some(super::new_uuid()), Some(super::new_token()))
    } else {
        (r.install_id, r.delete_token)
    };
    decide(&Inputs {
        send: r.send,
        consent_version: r.consent_version,
        install_id,
        delete_token,
        ini_endpoint: r.endpoint,
        test_on: env.test_on,
        env_off: env.env_off,
        endpoint_env: env.endpoint_env.clone(),
        forced_off,
        official: super::OFFICIAL_BUILD,
        production: super::production_allowed(),
        channel,
    })
}

/// The reports folders `pending` and `sent`, created and checked.
pub fn folders() -> Result<(PathBuf, PathBuf), String> {
    let home = EngineHome::user().ok_or("no engine home for the reports folder")?;
    let root = home.reports();
    let (pending, sent) = (root.join("pending"), root.join("sent"));
    for d in [&pending, &sent] {
        fnv_install::guard_write(d, None).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    Ok((pending, sent))
}

/// A result's file name: `benchmark-<UTC time>-<pid>.json`.
pub fn file_name(unix_secs: u64, pid: u32) -> String {
    format!("benchmark-{}-{pid}.json", crate::crash::stamp(unix_secs))
}

/// The file beside a result that names the server it was made for.
pub fn endpoint_file(result: &Path) -> PathBuf {
    result.with_extension(ENDPOINT_EXT)
}

/// Delete a result and the file beside it.
fn remove(result: &Path) {
    let _ = std::fs::remove_file(endpoint_file(result));
    let _ = std::fs::remove_file(result);
}

/// Write the result (the JSON as sent, before gzip) into `pending`, where the player can
/// read it, and with `keep_to` the server it may wait for; the result's path.
pub fn write_pending(pending: &Path, json: &[u8], unix_secs: u64, pid: u32, keep_to: Option<&str>) -> Result<PathBuf, String> {
    let file = pending.join(file_name(unix_secs, pid));
    fnv_install::guard_write(&file, None).map_err(|e| e.to_string())?;
    std::fs::write(&file, json).map_err(|e| format!("{}: {e}", file.display()))?;
    if let Some(endpoint) = keep_to {
        let side = endpoint_file(&file);
        if let Err(e) = std::fs::write(&side, endpoint) {
            // Without it the result could never be sent later: not written at all.
            let _ = std::fs::remove_file(&file);
            return Err(format!("{}: {e}", side.display()));
        }
    }
    Ok(file)
}

/// What became of one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub outcome: Outcome,
    /// The status, or why nothing was posted.
    pub why: String,
    /// The server's name for the result (`ref` of its `202`).
    pub reference: Option<String>,
}

/// The server's answer to a post (`None`: no answer) as an [`Attempt`].
pub fn answer(a: Option<(u16, Vec<u8>)>) -> Attempt {
    let status = a.as_ref().map(|(s, _)| *s);
    let reference = a
        .as_ref()
        .filter(|(s, _)| (200..300).contains(s))
        .and_then(|(_, b)| serde_json::from_slice::<serde_json::Value>(b).ok())
        .and_then(|v| v.get("ref").and_then(|r| r.as_str()).map(str::to_string));
    let why = match &a {
        None => "no answer".to_string(),
        Some((s, b)) if !(200..300).contains(s) => match server_reason(b) {
            Some(r) => format!("HTTP {s}: {r}"),
            None => format!("HTTP {s}"),
        },
        Some((s, _)) => format!("HTTP {s}"),
    };
    Attempt { outcome: upload::outcome(status), why, reference }
}

/// What a server said when it did not take a result, for the log line: the `error` or
/// `message` of a JSON answer, else the answer's text; one line of printable characters, at
/// most 200 of them. `None` when it said nothing usable. [design]
fn server_reason(body: &[u8]) -> Option<String> {
    let json = serde_json::from_slice::<serde_json::Value>(body).ok();
    let text = match json.as_ref().and_then(|v| ["error", "message"].iter().find_map(|k| v.get(*k).and_then(|m| m.as_str()))) {
        Some(m) => m.to_string(),
        None => String::from_utf8_lossy(body).into_owned(),
    };
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(200).collect();
    (!line.is_empty()).then_some(line)
}

/// The multipart body of a result (`gz`: the gzip JSON) and its content type.
pub fn body(gz: &[u8]) -> (Vec<u8>, String) {
    upload::multipart(&[("result", "result.json.gz", "application/gzip", gz)])
}

/// One attempt (module notes): `/v1/config`, then the post. `get` and `post` are the
/// uploader's `http` calls; tests give stand-ins.
pub fn send_with(
    endpoint: &str,
    delete_token: &str,
    gz: &[u8],
    get: impl Fn(&str) -> Option<(u16, Vec<u8>)>,
    post: impl Fn(&str, &[u8], &str, Option<&str>) -> Option<(u16, Vec<u8>)>,
) -> Attempt {
    let kept = |outcome, why: &str| Attempt { outcome, why: why.to_string(), reference: None };
    let config = get(&format!("{endpoint}/v1/config")).and_then(|(s, b)| (s == 200).then(|| upload::parse_config(&b)).flatten());
    let Some(config) = config else { return kept(Outcome::Keep, "the server could not be reached") };
    if config.kill {
        return kept(Outcome::Stop, "the server is not taking reports now");
    }
    if !config.benchmark {
        return kept(Outcome::Stop, "the server is not taking benchmark results now");
    }
    let (body, ctype) = body(gz);
    answer(post(&format!("{endpoint}{ROUTE}"), &body, &ctype, Some(delete_token)))
}

/// [`send_with`] over the network.
pub fn send(s: &Sender, gz: &[u8]) -> Attempt {
    send_with(&s.endpoint, &s.delete_token, gz, upload::http::get, upload::http::post_for)
}

/// Where a result is after an attempt ([`settle`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Accepted; the copy is in `sent`.
    Sent(PathBuf),
    /// Accepted; the copy could not be moved to `sent`, so it was deleted.
    SentDeleted,
    /// Accepted; the copy could be neither moved nor deleted. The file naming its server is
    /// gone or emptied, so no start sends it again ([`prune_kept`] deletes it).
    SentStuck(PathBuf),
    /// Accepted; the copy could be neither moved nor deleted, and the file naming its server
    /// could be neither deleted nor emptied: a later start may send it again.
    SentStuckMaySendAgain(PathBuf),
    /// Refused: deleted.
    Deleted,
    /// Not taken: waits for a later start.
    Kept(PathBuf),
    /// Not taken, and not kept (a test server, a run that never sends on its own, or a build
    /// whose own reports' sender never runs): deleted.
    NotKept,
}

/// Move, keep or delete the pending `file` after an attempt (module notes).
pub fn settle(file: &Path, sent: &Path, outcome: Outcome, keep_for_later: bool) -> Place {
    match outcome {
        Outcome::Sent => {
            // First, so a copy that cannot be moved or deleted is never eligible again: the
            // file naming its server deleted, or else emptied (an empty one names no server).
            let side = endpoint_file(file);
            let unmatched = std::fs::remove_file(&side).is_ok() || !side.exists() || std::fs::write(&side, b"").is_ok();
            if let Some(to) = file.file_name().map(|n| sent.join(n)) {
                if std::fs::rename(file, &to).is_ok() {
                    return Place::Sent(to);
                }
            }
            if std::fs::remove_file(file).is_ok() || !file.exists() {
                Place::SentDeleted
            } else if unmatched {
                Place::SentStuck(file.to_path_buf())
            } else {
                Place::SentStuckMaySendAgain(file.to_path_buf())
            }
        }
        Outcome::Drop => {
            remove(file);
            Place::Deleted
        }
        Outcome::Keep | Outcome::Stop if keep_for_later => Place::Kept(file.to_path_buf()),
        Outcome::Keep | Outcome::Stop => {
            remove(file);
            Place::NotKept
        }
    }
}

/// The one line an upload by hand prints about its attempt.
pub fn line(endpoint: &str, a: &Attempt, place: &Place) -> String {
    let sent = match &a.reference {
        Some(r) => format!("benchmark upload: sent to {endpoint}, reference {r}"),
        None => format!("benchmark upload: sent to {endpoint} (no reference in the answer)"),
    };
    let not_sent = format!("benchmark upload: not sent to {endpoint} ({})", a.why);
    match place {
        Place::Sent(p) => format!("{sent}; a copy is in {}", p.display()),
        Place::SentDeleted => format!("{sent}; the copy could not be moved to the sent folder and was deleted"),
        Place::SentStuck(p) => format!("{sent}; the copy in {} could be neither moved nor deleted (no later start sends it; delete it by hand)", p.display()),
        Place::SentStuckMaySendAgain(p) => format!(
            "{sent}; the copy in {} and the file naming its server beside it could be neither moved nor deleted, and a later start may send it again: delete both by hand",
            p.display()
        ),
        Place::Deleted => format!("benchmark upload: refused by {endpoint} ({}); the copy in the reports folder is deleted", a.why),
        Place::Kept(p) => format!("{not_sent}; the result waits in {} for a later start with reports on, to the same server", p.display()),
        Place::NotKept => format!("{not_sent}; not kept for a later start (a test server, a developer or test run, or a build that never sends kept results): deleted from the reports folder"),
    }
}

/// Kept results among `names` (a folder's file names, in `dir`), oldest first.
pub fn kept_in(dir: &Path, names: &[String]) -> Vec<PathBuf> {
    let mut v: Vec<&String> = names.iter().filter(|n| n.starts_with("benchmark-") && n.ends_with(".json")).collect();
    v.sort();
    v.into_iter().map(|n| dir.join(n)).collect()
}

/// Sent results to delete so the last `keep` remain (as the sessions, upload.rs `old_sent`).
pub fn old_sent(dir: &Path, names: &[String], keep: usize) -> Vec<PathBuf> {
    let all = kept_in(dir, names);
    let n = all.len().saturating_sub(keep);
    all.into_iter().take(n).collect()
}

/// Delete every kept result in `pending` and the files beside them (reports turned off:
/// they were sent under the ID just retired and would never go); how many results went.
pub fn drop_kept(pending: &Path) -> usize {
    let names: Vec<String> = std::fs::read_dir(pending).map(|r| r.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
    let mut n = 0;
    for f in kept_in(pending, &names) {
        remove(&f);
        n += usize::from(!f.exists());
    }
    for side in names.iter().filter(|name| name.starts_with("benchmark-") && name.ends_with(&format!(".{ENDPOINT_EXT}"))) {
        let _ = std::fs::remove_file(pending.join(side));
    }
    n
}

/// Whether a kept result was written under `install_id`: one written before reports were
/// turned off, or before "Delete my reports" made a new ID, is not sent under another.
pub fn same_install(json: &[u8], install_id: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(json).is_ok_and(|v| v["install_id"].as_str() == Some(install_id))
}

/// A server's address as compared: trimmed, without a trailing `/`. Nothing looser (no
/// case folding, no scheme or port defaults): a looser match could send a result to a server
/// that is not exactly the one the player's run sent it to.
fn server(s: &str) -> &str {
    s.trim().trim_end_matches('/')
}

/// What a start does with one kept result ([`prune_kept`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Sent to this start's server.
    Send,
    /// Made for another server: left as it is, unsent, for a start on its own server (or
    /// the age prune).
    Elsewhere,
    /// Never to be sent: deleted, for this reason.
    Delete(&'static str),
}

/// What a start sending to `endpoint` under `install_id` does with the kept result `file`.
pub fn verdict(file: &Path, install_id: &str, endpoint: &str) -> Verdict {
    let Ok(json) = std::fs::read(file) else { return Verdict::Delete("it cannot be read") };
    if !same_install(&json, install_id) {
        return Verdict::Delete("it was written under another install ID");
    }
    match std::fs::read_to_string(endpoint_file(file)) {
        Ok(e) if server(&e).is_empty() => Verdict::Delete("no server is recorded for it"),
        Ok(e) if server(&e) == server(endpoint) => Verdict::Send,
        Ok(_) => Verdict::Elsewhere,
        Err(_) => Verdict::Delete("no server is recorded for it"),
    }
}

/// The kept results a start may send (upload.rs `send_all`), before it asks the server
/// anything: oldest first; those of a run still going (`running`, by the pid in the name,
/// not this run `own`) wait; those made for another server are left as they are; those
/// `too_old`, written under another install ID or with no server recorded are deleted
/// unsent, and so is a file naming a server whose result is gone.
pub fn prune_kept(
    dir: &Path,
    names: &[String],
    own: u32,
    running: impl Fn(u32) -> bool,
    too_old: impl Fn(&Path) -> bool,
    install_id: &str,
    endpoint: &str,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for f in kept_in(dir, names) {
        if !upload::sendable_file(&f, own, &running) {
            continue;
        }
        let v = if too_old(&f) { Verdict::Delete("it is older than 14 days") } else { verdict(&f, install_id, endpoint) };
        match v {
            Verdict::Delete(why) => {
                remove(&f);
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                bevy::log::info!("reports: {name} deleted unsent: {why}");
            }
            Verdict::Elsewhere => {}
            Verdict::Send => out.push(f),
        }
    }
    // A file naming a server whose result is gone (its deletion failed once): it goes too.
    for side in names.iter().filter(|n| n.starts_with("benchmark-") && n.ends_with(&format!(".{ENDPOINT_EXT}"))) {
        let result = dir.join(side).with_extension("json");
        if upload::sendable_file(&result, own, &running) && !result.exists() {
            let _ = std::fs::remove_file(dir.join(side));
        }
    }
    out
}

/// Send kept results ([`prune_kept`]'s, after the server's config said `benchmark: true`):
/// oldest first, at most `limit`, stopping at the first that has to wait. How many were sent.
pub fn resend(endpoint: &str, delete_token: &str, files: &[PathBuf], sent: &Path, limit: usize, post: impl Fn(&str, &[u8], &str, Option<&str>) -> Option<(u16, Vec<u8>)>) -> usize {
    let mut n = 0;
    for file in files.iter().take(limit) {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(json) = std::fs::read(file) else { continue };
        let gz = upload::gzip(&json);
        if gz.len() > MAX_COMPRESSED {
            remove(file);
            bevy::log::warn!("reports: {name} is over the server's cap; it is deleted unsent");
            continue;
        }
        let (body, ctype) = body(&gz);
        let a = answer(post(&format!("{endpoint}{ROUTE}"), &body, &ctype, Some(delete_token)));
        let place = settle(file, sent, a.outcome, true);
        match a.outcome {
            Outcome::Sent => {
                n += 1;
                let stuck = match place {
                    Place::SentStuck(_) => "; its copy could be neither moved nor deleted (no later start sends it)",
                    Place::SentStuckMaySendAgain(_) => "; its copy and the file naming its server could be neither moved nor deleted: a later start may send it again",
                    _ => "",
                };
                bevy::log::info!("reports: sent {name}{}{stuck}", a.reference.as_deref().map(|r| format!(", reference {r}")).unwrap_or_default());
            }
            Outcome::Drop => bevy::log::warn!("reports: the server refused {name} ({}); it is deleted", a.why),
            Outcome::Keep | Outcome::Stop => {
                bevy::log::info!("reports: {name} not sent ({}); kept for a later start", a.why);
                break;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn on() -> Inputs {
        Inputs {
            send: Some(true),
            consent_version: Some(super::super::CONSENT_VERSION),
            install_id: Some("id-1".into()),
            delete_token: Some("tok-1".into()),
            official: true,
            ..Inputs::default()
        }
    }

    fn temp(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nvf-bench-upload-{name}-{}", uuid::Uuid::new_v4()));
        let (pending, sent) = (dir.join("pending"), dir.join("sent"));
        std::fs::create_dir_all(&pending).unwrap();
        std::fs::create_dir_all(&sent).unwrap();
        (dir, pending, sent)
    }

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
    }

    #[test]
    fn a_profiler_build_never_uploads_a_benchmark_result() {
        use nvf_build::Channel;
        assert!(decide(&Inputs { channel: Channel::Stable, ..on() }).is_ok());
        assert!(decide(&Inputs { channel: Channel::Nightly, ..on() }).is_ok());
        assert_eq!(decide(&Inputs { channel: Channel::Profiler, ..on() }).map(|s| s.endpoint), Err("profiler builds do not upload benchmark results".to_string()));
        let test_server = Inputs { channel: Channel::Profiler, test_on: true, endpoint_env: Some("http://127.0.0.1:8787".into()), ..on() };
        assert!(decide(&test_server).is_err(), "not even to a test server");
    }

    #[test]
    fn reports_must_be_on_and_carry_an_install_id() {
        assert_eq!(decide(&on()).map(|s| s.endpoint), Ok(upload::DEFAULT_ENDPOINT.to_string()), "an official build with reports on");
        for i in [
            Inputs { send: None, ..on() },
            Inputs { send: Some(false), ..on() },
            Inputs { consent_version: Some(0), ..on() },
            Inputs { install_id: None, ..on() },
            Inputs { delete_token: None, ..on() },
        ] {
            let why = decide(&i).unwrap_err();
            assert!(why.starts_with(REPORTS_OFF), "{why}");
        }
        assert_eq!(decide(&on()).unwrap().install_id, "id-1");
    }

    #[test]
    fn the_gates_of_automatic_sending_hold() {
        // A build that is not official sends a benchmark result to the project's server
        // (#5219 answer 3), with reports on, outside a developer or test run.
        let local = Inputs { official: false, ..on() };
        assert_eq!(decide(&local).unwrap().endpoint, upload::DEFAULT_ENDPOINT, "a local build, reports on");
        assert!(decide(&Inputs { send: Some(false), ..local.clone() }).unwrap_err().starts_with(REPORTS_OFF), "reports off");
        assert!(decide(&Inputs { env_off: true, ..local.clone() }).unwrap_err().contains("NVF_REPORTS=0"));
        for why in ["a developer or smoke run (--data)", "a test aid drives this run", "player 2 of split screen (player 1's game reports)"] {
            let held = Inputs { forced_off: Some(why), ..local.clone() };
            assert_eq!(decide(&held), Err(format!("This run does not send reports ({why}; NVF_REPORTS_ENDPOINT for a test server)")), "{why}");
        }
        // The hand report's rule for the same build is unchanged: refused without a server of
        // its own or NVF_REPORTS_PRODUCTION.
        assert_eq!(
            super::super::hand_destination(None, None, None, false, false),
            Err("This build does not send reports: only official releases send to the project's server".to_string())
        );
        assert_eq!(super::super::hand_destination(None, None, None, false, true), Ok(upload::DEFAULT_ENDPOINT.to_string()));
        assert_eq!(decide(&Inputs { production: true, ..local.clone() }).unwrap().endpoint, upload::DEFAULT_ENDPOINT);
        let env = Inputs { endpoint_env: Some("http://127.0.0.1:9/".into()), ..local.clone() };
        assert_eq!(decide(&env).unwrap().endpoint, "http://127.0.0.1:9", "a test server");
        assert_eq!(decide(&Inputs { ini_endpoint: Some("https://self.example".into()), ..local.clone() }).unwrap().endpoint, "https://self.example");
        let dev = Inputs { forced_off: Some("a developer or smoke run (--data)"), ..on() };
        assert!(decide(&dev).unwrap_err().starts_with("This run does not send reports (a developer or smoke run"), "--data, official or not");
        assert_eq!(decide(&Inputs { endpoint_env: Some("http://127.0.0.1:9".into()), ..dev }).unwrap().endpoint, "http://127.0.0.1:9");
        assert!(decide(&Inputs { env_off: true, ..env }).unwrap_err().contains("NVF_REPORTS=0"), "NVF_REPORTS=0 even with a test server");
    }

    /// Review round 1, point 2: only a player's own run to its own server keeps a result.
    #[test]
    fn only_a_players_run_to_its_configured_server_keeps_a_result() {
        assert!(decide(&on()).unwrap().keep_for_later, "official, reports on, the project's server");
        assert!(decide(&Inputs { ini_endpoint: Some("https://self.example".into()), ..on() }).unwrap().keep_for_later);
        // A build that is not official keeps one only where its own sender runs.
        assert!(!decide(&Inputs { official: false, ..on() }).unwrap().keep_for_later, "no server of its own");
        assert!(decide(&Inputs { ini_endpoint: Some("https://self.example".into()), official: false, ..on() }).unwrap().keep_for_later, "self-hosted");
        assert!(decide(&Inputs { production: true, official: false, ..on() }).unwrap().keep_for_later, "NVF_REPORTS_PRODUCTION=1");
        let env = decide(&Inputs { endpoint_env: Some("http://127.0.0.1:9".into()), ..on() }).unwrap();
        assert!(!env.keep_for_later, "NVF_REPORTS_ENDPOINT");
        let dev = Inputs { endpoint_env: Some("http://127.0.0.1:9".into()), forced_off: Some("a developer or smoke run (--data)"), ..on() };
        assert!(!decide(&dev).unwrap().keep_for_later, "--data");
        let test = Inputs { test_on: true, ..dev };
        assert!(!decide(&test).unwrap().keep_for_later, "NVF_REPORTS=1");
    }

    #[test]
    fn the_test_switch_sends_only_to_a_test_server() {
        let test = Inputs { test_on: true, send: None, consent_version: None, official: false, ..on() };
        assert!(decide(&test).unwrap_err().contains("only to NVF_REPORTS_ENDPOINT"));
        assert!(decide(&Inputs { official: true, ..test.clone() }).is_err(), "never the project's server");
        let to = Inputs { endpoint_env: Some("http://127.0.0.1:9".into()), forced_off: Some("a developer or smoke run (--data)"), ..test };
        assert_eq!(decide(&to).unwrap().endpoint, "http://127.0.0.1:9");
    }

    /// `get` answering `config`, `post` answering `answer`, and what was posted.
    fn attempt(config: Option<&str>, posted: Option<(u16, &str)>) -> (Attempt, Vec<(String, String, Option<String>)>) {
        let calls = RefCell::new(Vec::new());
        let a = send_with(
            "http://127.0.0.1:9",
            "tok-1",
            b"gz",
            |url| {
                assert_eq!(url, "http://127.0.0.1:9/v1/config");
                config.map(|c| (200, c.as_bytes().to_vec()))
            },
            |url, body, ctype, token| {
                calls.borrow_mut().push((url.to_string(), format!("{ctype}\n{}", String::from_utf8_lossy(body)), token.map(str::to_string)));
                posted.map(|(s, b)| (s, b.as_bytes().to_vec()))
            },
        );
        (a, calls.into_inner())
    }

    #[test]
    fn the_server_config_comes_first() {
        let (a, posts) = attempt(None, Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Keep, 0), "no answer: kept, nothing posted");
        let (a, posts) = attempt(Some(r#"{"kill":true,"benchmark":true}"#), Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Stop, 0), "kill");
        // #7822: this build's channel switched off; the other channel's switch leaves it be.
        let own = nvf_build::channel().as_str();
        let other = if own == "nightly" { "stable" } else { "nightly" };
        let (a, posts) = attempt(Some(&format!(r#"{{"kill_channels":["{own}"],"benchmark":true}}"#)), Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Stop, 0), "kill_channels: own channel");
        let (a, posts) = attempt(Some(&format!(r#"{{"kill_channels":["{other}"],"benchmark":true}}"#)), Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Sent, 1), "kill_channels: the other channel");
        let (a, posts) = attempt(Some(r#"{"kill":false}"#), Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Stop, 0), "a server that does not say it takes results");
        let (a, posts) = attempt(Some(r#"{"benchmark":false}"#), Some((202, "{}")));
        assert_eq!((a.outcome, posts.len()), (Outcome::Stop, 0), "benchmark: false");
    }

    #[test]
    fn a_result_is_posted_as_one_gzip_part_with_the_token() {
        let (a, posts) = attempt(Some(r#"{"benchmark":true}"#), Some((202, r#"{"id":"x","ref":"B-K7Q2M9TB"}"#)));
        assert_eq!(a, Attempt { outcome: Outcome::Sent, why: "HTTP 202".into(), reference: Some("B-K7Q2M9TB".into()) });
        let (url, body, token) = &posts[0];
        assert_eq!(url, "http://127.0.0.1:9/v1/benchmark");
        assert_eq!(token.as_deref(), Some("tok-1"));
        assert!(body.starts_with("multipart/form-data; boundary="), "{body}");
        assert!(body.contains("name=\"result\"; filename=\"result.json.gz\"\r\nContent-Type: application/gzip\r\n\r\ngz\r\n"), "{body}");
    }

    #[test]
    fn the_answers_decide_the_file() {
        let outcome = |s: Option<u16>| answer(s.map(|s| (s, b"{}".to_vec()))).outcome;
        assert_eq!(outcome(Some(202)), Outcome::Sent);
        for s in [400, 403, 410, 413] {
            assert_eq!(outcome(Some(s)), Outcome::Drop, "{s}");
        }
        for s in [Some(429), Some(500), None] {
            assert_eq!(outcome(s), Outcome::Keep, "{s:?}");
        }
        assert_eq!(outcome(Some(503)), Outcome::Stop);
        assert_eq!(answer(Some((400, br#"{"ref":"no"}"#.to_vec()))).reference, None, "a refusal names nothing");
        assert_eq!(answer(None).why, "no answer");
        assert_eq!(answer(Some((400, br#"{"error":"missing install_id"}"#.to_vec()))).why, "HTTP 400: missing install_id");
        assert_eq!(answer(Some((400, b"bad\n  part\r\n".to_vec()))).why, "HTTP 400: bad part", "text, on one line");
        assert_eq!(answer(Some((400, br#"{"ref":"no"}"#.to_vec()))).why, r#"HTTP 400: {"ref":"no"}"#);
        assert_eq!(answer(Some((503, Vec::new()))).why, "HTTP 503", "nothing said");
        assert_eq!(answer(Some((413, "x".repeat(500).into_bytes()))).why.len(), "HTTP 413: ".len() + 200);
    }

    const JSON: &[u8] = br#"{"schema":"nvf-benchmark/1","install_id":"id-1"}"#;

    #[test]
    fn a_result_is_written_with_its_server_and_moved_kept_or_deleted() {
        let (dir, pending, sent) = temp("settle");
        let a = write_pending(&pending, JSON, 1_700_000_000, 42, Some("https://e")).unwrap();
        assert_eq!(a.file_name().unwrap(), "benchmark-20231114-221320-42.json");
        assert_eq!(std::fs::read(&a).unwrap(), JSON, "the JSON as sent, readable");
        assert_eq!(std::fs::read_to_string(endpoint_file(&a)).unwrap(), "https://e");
        assert_eq!(settle(&a, &sent, Outcome::Keep, true), Place::Kept(a.clone()));
        assert!(a.exists() && endpoint_file(&a).exists());
        assert_eq!(settle(&a, &sent, Outcome::Sent, true), Place::Sent(sent.join(a.file_name().unwrap())));
        assert!(!a.exists() && !endpoint_file(&a).exists(), "nothing of it left in pending");
        // Not to be kept: a test server's, or a developer run's.
        let b = write_pending(&pending, JSON, 1_700_000_100, 43, None).unwrap();
        assert!(!endpoint_file(&b).exists());
        assert_eq!(settle(&b, &sent, Outcome::Stop, false), Place::NotKept);
        assert!(!b.exists());
        let c = write_pending(&pending, JSON, 1_700_000_200, 44, Some("https://e")).unwrap();
        assert_eq!(settle(&c, &sent, Outcome::Drop, true), Place::Deleted);
        assert!(names(&pending).is_empty(), "{:?}", names(&pending));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review round 1, point 4: an accepted result whose copy cannot go to `sent` leaves
    /// `pending` (here `sent` is missing, so the move fails).
    #[test]
    fn an_accepted_result_is_never_eligible_again() {
        let (dir, pending, _) = temp("accepted");
        let a = write_pending(&pending, JSON, 1_700_000_000, 42, Some("https://e")).unwrap();
        assert_eq!(settle(&a, &dir.join("no-such-folder"), Outcome::Sent, true), Place::SentDeleted);
        assert!(names(&pending).is_empty());
        // Review round 2, point 1. A copy that can be neither moved nor deleted (a folder
        // here: a file call cannot remove it, and `sent` is missing, so no move) ...
        let stuck = pending.join("benchmark-20231114-221320-43.json");
        std::fs::create_dir(&stuck).unwrap();
        // ... with its server's file deletable: no later start sends it.
        std::fs::write(endpoint_file(&stuck), "https://e").unwrap();
        assert_eq!(settle(&stuck, &dir.join("no-such-folder"), Outcome::Sent, true), Place::SentStuck(stuck.clone()));
        assert!(!endpoint_file(&stuck).exists());
        // An emptied server file names no server.
        let emptied = write_pending(&pending, JSON, 1_700_000_100, 44, Some("https://e")).unwrap();
        std::fs::write(endpoint_file(&emptied), b"").unwrap();
        assert_eq!(verdict(&emptied, "id-1", "https://e"), Verdict::Delete("no server is recorded for it"));
        // ... with its server's file a folder too: neither deleted nor emptied, said so.
        std::fs::create_dir(endpoint_file(&stuck)).unwrap();
        assert_eq!(settle(&stuck, &dir.join("no-such-folder"), Outcome::Sent, true), Place::SentStuckMaySendAgain(stuck.clone()));
        let said = line("https://e", &Attempt { outcome: Outcome::Sent, why: "HTTP 202".into(), reference: None }, &Place::SentStuckMaySendAgain(stuck));
        assert!(said.contains("a later start may send it again"), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kept_results_are_pruned_before_the_server_is_asked() {
        let (dir, pending, sent) = temp("prune");
        let w = |t: u64, pid: u32, id: &str, to: Option<&str>| write_pending(&pending, format!(r#"{{"install_id":"{id}"}}"#).as_bytes(), t, pid, to).unwrap();
        let good = w(1_700_000_000, 1, "id-1", Some("https://e/"));
        let running = w(1_700_000_100, 2, "id-1", Some("https://e"));
        let other_id = w(1_700_000_200, 3, "id-0", Some("https://e"));
        let other_server = w(1_700_000_300, 4, "id-1", Some("http://127.0.0.1:9"));
        let no_server = w(1_700_000_400, 5, "id-1", None);
        let old = w(1_700_000_500, 6, "id-1", Some("https://e"));
        let emptied = w(1_700_000_600, 7, "id-1", Some(" "));
        // A file naming a server whose result is gone, and one whose run is still going.
        std::fs::write(pending.join("benchmark-20231114-230000-8.endpoint"), "https://e").unwrap();
        std::fs::write(pending.join("benchmark-20231114-230000-2.endpoint"), "https://e").unwrap();
        let got = prune_kept(&pending, &names(&pending), 99, |pid| pid == 2, |f: &Path| *f == old, "id-1", " https://e/ ");
        assert_eq!(got, std::slice::from_ref(&good), "the same server, trimmed and without the trailing /");
        assert!(running.exists() && endpoint_file(&running).exists(), "a run still going keeps its result");
        assert!(other_server.exists() && endpoint_file(&other_server).exists(), "another server's result is left as it is");
        for gone in [&other_id, &no_server, &old, &emptied] {
            assert!(!gone.exists() && !endpoint_file(gone).exists(), "{}", gone.display());
        }
        assert!(!pending.join("benchmark-20231114-230000-8.endpoint").exists(), "an orphan goes");
        assert!(pending.join("benchmark-20231114-230000-2.endpoint").exists(), "a run still going may be writing its pair");
        let elsewhere = prune_kept(&pending, &names(&pending), 99, |_| false, |_: &Path| false, "id-1", "HTTP://127.0.0.1:9");
        assert!(!elsewhere.contains(&other_server) && other_server.exists(), "no case folding: not that server");
        let there = prune_kept(&pending, &names(&pending), 99, |_| false, |_: &Path| false, "id-1", "http://127.0.0.1:9");
        assert!(there.contains(&other_server), "a start on its own server sends it");
        // With no run going any more, that orphan went in the passes above.
        assert!(!pending.join("benchmark-20231114-230000-2.endpoint").exists());
        remove(&other_server);
        let posts = RefCell::new(0);
        let post = |url: &str, _: &[u8], _: &str, token: Option<&str>| {
            assert_eq!((url, token), ("https://e/v1/benchmark", Some("tok-1")));
            *posts.borrow_mut() += 1;
            Some((202, br#"{"ref":"B-1"}"#.to_vec()))
        };
        assert_eq!(resend("https://e", "tok-1", &got, &sent, 0, post), 0, "no budget left");
        assert_eq!(resend("https://e", "tok-1", &got, &sent, 5, post), 1);
        assert_eq!(*posts.borrow(), 1);
        assert!(sent.join(good.file_name().unwrap()).exists() && !good.exists());
        let session = pending.join("session-20231114-221320-3.json");
        std::fs::write(&session, br#"{"install_id":"id-1"}"#).unwrap();
        assert_eq!(drop_kept(&pending), 1, "reports turned off: the result left goes");
        assert_eq!(names(&pending), ["session-20231114-221320-3.json"], "sessions are not drop_kept's");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review round 2, point 6: turning reports off drops kept results, not sessions.
    #[test]
    fn turning_reports_off_drops_kept_results() {
        let (dir, _, _) = temp("off");
        let home = EngineHome::new(dir.join("home"));
        let pending = home.reports().join("pending");
        std::fs::create_dir_all(&pending).unwrap();
        let r = write_pending(&pending, JSON, 1_700_000_000, 42, Some("https://e")).unwrap();
        std::fs::write(pending.join("session-20231114-221320-3.json"), JSON).unwrap();
        super::super::store_choice(&home, true).unwrap();
        assert!(r.exists(), "turning reports on keeps it");
        super::super::store_choice(&home, false).unwrap();
        assert_eq!(names(&pending), ["session-20231114-221320-3.json"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review round 4, point 1: the test switch stores no choice. The home's INI is the same
    /// byte for byte after a send's decision, whether reports are off there or never answered.
    #[test]
    fn the_test_switch_leaves_the_reports_choice_as_it_was() {
        const STABLE: nvf_build::Channel = nvf_build::Channel::Stable;
        let (dir, _, _) = temp("switch");
        let env = Env { test_on: true, endpoint_env: Some("http://127.0.0.1:9".into()), ..Env::default() };
        let home = EngineHome::new(dir.join("never-asked"));
        let s = sender_in_for(&home, &env, Some("a developer or smoke run (--data)"), STABLE).unwrap();
        assert_eq!((s.endpoint.as_str(), s.keep_for_later), ("http://127.0.0.1:9", false));
        assert!(!home.config_file().exists(), "no INI written");
        let home = EngineHome::new(dir.join("off"));
        std::fs::create_dir_all(&home.root).unwrap();
        let ini = "[Reports]\nSend=0\nConsentVersion=1\n";
        std::fs::write(home.config_file(), ini).unwrap();
        let a = sender_in_for(&home, &env, None, STABLE).unwrap();
        let b = sender_in_for(&home, &env, None, STABLE).unwrap();
        assert_ne!(a.install_id, b.install_id, "an identity for that one send");
        assert_eq!(std::fs::read_to_string(home.config_file()).unwrap(), ini);
        // A home with reports on sends as its own install.
        let home = EngineHome::new(dir.join("on"));
        std::fs::create_dir_all(&home.root).unwrap();
        std::fs::write(home.config_file(), "[Reports]\nSend=1\nConsentVersion=1\nInstallId=id-9\nDeleteToken=tok-9\n").unwrap();
        assert_eq!(sender_in_for(&home, &env, None, STABLE).unwrap().install_id, "id-9");
        // A profiler build never uploads, and decides that before it touches the INI.
        let home = EngineHome::new(dir.join("profiler"));
        assert_eq!(
            sender_in_for(&home, &env, None, nvf_build::Channel::Profiler).err().as_deref(),
            Some("profiler builds do not upload benchmark results")
        );
        assert!(!home.config_file().exists(), "no INI written");
        if nvf_build::channel() == nvf_build::Channel::Profiler {
            assert_eq!(sender_in(&home, &env, None).err().as_deref(), Some("profiler builds do not upload benchmark results"));
            assert!(!home.config_file().exists(), "no INI written");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Review round 2, point 6: a result whose server cannot be recorded is not left behind.
    /// The file beside it is a folder here, which no platform writes as a file.
    #[test]
    fn a_result_whose_server_cannot_be_recorded_is_not_written() {
        let (dir, pending, _) = temp("noside");
        std::fs::create_dir(pending.join("benchmark-20231114-221320-42.endpoint")).unwrap();
        assert!(write_pending(&pending, JSON, 1_700_000_000, 42, Some("https://e")).is_err());
        assert!(!pending.join("benchmark-20231114-221320-42.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_last_sent_results_are_kept() {
        let names: Vec<String> = ["benchmark-20261201-100000-1.json", "benchmark-20261130-100000-2.json", "session-20261101-100000-3.json", "notes.txt"].map(String::from).to_vec();
        let dir = Path::new("s");
        assert_eq!(old_sent(dir, &names, 1), [dir.join("benchmark-20261130-100000-2.json")]);
        assert!(old_sent(dir, &names, 5).is_empty());
        assert!(same_install(br#"{"install_id":"a"}"#, "a") && !same_install(br#"{"install_id":"b"}"#, "a") && !same_install(b"x", "a"));
    }

    #[test]
    fn the_line_says_what_became_of_it() {
        let at = PathBuf::from("home/reports/sent/benchmark-x.json");
        let sent = Attempt { outcome: Outcome::Sent, why: "HTTP 202".into(), reference: Some("B-1".into()) };
        assert!(line("http://e", &sent, &Place::Sent(at.clone())).starts_with("benchmark upload: sent to http://e, reference B-1; a copy is in "));
        assert!(line("http://e", &sent, &Place::SentDeleted).contains("could not be moved to the sent folder and was deleted"));
        let kept = Attempt { outcome: Outcome::Keep, why: "the server could not be reached".into(), reference: None };
        assert!(line("http://e", &kept, &Place::Kept(at)).contains("(the server could not be reached); the result waits in "));
        assert!(line("http://e", &kept, &Place::NotKept).contains("); not kept for a later start"));
        let refused = Attempt { outcome: Outcome::Drop, why: "HTTP 400".into(), reference: None };
        assert!(line("http://e", &refused, &Place::Deleted).contains("refused by http://e (HTTP 400)"));
    }
}
