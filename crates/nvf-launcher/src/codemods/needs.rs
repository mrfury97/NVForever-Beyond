//! Which installed code mods are on, what each needs, and turning them on and off (#8187).
//!
//! The rules are the game's: its reading of `codemods.ini` (nvf-play's
//! `codemods/preferences.rs`), of NVForever.ini's switch for all code mods and of a package's
//! needs (`fnv_codemod::resolve`) [design: the launcher cannot depend on the engine crates].

use super::install::{self, Local, Origin, Package};
use super::*;
use fnv_install::{ini_set, EngineHome};

const ENABLED: &str = "CodeMods";
const APPROVED: &str = "CodeModPermissions";

fn header(line: &str) -> Option<&str> {
    line.strip_prefix('[')?.strip_suffix(']')
}

/// The value the game reads: section and key exactly as written, the last entry.
pub(super) fn get<'a>(ini: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    ini.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('[') {
                inside = header(line) == Some(section);
            }
            if !inside {
                return None;
            }
            let (k, value) = line.split_once('=')?;
            (k.trim() == key).then(|| value.trim())
        })
        .last()
}

/// `ini` with `key=value` written as the game writes it, every other line kept.
pub(super) fn set(ini: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<_> = ini.lines().collect();
    let at = lines.iter().rposition(|line| header(line.trim()) == Some(section));
    let assignment = format!("{key}={value}");
    let Some(at) = at else {
        let mut text = ini.to_owned();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("[{section}]\n{assignment}\n"));
        return text;
    };
    let end = lines[at + 1..]
        .iter()
        .position(|line| line.trim().starts_with('['))
        .map_or(lines.len(), |n| at + 1 + n);
    let last_key = lines[at + 1..end]
        .iter()
        .rposition(|line| line.split_once('=').is_some_and(|(k, _)| k.trim() == key));
    match last_key {
        Some(index) => lines[at + 1 + index] = &assignment,
        None => lines.insert(end, &assignment),
    }
    lines.join("\n") + "\n"
}

/// The permissions as the game records their approval.
pub(super) fn approval(permissions: &BTreeSet<String>) -> String {
    permissions.iter().map(String::as_str).collect::<Vec<_>>().join(", ")
}

/// On for the game: switched on, with exactly its present permissions accepted.
pub(super) fn switched_on(switches: &str, id: &str, permissions: &BTreeSet<String>) -> bool {
    get(switches, ENABLED, id) == Some("1")
        && get(switches, APPROVED, id) == Some(approval(permissions).as_str())
}

/// NVForever.ini's switch for all code mods (`fnv_codemod::Settings::parse`): on unless the
/// last `Enabled` of a `[CodeMods]` section is `0`.
pub(super) fn all_on(ini: &str) -> bool {
    let mut inside = false;
    let mut on = true;
    for line in ini.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if let Some(section) = header(line) {
            inside = section.trim().eq_ignore_ascii_case(ENABLED);
        } else if let Some((key, value)) = line.split_once('=') {
            if inside && key.trim() == "Enabled" {
                on = value.trim() != "0";
            }
        }
    }
    on
}

/// NVForever.ini with every code mod switch for all of them turned on.
fn with_all_on(ini: &str) -> String {
    let mut inside = false;
    let mut found = false;
    let mut lines: Vec<String> = Vec::new();
    for line in ini.lines() {
        let trimmed = line.trim_start_matches('\u{feff}').trim();
        if let Some(section) = header(trimmed) {
            inside = section.trim().eq_ignore_ascii_case(ENABLED);
        } else if inside && trimmed.split_once('=').is_some_and(|(k, _)| k.trim() == "Enabled") {
            found = true;
            lines.push("Enabled=1".into());
            continue;
        }
        lines.push(line.to_owned());
    }
    if found {
        lines.join("\n") + "\n"
    } else {
        ini_set(ini, ENABLED, "Enabled", "1")
    }
}

/// Why a mod cannot be turned on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Blocked {
    Missing { by: String, id: String, version: String },
    Version { by: String, id: String, version: String, installed: String },
    /// A needed mod that is installed but that the game cannot take.
    Unusable { by: String, id: String, why: String },
    Cycle(Vec<String>),
    Broken(String),
}

/// What turning one mod on does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TurnOn {
    pub(super) id: String,
    /// The mods it needs that are off, each after what it needs.
    pub(super) needed: Vec<String>,
    /// The permissions of the mod and of each needed one.
    pub(super) permissions: BTreeMap<String, BTreeSet<String>>,
    /// Optional mods that stay off or are not installed.
    pub(super) optional: Vec<String>,
    /// All code mods are switched off; turning on switches them on.
    pub(super) all_off: bool,
    /// Mods that come back with that switch.
    pub(super) returning: Vec<String>,
}

impl TurnOn {
    pub(super) fn needs_prompt(&self) -> bool {
        !self.needed.is_empty() || self.all_off || self.permissions.values().any(|p| !p.is_empty())
    }
}

fn satisfies(package: &Package, requirement: &str) -> bool {
    version::Version::parse(&package.version)
        .zip(version::Requirement::parse(requirement))
        .is_some_and(|(version, requirement)| requirement.matches(version))
}

impl Local {
    /// A readable installed package.
    pub(super) fn package(&self, id: &str) -> Option<&Package> {
        self.packages.get(id).filter(|p| p.broken.is_none())
    }

    pub(super) fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.packages.get(id).map_or(id, |p| p.name.as_str())
    }

    /// On as far as `codemods.ini` says; the switch for all code mods is apart.
    pub(super) fn is_on(&self, id: &str) -> bool {
        self.package(id)
            .is_some_and(|p| switched_on(&self.switches, id, &p.permissions))
    }

    /// The load-order edges of `id` among `set`: what it needs, what it loads after and the
    /// optional mods present.
    fn edges<'a>(&'a self, id: &str, set: &BTreeSet<String>) -> Vec<&'a str> {
        let Some(package) = self.package(id) else {
            return Vec::new();
        };
        let optional = package
            .optional
            .iter()
            .filter(|r| self.package(&r.id).is_some_and(|p| satisfies(p, &r.version)));
        package
            .required
            .iter()
            .chain(optional)
            .map(|r| r.id.as_str())
            .chain(package.after.iter().map(String::as_str))
            .filter(|dep| set.contains(*dep))
            .collect()
    }

    /// The members of `set` that are part of a dependency or ordering cycle.
    fn cycle(&self, set: &BTreeSet<String>) -> Vec<String> {
        set.iter()
            .filter(|id| self.leads_to(id, id, set))
            .cloned()
            .collect()
    }

    /// The mods of `set` whose needs are all in `set`, in a version that will do.
    fn met(&self, mut set: BTreeSet<String>) -> BTreeSet<String> {
        loop {
            let unmet = set.iter().find(|id| {
                self.package(id).is_none_or(|package| {
                    package.required.iter().any(|r| {
                        !set.contains(&r.id)
                            || !self.package(&r.id).is_some_and(|p| satisfies(p, &r.version))
                    })
                })
            });
            let Some(id) = unmet.cloned() else { return set };
            set.remove(&id);
        }
    }

    /// Whether `from` leads to `to` over the edges among `set`.
    fn leads_to(&self, from: &str, to: &str, set: &BTreeSet<String>) -> bool {
        let mut stack = self.edges(from, set);
        let mut seen = BTreeSet::new();
        while let Some(dep) = stack.pop() {
            if dep == to {
                return true;
            }
            if seen.insert(dep) {
                stack.extend(self.edges(dep, set));
            }
        }
        false
    }

    /// The mods of `set` with their needs met and outside any cycle: what the game would run.
    fn runnable(&self, mut set: BTreeSet<String>) -> BTreeSet<String> {
        loop {
            set = self.met(set);
            let cyclic = self.cycle(&set);
            if cyclic.is_empty() {
                return set;
            }
            set.retain(|id| !cyclic.contains(id));
        }
    }

    fn on_set(&self) -> BTreeSet<String> {
        self.packages
            .keys()
            .filter(|id| self.is_on(id))
            .cloned()
            .collect()
    }

    pub(super) fn plan_on(&self, id: &str) -> Result<TurnOn, Blocked> {
        if self.package(id).is_none() {
            let why = self.packages.get(id).and_then(|p| p.broken.clone());
            return Err(Blocked::Broken(why.unwrap_or_else(|| "It is not installed.".into())));
        }
        let mut order = Vec::new();
        self.visit(id, &mut Vec::new(), &mut order)?;
        let mut set = self.on_set();
        set.extend(order.iter().cloned());
        // As the game: mods with an unmet need are dropped before circles are looked for.
        let run = self.met(set.clone());
        let cyclic = self.cycle(&run);
        if let Some(one) = cyclic.iter().find(|c| order.contains(c)) {
            // Only the circle through that one.
            let circle = cyclic
                .iter()
                .filter(|m| self.leads_to(one, m, &run) && self.leads_to(m, one, &run))
                .cloned()
                .collect();
            return Err(Blocked::Cycle(circle));
        }
        let optional: BTreeSet<String> = order
            .iter()
            .filter_map(|id| self.package(id))
            .flat_map(|p| &p.optional)
            .filter(|r| !set.contains(&r.id))
            .map(|r| r.id.clone())
            .collect();
        let needed: Vec<String> = order
            .iter()
            .filter(|other| other.as_str() != id && !self.is_on(other))
            .cloned()
            .collect();
        let permissions = needed
            .iter()
            .map(String::as_str)
            .chain([id])
            .filter_map(|id| Some((id.to_owned(), self.package(id)?.permissions.clone())))
            .collect();
        Ok(TurnOn {
            id: id.to_owned(),
            permissions,
            optional: optional.into_iter().collect(),
            all_off: !self.all_on,
            returning: if self.all_on {
                Vec::new()
            } else {
                self.on_set()
                    .into_iter()
                    .filter(|other| other != id && !needed.contains(other))
                    .collect()
            },
            needed,
        })
    }

    /// Everything `id` needs, itself last. `path` is the chain that led here.
    fn visit(
        &self,
        id: &str,
        path: &mut Vec<String>,
        order: &mut Vec<String>,
    ) -> Result<(), Blocked> {
        if let Some(at) = path.iter().position(|p| p == id) {
            return Err(Blocked::Cycle(path[at..].to_vec()));
        }
        // A mod needed by two is walked once; its range is checked for each.
        if order.iter().any(|o| o == id) {
            return Ok(());
        }
        let Some(package) = self.package(id) else {
            return Ok(());
        };
        path.push(id.to_owned());
        for r in &package.required {
            let Some(found) = self.package(&r.id) else {
                if let Some(why) = self.packages.get(&r.id).and_then(|p| p.broken.clone()) {
                    return Err(Blocked::Unusable {
                        by: id.to_owned(),
                        id: r.id.clone(),
                        why,
                    });
                }
                return Err(Blocked::Missing {
                    by: id.to_owned(),
                    id: r.id.clone(),
                    version: r.version.clone(),
                });
            };
            if !satisfies(found, &r.version) {
                return Err(Blocked::Version {
                    by: id.to_owned(),
                    id: r.id.clone(),
                    version: r.version.clone(),
                    installed: found.version.clone(),
                });
            }
            self.visit(&r.id, path, order)?;
        }
        path.pop();
        order.push(id.to_owned());
        Ok(())
    }

    /// The mods that are on and need `id`, directly or through another.
    pub(super) fn dependents(&self, id: &str) -> Vec<String> {
        let on = self.on_set();
        let mut lost: BTreeSet<&str> = BTreeSet::from([id]);
        loop {
            let next = on.iter().find(|other| {
                !lost.contains(other.as_str())
                    && self.package(other).is_some_and(|p| {
                        p.required.iter().any(|r| lost.contains(r.id.as_str()))
                    })
            });
            let Some(next) = next else { break };
            lost.insert(next);
        }
        lost.remove(id);
        lost.into_iter().map(str::to_owned).collect()
    }

    /// The mods that are on and need any of `ids`, which go together: the ones not in `ids`.
    pub(super) fn dependents_of(&self, ids: &[String]) -> Vec<String> {
        let mut all = BTreeSet::new();
        for id in ids {
            all.extend(self.dependents(id));
        }
        all.retain(|other| !ids.contains(other));
        all.into_iter().collect()
    }
}

/// Write `edit` to `codemods.ini` and, when `master`, turn all code mods on in
/// NVForever.ini: both or neither.
fn write(
    home: &EngineHome,
    edit: impl FnOnce(&str) -> String,
    master: bool,
) -> Result<(), String> {
    let _lock = install::lock(home)?;
    let old = install::switches_text(home)?;
    let ini = if master {
        Some(install::ini_text(home).map_err(|e| e.to_string())?)
    } else {
        None
    };
    install::write_switches(home, &old, &edit(&old))?;
    let Some(ini) = ini else { return Ok(()) };
    restoring(
        install::write_ini_text(home, &with_all_on(&ini)),
        || install::restore_switches(home, &old),
    )
}

/// `result`, with `undo` run when it failed.
fn restoring(
    result: Result<(), String>,
    undo: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    result.map_err(|error| match undo() {
        Ok(()) => format!("Nothing was changed: {error}"),
        Err(undo) => format!("{error} codemods.ini could not be restored: {undo}"),
    })
}

/// Turn on what `shown` named, unless the mods changed since it was shown.
pub(super) fn turn_on(
    home: &EngineHome,
    data: Option<&std::path::Path>,
    shown: &TurnOn,
) -> Result<(), String> {
    let local = Local::read(home, BTreeSet::new(), data)?;
    if local.plan_on(&shown.id).ok().as_ref() != Some(shown) {
        return Err("The code mods changed while this was open. Try again.".into());
    }
    write(
        home,
        |ini| {
            shown.permissions.iter().fold(ini.to_owned(), |text, (id, permissions)| {
                let text = set(&text, ENABLED, id, "1");
                set(&text, APPROVED, id, &approval(permissions))
            })
        },
        shown.all_off,
    )
}

/// Turn `id` off along with the mods that need it: `shown` are those the player was told of.
pub(super) fn turn_off(
    home: &EngineHome,
    data: Option<&std::path::Path>,
    id: &str,
    shown: &[String],
) -> Result<(), String> {
    let local = Local::read(home, BTreeSet::new(), data)?;
    if local.dependents(id) != shown {
        return Err("The code mods changed while this was open. Try again.".into());
    }
    write(
        home,
        |ini| {
            shown
                .iter()
                .map(String::as_str)
                .chain([id])
                .fold(ini.to_owned(), |text, id| set(&text, ENABLED, id, "0"))
        },
        false,
    )
}

/// Turn off `ids` and the mods `shown` that need them, as one write; refused when the mods
/// changed since `shown` was listed.
pub(super) fn turn_off_all(
    home: &EngineHome,
    data: Option<&std::path::Path>,
    ids: &[String],
    shown: &[String],
) -> Result<(), String> {
    let local = Local::read(home, BTreeSet::new(), data)?;
    if local.dependents_of(ids) != shown {
        return Err("The code mods changed while this was open. Try again.".into());
    }
    write(
        home,
        |ini| {
            shown
                .iter()
                .chain(ids)
                .fold(ini.to_owned(), |text, id| set(&text, ENABLED, id, "0"))
        },
        false,
    )
}

/// What an update or rollback turned off, and why.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct TurnedOff {
    /// The updated mod asks for a permission the player has not approved.
    pub(super) asks_more: bool,
    pub(super) mods: Vec<String>,
}

/// What an update of `id` takes down: `id` itself when it reads On, last, after the mods on
/// that need it.
pub(super) fn taken_down(before: &Local, id: &str) -> Vec<String> {
    if !before.is_on(id) {
        return Vec::new();
    }
    let mut down = before.dependents(id);
    down.push(id.to_owned());
    down
}

/// Switch `down` on again, after an install that failed with nothing replaced.
pub(super) fn put_back(home: &EngineHome, down: &[String]) -> Result<(), String> {
    write(
        home,
        |ini| {
            down.iter()
                .fold(ini.to_owned(), |text, id| set(&text, ENABLED, id, "1"))
        },
        false,
    )
}

/// After `updated` was installed or replaced, which left it and the mods needing it off:
/// those that read On `before` are switched on again where their needs are met. `updated`
/// itself only when `keep` (an update or rollback, not a new install) and its version asks
/// for no permission that is not yet approved.
pub(super) fn keep_on(
    home: &EngineHome,
    data: Option<&std::path::Path>,
    before: &Local,
    updated: &str,
    keep: bool,
) -> Result<TurnedOff, String> {
    let down: BTreeSet<String> = taken_down(before, updated).into_iter().collect();
    if down.is_empty() {
        return Ok(TurnedOff::default());
    }
    let after = Local::read(home, BTreeSet::new(), data)?;
    let approved: BTreeSet<&str> = get(&before.switches, APPROVED, updated)
        .unwrap_or_default()
        .split(", ")
        .filter(|p| !p.is_empty())
        .collect();
    let asks_more = keep
        && after
            .package(updated)
            .is_some_and(|p| p.permissions.iter().any(|p| !approved.contains(p.as_str())));
    let mut wanted = after.on_set();
    wanted.extend(down.iter().cloned());
    if asks_more || !keep {
        wanted.remove(updated);
    }
    let kept = after.runnable(wanted);
    write(
        home,
        |ini| {
            down.iter().fold(ini.to_owned(), |text, id| {
                if !kept.contains(id) {
                    set(&text, ENABLED, id, "0")
                } else if id == updated {
                    let permissions = &after.packages[id].permissions;
                    let text = set(&text, ENABLED, id, "1");
                    set(&text, APPROVED, id, &approval(permissions))
                } else {
                    set(&text, ENABLED, id, "1")
                }
            })
        },
        false,
    )?;
    Ok(TurnedOff {
        asks_more,
        mods: down.difference(&kept).cloned().collect(),
    })
}

/// Where an installed mod came from, when not from a source.
pub(super) fn origin_words(origin: &Origin) -> String {
    match origin {
        Origin::Browser => "From a source".into(),
        Origin::ByHand => "Copied in by hand".into(),
        Origin::Data => "From the Data folder".into(),
        Origin::Mod(name) => format!("From {name}"),
    }
}

#[cfg(test)]
mod tests;
