//! Which build this is (docs/design/nightly-channel.md §3).
//!
//! The release version is the workspace's (`CARGO_PKG_VERSION`), which only a release
//! changes. A nightly build of `main` keeps that number and says what it is through
//! build-time variables, set by the nightly workflow and read here with `option_env!`
//! (Cargo rebuilds this crate when one changes):
//!
//! - `NVF_CHANNEL=nightly`: a nightly. Unset (or any other value): a stable release or a
//!   local build, which say exactly what they said before this crate existed.
//! - `NVF_BUILD_ID=20261210.1`: the nightly's id, its UTC build date and the day's run.
//! - `NVF_GIT_COMMIT`: the commit it was built from (the player reports already read it).
//!
//! [`describe`] is the one string every place that must tell builds apart uses:
//! `0.9.2` for a stable build, `0.9.2+nightly.20261210.1` for a nightly (semver build data,
//! which the launcher's version comparison already ignores). [`display`] is the player's
//! words for it.

use std::sync::OnceLock;

/// The release version, the workspace's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Which line of builds a build belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    /// A release, or a local build.
    #[default]
    Stable,
    /// A nightly build of `main`.
    Nightly,
    /// A profiler build of `main` [design: #8602]: its own saves and cache, no reports.
    Profiler,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Nightly => "nightly",
            Channel::Profiler => "profiler",
        }
    }
}

/// A build's identity: its release version, its channel, and for a nightly or profiler build
/// its build id (none when it was built without one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    pub version: String,
    pub channel: Channel,
    pub id: Option<String>,
}

/// Whether `s` may stand in a build id: letters, digits and `.`, at most 32, not empty.
/// It ends up in file names, headers and the co-op service's lobby list.
fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

impl Build {
    /// A stable build of release `version`.
    pub fn stable(version: &str) -> Build {
        Build { version: version.to_string(), channel: Channel::Stable, id: None }
    }

    /// The build that the variables `channel` (`NVF_CHANNEL`) and `id` (`NVF_BUILD_ID`) make
    /// of release `version`. An id that is not [`safe_id`] is left out.
    pub fn from_vars(version: &str, channel: Option<&str>, id: Option<&str>) -> Build {
        let channel = match channel.map(str::trim) {
            Some("nightly") => Channel::Nightly,
            Some("profiler") => Channel::Profiler,
            _ => Channel::Stable,
        };
        let id = (channel != Channel::Stable).then(|| id.map(str::trim).filter(|i| safe_id(i)).map(str::to_string)).flatten();
        Build { version: version.to_string(), channel, id }
    }

    /// A [`Build::describe`] string read back (another game's, a save's). Build data other
    /// than a nightly's or a profiler build's counts as stable.
    pub fn parse(s: &str) -> Build {
        let s = s.trim();
        let (version, meta) = s.split_once('+').unwrap_or((s, ""));
        let read = |name: &str, channel: Channel| -> Option<Build> {
            let id = if meta == name { None } else { Some(meta.strip_prefix(name)?.strip_prefix('.').filter(|i| safe_id(i))?.to_string()) };
            Some(Build { version: version.to_string(), channel, id })
        };
        read("nightly", Channel::Nightly).or_else(|| read("profiler", Channel::Profiler)).unwrap_or_else(|| Build::stable(version))
    }

    pub fn channel(&self) -> Channel {
        self.channel
    }

    /// `0.9.2`, `0.9.2+nightly.20261210.1` (`0.9.2+nightly` without an id), or
    /// `0.9.2+profiler.20261210.1`.
    pub fn describe(&self) -> String {
        match (self.channel, self.id.as_deref().filter(|id| !id.is_empty())) {
            (Channel::Stable, _) => self.version.clone(),
            (c, None) => format!("{}+{}", self.version, c.as_str()),
            (c, Some(id)) => format!("{}+{}.{id}", self.version, c.as_str()),
        }
    }

    /// The player's words: `0.9.2`, or `Nightly 10 Dec 2026 (after 0.9.2)` (the id's date;
    /// `Nightly <id> (after 0.9.2)` when the id does not start with one), `Profiler ...` alike.
    pub fn display(&self) -> String {
        let name = match self.channel {
            Channel::Stable => return self.version.clone(),
            Channel::Nightly => "Nightly",
            Channel::Profiler => "Profiler",
        };
        let id = self.id.as_deref().unwrap_or("");
        let date = id.get(..8).filter(|d| d.bytes().all(|b| b.is_ascii_digit())).and_then(|d| {
            let (y, m, day) = (&d[..4], d[4..6].parse::<usize>().ok()?, d[6..].parse::<u32>().ok()?);
            (1..=31).contains(&day).then_some(())?;
            Some(format!("{day} {} {y}", MONTHS.get(m.checked_sub(1)?)?))
        });
        match (date, id) {
            (Some(d), _) => format!("{name} {d} (after {})", self.version),
            (None, "") => format!("{name} (after {})", self.version),
            (None, id) => format!("{name} {id} (after {})", self.version),
        }
    }

    /// Whether a co-op game between this build and `other` may start. Two stable builds
    /// leave it to the co-op protocol number, as before; a nightly or profiler build plays
    /// only with the very same build, since a day's changes need not bump the protocol (and
    /// a profiler build is kept apart from every other line) [design: #8602].
    pub fn plays_with(&self, other: &Build) -> bool {
        (self.channel == Channel::Stable && other.channel == Channel::Stable) || self == other
    }
}

/// This build.
pub fn this() -> &'static Build {
    static B: OnceLock<Build> = OnceLock::new();
    B.get_or_init(|| Build::from_vars(VERSION, option_env!("NVF_CHANNEL"), option_env!("NVF_BUILD_ID")))
}

/// This build's channel.
pub fn channel() -> Channel {
    this().channel()
}

/// This build's id (none on a stable build, or a nightly or profiler build made without one).
pub fn build_id() -> Option<&'static str> {
    this().id.as_deref().filter(|i| !i.is_empty())
}

/// The commit this build was made from, when the build says (`NVF_GIT_COMMIT`).
pub fn commit() -> Option<&'static str> {
    option_env!("NVF_GIT_COMMIT").map(str::trim).filter(|c| !c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What marks the commit stamp in the game's executable, [`stamp_of`]: the smoke runner
/// (tools/smoke/smoke/runner.py `exe_commit`) finds the build's commit by these bytes in the
/// file, without starting it (#7894).
pub const STAMP_MARK: &[u8; 17] = b"NVF-BUILD-COMMIT=";

/// The size of a [`stamp_of`] stamp: the mark, up to 64 characters of the commit, and zeros.
pub const STAMP_LEN: usize = STAMP_MARK.len() + 64 + 1;

/// The commit stamp of `raw`, a file that starts with the commit (a git ref file, `.git/HEAD`
/// when detached, or the build script's own file): [`STAMP_MARK`], then the file's leading
/// letters and digits (at most 64: a SHA-1 or SHA-256 commit, or `unknown`), then zeros.
/// A `const fn`, so the game's binary holds the stamp as one run of bytes (#7894).
pub const fn stamp_of(raw: &[u8]) -> [u8; STAMP_LEN] {
    let mut out = [0u8; STAMP_LEN];
    let mut i = 0;
    while i < STAMP_MARK.len() {
        out[i] = STAMP_MARK[i];
        i += 1;
    }
    let mut j = 0;
    while j < raw.len() && j < 64 && raw[j].is_ascii_alphanumeric() {
        out[i + j] = raw[j];
        j += 1;
    }
    out
}

/// The commit a [`stamp_of`] stamp holds: a hex commit, lowercased by git already; none for
/// `unknown`, an empty stamp or anything else.
pub fn stamp_commit(stamp: &[u8]) -> Option<&str> {
    let rest = stamp.strip_prefix(STAMP_MARK.as_slice())?;
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    let c = std::str::from_utf8(&rest[..end]).ok()?;
    (c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit())).then_some(c)
}

/// [`Build::describe`] of this build: `0.9.2` on a stable build.
pub fn describe() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| this().describe())
}

/// [`Build::display`] of this build: `0.9.2` on a stable build.
pub fn display() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| this().display())
}

/// [`describe`] on a nightly, nothing on a stable build: for fields that a stable build
/// leaves out, so what it writes stays as it was.
pub fn nightly_describe() -> Option<&'static str> {
    (channel() == Channel::Nightly).then(describe)
}

/// [`describe`] on any channel but stable, nothing on a stable build [design: #8602].
pub fn channel_describe() -> Option<&'static str> {
    (channel() != Channel::Stable).then(describe)
}

/// Whether a release or nightly workflow made this build (`NVF_OFFICIAL_BUILD` set at build
/// time by `.github/workflows/release.yml` and `nightly.yml`). The one check every place
/// that treats official builds apart reads: the player reports' sender, the benchmark
/// result's `build.official`, the overlays' build tag (#5092).
pub const OFFICIAL: bool = option_env!("NVF_OFFICIAL_BUILD").is_some();

/// Where this build came from: the GitHub repository whose workflow built it
/// (`NVF_BUILD_ORIGIN`, which the workflows set to `github.repository`, so a fork's names
/// the fork), or `source` for a local build. Self-reported: a label, never proof (#4939).
pub const ORIGIN: &str = match option_env!("NVF_BUILD_ORIGIN") {
    Some(o) => o,
    None => "source",
};

/// The project's own repository, as [`ORIGIN`] names it lowercased (the co-op service's
/// `nvf_signal::wire::OFFICIAL_ORIGIN` is the same; a test in nvf-coop keeps them equal).
pub const MAIN_ORIGIN: &str = "lootjunkieazza/nvforever";

/// The same repository once it has moved to its organisation (#9647;
/// `nvf_signal::wire::MOVED_ORIGIN` is the same).
pub const MOVED_ORIGIN: &str = "forever-engine/nvforever";

/// What made a build: the project's release or nightly workflow, a fork's copy of them, or
/// anything else (a local build, which may hold changes of its own) [design: #5092].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provenance {
    /// The project's release workflow.
    Release,
    /// The project's nightly workflow.
    Nightly,
    /// The project's profiler workflow [design: #8602].
    Profiler,
    /// A workflow of another repository, named as it said (letters, digits and `._/-`,
    /// at most 64; else empty).
    Fork(String),
    /// Not a workflow's build: a local or modified build.
    Local,
}

impl Provenance {
    /// The provenance of a build that `official` (`NVF_OFFICIAL_BUILD` set), `origin`
    /// (`NVF_BUILD_ORIGIN`) and `channel` say. An official build that names no origin (from
    /// before the variable) counts as the project's, as the co-op service counts it.
    pub fn of(official: bool, origin: Option<&str>, channel: Channel) -> Provenance {
        if !official {
            return Provenance::Local;
        }
        match origin.map(str::trim) {
            Some(o) if !o.eq_ignore_ascii_case(MAIN_ORIGIN) && !o.eq_ignore_ascii_case(MOVED_ORIGIN) => {
                let safe = !o.is_empty() && o.len() <= 64 && o.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b));
                Provenance::Fork(if safe { o.to_string() } else { String::new() })
            }
            _ if channel == Channel::Nightly => Provenance::Nightly,
            _ if channel == Channel::Profiler => Provenance::Profiler,
            _ => Provenance::Release,
        }
    }

    /// The player's words for it: `official release`, `official nightly`, `official profiler`, `fork build`,
    /// `local build`.
    pub fn label(&self) -> &'static str {
        match self {
            Provenance::Release => "official release",
            Provenance::Nightly => "official nightly",
            Provenance::Profiler => "official profiler",
            Provenance::Fork(_) => "fork build",
            Provenance::Local => "local build",
        }
    }

    /// Whether the project's own workflows made it.
    pub fn is_official(&self) -> bool {
        matches!(self, Provenance::Release | Provenance::Nightly | Provenance::Profiler)
    }
}

/// The overlays' build tag of `build` made as `provenance` from `commit`: `NVForever 0.9.2
/// (official release)`, `NVForever 0.9.2+nightly.20261210.1 (official nightly, 3aa1dff)`,
/// `NVForever 0.9.2 (fork build: someone/nvforever)`, `NVForever 0.9.2 (local build)`. The
/// commit, when the build says it, as its first 7 digits [design: #5092].
pub fn tag_of(build: &Build, provenance: &Provenance, commit: Option<&str>) -> String {
    let mut s = format!("NVForever {} ({}", build.describe(), provenance.label());
    if let Provenance::Fork(o) = provenance {
        if !o.is_empty() {
            s += &format!(": {o}");
        }
    }
    if let Some(c) = commit.filter(|c| !c.is_empty()) {
        s += &format!(", {}", &c[..c.len().min(7)]);
    }
    s.push(')');
    s
}

/// This build's provenance.
pub fn provenance() -> &'static Provenance {
    static P: OnceLock<Provenance> = OnceLock::new();
    P.get_or_init(|| Provenance::of(OFFICIAL, option_env!("NVF_BUILD_ORIGIN"), channel()))
}

/// [`tag_of`] this build: `NVForever 0.9.2 (local build)` for a build made here.
pub fn tag() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| tag_of(this(), provenance(), commit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_variables_a_build_is_its_version() {
        let b = Build::from_vars("0.9.2", None, None);
        assert_eq!((b.describe(), b.display(), b.channel()), ("0.9.2".into(), "0.9.2".into(), Channel::Stable));
        // Only `nightly` makes a nightly; an id alone does nothing.
        assert_eq!(Build::from_vars("0.9.2", Some("beta"), Some("1")).describe(), "0.9.2");
        assert_eq!(Build::from_vars("0.9.2", None, Some("20261210.1")).describe(), "0.9.2");
    }

    #[test]
    fn a_nightly_says_its_id_and_date() {
        let b = Build::from_vars("0.9.2", Some("nightly"), Some("20261210.1"));
        assert_eq!(b.channel(), Channel::Nightly);
        assert_eq!(b.describe(), "0.9.2+nightly.20261210.1");
        assert_eq!(b.display(), "Nightly 10 Dec 2026 (after 0.9.2)");
        assert_eq!(Build::from_vars("0.9.2", Some("nightly"), None).describe(), "0.9.2+nightly");
        assert_eq!(Build::from_vars("0.9.2", Some("nightly"), None).display(), "Nightly (after 0.9.2)");
        assert_eq!(Build::from_vars("0.9.2", Some("nightly"), Some("abc")).display(), "Nightly abc (after 0.9.2)");
        assert_eq!(Build::from_vars("0.9.2", Some("nightly"), Some("20261340.1")).display(), "Nightly 20261340.1 (after 0.9.2)", "no month 13");
    }

    #[test]
    fn an_unsafe_id_is_left_out() {
        for bad in ["", "a/b", "20261210 1", "x\"y", &"9".repeat(33), "-rf"] {
            assert_eq!(Build::from_vars("0.9.2", Some("nightly"), Some(bad)).describe(), "0.9.2+nightly", "{bad:?}");
        }
    }

    #[test]
    fn describe_reads_back() {
        for s in ["0.9.2", "0.9.2+nightly", "0.9.2+nightly.20261210.1", "0.9.2+profiler", "0.9.2+profiler.20261210.1"] {
            assert_eq!(Build::parse(s).describe(), s);
        }
        assert_eq!(Build::parse("0.9.2+local").channel(), Channel::Stable);
        assert_eq!(Build::parse("0.9.2+profiler.a/b"), Build::stable("0.9.2"));
        assert_eq!(Build::parse("0.9.2+nightlyx"), Build::stable("0.9.2"));
        assert_eq!(Build::parse("0.9.2+nightly.a/b"), Build::stable("0.9.2"));
    }

    #[test]
    fn nightlies_play_only_with_the_same_nightly() {
        let p = Build::parse;
        assert!(p("0.9.2").plays_with(&p("0.9.2")));
        assert!(p("0.9.2").plays_with(&p("0.9.1")), "stable builds leave it to the protocol number");
        assert!(p("0.9.2+nightly.20261210.1").plays_with(&p("0.9.2+nightly.20261210.1")));
        assert!(!p("0.9.2+nightly.20261210.1").plays_with(&p("0.9.2+nightly.20261211.1")));
        assert!(!p("0.9.2+nightly.20261210.1").plays_with(&p("0.9.2")));
        assert!(!p("0.9.2").plays_with(&p("0.9.2+nightly.20261210.1")));
    }

    #[test]
    fn a_profiler_build_plays_only_with_itself() {
        let p = Build::parse;
        let prof = "0.9.2+profiler.20261210.1";
        assert!(p(prof).plays_with(&p(prof)));
        assert!(!p(prof).plays_with(&p("0.9.2+profiler.20261211.1")));
        assert!(!p(prof).plays_with(&p("0.9.2")));
        assert!(!p("0.9.2").plays_with(&p(prof)));
        assert!(!p(prof).plays_with(&p("0.9.2+nightly.20261210.1")));
        assert!(!p("0.9.2+nightly.20261210.1").plays_with(&p(prof)));
    }

    #[test]
    fn a_profiler_build_says_its_id_and_date() {
        let b = Build::from_vars("0.9.2", Some("profiler"), Some("20261210.1"));
        assert_eq!((b.channel(), b.channel.as_str()), (Channel::Profiler, "profiler"));
        assert_eq!(b.describe(), "0.9.2+profiler.20261210.1");
        assert_eq!(b.display(), "Profiler 10 Dec 2026 (after 0.9.2)");
        assert_eq!(Build::from_vars("0.9.2", Some("profiler"), Some("abc")).display(), "Profiler abc (after 0.9.2)");
        let none = Build::from_vars("0.9.2", Some("profiler"), None);
        assert_eq!((none.describe(), none.display()), ("0.9.2+profiler".into(), "Profiler (after 0.9.2)".into()));
        assert_eq!(Build::from_vars("0.9.2", Some("profiler"), Some("a/b")).describe(), "0.9.2+profiler");
        let empty = Build { version: "0.9.2".into(), channel: Channel::Profiler, id: Some(String::new()) };
        assert_eq!(empty.describe(), "0.9.2+profiler", "an empty id is no id");
    }

    #[test]
    fn the_default_channel_is_stable_and_stable_builds_keep_no_id() {
        assert_eq!(Channel::default(), Channel::Stable);
        assert_eq!(Build::from_vars("0.9.2", None, Some("1")), Build::stable("0.9.2"));
    }

    #[test]
    fn provenance_reads_the_workflow_variables() {
        use Provenance::*;
        assert_eq!(Provenance::of(false, None, Channel::Stable), Local);
        assert_eq!(Provenance::of(false, Some(MAIN_ORIGIN), Channel::Nightly), Local, "the origin alone makes nothing official");
        assert_eq!(Provenance::of(true, Some("LootJunkieAzza/NVForever"), Channel::Stable), Release);
        assert_eq!(Provenance::of(true, Some("Forever-Engine/NVForever"), Channel::Stable), Release, "after the move (#9647)");
        assert_eq!(Provenance::of(true, Some(MOVED_ORIGIN), Channel::Nightly), Nightly);
        assert_eq!(Provenance::of(true, None, Channel::Stable), Release, "from before NVF_BUILD_ORIGIN");
        assert_eq!(Provenance::of(true, Some(MAIN_ORIGIN), Channel::Nightly), Nightly);
        assert_eq!(Provenance::of(true, Some("someone/nvforever"), Channel::Nightly), Fork("someone/nvforever".into()));
        assert_eq!(Provenance::of(true, Some("a b\"c"), Channel::Stable), Fork(String::new()), "an unsafe name is left out");
        assert_eq!(Provenance::of(true, Some(MAIN_ORIGIN), Channel::Profiler), Profiler);
        assert_eq!(Provenance::of(true, Some("someone/nvforever"), Channel::Profiler), Fork("someone/nvforever".into()));
        assert_eq!(Provenance::of(false, Some(MAIN_ORIGIN), Channel::Profiler), Local);
        assert_eq!(Profiler.label(), "official profiler");
        assert!(Profiler.is_official());
        assert!(Release.is_official() && Nightly.is_official() && !Local.is_official() && !Fork(String::new()).is_official());
    }

    #[test]
    fn the_tag_says_version_provenance_and_commit() {
        let stable = Build::from_vars("0.9.2", None, None);
        let nightly = Build::from_vars("0.9.2", Some("nightly"), Some("20261210.1"));
        let profiler = Build::from_vars("0.9.2", Some("profiler"), Some("20261210.1"));
        assert_eq!(tag_of(&profiler, &Provenance::Profiler, Some("3aa1dff56abcdef")), "NVForever 0.9.2+profiler.20261210.1 (official profiler, 3aa1dff)");
        assert_eq!(tag_of(&stable, &Provenance::Release, None), "NVForever 0.9.2 (official release)");
        assert_eq!(tag_of(&stable, &Provenance::Local, None), "NVForever 0.9.2 (local build)");
        assert_eq!(tag_of(&nightly, &Provenance::Nightly, Some("3aa1dff56abcdef")), "NVForever 0.9.2+nightly.20261210.1 (official nightly, 3aa1dff)");
        assert_eq!(tag_of(&stable, &Provenance::Fork("someone/nvforever".into()), Some("abc")), "NVForever 0.9.2 (fork build: someone/nvforever, abc)");
        assert_eq!(tag_of(&stable, &Provenance::Fork(String::new()), None), "NVForever 0.9.2 (fork build)");
    }

    #[test]
    fn a_stamp_holds_the_commit_after_its_mark() {
        let sha = "3aa1dff56abcdef0123456789abcdef012345678";
        let s = stamp_of(format!("{sha}\n").as_bytes());
        assert!(s.starts_with(b"NVF-BUILD-COMMIT=3aa1dff"));
        assert_eq!(stamp_commit(&s), Some(sha));
        assert_eq!(stamp_commit(&stamp_of(b"unknown\n")), None);
        assert_eq!(stamp_commit(&stamp_of(b"")), None);
        assert_eq!(stamp_commit(&stamp_of(b"ref: refs/heads/main\n")), None, "a symbolic ref is no commit");
        let long = "a".repeat(80);
        assert_eq!(stamp_commit(&stamp_of(long.as_bytes())).map(str::len), Some(64), "at most 64 digits");
        const AT_COMPILE_TIME: [u8; STAMP_LEN] = stamp_of(b"0123456789abcdef0123456789abcdef01234567\n");
        assert_eq!(stamp_commit(&AT_COMPILE_TIME), Some("0123456789abcdef0123456789abcdef01234567"));
    }

    /// A test build sets none of the variables, so it is what a stable release is.
    #[test]
    fn this_build_is_stable_in_tests() {
        if option_env!("NVF_CHANNEL").is_none() {
            assert_eq!((describe(), display(), channel(), build_id(), nightly_describe()), (VERSION, VERSION, Channel::Stable, None, None));
            assert_eq!(channel_describe(), None);
        }
        if option_env!("NVF_OFFICIAL_BUILD").is_none() {
            assert_eq!((provenance(), ORIGIN), (&Provenance::Local, "source"));
            assert!(tag().starts_with(&format!("NVForever {} (local build", describe())), "{}", tag());
        }
    }
}
