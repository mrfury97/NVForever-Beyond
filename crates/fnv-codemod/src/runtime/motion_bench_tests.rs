//! Design code-mods-0.4-animation.md §11 M2: the cost of motion work in a
//! motion-tier Wasm guest against the same code built natively. The guest is
//! `tests/fixtures/motion-bench` (its `kernels.rs` is compiled here too).
//!
//! Ignored by default (a measurement, not a check):
//! `cargo test --release -p fnv-codemod --lib motion_bench -- --ignored --nocapture`.
//! The kernels' agreement between the two builds is checked by the
//! non-ignored test.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::phase4a::{
    ActorFrameIn, Phase4aAction, Phase4aHost, RootTransform,
};
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[allow(dead_code)]
#[path = "../../tests/fixtures/motion-bench/src/kernels.rs"]
mod kernels;

struct NoHost;

impl Phase4aHost for NoHost {
    fn apply_actions(&self, _: &[Phase4aAction]) {}
    fn read_package_file(&self, _: &str, path: &str) -> Result<Vec<u8>, String> {
        match path {
            "data/actors.txt" => Ok(b"64".to_vec()),
            _ => Err(format!("{path} not found")),
        }
    }
}

fn load_bench(dir: &std::path::Path) -> (Host, WorldFixture) {
    let mod_dir = dir.join("CodeMods").join("motion-bench");
    std::fs::create_dir_all(&mod_dir).unwrap();
    let wasm = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/motion-bench/motion_bench.wasm"),
    )
    .expect("motion_bench.wasm must be built");
    std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
    std::fs::write(
        mod_dir.join("codemod.toml"),
        r#"
id = "motion-bench"
name = "Motion bench"
version = "0.4.0"
api = "0.4"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Motion tier cost measurement"
permissions = ["anim.pose", "anim.assets"]
function-prefix = "MB_"
"#,
    )
    .unwrap();
    let pkg = Package::open(&mod_dir).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase4a_host(Arc::new(NoHost) as Arc<dyn Phase4aHost>)
        .unwrap();
    host.load_package_in_game(&pkg, dir, None, &mut game)
        .unwrap();
    (host, fixture)
}

fn frames(kind: u8, actors: u32, t: f32) -> Vec<ActorFrameIn> {
    (0..actors)
        .map(|i| ActorFrameIn {
            actor: 0x100 + i,
            state: vec![kind],
            root: RootTransform {
                pos: [t, 0.0, 0.0],
                yaw: 0.0,
            },
            speed_mult: 1.0,
            ..Default::default()
        })
        .collect()
}

const BUDGET: Duration = Duration::from_secs(10);

/// The native side of [`kernels::KERNEL_SEARCH`]: the host's own indexed search.
struct Native {
    bench: kernels::Bench,
    matrix: crate::motion_kernels::Matrix,
}

impl Native {
    fn new() -> Self {
        let bench = kernels::Bench::new();
        let mut matrix = crate::motion_kernels::Matrix::new(
            kernels::DB_FRAMES as u32,
            kernels::DB_DIMS as u32,
            bench.db.clone(),
        )
        .unwrap();
        matrix.build_index(crate::motion_kernels::IndexKind::AabbTree);
        Self { bench, matrix }
    }

    fn run(&self, kind: u8, t: f32) -> f32 {
        if kind == kernels::KERNEL_SEARCH {
            let q = kernels::query(&self.bench.db, t);
            self.matrix.nearest(&q, &[], &[], 1).unwrap()[0].0 as f32
        } else {
            self.bench.run(kind, t)
        }
    }
}

/// One guest call's results for `kind` over `actors` actors.
fn guest(host: &mut Host, kind: u8, actors: u32, t: f32) -> Vec<f32> {
    let prepared = host
        .motion_prepare("motion-bench", 1.0 / 60.0, frames(kind, actors, t), BUDGET)
        .expect("motion prepare");
    assert!(prepared.refused.is_empty(), "{:?}", prepared.refused);
    prepared
        .outputs
        .iter()
        .map(|o| f32::from_le_bytes(o.state[1..5].try_into().unwrap()))
        .collect()
}

#[test]
fn guest_and_native_kernels_agree() {
    let tmp = tempdir().unwrap();
    let (mut host, _fixture) = load_bench(tmp.path());
    let bench = Native::new();
    for kind in [
        kernels::SAMPLE,
        kernels::BLEND,
        kernels::FK,
        kernels::SEARCH,
        kernels::ALL,
        kernels::KERNEL_SEARCH,
    ] {
        let got = guest(&mut host, kind, 4, 0.37);
        let want: Vec<f32> = (0..4u32)
            .map(|i| bench.run(kind, 0.37 + (0x100 + i) as f32 * 0.01))
            .collect();
        if kind == kernels::KERNEL_SEARCH {
            // The indexed search finds what the brute-force one finds.
            let brute: Vec<f32> = (0..4u32)
                .map(|i| bench.run(kernels::SEARCH, 0.37 + (0x100 + i) as f32 * 0.01))
                .collect();
            assert_eq!(want, brute);
        }
        for (g, w) in got.iter().zip(&want) {
            assert!(
                (g - w).abs() <= 1e-4 * w.abs().max(1.0),
                "{}: {got:?} vs {want:?}",
                kernels::NAMES[kind as usize]
            );
        }
    }
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

#[test]
#[ignore = "a measurement: run with --ignored --nocapture"]
fn motion_bench_wasm_vs_native() {
    const RUNS: usize = 41;
    let tmp = tempdir().unwrap();
    let (mut host, _fixture) = load_bench(tmp.path());
    let bench = Native::new();
    println!("| Workload | Actors | Wasm us/actor | Native us/actor | Ratio |");
    println!("|---|---|---|---|---|");
    for kind in [
        kernels::NONE,
        kernels::SAMPLE,
        kernels::BLEND,
        kernels::FK,
        kernels::SEARCH,
        kernels::KERNEL_SEARCH,
        kernels::ALL,
    ] {
        for actors in [1u32, 20, 64] {
            for t in 0..3 {
                guest(&mut host, kind, actors, t as f32);
            }
            let wasm = median(
                (0..RUNS)
                    .map(|r| {
                        let started = Instant::now();
                        black_box(guest(&mut host, kind, actors, r as f32 * 0.1));
                        started.elapsed()
                    })
                    .collect(),
            );
            let native =
                median(
                    (0..RUNS)
                        .map(|r| {
                            let started = Instant::now();
                            for i in 0..actors {
                                black_box(bench.run(
                                    black_box(kind),
                                    r as f32 * 0.1 + (0x100 + i) as f32 * 0.01,
                                ));
                            }
                            started.elapsed()
                        })
                        .collect(),
                );
            let per = |d: Duration| d.as_secs_f64() * 1e6 / f64::from(actors);
            let ratio = if native.is_zero() {
                f64::NAN
            } else {
                wasm.as_secs_f64() / native.as_secs_f64()
            };
            println!(
                "| {} | {actors} | {:.2} | {:.2} | {:.1} |",
                kernels::NAMES[kind as usize],
                per(wasm),
                per(native),
                ratio
            );
        }
    }
}
