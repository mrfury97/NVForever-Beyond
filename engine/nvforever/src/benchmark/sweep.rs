//! The settings sweep's plan (#5229; docs/design/benchmark-mode.md, "Settings sweep"): which
//! settings rows a sweep changes, to which values, in what order, and which it leaves out and
//! why. A sweep measures a baseline, then each row changed alone; this module plans it and
//! drives it from the command line ([`run`]). The engine process's measuring is
//! `sweep_run.rs`, the report `sweep_report.rs`.
//!
//! The rows are the settings page's Graphics tab and the Display tab's Upscaling and
//! Anti-Aliasing heading (`nvf_play::settings_layout::SECTIONS`), so a row added to the
//! Graphics tab is swept with no change here. [`plan`] works on plain data ([`Row`]), which
//! [`describe`] reads from the live registry (`nvf_play::settings::Settings`).

use super::path;
use super::report::Process;
use super::{Job, SceneJob};
use bevy::prelude::*;
use nvf_play::settings_layout::{Rule, Section};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// `--benchmark-sweep`'s run.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    /// One scene; each switch flipped, each list's first and last other choice, each
    /// slider's ends; the rows that need a restart are listed, not measured.
    #[default]
    Short,
    /// Four scenes, two passes; every other choice of every list, five points across each
    /// slider, and the rows that need a restart in processes of their own.
    Long,
}

impl Mode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Short => "short",
            Mode::Long => "long",
        }
    }

    /// The stock scenes the run measures [design, #5229].
    pub(crate) fn scenes(self) -> &'static [&'static str] {
        match self {
            Mode::Short => &["goodsprings-day"],
            Mode::Long => &["goodsprings-day", "strip-night", "saloon-interior", "hoover-vista"],
        }
    }

    /// How many times the run goes over its variants: the long run twice, in opposite order.
    fn passes(self) -> usize {
        match self {
            Mode::Short => 1,
            Mode::Long => 2,
        }
    }
}

/// `--benchmark-sweep-baseline`: the values the variants change from.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Baseline {
    /// A fresh install's: the preset and the command line, no INI read; comparable across
    /// machines (#5197's tables).
    #[default]
    Defaults,
    /// The Graphics and Display rows of the player's `NVForever.ini`, only read, as
    /// `--benchmark-settings stored` reads them: the player's own question.
    Stored,
}

impl Baseline {
    /// The option's own word, as the report records it.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Baseline::Defaults => "defaults",
            Baseline::Stored => "stored",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Baseline::Defaults => "defaults (a fresh install's)",
            Baseline::Stored => "stored (NVForever.ini, read only)",
        }
    }
}

/// What the sweep's engine process is asked for (the job's `sweep`).
#[derive(Resource, Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct Request {
    pub mode: Mode,
    pub baseline: Baseline,
    /// Measure the plan (`--benchmark-sweep` alone); false: print it and exit
    /// (`--benchmark-sweep-plan`).
    #[serde(default)]
    pub measure: bool,
    /// `--benchmark-sweep-rows`: only these rows are swept; empty: every row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<String>,
}

/// The tab whose every row is swept.
const SWEPT_TAB: &str = "Graphics";

/// The Display tab's headings: `None` swept, else why it is left out. A heading missing here
/// is left out as undecided, and a test fails on it.
pub(crate) const DISPLAY_HEADINGS: &[(&str, Option<&str>)] = &[
    ("Screen", Some("the window is the benchmark's own (--size)")),
    (
        "Frame Rate",
        Some("a benchmark paces its own frames, uncapped, and runs none of the play mode's physics"),
    ),
    ("Upscaling and Anti-Aliasing", None),
    (
        "Frame Generation and Latency",
        Some("every benchmark draws without generated frames, and latency reduction changes when input shows, which a sweep does not measure"),
    ),
    ("Interface", Some("the game's interface, which a benchmark does not draw")),
    ("Crosshair", Some("the game's interface, which a benchmark does not draw")),
    ("Colours", Some("the game's interface, which a benchmark does not draw")),
    (
        "Performance Overlay",
        Some("its rows are not registered in a benchmark: the overlay stays as --benchmark-overlay sets it (drawn by default) in every measurement"),
    ),
];

/// Why a Display heading the table above does not name is left out.
pub(crate) const UNDECIDED_HEADING: &str = "a heading the sweep has no rule for yet";

/// Rows a benchmark reads but the sweep leaves as they are, and the Quality row's reason for
/// a sweep; looked up before settings.rs `BENCHMARK_ABSENT`, whose reasons cover the rest.
pub(crate) const SWEEP_ABSENT: &[(&str, &str)] = &[
    ("quality", "it sets other rows"),
    ("decal-limit", "decals come from shots and blasts, and a benchmark fires none"),
    ("actor-distance", "a sweep's scenes draw no actors"),
];

/// Rows that act only on what loads after the change, so a process that switches them
/// measures what it loaded before: measured like a row that needs a restart.
pub(crate) const SWEEP_FRESH: &[(&str, &str)] =
    &[("anisotropic", "applies to textures loaded after the change; measured in the long run")];

/// Why the short run leaves out a row that takes effect at the next start.
pub(crate) const RESTART: &str = "needs a restart; measured in the long run";

/// Why a row the layout names is not in the plan when no module registers it in this run.
pub(crate) const NOT_REGISTERED: &str = "not registered in this run";

/// Why a choice that is an action is left out.
const ACTION: &str = "an action, not a setting";

/// Why a row is left out of a sweep limited by `--benchmark-sweep-rows`.
pub(crate) const NOT_ASKED: &str = "not in --benchmark-sweep-rows";

/// How many swept rows go between two measurements of the baseline [design, #5229].
pub(crate) const BASELINE_EVERY: usize = 4;

/// A list's choice as the registry gives it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choice {
    pub name: String,
    /// Why it cannot be taken now (`Settings::choice_unavailable`).
    pub unavailable: Option<String>,
    /// An action rather than a state (`set_choice_action`).
    pub action: bool,
}

impl Choice {
    fn in_reach(&self) -> bool {
        !self.action && self.unavailable.is_none()
    }
}

/// A row's kind and range.
#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Switch,
    List { choices: Vec<Choice>, ask_keep: bool },
    /// A part of a full amount from `min` to 1 in `step`s (`nvf_play::settings::Slider`).
    Slider { min: f32, step: f32, shown: Option<fn(f32) -> String> },
}

/// A row's state.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Switch(bool),
    Choice(String),
    Part(f32),
}

impl Value {
    fn text(&self, kind: &Kind) -> String {
        match (self, kind) {
            (Value::Switch(on), _) => (if *on { "On" } else { "Off" }).to_string(),
            (Value::Choice(name), _) => name.clone(),
            (Value::Part(v), Kind::Slider { shown: Some(shown), .. }) => shown(*v),
            (Value::Part(v), _) => format!("{:.0}%", v * 100.0),
        }
    }
}

/// One registered row, as the plan needs it.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Its state the variants change from.
    pub baseline: Value,
    /// Its module's own reason it is greyed now (`Settings::own_status`), apart from its
    /// rules' words. It may depend on the row it needs (the DLSS model row is greyed while DLSS
    /// does not draw), so where a rule does not hold at the baseline the plan keeps the row and
    /// says it was greyed ([`Variant::greyed_now`]).
    pub own_status: Option<String>,
    /// Why it is greyed now, everything included (`Settings::disabled_status`: its own reason,
    /// then the game's answer to its rules, then the rules' words): read where its rules hold.
    pub status: Option<String>,
    /// Read once at the start (`set_applies_at_start`).
    pub at_start: bool,
    /// What it needs of other rows to apply or be shown (`settings_layout::needs`, then
    /// `shown_with`).
    pub needs: Vec<Rule>,
    /// The game answers its rules itself (`set_needs_in_game`): `status` is the run's own
    /// answer, which setting the rows it needs may not change (eye adaptation also applies
    /// under Physical lighting, Sun shafts yield to the light in the air).
    pub in_game: bool,
}

/// One row set to one value, as a variant changes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Change {
    pub key: &'static str,
    pub label: &'static str,
    pub value: Value,
    /// The value as the page shows it, and the baseline's.
    pub text: String,
    pub baseline: String,
}

/// One measurement of the sweep: its changes from the baseline, the row measured last.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Variant {
    pub changes: Vec<Change>,
    /// The variant it is compared with (an index into the plan's variants): one with only the
    /// rows it needs changed; `None`: the baseline.
    pub reference: Option<usize>,
    /// Measured in a process of its own, against a baseline measured the same way.
    pub fresh_process: bool,
    /// Only the reference of the rows that need it, not a row's own variant.
    pub reference_only: bool,
    /// The measured row's own greyed reason at the baseline (for a row whose rules the game
    /// answers, that answer: [`Row::in_game`]), while a row it needs was not set there: whether
    /// it still holds once that row is set is for the run to see.
    pub greyed_now: Option<String>,
}

impl Variant {
    /// The row it measures.
    pub(crate) fn row(&self) -> &Change {
        self.changes.last().expect("a variant changes a row")
    }
}

/// A row, or one choice of a list, left out, and why.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Skipped {
    pub key: &'static str,
    pub choice: Option<String>,
    pub reason: String,
}

/// The sweep's plan.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub mode: Mode,
    pub variants: Vec<Variant>,
    pub skipped: Vec<Skipped>,
    /// The Display headings left out, and why.
    pub headings: Vec<(&'static str, String)>,
    /// The list choices between the first and the last the short run leaves to the long run.
    pub left_to_long: usize,
    /// `--benchmark-sweep-rows`: the rows asked for; empty: every row.
    pub only: Vec<String>,
}

/// Why the sweep leaves row `key` as it is, when it does: its own table, then the
/// benchmark's (settings.rs `BENCHMARK_ABSENT`).
pub(crate) fn left_out(key: &str) -> Option<&'static str> {
    SWEEP_ABSENT
        .iter()
        .chain(crate::settings::BENCHMARK_ABSENT)
        .find(|entry| entry.0.eq_ignore_ascii_case(key))
        .map(|entry| entry.1)
}

/// Why row `key` is measured in a process of its own other than a restart, when it is.
fn fresh_reason(key: &str) -> Option<&'static str> {
    SWEEP_FRESH.iter().find(|entry| entry.0 == key).map(|entry| entry.1)
}

/// Why a row that needs `parent`, which is measured in a process of its own, is left out of
/// the short run: the parent's own reason (a restart, or anisotropic filtering's textures).
fn fresh_parent_reason(parent: &Row) -> String {
    match fresh_reason(parent.key) {
        Some(why) => format!("needs {}, which {why}", parent.label),
        None => format!("needs {}, which {RESTART}", parent.label),
    }
}

/// The plan for `rows` over the layout's `sections` in `mode`: every row of the Graphics tab
/// and of the Display headings [`DISPLAY_HEADINGS`] sweeps, in the page's order, each either
/// planned or left out with its reason. The run limits it with [`plan_rows`].
#[cfg(test)]
pub(crate) fn plan(sections: &[Section], rows: &[Row], mode: Mode) -> Plan {
    plan_rows(sections, rows, mode, &[])
}

/// Whether the sweep takes a section's rows: the Graphics tab, and the Display headings
/// [`DISPLAY_HEADINGS`] sweeps.
fn swept_section(section: &Section) -> bool {
    let placement = &section.placement;
    match placement.tab {
        "Display" => DISPLAY_HEADINGS.iter().any(|(h, why)| Some(*h) == placement.heading && why.is_none()),
        tab => tab == SWEPT_TAB,
    }
}

/// The keys of `--benchmark-sweep-rows` that name no row the sweep takes (any case), so a
/// misspelt key is refused rather than measuring nothing.
pub(crate) fn unknown_rows(sections: &[Section], only: &[String]) -> Vec<String> {
    only.iter()
        .filter(|k| !sections.iter().filter(|s| swept_section(s)).any(|s| s.keys.iter().any(|key| key.eq_ignore_ascii_case(k))))
        .cloned()
        .collect()
}

/// [`plan`] limited to the rows `only` names (`--benchmark-sweep-rows`; empty: every row). A
/// row it names still has the rows it needs set with it.
pub(crate) fn plan_rows(sections: &[Section], rows: &[Row], mode: Mode, only: &[String]) -> Plan {
    let mut plan = Plan { mode, variants: Vec::new(), skipped: Vec::new(), headings: Vec::new(), left_to_long: 0, only: only.to_vec() };
    for section in sections {
        let placement = &section.placement;
        if placement.tab == "Display" {
            let heading = placement.heading.unwrap_or("");
            match DISPLAY_HEADINGS.iter().find(|entry| entry.0 == heading) {
                Some((_, None)) => {}
                Some((_, Some(why))) => {
                    plan.headings.push((heading, (*why).to_string()));
                    continue;
                }
                None => {
                    plan.headings.push((heading, UNDECIDED_HEADING.to_string()));
                    continue;
                }
            }
        } else if placement.tab != SWEPT_TAB {
            continue;
        }
        for &key in section.keys {
            plan.row(rows, key);
        }
    }
    plan.order_references();
    plan
}

impl Plan {
    fn skip(&mut self, key: &'static str, choice: Option<String>, reason: impl Into<String>) {
        self.skipped.push(Skipped { key, choice, reason: reason.into() });
    }

    /// Plan row `key`, or leave it out with its reason.
    fn row(&mut self, rows: &[Row], key: &'static str) {
        if let Some(why) = left_out(key) {
            return self.skip(key, None, why);
        }
        if !self.only.is_empty() && !self.only.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            return self.skip(key, None, NOT_ASKED);
        }
        let Some(row) = rows.iter().find(|r| r.key == key) else {
            return self.skip(key, None, NOT_REGISTERED);
        };
        if let Kind::List { ask_keep: true, .. } = row.kind {
            return self.skip(key, None, "a list that asks to be kept: it changes the window");
        }
        // The rows it needs, set where the baseline does not have them.
        let mut needed = Vec::new();
        let own_fresh = row.at_start || fresh_reason(key).is_some();
        let mut fresh_parent = None;
        for rule in &row.needs {
            let Some(parent) = rows.iter().find(|r| r.key == rule.parent) else {
                return self.skip(key, None, format!("needs {}, which this run does not register", rule.parent));
            };
            if holds(parent, rule) {
                // On, but greyed itself (its own module's reason, or a rule of its own that
                // does not hold): what it switches does not draw, so neither does this row's
                // change (review point 1).
                if let Some(status) = &parent.status {
                    return self.skip(key, None, format!("needs {}, which is on but greyed here: {status}", parent.label));
                }
                continue;
            }
            if left_out(parent.key).is_some() {
                return self.skip(key, None, format!("needs {}, which the sweep leaves as it is", parent.label));
            }
            if let Some(why) = blocked(parent, rows) {
                return self.skip(key, None, format!("needs {}, {why}", parent.label));
            }
            let Some(value) = fix(parent, rule) else {
                return self.skip(key, None, format!("needs {} on {}, out of reach here", parent.label, rule.choices.join(" or ")));
            };
            if fresh_parent.is_none() && (parent.at_start || fresh_reason(parent.key).is_some()) {
                fresh_parent = Some(parent);
            }
            needed.push(change(parent, value));
        }
        if needed.is_empty() {
            if let Some(status) = &row.status {
                return self.skip(key, None, format!("greyed in this run: {status}"));
            }
        }
        let fresh = own_fresh || fresh_parent.is_some();
        if fresh && self.mode == Mode::Short {
            let why = match (own_fresh, fresh_parent) {
                (false, Some(parent)) => fresh_parent_reason(parent),
                _ => fresh_reason(key).unwrap_or(RESTART).to_string(),
            };
            return self.skip(key, None, why);
        }
        if let Kind::List { choices, .. } = &row.kind {
            for c in choices {
                if c.action {
                    self.skip(key, Some(c.name.clone()), ACTION);
                } else if let Some(why) = &c.unavailable {
                    self.skip(key, Some(c.name.clone()), why.clone());
                }
            }
        }
        let (values, left) = values(row, self.mode);
        self.left_to_long += left;
        if values.is_empty() {
            return self.skip(key, None, "no other value in reach here");
        }
        let reference = (!needed.is_empty()).then(|| self.reference_for(&needed, fresh));
        // Checked by the run once the needed rows are set: the module's own reason, or for a
        // row whose rules the game answers, that answer (review point 2: it may hold whatever
        // the needed rows say).
        let greyed_now = match (needed.is_empty(), row.in_game) {
            (true, _) => None,
            (false, true) => row.status.clone(),
            (false, false) => row.own_status.clone(),
        };
        for value in values {
            let mut changes = needed.clone();
            changes.push(change(row, value));
            // A reference planned earlier for a row that needs this one, with the same change
            // measured the same way: one measurement serves both.
            if let Some(i) = self.find(&changes, fresh) {
                let v = &mut self.variants[i];
                if v.reference_only {
                    v.reference_only = false;
                    v.reference = reference;
                    v.greyed_now.clone_from(&greyed_now);
                    continue;
                }
            }
            self.variants.push(Variant { changes, reference, fresh_process: fresh, reference_only: false, greyed_now: greyed_now.clone() });
        }
    }

    /// The variant with exactly `changes` (by row and value), measured the same way (`fresh`).
    fn find(&self, changes: &[Change], fresh: bool) -> Option<usize> {
        self.variants.iter().position(|v| {
            v.fresh_process == fresh
                && v.changes.len() == changes.len()
                && v.changes.iter().zip(changes).all(|(a, b)| a.key == b.key && a.value == b.value)
        })
    }

    /// The variant with exactly `needed` changed, measured the same way (`fresh`): one planned
    /// already (the needed row's own), else a new one planned for this, which the needed row's
    /// own variant later on the page then becomes.
    fn reference_for(&mut self, needed: &[Change], fresh: bool) -> usize {
        if let Some(i) = self.find(needed, fresh) {
            return i;
        }
        self.variants.push(Variant { changes: needed.to_vec(), reference: None, fresh_process: fresh, reference_only: true, greyed_now: None });
        self.variants.len() - 1
    }

    /// Put each reference before the variants compared with it (review point 6): a reference
    /// planned before its row became that row's own variant keeps the earlier place, and that
    /// row's own reference, planned later, moves up before it. Stable otherwise.
    fn order_references(&mut self) {
        fn visit(at: usize, variants: &[Variant], seen: &mut [bool], order: &mut Vec<usize>) {
            if seen[at] {
                return;
            }
            seen[at] = true;
            if let Some(r) = variants[at].reference {
                visit(r, variants, seen, order);
            }
            order.push(at);
        }
        let mut seen = vec![false; self.variants.len()];
        let mut order = Vec::with_capacity(self.variants.len());
        for at in 0..self.variants.len() {
            visit(at, &self.variants, &mut seen, &mut order);
        }
        let mut new_index = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            new_index[*old] = new;
        }
        let old = std::mem::take(&mut self.variants);
        self.variants = order.iter().map(|&i| old[i].clone()).collect();
        for v in &mut self.variants {
            v.reference = v.reference.map(|r| new_index[r]);
        }
    }

    /// The order the run measures in, one scene and pass: the variants measured in this
    /// process (`None`: a baseline), a baseline at the start, after every [`BASELINE_EVERY`]
    /// variants and at the end, as [`Plan::measurements`] counts them. The variants measured in
    /// a process of their own are not in it.
    pub(crate) fn steps(&self) -> Vec<Option<usize>> {
        let shared: Vec<usize> = (0..self.variants.len()).filter(|&i| !self.variants[i].fresh_process).collect();
        let mut steps = vec![None];
        for group in shared.chunks(BASELINE_EVERY) {
            steps.extend(group.iter().map(|&i| Some(i)));
            steps.push(None);
        }
        steps
    }

    /// The variants as the report names them.
    pub(crate) fn variant_infos(&self) -> Vec<super::sweep_report::VariantInfo> {
        self.variants
            .iter()
            .map(|v| {
                let row = v.row();
                super::sweep_report::VariantInfo {
                    key: row.key.to_owned(),
                    label: row.label.to_owned(),
                    value: row.text.clone(),
                    baseline: row.baseline.clone(),
                    with: v.changes[..v.changes.len() - 1].iter().map(|c| (c.key.to_owned(), c.text.clone())).collect(),
                    reference: v.reference,
                    reference_only: v.reference_only,
                }
            })
            .collect()
    }

    /// How many measurements the plan takes: per scene and pass, its variants and the
    /// baselines measured between them (every [`BASELINE_EVERY`] variants, and once more at
    /// the end), the variants in a process of their own with baselines of their own.
    pub(crate) fn measurements(&self) -> (usize, usize, usize) {
        let fresh = self.variants.iter().filter(|v| v.fresh_process).count();
        let shared = self.variants.len() - fresh;
        let baselines = |n: usize| if n == 0 { 0 } else { 1 + n.div_ceil(BASELINE_EVERY) };
        let baselines = baselines(shared).max(1) + baselines(fresh);
        let per = self.variants.len() + baselines;
        (per, baselines, per * self.mode.scenes().len() * self.mode.passes())
    }

    /// The plan as `--benchmark-sweep-plan` prints it: the variants in order, the rows and
    /// headings left out with their reasons, the counts and the estimate.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        for (n, v) in self.variants.iter().enumerate() {
            let row = v.row();
            let _ = write!(out, "variant {}: {} = {} ({}; baseline {})", n + 1, row.key, row.text, row.label, row.baseline);
            for c in &v.changes[..v.changes.len() - 1] {
                let _ = write!(out, ", with {} = {}", c.key, c.text);
            }
            match v.reference {
                Some(r) => {
                    let _ = write!(out, ", against variant {}", r + 1);
                }
                None => out.push_str(", against the baseline"),
            }
            if v.fresh_process {
                out.push_str(", in a process of its own");
            }
            if v.reference_only {
                out.push_str(" (a reference for the rows that need it)");
            }
            if let Some(greyed) = &v.greyed_now {
                let _ = write!(out, "; greyed at the baseline ({greyed}): checked once the rows it needs are set");
            }
            out.push('\n');
        }
        for s in &self.skipped {
            let _ = match &s.choice {
                Some(choice) => writeln!(out, "skipped: {} {choice}: {}", s.key, s.reason),
                None => writeln!(out, "skipped: {}: {}", s.key, s.reason),
            };
        }
        for (heading, why) in &self.headings {
            let _ = writeln!(out, "skipped heading: Display > {heading}: {why}");
        }
        let references = self.variants.iter().filter(|v| v.reference_only).count();
        let fresh = self.variants.iter().filter(|v| v.fresh_process).count();
        let _ = writeln!(
            out,
            "sweep plan: {} variants ({references} references, {fresh} in a process of their own), {} rows or choices left out, {} headings left out",
            self.variants.len(),
            self.skipped.len(),
            self.headings.len()
        );
        if self.mode == Mode::Short {
            let _ = writeln!(out, "sweep plan: {} list choices between the first and the last are left to the long run", self.left_to_long);
        }
        let (per, baselines, total) = self.measurements();
        let _ = writeln!(
            out,
            "sweep estimate: {total} measurements: {per} per scene and pass ({} variants, {baselines} baselines) x {} scenes x {} passes",
            self.variants.len(),
            self.mode.scenes().len(),
            self.mode.passes()
        );
        out
    }
}

/// `row` set to `value`.
fn change(row: &Row, value: Value) -> Change {
    Change { key: row.key, label: row.label, text: value.text(&row.kind), baseline: row.baseline.text(&row.kind), value }
}

/// Whether `parent`'s baseline meets `rule` (`settings_layout::Rule`: on, a list past its first
/// choice, or one of the named choices; a switch's are "On" and "Off").
fn holds(parent: &Row, rule: &Rule) -> bool {
    match (&parent.kind, &parent.baseline) {
        (_, Value::Switch(on)) => {
            if rule.choices.is_empty() {
                *on
            } else {
                rule.choices.contains(&if *on { "On" } else { "Off" })
            }
        }
        (Kind::List { choices, .. }, Value::Choice(name)) => {
            if rule.choices.is_empty() {
                choices.first().is_some_and(|first| first.name != *name)
            } else {
                rule.choices.contains(&name.as_str())
            }
        }
        (Kind::Slider { min, .. }, Value::Part(v)) => rule.choices.is_empty() && *v > *min,
        _ => false,
    }
}

/// Why `parent`, which a row needs set, cannot be set by the sweep, when so: it asks to be
/// kept, a row it needs itself does not hold at the baseline, or it is greyed here.
fn blocked(parent: &Row, rows: &[Row]) -> Option<String> {
    if let Kind::List { ask_keep: true, .. } = parent.kind {
        return Some("which asks to be kept".into());
    }
    for rule in &parent.needs {
        match rows.iter().find(|r| r.key == rule.parent) {
            Some(grand) if holds(grand, rule) => {}
            Some(grand) => return Some(format!("which itself needs {}", grand.label)),
            None => return Some(format!("which itself needs {}, not registered in this run", rule.parent)),
        }
    }
    parent.status.as_ref().map(|status| format!("which is greyed here: {status}"))
}

/// The value that makes `parent` meet `rule`: a switch on (or the named state), a list's last
/// choice in reach past its first (or the first named one in reach), a slider's top.
fn fix(parent: &Row, rule: &Rule) -> Option<Value> {
    match &parent.kind {
        Kind::Switch => {
            if rule.choices.is_empty() || rule.choices.contains(&"On") {
                Some(Value::Switch(true))
            } else if rule.choices.contains(&"Off") {
                Some(Value::Switch(false))
            } else {
                None
            }
        }
        Kind::List { choices, .. } => {
            let chosen = if rule.choices.is_empty() {
                choices.iter().skip(1).rev().find(|c| c.in_reach())
            } else {
                rule.choices.iter().find_map(|want| choices.iter().find(|c| c.name == *want && c.in_reach()))
            };
            chosen.map(|c| Value::Choice(c.name.clone()))
        }
        Kind::Slider { .. } => rule.choices.is_empty().then_some(Value::Part(1.0)),
    }
}

/// `v` brought into `min..=1` and onto a step, as `nvf_play::settings::Slider::fit` keeps it.
fn fit(v: f32, min: f32, step: f32) -> f32 {
    let step = step.max(1e-3);
    let v = (v.clamp(min, 1.0) / step).round() * step;
    ((v * 1000.0).round() / 1000.0).clamp(min, 1.0)
}

/// The values a row's own variants take, in order: a switch flipped; a list's other choices in
/// reach (short: the first and the last of them); a slider's ends (long: five points across its
/// range), each without the baseline. With them, how many list choices the short run leaves
/// to the long run.
fn values(row: &Row, mode: Mode) -> (Vec<Value>, usize) {
    if let (Kind::List { choices, .. }, baseline) = (&row.kind, &row.baseline) {
        let open: Vec<&Choice> = choices.iter().filter(|c| c.in_reach() && !matches!(baseline, Value::Choice(b) if *b == c.name)).collect();
        let left = if mode == Mode::Short { open.len().saturating_sub(2) } else { 0 };
        let picked = if left > 0 { vec![open[0], open[open.len() - 1]] } else { open };
        return (picked.into_iter().map(|c| Value::Choice(c.name.clone())).collect(), left);
    }
    (point_values(row, mode), 0)
}

/// [`values`] for a switch or a slider.
fn point_values(row: &Row, mode: Mode) -> Vec<Value> {
    match (&row.kind, &row.baseline) {
        (Kind::Switch, Value::Switch(on)) => vec![Value::Switch(!*on)],
        (Kind::Slider { min, step, .. }, Value::Part(baseline)) => {
            let points: Vec<f32> = match mode {
                Mode::Short => vec![*min, 1.0],
                Mode::Long => (0..5).map(|i| *min + (1.0 - *min) * i as f32 / 4.0).collect(),
            };
            let mut out: Vec<Value> = Vec::new();
            for p in points {
                let v = fit(p, *min, *step);
                let taken = out.iter().any(|o| matches!(o, Value::Part(x) if (*x - v).abs() <= 1e-3));
                if (v - *baseline).abs() > 1e-3 && !taken {
                    out.push(Value::Part(v));
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// The registered rows as [`plan`] reads them, from the live registry in `world`: each row's
/// kind and range, its state now (the baseline), its greyed status, its choices out of reach
/// or that are actions, whether it asks to be kept or applies at the next start, and its
/// NEEDS and SHOWN_WITH rules.
pub(crate) fn describe(world: &World) -> Vec<Row> {
    use nvf_play::settings_layout as layout;
    let Some(settings) = world.get_resource::<nvf_play::settings::Settings>() else { return Vec::new() };
    settings
        .list()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (kind, baseline) = match (settings.choices(i), &s.slider) {
                (Some(list), _) => {
                    let action = settings.choice_looks(i).and_then(|looks| looks.action);
                    let choices = (list.names)(world)
                        .into_iter()
                        .map(|name| Choice {
                            unavailable: settings
                                .choice_unavailable(world, i, &name)
                                .or_else(|| (s.key == crate::settings::UPSCALER_KEY).then(|| upscaler_reach(world, &name)).flatten()),
                            action: action.is_some_and(|is_action| is_action(&name)),
                            name,
                        })
                        .collect();
                    (Kind::List { choices, ask_keep: list.ask_keep }, Value::Choice((list.chosen)(world)))
                }
                (None, Some(slider)) => (Kind::Slider { min: slider.min, step: slider.step, shown: slider.shown }, Value::Part((slider.get)(world))),
                (None, None) => (Kind::Switch, Value::Switch((s.get)(world))),
            };
            Row {
                key: s.key,
                label: s.label,
                kind,
                baseline,
                own_status: settings.own_status(world, i).map(str::to_owned),
                status: settings.disabled_status(world, i).map(str::to_owned),
                at_start: settings.applies_at_start(s.key),
                needs: layout::needs(s.key).into_iter().chain(layout::shown_with(s.key)).collect(),
                in_game: settings.needs_in_game(s.key),
            }
        })
        .collect()
}

/// Why an Upscaler choice the row offers cannot draw in this run, by the rule that decides
/// what draws (`upscaler::resolve`): FSR or SGSR 2 where they cannot run (the row holds only
/// DLSS and SGSR 2 out of reach itself; review point 3), DLSS where it would need a restart
/// because Streamline was not loaded at the start (review point 4). The session is the
/// upscaler status's once it exists (the first frame), else read now from the supports (one
/// not decided yet counts as there).
fn upscaler_reach(world: &World, name: &str) -> Option<String> {
    use crate::upscaler::{DlssState, Upscaler, UpscalerStatus};
    let session = match world.get_resource::<UpscalerStatus>() {
        Some(status) => status.session,
        // A support not decided yet counts as there: the plan does not claim what it cannot see.
        None => {
            let fsr = world.get_resource::<crate::fsr::FsrSupport>().is_none_or(|s| s.0);
            // MetalFX only ever runs on macOS; there, a support not decided yet counts as there.
            let metalfx = if crate::upscaler::metalfx_platform() {
                let support = world.get_resource::<crate::fsr::MetalFxSupport>().map_or(crate::fsr::MetalFxSupport(true), |s| crate::fsr::MetalFxSupport(s.0));
                crate::fsr::metalfx_unavailable(fsr, Some(&support))
            } else {
                Some(crate::upscaler::Unavailable::MetalFxUnsupported)
            };
            crate::upscaler::session_now(fsr, world.get_resource::<crate::upscaler::sgsr2::Support>().is_none_or(|s| s.0), metalfx)
        }
    };
    match crate::settings::upscaler_named(name)? {
        // Bilinear draws on every GPU (`upscaler::resolve`).
        Upscaler::Off | Upscaler::Bilinear => None,
        Upscaler::Fsr => session.fsr.map(|why| why.words().to_owned()),
        Upscaler::Sgsr2 => session.sgsr2.map(|why| why.words().to_owned()),
        // Where MetalFX can't run, FSR 3.1 draws on a Mac and nothing off one: either way not MetalFX.
        Upscaler::MetalFx => session.metalfx.map(|why| why.words().to_owned()),
        Upscaler::Dlss => match session.dlss {
            DlssState::Ready => None,
            DlssState::Unavailable(why) => Some(why.words().to_owned()),
            DlssState::NotLoaded => Some(DLSS_RESTART.to_owned()),
        },
    }
}

/// Why DLSS is left out of a run that started without Streamline.
pub(crate) const DLSS_RESTART: &str = "DLSS needs a restart in this run (Streamline was not loaded at the start); measured in the long run";

/// `--benchmark-sweep`: one engine process of the run's first scene registers the rows (and,
/// with `--benchmark-sweep-baseline stored`, reads the INI). With `--benchmark-sweep-plan` it
/// prints the plan and exits; otherwise it measures the short run (`sweep_run.rs`) and this
/// driver writes `sweep.json` and `sweep.md` into the output folder. The long run is planned
/// only so far.
pub(crate) fn run(args: &crate::Args, line: &[String]) -> Result<(), String> {
    let Some(mode) = args.benchmark_sweep else { return Err("no --benchmark-sweep".into()) };
    if args.benchmark.is_some() {
        return Err("--benchmark-sweep chooses its own scenes; leave out --benchmark".into());
    }
    let measure = !args.benchmark_sweep_plan;
    if measure && mode == Mode::Long {
        return Err("--benchmark-sweep long is not measured yet: --benchmark-sweep-plan prints its plan".into());
    }
    let unknown = unknown_rows(nvf_play::settings_layout::SECTIONS, &args.benchmark_sweep_rows);
    if !unknown.is_empty() {
        return Err(format!(
            "--benchmark-sweep-rows: {} is no row the sweep takes (the Graphics tab and Display's Upscaling and Anti-Aliasing rows, by their settings keys)",
            unknown.join(", ")
        ));
    }
    if cfg!(target_os = "android") {
        return Err("benchmark runs require the desktop executable".into());
    }
    let request = Request {
        mode,
        baseline: args.benchmark_sweep_baseline.unwrap_or_default(),
        measure,
        rows: args.benchmark_sweep_rows.clone(),
    };
    let first = mode.scenes()[0];
    // A stock scene: never the scene folder (#5088).
    let path::Selection { scenes, builtin, .. } = path::Suite::select(first, None)?;
    let preset = args.graphics.unwrap_or(crate::graphics::Preset::Vanilla);
    let out = if measure {
        let install = crate::setup::game_install(args.data.as_deref(), true, &|_| {})?;
        Some(super::output_dir(args, &install)?)
    } else {
        None
    };
    eprintln!(
        "benchmark sweep{}: {} run, baseline {}, scenes {}",
        if measure { "" } else { " plan" },
        mode.name(),
        request.baseline.name(),
        mode.scenes().join(", ")
    );
    let raw_path = |scene: &path::Scene| match &out {
        Some(out) => out.join(".sweep.json"),
        // Nothing is measured, so no capture is written.
        None => std::env::temp_dir().join(format!(".nvf-sweep-plan-{}.json", scene.id)),
    };
    let job = Job {
        preset: super::preset_name(preset).to_owned(),
        builtin,
        ttw: false,
        process: Process::Fresh,
        torture: None,
        scenes: scenes.into_iter().map(|scene| SceneJob { report: raw_path(&scene), scene, screenshot: None }).collect(),
        lamp_shadows: None,
        clouds: false,
        stored: true,
        // Set from the child's own command line (`Job::receive`).
        overlay: true,
        quality: None,
        skip_data_errors: false,
        sweep: Some(request),
    };
    let mut child = line[1..].to_vec();
    child.extend(["--benchmark".to_owned(), first.to_owned()]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let label = if measure { "sweep" } else { "sweep plan" };
    super::run_job(&executable, &child, &job, label)?;
    let Some(out) = out else {
        eprintln!("benchmark sweep plan: done; nothing was measured");
        return Ok(());
    };
    let raw_file = &job.scenes[0].report;
    let raw: Option<super::sweep_report::Raw> = super::report::read_json(raw_file)?;
    let raw = raw.ok_or("sweep: the engine process wrote no measurements")?;
    let report = raw.analyse(super::revision());
    super::report::write_json(&out.join("sweep.json"), &report)?;
    let markdown = report.markdown();
    std::fs::write(out.join("sweep.md"), &markdown).map_err(|e| format!("sweep.md: {e}"))?;
    std::fs::remove_file(raw_file).map_err(|e| e.to_string())?;
    println!("{markdown}");
    eprintln!(
        "benchmark sweep complete: {} rows measured, {} not measured, {:.0} s: {}",
        report.rows.len(),
        report.not_measured.len(),
        report.duration_s,
        out.display()
    );
    Ok(())
}

/// In the sweep's engine process with `--benchmark-sweep-plan`, once the rows are registered
/// and read (`apply_stored`): the plan, on standard output, then the process ends.
pub(super) fn print_plan(world: &mut World) {
    let Some(request) = world.get_resource::<Request>().cloned() else { return };
    let rows = describe(world);
    let plan = plan_rows(nvf_play::settings_layout::SECTIONS, &rows, request.mode, &request.rows);
    print!("{}", plan.text());
    world.write_message(AppExit::Success);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::settings_layout::section;

    fn choices(names: &[&str]) -> Vec<Choice> {
        names.iter().map(|n| Choice { name: (*n).to_string(), unavailable: None, action: false }).collect()
    }

    fn row(key: &'static str, kind: Kind, baseline: Value) -> Row {
        Row { key, label: key, kind, baseline, own_status: None, status: None, at_start: false, needs: Vec::new(), in_game: false }
    }

    /// One row of each kind the plan meets (none of them the game's own keys but `quality`).
    fn fixture() -> (Vec<Section>, Vec<Row>) {
        let mut list = choices(&["Off", "Low", "Mid", "High", "Fetch..."]);
        list[3].unavailable = Some("Not on this GPU".into());
        list[4].action = true;
        let mut disabled = row("t-greyed", Kind::Switch, Value::Switch(false));
        disabled.status = Some("Not on this GPU".into());
        let mut restart = row("t-restart", Kind::Switch, Value::Switch(false));
        restart.at_start = true;
        let mut child = row("t-child", Kind::Switch, Value::Switch(false));
        child.needs = vec![Rule { parent: "t-switch", choices: &[], why: "" }];
        child.status = Some("Needs t-switch.".into());
        let rows = vec![
            row("t-switch", Kind::Switch, Value::Switch(false)),
            row("t-list", Kind::List { choices: list, ask_keep: false }, Value::Choice("Off".into())),
            row("t-slider", Kind::Slider { min: 0.2, step: 0.1, shown: None }, Value::Part(0.6)),
            disabled,
            row("t-window", Kind::List { choices: choices(&["800x600", "1024x768"]), ask_keep: true }, Value::Choice("800x600".into())),
            restart,
            child,
            row("t-upscale", Kind::List { choices: choices(&["Off", "On"]), ask_keep: false }, Value::Choice("Off".into())),
        ];
        static GRAPHICS: [&str; 9] = ["quality", "t-switch", "t-list", "t-slider", "t-greyed", "t-window", "t-restart", "t-child", "t-missing"];
        let sections = vec![
            section("Display", Some("Screen"), &["t-display"]),
            section("Display", Some("Upscaling and Anti-Aliasing"), &["t-upscale"]),
            section("Display", Some("Something New"), &["t-new"]),
            section("Gameplay", Some("Game"), &["t-gameplay"]),
            section("Graphics", Some("Test"), &GRAPHICS),
        ];
        (sections, rows)
    }

    fn reason<'a>(plan: &'a Plan, key: &str, choice: Option<&str>) -> Option<&'a str> {
        plan.skipped.iter().find(|s| s.key == key && s.choice.as_deref() == choice).map(|s| s.reason.as_str())
    }

    fn planned(plan: &Plan, key: &str) -> Vec<String> {
        plan.variants.iter().filter(|v| !v.reference_only && v.row().key == key).map(|v| v.row().text.clone()).collect()
    }

    #[test]
    fn the_short_plan_takes_each_rows_ends_and_leaves_out_the_rest_with_reasons() {
        let (sections, rows) = fixture();
        let plan = plan(&sections, &rows, Mode::Short);
        // In the page's order: Display's swept heading first, then the Graphics rows.
        assert_eq!(plan.variants[0].row().key, "t-upscale");
        assert_eq!(planned(&plan, "t-upscale"), ["On"]);
        assert_eq!(planned(&plan, "t-switch"), ["On"], "a switch flipped from its baseline");
        assert_eq!(planned(&plan, "t-list"), ["Low", "Mid"], "the first and last other choice in reach");
        assert_eq!(planned(&plan, "t-slider"), ["20%", "100%"], "a slider's ends");
        assert_eq!(reason(&plan, "quality", None), Some("it sets other rows"));
        assert_eq!(reason(&plan, "t-greyed", None), Some("greyed in this run: Not on this GPU"));
        assert_eq!(reason(&plan, "t-window", None), Some("a list that asks to be kept: it changes the window"));
        assert_eq!(reason(&plan, "t-restart", None), Some(RESTART));
        assert_eq!(reason(&plan, "t-missing", None), Some(NOT_REGISTERED));
        assert_eq!(reason(&plan, "t-list", Some("High")), Some("Not on this GPU"));
        assert_eq!(reason(&plan, "t-list", Some("Fetch...")), Some(ACTION));
        assert!(reason(&plan, "t-gameplay", None).is_none() && planned(&plan, "t-gameplay").is_empty(), "other tabs are not the sweep's");
        assert_eq!(
            plan.headings,
            [("Screen", "the window is the benchmark's own (--size)".to_string()), ("Something New", UNDECIDED_HEADING.to_string())]
        );
        // The row that needs another: planned with it on, against the needed row's own variant.
        let child = plan.variants.iter().find(|v| v.row().key == "t-child").unwrap();
        assert_eq!(child.changes.iter().map(|c| (c.key, c.text.as_str())).collect::<Vec<_>>(), [("t-switch", "On"), ("t-child", "On")]);
        let reference = &plan.variants[child.reference.unwrap()];
        assert_eq!(reference.changes.len(), 1);
        assert_eq!((reference.row().key, reference.row().text.as_str()), ("t-switch", "On"));
        assert!(!reference.reference_only, "the switch's own variant serves");
        assert!(plan.variants.iter().all(|v| !v.fresh_process));
        let text = plan.text();
        assert!(text.contains("variant 2: t-switch = On (t-switch; baseline Off), against the baseline\n"), "{text}");
        assert!(text.contains("skipped: quality: it sets other rows\n"), "{text}");
        assert!(text.contains("skipped: t-list High: Not on this GPU\n"), "{text}");
        assert!(text.contains("skipped heading: Display > Screen: "), "{text}");
        assert!(text.contains("sweep plan: 7 variants (0 references, 0 in a process of their own), "), "{text}");
        // 7 variants, a baseline at the start and after every 4: 3 baselines, 1 scene, 1 pass.
        assert_eq!(plan.measurements(), (10, 3, 10));
    }

    #[test]
    fn the_long_plan_takes_every_choice_five_slider_points_and_restart_rows_in_their_own_process() {
        let (sections, mut rows) = fixture();
        // The needed row is one that takes a restart: the reference is planned for it.
        rows[0].at_start = true;
        let plan = plan(&sections, &rows, Mode::Long);
        assert_eq!(planned(&plan, "t-list"), ["Low", "Mid"], "every other choice in reach");
        assert_eq!(planned(&plan, "t-slider"), ["20%", "40%", "80%", "100%"], "five points, the baseline's left out");
        let restart = plan.variants.iter().find(|v| v.row().key == "t-restart").unwrap();
        assert!(restart.fresh_process && restart.reference.is_none());
        let child = plan.variants.iter().find(|v| v.row().key == "t-child").unwrap();
        assert!(child.fresh_process, "it needs a row that takes a restart");
        let reference = &plan.variants[child.reference.unwrap()];
        assert!(reference.fresh_process && reference.row().key == "t-switch");
        assert!(plan.text().contains(", in a process of its own"));
        // In the short run both are left out as needing a restart.
        let short = super::plan(&sections, &rows, Mode::Short);
        assert_eq!(reason(&short, "t-switch", None), Some(RESTART));
        assert_eq!(
            reason(&short, "t-child", None),
            Some("needs t-switch, which needs a restart; measured in the long run"),
            "live itself: the restart is its parent's"
        );
        let (per, _, total) = plan.measurements();
        assert_eq!(total, per * 4 * 2, "four scenes, two passes");
    }

    #[test]
    fn a_reference_planned_before_its_row_becomes_that_rows_own_variant() {
        let mut list = row("t-up", Kind::List { choices: choices(&["Off", "A", "B"]), ask_keep: false }, Value::Choice("Off".into()));
        if let Kind::List { choices, .. } = &mut list.kind {
            choices[2].unavailable = Some("No B here".into());
        }
        let mut needs_b = row("t-needs-b", Kind::Switch, Value::Switch(false));
        needs_b.needs = vec![Rule { parent: "t-up", choices: &["B"], why: "" }];
        let mut needs_a = row("t-needs-a", Kind::Switch, Value::Switch(false));
        needs_a.needs = vec![Rule { parent: "t-up", choices: &["A"], why: "" }];
        // The needed row comes after its dependant on the page.
        static KEYS: [&str; 3] = ["t-needs-b", "t-needs-a", "t-up"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[list, needs_b, needs_a], Mode::Short);
        assert_eq!(reason(&plan, "t-needs-b", None), Some("needs t-up on B, out of reach here"));
        let a = plan.variants.iter().find(|v| v.row().key == "t-needs-a").unwrap();
        let reference = &plan.variants[a.reference.unwrap()];
        assert_eq!((reference.row().key, reference.row().text.as_str()), ("t-up", "A"));
        assert!(!reference.reference_only, "t-up's own variant, planned once, serves as the reference");
        assert_eq!(planned(&plan, "t-up"), ["A"]);
        assert_eq!(plan.variants.iter().filter(|v| v.row().key == "t-up").count(), 1, "no second measurement of the same change");
    }

    #[test]
    fn a_needed_row_that_cannot_be_set_makes_its_dependant_a_skip_with_the_reason() {
        let mut greyed = row("t-greyed-parent", Kind::Switch, Value::Switch(false));
        greyed.own_status = Some("Not on this GPU".into());
        greyed.status = Some("Not on this GPU".into());
        let mut kept = row("t-kept-parent", Kind::List { choices: choices(&["Off", "On"]), ask_keep: true }, Value::Choice("Off".into()));
        kept.label = "Kept";
        let grand = row("t-grand", Kind::Switch, Value::Switch(false));
        let mut needy = row("t-needy-parent", Kind::Switch, Value::Switch(false));
        needy.needs = vec![Rule { parent: "t-grand", choices: &[], why: "" }];
        let child = |key: &'static str, parent: &'static str| {
            let mut r = row(key, Kind::Switch, Value::Switch(false));
            r.needs = vec![Rule { parent, choices: &[], why: "" }];
            r
        };
        let rows = [
            greyed,
            kept,
            grand,
            needy,
            child("t-on-greyed", "t-greyed-parent"),
            child("t-on-kept", "t-kept-parent"),
            child("t-on-needy", "t-needy-parent"),
        ];
        static KEYS: [&str; 3] = ["t-on-greyed", "t-on-kept", "t-on-needy"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &rows, Mode::Long);
        assert_eq!(reason(&plan, "t-on-greyed", None), Some("needs t-greyed-parent, which is greyed here: Not on this GPU"));
        assert_eq!(reason(&plan, "t-on-kept", None), Some("needs Kept, which asks to be kept"));
        assert_eq!(reason(&plan, "t-on-needy", None), Some("needs t-needy-parent, which itself needs t-grand"));
        assert!(plan.variants.is_empty());
    }

    #[test]
    fn a_rows_own_greyed_reason_is_kept_apart_from_its_rules() {
        let parent = row("t-parent", Kind::Switch, Value::Switch(false));
        // Greyed by its own module while the row it needs is off (as the DLSS model row while
        // DLSS does not draw): planned with the parent set, the reason said.
        let mut by_parent = row("t-by-parent", Kind::Switch, Value::Switch(false));
        by_parent.needs = vec![Rule { parent: "t-parent", choices: &[], why: "" }];
        by_parent.own_status = Some("Parent only".into());
        by_parent.status = Some("Parent only".into());
        // Greyed by its own module with its rules holding: left out.
        let mut on = row("t-on", Kind::Switch, Value::Switch(true));
        on.label = "On parent";
        let mut held = row("t-held", Kind::Switch, Value::Switch(false));
        held.needs = vec![Rule { parent: "t-on", choices: &[], why: "" }];
        held.own_status = Some("Built-in (NVF_FFX_API=0)".into());
        held.status = Some("Built-in (NVF_FFX_API=0)".into());
        static KEYS: [&str; 2] = ["t-by-parent", "t-held"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[parent, by_parent, on, held], Mode::Short);
        let v = plan.variants.iter().find(|v| v.row().key == "t-by-parent").unwrap();
        assert_eq!(v.greyed_now.as_deref(), Some("Parent only"));
        assert!(plan.text().contains("; greyed at the baseline (Parent only): checked once the rows it needs are set"));
        assert_eq!(reason(&plan, "t-held", None), Some("greyed in this run: Built-in (NVF_FFX_API=0)"));
    }

    #[test]
    fn a_reference_is_measured_the_way_its_dependant_is() {
        let parent = row("t-parent", Kind::Switch, Value::Switch(false));
        let mut live = row("t-live", Kind::Switch, Value::Switch(false));
        live.needs = vec![Rule { parent: "t-parent", choices: &[], why: "" }];
        let mut restart = row("t-restart-child", Kind::Switch, Value::Switch(false));
        restart.needs = vec![Rule { parent: "t-parent", choices: &[], why: "" }];
        restart.at_start = true;
        static KEYS: [&str; 3] = ["t-parent", "t-live", "t-restart-child"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[parent, live, restart], Mode::Long);
        fn reference_of<'a>(plan: &'a Plan, key: &str) -> &'a Variant {
            let v = plan.variants.iter().find(|v| v.row().key == key && v.changes.len() == 2).unwrap();
            &plan.variants[v.reference.unwrap()]
        }
        let shared = reference_of(&plan, "t-live");
        assert!(!shared.fresh_process && !shared.reference_only, "the parent's own shared variant");
        let fresh = reference_of(&plan, "t-restart-child");
        assert!(fresh.fresh_process && fresh.reference_only, "its own process, as its dependant");
        assert_eq!(plan.variants.iter().filter(|v| v.changes.len() == 1 && v.row().key == "t-parent").count(), 2);
    }

    #[test]
    fn the_short_plan_says_how_many_list_choices_it_leaves_to_the_long_run() {
        let wide = row("t-wide", Kind::List { choices: choices(&["Off", "1", "2", "3", "4"]), ask_keep: false }, Value::Choice("Off".into()));
        static KEYS: [&str; 1] = ["t-wide"];
        let sections = [section("Graphics", None, &KEYS)];
        let short = plan(&sections, std::slice::from_ref(&wide), Mode::Short);
        assert_eq!(planned(&short, "t-wide"), ["1", "4"]);
        assert_eq!(short.left_to_long, 2);
        assert!(short.text().contains("sweep plan: 2 list choices between the first and the last are left to the long run\n"));
        let long = plan(&sections, std::slice::from_ref(&wide), Mode::Long);
        assert_eq!(long.left_to_long, 0);
        assert!(!long.text().contains("left to the long run"));
    }

    #[test]
    fn the_sweep_options_parse_and_only_the_plan_runs() {
        use clap::Parser;
        let parse = |opts: &[&str]| {
            let line = std::iter::once("nvforever").chain(opts.iter().copied()).map(String::from).collect();
            crate::Args::try_parse_from(crate::with_default_mode(line))
        };
        let bare = parse(&["--benchmark-sweep", "--benchmark-sweep-plan"]).unwrap();
        assert_eq!(bare.benchmark_sweep, Some(Mode::Short), "short when given bare");
        assert!(bare.benchmark_sweep_plan && !bare.play && !bare.menu, "a mode of its own");
        assert_eq!(bare.benchmark_sweep_baseline, None);
        let long = parse(&["--benchmark-sweep", "long", "--benchmark-sweep-baseline", "stored"]).unwrap();
        assert_eq!(long.benchmark_sweep, Some(Mode::Long));
        assert_eq!(long.benchmark_sweep_baseline, Some(Baseline::Stored));
        assert_eq!(parse(&["--benchmark-sweep=long"]).unwrap().benchmark_sweep, Some(Mode::Long));
        assert!(parse(&["--benchmark-sweep", "medium"]).is_err());
        assert!(parse(&["--benchmark-sweep", "--benchmark-sweep-baseline", "ini"]).is_err());
        assert!(parse(&["--benchmark-sweep", "--play"]).is_err());
        // What --benchmark refuses is refused here, by the option typed, not in the child.
        for given in [&["--cell", "Goodsprings"][..], &["--world", "WastelandNV"], &["--hour", "12"], &["--run-seconds", "20"], &["--weather", "NVWastelandClear"]] {
            let line: Vec<&str> = ["--benchmark-sweep", "--benchmark-sweep-plan"].into_iter().chain(given.iter().copied()).collect();
            let refused = parse(&line).err().unwrap_or_else(|| panic!("{given:?} taken with the sweep"));
            assert_eq!(refused.kind(), clap::error::ErrorKind::ArgumentConflict, "{given:?}");
        }
        // Without a mode on the line the default mode's --play makes clap drop `requires`
        // (main.rs refuses them itself); on the bare line clap's own rule holds.
        assert!(crate::Args::try_parse_from(["nvforever", "--benchmark-sweep-plan"]).is_err());
        assert!(crate::Args::try_parse_from(["nvforever", "--benchmark-sweep-baseline", "stored"]).is_err());
        // The long run is planned only: measuring it is refused before any process starts.
        let measure = parse(&["--benchmark-sweep", "long"]).unwrap();
        let refused = run(&measure, &[]).unwrap_err();
        assert!(refused.contains("long is not measured yet"), "{refused}");
        let out = parse(&["--benchmark-sweep", "--benchmark-out", "somewhere"]).unwrap();
        assert!(out.benchmark_out.is_some(), "--benchmark-out goes with a sweep");
        let with_scene = parse(&["--benchmark-sweep", "--benchmark-sweep-plan", "--benchmark", "all"]).unwrap();
        assert!(run(&with_scene, &[]).unwrap_err().contains("leave out --benchmark"));
        // The engine process's job carries the request.
        let request = Request { mode: Mode::Long, baseline: Baseline::Stored, measure: false, rows: Vec::new() };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(json, r#"{"mode":"long","baseline":"stored","measure":false}"#);
        assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), request);
        let limited = parse(&["--benchmark-sweep", "--benchmark-sweep-rows", "bloom,fog"]).unwrap();
        assert_eq!(limited.benchmark_sweep_rows, ["bloom", "fog"]);
        // A key the sweep does not take is refused before any process starts.
        let misspelt = parse(&["--benchmark-sweep", "--benchmark-sweep-rows", "bloom,blom"]).unwrap();
        let refused = run(&misspelt, &[]).unwrap_err();
        assert!(refused.starts_with("--benchmark-sweep-rows: blom is no row the sweep takes"), "{refused}");
    }

    #[test]
    fn a_parent_that_is_on_but_greyed_leaves_its_dependant_out() {
        // Review point 1: the parent holds at the baseline but is greyed itself.
        let mut parent = row("t-parent", Kind::Switch, Value::Switch(true));
        parent.label = "Parent";
        parent.status = Some("Not on this GPU".into());
        let mut child = row("t-child", Kind::Switch, Value::Switch(false));
        child.needs = vec![Rule { parent: "t-parent", choices: &[], why: "" }];
        static KEYS: [&str; 1] = ["t-child"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[parent, child], Mode::Short);
        assert_eq!(reason(&plan, "t-child", None), Some("needs Parent, which is on but greyed here: Not on this GPU"));
        assert!(plan.variants.is_empty());
    }

    #[test]
    fn a_row_whose_rules_the_game_answers_is_checked_by_that_answer() {
        // Review point 2: its status is the game's own answer, not only its module's reason.
        let parent = row("t-parent", Kind::Switch, Value::Switch(false));
        let mut child = row("t-in-game", Kind::Switch, Value::Switch(false));
        child.needs = vec![Rule { parent: "t-parent", choices: &[], why: "" }];
        child.in_game = true;
        child.status = Some("Yields to the light in the air".into());
        static KEYS: [&str; 1] = ["t-in-game"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[parent, child], Mode::Short);
        let v = plan.variants.iter().find(|v| v.row().key == "t-in-game").unwrap();
        assert_eq!(v.greyed_now.as_deref(), Some("Yields to the light in the air"));
    }

    #[test]
    fn a_row_needing_anisotropic_filtering_says_why_it_waits_for_the_long_run() {
        // Review point 5: the parent's own reason, not a restart it does not need.
        let mut aniso = row("anisotropic", Kind::Switch, Value::Switch(false));
        aniso.label = "Anisotropic filtering";
        let mut child = row("t-sharp", Kind::Switch, Value::Switch(false));
        child.needs = vec![Rule { parent: "anisotropic", choices: &[], why: "" }];
        static KEYS: [&str; 2] = ["anisotropic", "t-sharp"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = plan(&sections, &[aniso, child], Mode::Short);
        assert_eq!(reason(&plan, "anisotropic", None), Some(SWEEP_FRESH[0].1));
        assert_eq!(
            reason(&plan, "t-sharp", None),
            Some("needs Anisotropic filtering, which applies to textures loaded after the change; measured in the long run")
        );
    }

    #[test]
    fn a_merged_reference_comes_before_the_variants_compared_with_it() {
        // Review point 6: whatever the merges leave, a variant is measured after the one it is
        // compared with, and the indices follow the move.
        let change = |key: &'static str| Change { key, label: key, value: Value::Switch(true), text: "On".into(), baseline: "Off".into() };
        let variant = |key, reference| Variant { changes: vec![change(key)], reference, fresh_process: false, reference_only: false, greyed_now: None };
        let mut plan = Plan { mode: Mode::Short, variants: vec![variant("a", Some(2)), variant("b", None), variant("c", Some(1))], skipped: Vec::new(), headings: Vec::new(), left_to_long: 0, only: Vec::new() };
        plan.order_references();
        let order: Vec<(&str, Option<usize>)> = plan.variants.iter().map(|v| (v.row().key, v.reference)).collect();
        assert_eq!(order, [("b", None), ("c", Some(0)), ("a", Some(1))]);
        // A plan that merged a reference into its row's own variant keeps the rule too.
        let mut list = row("t-up", Kind::List { choices: choices(&["Off", "A"]), ask_keep: false }, Value::Choice("Off".into()));
        list.label = "Up";
        let mut needs_a = row("t-needs-a", Kind::Switch, Value::Switch(false));
        needs_a.needs = vec![Rule { parent: "t-up", choices: &["A"], why: "" }];
        static KEYS: [&str; 2] = ["t-needs-a", "t-up"];
        let sections = [section("Graphics", None, &KEYS)];
        let plan = super::plan(&sections, &[list, needs_a], Mode::Short);
        for (i, v) in plan.variants.iter().enumerate() {
            assert!(v.reference.is_none_or(|r| r < i), "variant {} before its reference", i + 1);
        }
    }

    #[test]
    fn the_steps_put_a_baseline_first_after_every_four_variants_and_last() {
        let (sections, rows) = fixture();
        let plan = plan(&sections, &rows, Mode::Short);
        let steps = plan.steps();
        assert_eq!(steps, [None, Some(0), Some(1), Some(2), Some(3), None, Some(4), Some(5), Some(6), None]);
        let (per, baselines, _) = plan.measurements();
        assert_eq!((steps.len(), steps.iter().filter(|s| s.is_none()).count()), (per, baselines), "as the estimate counts them");
        let infos = plan.variant_infos();
        let child = infos.iter().find(|i| i.key == "t-child").unwrap();
        assert_eq!(child.with, [("t-switch".to_string(), "On".to_string())]);
        assert_eq!(child.reference.map(|r| infos[r].key.as_str()), Some("t-switch"));
    }

    #[test]
    fn a_limited_sweep_keeps_the_rows_asked_for_and_what_they_need() {
        let (sections, rows) = fixture();
        let plan = plan_rows(&sections, &rows, Mode::Short, &["t-child".to_string(), "T-Slider".to_string()]);
        let keys: Vec<&str> = plan.variants.iter().map(|v| v.row().key).collect();
        assert_eq!(keys, ["t-slider", "t-slider", "t-switch", "t-child"], "t-switch only as t-child's reference");
        assert!(plan.variants.iter().find(|v| v.row().key == "t-switch").unwrap().reference_only);
        assert_eq!(reason(&plan, "t-list", None), Some(NOT_ASKED));
        assert_eq!(reason(&plan, "quality", None), Some("it sets other rows"), "left out for its own reason first");
    }

    #[test]
    fn rows_the_sweep_does_not_take_are_named() {
        let (sections, _) = fixture();
        let only = |keys: &[&str]| keys.iter().map(|k| (*k).to_string()).collect::<Vec<_>>();
        assert!(unknown_rows(&sections, &only(&["t-switch", "T-UPSCALE"])).is_empty(), "a Graphics row and a swept Display heading's, any case");
        assert_eq!(unknown_rows(&sections, &only(&["t-swich", "t-display", "t-gameplay"])), ["t-swich", "t-display", "t-gameplay"], "a misspelt key, a left-out heading's row, another tab's");
        assert!(unknown_rows(nvf_play::settings_layout::SECTIONS, &only(&["bloom", "anti-aliasing"])).is_empty(), "the smoke scenario's rows");
    }

    #[test]
    fn slider_points_are_fitted_to_the_steps() {
        assert_eq!(fit(0.56, 0.0, 0.1), 0.6);
        assert_eq!(fit(1.2, 0.25, 0.25), 1.0);
        assert_eq!(fit(0.0, 0.25, 0.25), 0.25);
    }
}
