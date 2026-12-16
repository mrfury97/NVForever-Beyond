// SPDX-License-Identifier: MIT OR Apache-2.0
//! Motion workloads measured in Wasm and native code (design
//! docs/design/code-mods-0.4-animation.md §11 M2). The same file is compiled
//! into the `motion-bench` guest and into fnv-codemod's native benchmark
//! (`runtime/motion_bench_tests.rs`), so both run identical code.
//!
//! The data is synthetic (a seeded generator); nothing of the game is used.

/// Bones per skeleton, about a humanoid rig (design §5.2: ~60).
pub const BONES: usize = 60;
/// Frames in the motion database searched by [`search`] (design §11 M2: 30k).
pub const DB_FRAMES: usize = 30_000;
/// Features per database frame: 3 future root positions (x, y), 3 facings
/// (x, y), feet positions and velocities (2 × 6), hip velocity (3).
pub const DB_DIMS: usize = 27;
/// Frames in each test clip, 30 per second.
pub const CLIP_FRAMES: usize = 90;
pub const CLIP_RATE: f32 = 30.0;

/// The workloads, selected by the first state byte in the guest.
pub const SAMPLE: u8 = 0;
pub const BLEND: u8 = 1;
pub const FK: u8 = 2;
pub const SEARCH: u8 = 3;
pub const ALL: u8 = 4;
/// No work: the cost of the call itself (lifting and lowering the batch).
pub const NONE: u8 = 5;
/// The same search through the host's `motion-kernels` (an indexed matrix);
/// run by the guest and by fnv-codemod's `motion_kernels`, not here.
pub const KERNEL_SEARCH: u8 = 6;
pub const NAMES: [&str; 7] = [
    "sample (60 bones)",
    "blend (60 bones)",
    "FK (60 bones)",
    "search (30k x 27)",
    "all four",
    "none (call only)",
    "kernel search (30k x 27, indexed)",
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub rot: [f32; 4],
    pub pos: [f32; 3],
}

const IDENTITY: Pose = Pose {
    rot: [0.0, 0.0, 0.0, 1.0],
    pos: [0.0; 3],
};

/// Deterministic generator (64-bit LCG), so both builds see the same data.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(6364136223846793005).wrapping_add(1))
    }

    pub fn next_f32(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32) * 2.0 - 1.0
    }
}

fn normalize(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l <= f32::EPSILON {
        IDENTITY.rot
    } else {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    }
}

fn nlerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    normalize([
        a[0] + (b[0] * s - a[0]) * t,
        a[1] + (b[1] * s - a[1]) * t,
        a[2] + (b[2] * s - a[2]) * t,
        a[3] + (b[3] * s - a[3]) * t,
    ])
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    // v + 2w(u × v) + 2u × (u × v)
    let u = [q[0], q[1], q[2]];
    let c1 = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let c2 = [
        u[1] * c1[2] - u[2] * c1[1],
        u[2] * c1[0] - u[0] * c1[2],
        u[0] * c1[1] - u[1] * c1[0],
    ];
    [
        v[0] + 2.0 * (q[3] * c1[0] + c2[0]),
        v[1] + 2.0 * (q[3] * c1[1] + c2[1]),
        v[2] + 2.0 * (q[3] * c1[2] + c2[2]),
    ]
}

/// A clip of [`CLIP_FRAMES`] key poses for [`BONES`] bones.
pub struct Clip {
    pub keys: Vec<Pose>,
}

impl Clip {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let keys = (0..CLIP_FRAMES * BONES)
            .map(|_| Pose {
                rot: normalize([rng.next_f32(), rng.next_f32(), rng.next_f32(), 1.0]),
                pos: [rng.next_f32(), rng.next_f32(), rng.next_f32() * 10.0],
            })
            .collect();
        Self { keys }
    }
}

/// Sample `clip` at `t` seconds (looping), interpolating between key frames.
pub fn sample(clip: &Clip, t: f32, out: &mut [Pose; BONES]) {
    let length = CLIP_FRAMES as f32 / CLIP_RATE;
    let f = (t.rem_euclid(length)) * CLIP_RATE;
    let i = (f as usize).min(CLIP_FRAMES - 1);
    let j = (i + 1) % CLIP_FRAMES;
    let w = f - i as f32;
    for (b, o) in out.iter_mut().enumerate() {
        let a = clip.keys[i * BONES + b];
        let c = clip.keys[j * BONES + b];
        *o = Pose {
            rot: nlerp(a.rot, c.rot, w),
            pos: lerp3(a.pos, c.pos, w),
        };
    }
}

/// Blend two poses by weight `w` of `b`.
pub fn blend(a: &[Pose; BONES], b: &[Pose; BONES], w: f32, out: &mut [Pose; BONES]) {
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        *o = Pose {
            rot: nlerp(x.rot, y.rot, w),
            pos: lerp3(x.pos, y.pos, w),
        };
    }
}

/// A humanoid-shaped parent table: a spine chain with limbs hanging off it.
pub fn parents() -> [i32; BONES] {
    let mut p = [0i32; BONES];
    p[0] = -1;
    for (i, slot) in p.iter_mut().enumerate().skip(1) {
        // Chains of 6 bones, each starting from a spine bone.
        *slot = if i % 6 == 1 {
            (i / 6) as i32
        } else {
            i as i32 - 1
        };
    }
    p
}

/// Model-space poses from local poses (parents before children).
pub fn fk(parents: &[i32; BONES], local: &[Pose; BONES], world: &mut [Pose; BONES]) {
    for i in 0..BONES {
        world[i] = match usize::try_from(parents[i]) {
            Ok(p) => {
                let pw = world[p];
                Pose {
                    rot: qmul(pw.rot, local[i].rot),
                    pos: {
                        let r = rotate(pw.rot, local[i].pos);
                        [pw.pos[0] + r[0], pw.pos[1] + r[1], pw.pos[2] + r[2]]
                    },
                }
            }
            Err(_) => local[i],
        };
    }
}

/// A motion database of [`DB_FRAMES`] × [`DB_DIMS`] features.
/// Shaped like a real one: clips of [`DB_CLIP`] frames whose features change
/// a little from frame to frame (a random walk), each clip starting anew.
pub fn database(seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut row = [0.0f32; DB_DIMS];
    let mut db = Vec::with_capacity(DB_FRAMES * DB_DIMS);
    for f in 0..DB_FRAMES {
        for v in row.iter_mut() {
            *v = if f % DB_CLIP == 0 {
                rng.next_f32()
            } else {
                (*v + rng.next_f32() * 0.02).clamp(-1.0, 1.0)
            };
        }
        db.extend_from_slice(&row);
    }
    db
}

/// Frames per clip in [`database`].
pub const DB_CLIP: usize = 300;

/// A search query near database frame `t`'s features, as a motion-matching
/// query is near the current trajectory.
pub fn query(db: &[f32], t: f32) -> [f32; DB_DIMS] {
    let frame = ((t.abs() * 997.0) as usize) % DB_FRAMES;
    let mut q = [0.0; DB_DIMS];
    for (k, v) in q.iter_mut().enumerate() {
        *v = db[frame * DB_DIMS + k] + 0.05 * (t * (k as f32 + 1.0)).sin();
    }
    q
}

/// Brute-force nearest frame to `query` (squared distance), the search a
/// motion-matching mod runs when it re-plans.
pub fn search(db: &[f32], query: &[f32; DB_DIMS]) -> usize {
    let mut best = (f32::INFINITY, 0);
    for i in 0..db.len() / DB_DIMS {
        let row = &db[i * DB_DIMS..(i + 1) * DB_DIMS];
        let mut d = 0.0;
        for k in 0..DB_DIMS {
            let e = row[k] - query[k];
            d += e * e;
        }
        if d < best.0 {
            best = (d, i);
        }
    }
    best.1
}

/// Everything a workload needs, built once.
pub struct Bench {
    pub a: Clip,
    pub b: Clip,
    pub parents: [i32; BONES],
    pub db: Vec<f32>,
}

impl Default for Bench {
    fn default() -> Self {
        Self::new()
    }
}

impl Bench {
    pub fn new() -> Self {
        Self {
            a: Clip::new(1),
            b: Clip::new(2),
            parents: parents(),
            db: database(3),
        }
    }

    /// Run workload `kind` once for one actor at time `t`; returns a value
    /// derived from the result so the work cannot be optimized away.
    pub fn run(&self, kind: u8, t: f32) -> f32 {
        let mut p = [IDENTITY; BONES];
        let mut q = [IDENTITY; BONES];
        let mut r = [IDENTITY; BONES];
        match kind {
            SAMPLE => {
                sample(&self.a, t, &mut p);
                p[BONES - 1].pos[0]
            }
            BLEND => {
                // Two fixed poses; only the blend is measured.
                p.copy_from_slice(&self.a.keys[..BONES]);
                q.copy_from_slice(&self.b.keys[..BONES]);
                blend(&p, &q, t.fract().abs(), &mut r);
                r[BONES - 1].rot[0]
            }
            FK => {
                p.copy_from_slice(&self.a.keys[..BONES]);
                p[0].pos[0] = t;
                fk(&self.parents, &p, &mut q);
                q[BONES - 1].pos[2]
            }
            SEARCH => search(&self.db, &query(&self.db, t)) as f32,
            ALL => {
                sample(&self.a, t, &mut p);
                sample(&self.b, t, &mut q);
                blend(&p, &q, 0.5, &mut r);
                fk(&self.parents, &r, &mut p);
                let mut query = [0.0; DB_DIMS];
                query[0] = p[BONES - 1].pos[0];
                p[0].pos[1] + search(&self.db, &query) as f32
            }
            _ => t,
        }
    }
}
