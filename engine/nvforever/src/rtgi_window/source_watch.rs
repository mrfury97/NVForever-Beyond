//! Exterior source decisions are made on sampled phases, independently of worker latency and
//! the scene rebuild budget. The last accepted phase remains available while a replacement waits.

use crate::rtgi_collect::capture::{Capture, TranslucentWatch as Row, WindowScope, MAX_WATCHED_BLENDS};
use bevy::prelude::{info, Entity};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(500);
const SETTLE: Duration = Duration::from_millis(1500);
const REDISCOVER: Duration = Duration::from_secs(30);
const DISCOVERY_STEPS: usize = 512;
const CYCLE_WINDOW: Duration = Duration::from_secs(60);
const EDGES: usize = 5;
const MAX_REBUILDS: u32 = 6;

#[derive(Default)]
pub(super) struct RebuildBudget {
    used: u32,
    after: Option<Instant>,
}

impl RebuildBudget {
    pub(super) fn allows(&self, now: Instant) -> bool {
        self.used < MAX_REBUILDS && self.after.is_none_or(|at| now >= at)
    }

    pub(super) fn charge(&mut self, now: Instant) {
        self.after = Some(now + Duration::from_secs(10 << self.used));
        self.used += 1;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Refresh {
    Relight,
    Rebuild,
}

fn same_geometry(a: &Row, b: &Row) -> bool {
    a.reference == b.reference
        && a.mesh == b.mesh
        && a.transform
            .iter()
            .zip(b.transform)
            .all(|(a, b)| (a[3] - b[3]).abs() <= 0.5 && (0..3).all(|i| (a[i] - b[i]).abs() <= 0.01 * a[i].abs().max(b[i].abs()).max(0.01)))
}

fn difference(a: Option<Row>, b: Option<Row>) -> Option<Refresh> {
    match (a, b) {
        (None, None) => None,
        (Some(a), Some(b)) if same_geometry(&a, &b) => {
            // UV scrolling within one clip is sampled at a phase boundary. A new clip may
            // select a different texture region even with identical material coefficients.
            let mut material = b.material;
            material.uv = a.material.uv;
            (a.active != b.active || (a.active && (a.clip != b.clip || a.images != b.images || a.material != material))).then_some(Refresh::Relight)
        }
        (a, b) if a.is_some_and(|row| row.active) || b.is_some_and(|row| row.active) => Some(Refresh::Rebuild),
        _ => None,
    }
}

#[derive(Clone)]
struct Track {
    installed: Option<Row>,
    phase: Option<Row>,
    since: Instant,
    clip_since: Instant,
    lit_in_clip: Option<Row>,
    edges: VecDeque<(Instant, Option<Row>)>,
    mean: Option<Vec<(Row, f32)>>,
    force_light: bool,
}

impl Track {
    fn new(row: Option<Row>, now: Instant) -> Self {
        Self {
            installed: row,
            phase: row,
            since: now,
            clip_since: now,
            lit_in_clip: row.filter(|r| r.active),
            edges: VecDeque::new(),
            mean: None,
            force_light: false,
        }
    }

    fn see(&mut self, row: Option<Row>, now: Instant) {
        if self.phase.map(|r| r.clip) != row.map(|r| r.clip) {
            self.clip_since = now;
            self.lit_in_clip = None;
        }
        if row.is_some_and(|r| r.active) {
            self.lit_in_clip = row;
        }
        // A script can select a different clip (or move a blinking sign) while the old
        // clip is still flashing. Its mean is valid only for the clips and poses sampled.
        if self.mean.is_some()
            && row
                .is_some_and(|r| r.active && !self.edges.iter().any(|(_, was)| was.is_some_and(|was| was.clip == r.clip && same_geometry(&was, &r))))
        {
            self.mean = None;
            self.force_light = true;
            self.edges.clear();
        }
        if difference(self.phase, row).is_none() {
            // Retain the anchor for movement tolerance but remember the latest UV sample.
            if row.is_none_or(|r| !r.active) {
                self.phase = row;
                if self.mean.is_none() && self.installed.is_none_or(|r| !r.active) {
                    self.installed = row;
                }
            } else if let (Some(old), Some(new)) = (&mut self.phase, row) {
                old.material.uv = new.material.uv;
            }
            if self.mean.is_some() && now.duration_since(self.since) >= CYCLE_WINDOW {
                self.mean = None;
                self.edges.clear();
                self.force_light = true;
            }
            return;
        }
        self.phase = row;
        self.since = now;
        if self.mean.is_some() {
            return;
        }
        self.edges.retain(|(at, _)| now.duration_since(*at) <= CYCLE_WINDOW);
        self.edges.push_back((now, row));
        if self.edges.len() > EDGES {
            self.edges.pop_front();
        }
        // A growing sign or a fade through five distinct intensities is not a cycle.
        if self.edges.len() == EDGES && self.edges.iter().take(EDGES - 1).any(|(_, old)| difference(*old, row).is_none()) {
            let total = now.duration_since(self.edges[0].0).as_secs_f32();
            let mut mean: Vec<(Row, f32)> = Vec::new();
            for ((start, phase), (end, _)) in self.edges.iter().zip(self.edges.iter().skip(1)) {
                if let Some(lit) = phase.filter(|p| p.active) {
                    let weight = end.duration_since(*start).as_secs_f32() / total;
                    if let Some((_, sum)) = mean
                        .iter_mut()
                        .find(|(p, _)| p.transform == lit.transform && p.mesh == lit.mesh && p.material == lit.material && p.images == lit.images)
                    {
                        *sum += weight;
                    } else {
                        mean.push((lit, weight));
                    }
                }
            }
            if let Some(source) = self.edges.iter().find_map(|(_, r)| *r) {
                info!(
                    "rtgi window: cycling translucent source ref {:08X} shape {:?}; holding the time-averaged emission",
                    source.reference, source.entity
                );
            }
            self.mean = Some(mean);
            self.force_light = true;
        }
    }

    // A script's durable clip selection must survive flashes within that clip. Remember a
    // lit sample so that polling between flashes can still admit the selected sign.
    fn target(&self, now: Instant) -> Option<Row> {
        if let (Some(was), Some(lit)) = (self.installed, self.lit_in_clip) {
            if was.clip != lit.clip && now.duration_since(self.clip_since) >= SETTLE {
                return Some(lit);
            }
        }
        self.phase
    }

    fn due(&self, now: Instant) -> Option<Refresh> {
        if self.mean.is_some() {
            return self.force_light.then_some(Refresh::Relight);
        }
        let target = self.target(now);
        let clip_settled = self.installed.zip(target).is_some_and(|(a, b)| a.clip != b.clip && now.duration_since(self.clip_since) >= SETTLE);
        if !clip_settled && now.duration_since(self.since) < SETTLE {
            return None;
        }
        difference(self.installed, target).or(self.force_light.then_some(Refresh::Relight))
    }
}

pub(super) struct SourceWatch {
    tracks: BTreeMap<Entity, Track>,
    static_sources: BTreeMap<Entity, Row>,
    next: Instant,
    discover: Instant,
    walk: Vec<(Entity, usize)>,
    found: BTreeSet<Entity>,
}

impl SourceWatch {
    pub(super) fn new(mut rows: Vec<Row>, now: Instant, previous: Option<&Self>, keep_absent: bool) -> Self {
        let static_sources = rows.split_off(rows.len().min(MAX_WATCHED_BLENDS)).into_iter().map(|r| (r.entity, r)).collect();
        let mut tracks: BTreeMap<_, _> = rows
            .into_iter()
            .map(|r| {
                let mut track = previous.and_then(|w| w.tracks.get(&r.entity)).cloned().unwrap_or_else(|| Track::new(Some(r), now));
                track.see(Some(r), now);
                track.installed = track.target(now).filter(|target| target.clip == r.clip).or(Some(r));
                track.force_light = false;
                (r.entity, track)
            })
            .collect();
        if let Some(previous) = previous.filter(|_| keep_absent) {
            for (id, old) in &previous.tracks {
                if tracks.len() == MAX_WATCHED_BLENDS {
                    break;
                }
                tracks.entry(*id).or_insert_with(|| {
                    let mut track = old.clone();
                    track.see(None, now);
                    track.installed = None;
                    track.force_light = false;
                    track
                });
            }
        }
        Self { tracks, static_sources, next: now + POLL, discover: now + REDISCOVER, walk: Vec::new(), found: BTreeSet::new() }
    }

    pub(super) fn due(&self, now: Instant) -> bool {
        !self.walk.is_empty() || now >= self.discover || (!self.tracks.is_empty() && now >= self.next)
    }

    pub(super) fn poll(&mut self, now: Instant, capture: &Capture, scope: &WindowScope) -> Result<(), String> {
        if self.walk.is_empty() && now >= self.discover {
            self.walk.extend(scope.cells.iter().map(|&cell| (cell, 0)));
            self.found.clear();
            self.discover = now + REDISCOVER;
        }
        if !self.walk.is_empty() {
            let page = capture.discovery_page(&mut self.walk, DISCOVERY_STEPS);
            for row in capture.translucent_watch(scope, Some(&page), DISCOVERY_STEPS)? {
                self.found.insert(row.entity);
                if self.found.len() > MAX_WATCHED_BLENDS {
                    self.found.pop_last();
                }
            }
            if self.walk.is_empty() {
                // A completed walk can miss an entity reparented mid-walk. Only direct reads
                // decide absence. Drop old tombstones once their classification window ends.
                self.tracks
                    .retain(|_, t| t.installed.is_some() || t.phase.is_some() || t.mean.is_some() || now.duration_since(t.since) <= CYCLE_WINDOW);
                for &id in &self.found {
                    if self.tracks.len() < MAX_WATCHED_BLENDS {
                        self.tracks.entry(id).or_insert_with(|| Track::new(self.static_sources.remove(&id), now));
                    }
                }
                self.discover = now + REDISCOVER;
            }
        }
        if now >= self.next {
            self.next = now + POLL;
            let ids: Vec<_> = self.tracks.keys().copied().collect();
            let rows = capture.translucent_watch(scope, Some(&ids), MAX_WATCHED_BLENDS)?;
            let live: BTreeMap<_, _> = rows.into_iter().map(|r| (r.entity, r)).collect();
            for (id, track) in &mut self.tracks {
                track.see(live.get(id).copied(), now);
            }
        }
        Ok(())
    }

    pub(super) fn decision(&self, now: Instant, budget: &RebuildBudget) -> Option<Refresh> {
        let mut light = None;
        for track in self.tracks.values() {
            match track.due(now) {
                Some(Refresh::Rebuild) if budget.allows(now) => return Some(Refresh::Rebuild),
                Some(Refresh::Relight) => light = Some(Refresh::Relight),
                _ => {}
            }
        }
        light
    }

    /// Commit only the settled light changes. Geometry awaiting the visit budget keeps its
    /// installed phase, even when a different source causes a relight.
    pub(super) fn accept_light(&mut self, now: Instant) {
        for track in self.tracks.values_mut().filter(|t| t.due(now) == Some(Refresh::Relight)) {
            track.installed = track.target(now);
            track.force_light = false;
        }
    }

    pub(super) fn poses(&self) -> Vec<(Row, f32)> {
        let mut poses: Vec<_> = self.static_sources.values().map(|r| (*r, 1.0)).collect();
        for track in self.tracks.values() {
            if let Some(mean) = &track.mean {
                poses.extend(mean);
            } else if let Some(r) = track.installed.filter(|r| r.active) {
                poses.push((r, 1.0));
            }
        }
        poses
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::{AssetId, Mesh};
    use nvf_rtgi::Material;

    fn sign() -> Row {
        Row {
            entity: Entity::from_raw_u32(1).unwrap(),
            reference: 1,
            scale: 1.0,
            active: true,
            clip: None,
            mesh: AssetId::<Mesh>::default(),
            transform: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
            material: Material { emission: [1., 0., 0.], ..Material::default() },
            images: [None; 2],
        }
    }

    // Drive the production decisions and the same acknowledgement/rebase as a completed job.
    fn run(phase: impl Fn(u32) -> Option<Row>) -> (usize, usize, SourceWatch) {
        let start = Instant::now();
        let id = sign().entity;
        let mut watch = SourceWatch::new(vec![sign()], start, None, false);
        let mut budget = RebuildBudget::default();
        let (mut builds, mut relights) = (0, 0);
        for tick in 0..=600 {
            let now = start + POLL * tick;
            let row = phase(tick);
            watch.tracks.get_mut(&id).unwrap().see(row, now);
            match watch.decision(now, &budget) {
                Some(Refresh::Rebuild) => {
                    builds += 1;
                    budget.charge(now);
                    watch = SourceWatch::new(row.into_iter().collect(), now, Some(&watch), true);
                }
                Some(Refresh::Relight) => {
                    relights += 1;
                    watch.accept_light(now);
                }
                None => {}
            }
        }
        (builds, relights, watch)
    }

    #[test]
    fn a_steady_sign_and_a_single_switch() {
        let (builds, lights, _) = run(|_| Some(sign()));
        assert_eq!((builds, lights), (0, 0));
        let (builds, lights, watch) = run(|tick| Some(Row { active: tick < 6, ..sign() }));
        assert_eq!((builds, lights), (0, 1));
        assert!(watch.poses().is_empty());
    }

    #[test]
    fn one_move_or_disappearance_replaces_the_scene_once() {
        let mut moved = sign();
        moved.transform[0][3] = 100.;
        let (builds, lights, _) = run(|tick| Some(if tick < 6 { sign() } else { moved }));
        assert_eq!((builds, lights), (1, 0));
        let (builds, lights, _) = run(|tick| (tick < 6).then(sign));
        assert_eq!((builds, lights), (1, 0));
    }

    #[test]
    fn five_minutes_of_three_second_phases_hold_the_dwell_weighted_light() {
        let (builds, lights, watch) = run(|tick| Some(Row { active: (tick / 6).is_multiple_of(2), ..sign() }));
        assert_eq!((builds, lights), (0, 5));
        assert_eq!(watch.poses(), vec![(sign(), 0.5)]);
        let blue = Row { clip: Some(1), material: Material { emission: [0., 0., 1.], ..sign().material }, ..sign() };
        let (builds, lights, watch) = run(|tick| Some(if (tick / 6).is_multiple_of(2) { sign() } else { blue }));
        assert_eq!((builds, lights), (0, 5));
        assert_eq!(watch.poses(), vec![(blue, 0.5), (sign(), 0.5)]);
    }

    #[test]
    fn cycling_geometry_keeps_its_history_through_rebuilds() {
        let mut moved = sign();
        moved.transform[1][3] = 12.;
        let (builds, lights, watch) = run(|tick| Some(if (tick / 6).is_multiple_of(2) { sign() } else { moved }));
        assert_eq!((builds, lights), (2, 1));
        assert_eq!(watch.poses(), vec![(moved, 0.5), (sign(), 0.5)]);
    }

    #[test]
    fn a_longer_lit_phase_contributes_more_to_the_mean() {
        // Six seconds lit, three dark, for the whole stationary visit.
        let (builds, lights, watch) = run(|tick| Some(Row { active: tick % 18 < 12, ..sign() }));
        assert_eq!((builds, lights), (0, 5));
        let poses = watch.poses();
        assert_eq!(poses.len(), 1);
        assert!((poses[0].1 - 2. / 3.).abs() < 1e-6);
    }

    #[test]
    fn a_durable_new_clip_can_be_admitted_between_flashes() {
        let start = Instant::now();
        let mut track = Track::new(Some(sign()), start);
        let lit = Row { clip: Some(3), ..sign() };
        for tick in 1..=4 {
            track.see(Some(Row { active: tick % 2 == 1, ..lit }), start + POLL * tick);
        }
        let now = start + POLL * 4;
        assert_eq!(track.due(now), Some(Refresh::Relight));
        assert_eq!(track.target(now), Some(lit));
    }

    #[test]
    fn a_visit_budgets_repeated_unrelated_moves() {
        let mut now = Instant::now();
        let mut budget = RebuildBudget::default();
        for seconds in [10, 20, 40, 80, 160, 320] {
            assert!(budget.allows(now));
            budget.charge(now);
            now += Duration::from_secs(seconds);
            assert!(!budget.allows(now - POLL));
        }
        assert!(!budget.allows(now + Duration::from_secs(86_400)));
    }
}
