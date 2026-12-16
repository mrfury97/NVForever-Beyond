use super::*;
use crate::Reservation;
use nvf_rtgi::{prepare, solve, Cull, Instance, Material, Mesh, SceneInput, SceneLimits};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn config() -> EntryConfig {
    EntryConfig {
        gather: GatherConfig { rays: 32, spacing: 1.0, emission: 0.375, ..Default::default() },
        offset: 0.3,
        ..EntryConfig::new(Instant::now() + Duration::from_secs(120))
    }
}

/// Closed boxes half a spacing beyond the named grid planes. The second box can be one cell.
fn scene(boxes: &[(Place, Place)]) -> PreparedScene {
    let mut input = SceneInput::default();
    for &(lo, hi) in boxes {
        let positions = (0..8).map(|i| std::array::from_fn(|k| {
            if i & (1 << k) == 0 { lo[k] as f32 - 0.5 } else { hi[k] as f32 + 0.5 }
        })).collect();
        let sides = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
        let indices = sides.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
        let mesh = input.meshes.len();
        input.instances.push(Instance { mesh, material: mesh, world_from_local: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] });
        input.meshes.push(Mesh { positions, indices, ..Default::default() });
        input.materials.push(Material { base: [0.6, 0.25, 0.8, 1.0], double_sided: true, cull: Cull::None, unlit: mesh == 0, ..Default::default() });
    }
    prepare(input, &SceneLimits::default(), 1, &|| false).unwrap()
}

#[test]
fn cpu_waves_pack_the_reference_bytes_and_counts() {
    let cfg = config();
    let boxes = [([-2, -1, 0], [1, 1, 2]), ([4, 0, 0], [5, 1, 1])];
    let light = LightState { ambient: V3([0.2; 3]), lamps: vec![nvf_rtgi::Lamp { position: V3::new(5.0, 1.0, 0.0), range: 8.0, display: V3([0.8; 3]), cone: None }], ..Default::default() };
    for n in 1..=2 {
        let world = scene(&boxes[..n]);
        let seeds = Seeds::at(boxes[..n].iter().map(|(p, _)| V3(p.map(|k| k as f32))).collect());
        let budget = Budget::default();
        let entry = enter(&world, &light, &seeds, &cfg, &mut CpuWaves::default(), &budget, &|| false).unwrap();
        let reference = solve(&world, &light, &seeds, &cfg.solve(), &|| false).unwrap();
        let v = entry.volume;
        assert_eq!(v.rgba16f_le, reference.rgba16f_le);
        assert_eq!((v.low, v.dimensions, v.atlas, v.counts, v.coverage), (reference.low, reference.dimensions, reference.atlas, reference.counts, reference.coverage));
        assert_eq!(entry.reached.reached, reference.points().unwrap().iter().map(|p| p.place).collect::<BTreeSet<_>>());
        assert!(entry.peak_bytes >= v.rgba16f_le.len() as u64);
        assert_eq!(budget.usage().held, v.rgba16f_le.len() as u64);
        drop(entry.atlas_reservation);
        assert_eq!(budget.usage().held, 0);

        let fit_cfg = FitConfig { emission: reference.emission, offset: reference.offset, share: 0.4, groups: 32, ..Default::default() };
        let cfg = EntryConfig { fit: Some(fit_cfg), ..cfg };
        let (_, fitted) = enter_and_fit(&world, &light, &seeds, &cfg, &mut CpuWaves::default(), &budget, &|| false).unwrap();
        assert_eq!(fitted, fit(&world, &light, &reference, &seeds, &fit_cfg, &|| false).unwrap());
    }
}

#[derive(Default)]
struct Count {
    asked: usize,
    lit: usize,
    short: Option<&'static str>,
}

impl Waves for Count {
    fn reach(&mut self, _: &mut EntryRoom<'_>, places: &[Place], points: &[V3]) -> Result<Vec<[u32; 2]>, Failed> {
        assert_eq!(places.len(), points.len());
        self.asked += places.len();
        assert!(self.asked <= POINTS, "issued an over-limit wave");
        Ok(vec![[1, 0]; points.len() - usize::from(self.short == Some("reach"))])
    }

    fn moments(&mut self, _: &mut EntryRoom<'_>, points: &[V3]) -> Result<Vec<Moments>, Failed> {
        self.lit += points.len();
        Ok(vec![Moments::default(); points.len() - usize::from(self.short == Some("moments"))])
    }
}

#[test]
fn the_extra_candidate_is_refused_before_its_wave() {
    let world = scene(&[([0; 3], [63, 31, 31]), ([66, 0, 0], [66, 0, 0])]);
    let go = |seeds, waves: &mut Count| enter(&world, &LightState::default(), &Seeds::at(seeds), &config(), waves, &Budget::default(), &|| false);
    let mut exact = Count::default();
    let full = go(vec![V3::ZERO], &mut exact).unwrap();
    assert_eq!((exact.asked, exact.lit, full.reached.classified), (POINTS, POINTS, POINTS));
    // The extra seed reaches one point in its own closed box. The far corner of the large box
    // would now need classification number 65,537. The flood never calls the backend for it.
    let mut over = Count::default();
    let refused = go(vec![V3::ZERO, V3::new(66.0, 0.0, 0.0)], &mut over).unwrap_err();
    assert_eq!(refused, Refusal::solver("reach", Failed::Unavailable(Reason::TooManyPoints { limit: POINTS })));
    assert_eq!((over.asked, over.lit), (POINTS, 0));
}

#[test]
fn wrong_lengths_are_internal_and_expired_work_never_starts() {
    let world = scene(&[([0; 3], [2; 3])]);
    let budget = Budget::default();
    for stage in ["reach", "moments"] {
        let mut waves = Count { short: Some(stage), ..Default::default() };
        let failed = enter(&world, &LightState::default(), &Seeds::at(vec![V3::ZERO]), &config(), &mut waves, &budget, &|| false).unwrap_err();
        assert_eq!(failed, Refusal::solver(stage, Failed::Internal));
        assert_eq!(budget.usage().held, 0);
    }
    let mut waves = Count::default();
    let cfg = EntryConfig { deadline: Instant::now(), ..config() };
    let failed = enter(&world, &LightState::default(), &Seeds::default(), &cfg, &mut waves, &budget, &|| false).unwrap_err();
    assert_eq!(failed, Refusal { stage: "prepare", reason: Cause::Deadline });
    assert_eq!(waves.asked, 0);
}

#[test]
fn sparse_atlas_and_total_budget_are_independent_limits() {
    let input = |side| {
        (scene(&[([0; 3], [0; 3]), ([side; 3], [side; 3])]), Seeds::at(vec![V3::ZERO, V3([side as f32; 3])]))
    };
    let (world, seeds) = input(110);
    let budget = Budget::default();
    let mut waves = Count::default();
    let why = enter(&world, &LightState::default(), &seeds, &config(), &mut waves, &budget, &|| false).unwrap_err();
    assert!(matches!(why, Refusal { stage: "pack", reason: Cause::Solver(Failed::Unavailable(Reason::TooManyBytes { limit: ATLAS_BYTES, .. })) }));
    assert_eq!(budget.usage().held, 0);
    assert_eq!(waves.lit, 0);
    let (world, seeds) = input(2);
    let budget = Budget::new(100);
    let why = enter(&world, &LightState::default(), &seeds, &config(), &mut waves, &budget, &|| false).unwrap_err();
    assert!(matches!(why, Refusal { stage: "pack", reason: Cause::Budget { what: "atlas", .. } }));
    assert_eq!(waves.lit, 0);
    assert_eq!(budget.usage().held, 0);
}

struct Interrupted<'a> {
    stage: &'static str,
    cancelled: &'a AtomicBool,
    tables: Option<Reservation>,
}

impl Interrupted<'_> {
    fn at(&self, stage: &'static str) {
        if self.stage == stage {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl Waves for Interrupted<'_> {
    fn prepare(&mut self, job: &EntryRoom<'_>) -> Result<(), Refusal> {
        self.tables = Some(job.budget.reserve("test tables", 128)?);
        self.at("prepare");
        Ok(())
    }

    fn reach(&mut self, _: &mut EntryRoom<'_>, _: &[Place], points: &[V3]) -> Result<Vec<[u32; 2]>, Failed> {
        self.at("reach");
        Ok(vec![[1, 0]; points.len()])
    }

    fn moments(&mut self, _: &mut EntryRoom<'_>, points: &[V3]) -> Result<Vec<Moments>, Failed> {
        self.at("moments");
        Ok(vec![Moments::default(); points.len()])
    }

    fn release(&mut self) { self.tables = None; }
}

#[test]
fn cancellation_releases_every_stage() {
    let world = scene(&[([0; 3], [2; 3])]);
    let (seeds, cfg, light) = (Seeds::at(vec![V3::ZERO]), config(), LightState::default());
    for stage in ["prepare", "reach", "moments", "pack"] {
        let budget = Budget::default();
        let flag = AtomicBool::new(false);
        let mut waves = Interrupted { stage, cancelled: &flag, tables: None };
        let cancel = || flag.load(Ordering::Relaxed) || (stage == "pack" && budget.stages().contains_key("pack"));
        let refused = enter_and_fit(&world, &light, &seeds, &cfg, &mut waves, &budget, &cancel).unwrap_err();
        assert_eq!(refused, Refusal::solver(stage, Failed::Cancelled));
        assert!(budget.usage().peak >= 128);
        assert!(budget.stages().values().all(|u| u.held == 0));
    }
    // Measure the single-threaded prefix, then interrupt inside the fit's own checks.
    let budget = Budget::default();
    let calls = AtomicUsize::new(0);
    enter(&world, &light, &seeds, &cfg, &mut Count::default(), &budget, &|| { calls.fetch_add(1, Ordering::Relaxed); false }).unwrap();
    let before_fit = calls.swap(0, Ordering::Relaxed);
    let cancel = || calls.fetch_add(1, Ordering::Relaxed) > before_fit;
    let refused = enter_and_fit(&world, &light, &seeds, &cfg, &mut Count::default(), &budget, &cancel).unwrap_err();
    assert_eq!(refused, Refusal::solver("fit", Failed::Cancelled));
    assert_eq!(budget.usage().held, 0);
}

/// The CPU oracle, with what the driver asks of it at the end.
#[derive(Default)]
struct Watched {
    cpu: CpuWaves,
    ends: Vec<&'static str>,
    fail: bool,
    /// Set while keeping.
    cancel: Arc<AtomicBool>,
}

impl Waves for Watched {
    fn prepare(&mut self, room: &EntryRoom<'_>) -> Result<(), Refusal> {
        self.cpu.prepare(room)
    }

    fn reach(&mut self, room: &mut EntryRoom<'_>, places: &[Place], points: &[V3]) -> Result<Vec<[u32; 2]>, Failed> {
        self.cpu.reach(room, places, points)
    }

    fn moments(&mut self, room: &mut EntryRoom<'_>, points: &[V3]) -> Result<Vec<Moments>, Failed> {
        if self.fail { Err(Failed::Internal) } else { self.cpu.moments(room, points) }
    }

    fn release(&mut self) { self.ends.push("release"); }

    fn keep(&mut self, reached: &ReachedBy, volume: &SolvedVolume) -> Result<Kept, String> {
        self.ends.push("keep");
        self.cancel.store(true, Ordering::Relaxed);
        assert_eq!(volume.counts.reached, reached.reached.len());
        self.cpu.keep(reached, volume)
    }
}

#[test]
fn a_room_is_kept_on_success_and_released_on_refusal() {
    let world = scene(&[([0; 3], [2; 3])]);
    let (seeds, light) = (Seeds::at(vec![V3::ZERO]), LightState::default());
    let mut waves = Watched::default();
    let entry = enter(&world, &light, &seeds, &config(), &mut waves, &Budget::default(), &|| false).unwrap();
    assert_eq!((waves.ends.as_slice(), entry.kept.unwrap_err().as_str()), (&["keep"][..], "these waves keep nothing"));
    let mut waves = Watched { fail: true, ..Default::default() };
    let refused = enter(&world, &light, &seeds, &config(), &mut waves, &Budget::default(), &|| false).unwrap_err();
    assert_eq!((waves.ends.as_slice(), refused), (&["release"][..], Refusal::solver("moments", Failed::Internal)));
    // Cancelled once the atlas is reserved: released, never kept.
    let budget = Budget::default();
    let mut waves = Watched::default();
    let cancel = || budget.stages().contains_key("pack") && budget.usage().held > 0;
    let refused = enter(&world, &light, &seeds, &config(), &mut waves, &budget, &cancel).unwrap_err();
    assert_eq!((waves.ends.as_slice(), refused.stage), (&["release"][..], "pack"));
    // Cancelled while keeping: refused after it.
    let mut waves = Watched::default();
    let flag = waves.cancel.clone();
    let refused = enter(&world, &light, &seeds, &config(), &mut waves, &Budget::default(), &|| flag.load(Ordering::Relaxed)).unwrap_err();
    assert_eq!((waves.ends.as_slice(), refused), (&["keep"][..], Refusal::solver("pack", Failed::Cancelled)));
}
