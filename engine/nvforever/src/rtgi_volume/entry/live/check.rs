//! The test aid's check of a round (`NVF_PLAY_DEBUG_RTGI_LIVE_CHECK=1`, docs/design/rtgi-live.md
//! "The check"): the volume's texture as the round left it, read back without waiting (rows padded
//! as a copy has them), held against the entry's packed volume. Every point has to be written whole
//! and nothing else (the shell and the texels of no point as the entry left them, the fixed
//! channels exact, every value a number, no point skipped by the kernel's guard); a round in the
//! entry's light has to give the entry's volume again, within the gates of the half floats.

use half::f16;
use nvf_rtgi::SLABS;
use std::fmt::Write;

/// Bytes of a texel: four half floats.
pub(super) const TEXEL: usize = 8;
/// The gates of a round in the entry's light: of the points' largest differences the 95th
/// percentile and the most, in parts of the room's mean luminance of C0 (the prototype's check).
const P95: f64 = 0.01;
const MOST: f64 = 0.05;
/// A point differs from the entry's by more than this part: it changed.
const CHANGED: f64 = 0.01;
/// The mark each of the kernel's words is set to before a checked round: it writes 0 for a point it
/// wrote and 1 for one its guard skipped, never this.
pub(super) const SEED: u32 = 0x5EED;

/// The bytes of a row of a copy to a buffer.
pub(super) fn row(atlas: [u32; 3]) -> u32 {
    (atlas[0] * TEXEL as u32).next_multiple_of(256)
}

/// The texture of such a copy, without the rows' padding.
pub(super) fn unpadded(copy: &[u8], atlas: [u32; 3]) -> Option<Vec<u8>> {
    let (row, wide, rows) = (row(atlas) as usize, atlas[0] as usize * TEXEL, (atlas[1] * atlas[2]) as usize);
    let each = (0..rows).map(|i| copy.get(i * row..i * row + wide)).collect::<Option<Vec<_>>>()?;
    Some(each.concat())
}

/// Where a point's four texels are, of its texel in the first slab.
fn slabs(t: [u32; 3], slab_step: u32, atlas: [u32; 3]) -> [usize; SLABS] {
    let [x, y, z] = t.map(|c| c as usize);
    let [w, h, _] = atlas.map(|c| c as usize);
    std::array::from_fn(|s| ((z + s * slab_step as usize) * h + y) * w + x)
}

fn halves(bytes: &[u8], at: usize) -> [f32; 4] {
    std::array::from_fn(|k| f16::from_bits(u16::from_le_bytes([bytes[at * TEXEL + 2 * k], bytes[at * TEXEL + 2 * k + 1]])).to_f32())
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The least of `sorted` that a share of them is not above.
pub(super) fn percentile(sorted: &[f64], share: f64) -> f64 {
    let at = (share * sorted.len() as f64).ceil() as usize;
    sorted.get(at.clamp(1, sorted.len().max(1)) - 1).copied().unwrap_or(0.0)
}

/// What a round wrote, held against the entry's volume.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Verdict {
    pub(super) points: usize,
    /// Points the kernel's guard did not write, and points whose word is not the kernel's at all
    /// (still the seed: left out).
    pub(super) skipped: usize,
    pub(super) unwritten: usize,
    /// Texels of no point that are not the entry's.
    pub(super) stray: usize,
    /// Points whose fixed channels are not 1, the luminance of C0, 0 and 0.
    pub(super) alphas: usize,
    pub(super) unfinite: usize,
    /// Points further than [`CHANGED`] from the entry's.
    pub(super) changed: usize,
    pub(super) p95: f64,
    pub(super) most: f64,
    /// The round had the entry's light: its points are held to the gates.
    pub(super) as_entry: bool,
}

impl Verdict {
    /// `got` and `entry` are textures of `atlas` without padding; `texels` each point's in the
    /// first slab; `words` the kernel's, a point each, seeded with [`SEED`] before the round.
    pub(super) fn of(got: &[u8], entry: &[u8], texels: &[[u32; 3]], slab_step: u32, atlas: [u32; 3], words: &[u32], as_entry: bool) -> Result<Verdict, String> {
        Verdict::measured(got, entry, texels, slab_step, atlas, words, as_entry).map(|v| v.0)
    }

    /// [`Verdict::of`], and each point's largest difference from the entry's, in parts of the
    /// room's mean luminance of C0 (in the points' order).
    pub(super) fn measured(got: &[u8], entry: &[u8], texels: &[[u32; 3]], slab_step: u32, atlas: [u32; 3], words: &[u32], as_entry: bool) -> Result<(Verdict, Vec<f64>), String> {
        let count = atlas.iter().map(|c| *c as usize).product::<usize>();
        let inside = |t: &[u32; 3]| slabs(*t, slab_step, atlas).iter().all(|at| *at < count);
        if got.len() != count * TEXEL || entry.len() != got.len() || slab_step as usize * SLABS != atlas[2] as usize || !texels.iter().all(inside) || words.len() != texels.len() {
            return Err(format!("{} and {} bytes of {atlas:?}, {} points, {} words", got.len(), entry.len(), texels.len(), words.len()));
        }
        let skipped = words.iter().filter(|w| **w == 1).count();
        let unwritten = words.iter().filter(|w| **w > 1).count();
        let mut out = Verdict { points: texels.len(), skipped, unwritten, as_entry, ..Verdict::default() };
        let mut theirs = vec![false; count];
        let mut scale = 0.0f64;
        let mut off = Vec::with_capacity(texels.len());
        for t in texels {
            let at = slabs(*t, slab_step, atlas);
            at.iter().for_each(|i| theirs[*i] = true);
            let (g, w) = (at.map(|i| halves(got, i)), at.map(|i| halves(entry, i)));
            out.unfinite += usize::from(!g.iter().flatten().all(|v| v.is_finite()));
            let v = luminance([g[0][0], g[0][1], g[0][2]]);
            let fixed = g[0][3] == w[0][3] && (g[1][3] - v).abs() <= 2e-3 * v.abs() + 1e-6 && g[2][3] == 0.0 && g[3][3] == 0.0;
            out.alphas += usize::from(!fixed);
            scale += f64::from(luminance([w[0][0], w[0][1], w[0][2]]));
            let d = (0..SLABS).flat_map(|s| (0..3).map(move |k| (s, k))).map(|(s, k)| f64::from((g[s][k] - w[s][k]).abs())).fold(0.0, f64::max);
            off.push(d);
        }
        scale /= out.points.max(1) as f64;
        // In a black room any difference is beyond the gates.
        let part = |d: f64| if d == 0.0 { 0.0 } else if d.is_finite() && scale > 0.0 { d / scale } else { f64::INFINITY };
        let each: Vec<f64> = off.into_iter().map(part).collect();
        out.changed = each.iter().filter(|d| **d > CHANGED).count();
        let mut off = each.clone();
        off.sort_by(f64::total_cmp);
        (out.p95, out.most) = (percentile(&off, 0.95), percentile(&off, 1.0));
        let texel = |i: usize| i * TEXEL..(i + 1) * TEXEL;
        out.stray = (0..count).filter(|i| !theirs[*i] && got[texel(*i)] != entry[texel(*i)]).count();
        Ok((out, each))
    }

    /// Every point written whole, and nothing else.
    pub(super) fn written(&self) -> bool {
        self.points > 0 && [self.skipped, self.unwritten, self.stray, self.alphas, self.unfinite] == [0; 5]
    }

    pub(super) fn passed(&self) -> bool {
        self.written() && (!self.as_entry || (self.p95 <= P95 && self.most <= MOST))
    }

    pub(super) fn text(&self) -> String {
        let mut s = format!(
            "{}: {} points, {} skipped, {} not written, {} stray texels, {} fixed channels wrong, {} not finite; {} changed by more than 1 % against the entry's volume",
            if self.passed() { "PASS" } else { "FAIL" },
            self.points,
            self.skipped,
            self.unwritten,
            self.stray,
            self.alphas,
            self.unfinite,
            self.changed
        );
        let _ = write!(s, " (p95 {:.4} %, max {:.4} %)", 100.0 * self.p95, 100.0 * self.most);
        if self.as_entry {
            let _ = write!(s, "; the entry's light: within {:.0} % at p95 and {:.0} % at most: {}", 100.0 * P95, 100.0 * MOST, if self.passed() { "yes" } else { "no" });
        }
        s
    }
}

/// Which of the full lane's checks (8L) [design]: the near ring of a light, once its ring is whole
/// (the episode's first), or a closing attempt once it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LaneCheck {
    Ring { light: u64 },
    Closing { light: u64 },
}

/// The lane's books for its check: the points dispatched since the seed, and those that had to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LaneBooks {
    pub(super) check: LaneCheck,
    pub(super) written: Vec<bool>,
    pub(super) must: Vec<bool>,
}

/// What the full lane wrote since its seed, held against its own books and the entry's volume:
/// every point it had to solve solved, the kernel's words saying exactly what the books say
/// (written where dispatched, the seed elsewhere), nothing else touched, the fixed channels exact,
/// every value a number; of a closing in the entry's light, the whole atlas the entry's again.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct LaneVerdict {
    pub(super) of: Verdict,
    pub(super) ring: bool,
    /// Points that had to be solved, and points dispatched.
    pub(super) must: usize,
    pub(super) written: usize,
    /// Points that had to be and were not; points whose word disagrees with the books.
    pub(super) missed: usize,
    pub(super) mismatched: usize,
    /// Of the points that had to be, those further than 1 % from the entry's.
    pub(super) near_changed: usize,
}

impl LaneVerdict {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn of(got: &[u8], entry: &[u8], texels: &[[u32; 3]], slab_step: u32, atlas: [u32; 3], words: &[u32], books: &LaneBooks, as_entry: bool) -> Result<LaneVerdict, String> {
        if books.written.len() != texels.len() || books.must.len() != texels.len() {
            return Err(format!("books of {} and {} points for {}", books.written.len(), books.must.len(), texels.len()));
        }
        let ring = matches!(books.check, LaneCheck::Ring { .. });
        let (of, each) = Verdict::measured(got, entry, texels, slab_step, atlas, words, as_entry && !ring)?;
        let kernel = |w: u32| w == 0 || w == 1;
        let mismatched = words.iter().zip(&books.written).filter(|(w, d)| if **d { !kernel(**w) } else { **w != SEED }).count();
        let missed = books.must.iter().zip(&books.written).filter(|(m, d)| **m && !**d).count();
        let near_changed = books.must.iter().zip(&each).filter(|(m, d)| **m && **d > CHANGED).count();
        let count = |v: &[bool]| v.iter().filter(|b| **b).count();
        Ok(LaneVerdict { of, ring, must: count(&books.must), written: count(&books.written), missed, mismatched, near_changed })
    }

    pub(super) fn passed(&self) -> bool {
        let v = &self.of;
        let clean = v.points > 0 && [v.skipped, v.stray, v.alphas, v.unfinite, self.missed, self.mismatched] == [0; 6];
        // A ring that changed no near point shows no bounce of the Pip-Boy light.
        clean && (!self.ring || self.near_changed > 0) && (!v.as_entry || (v.p95 <= P95 && v.most <= MOST))
    }

    pub(super) fn text(&self) -> String {
        let v = &self.of;
        let verdict = if self.passed() { "PASS" } else { "FAIL" };
        if self.ring {
            return format!(
                "{verdict}: ring {} ids, {} written, {} missed, {} mismatched, {} skipped, {} stray texels, {} fixed channels wrong, {} not finite; near changed {} (of all points p95 {:.4} %, max {:.4} %)",
                self.must, self.written, self.missed, self.mismatched, v.skipped, v.stray, v.alphas, v.unfinite, self.near_changed, 100.0 * v.p95, 100.0 * v.most
            );
        }
        let mut s = format!(
            "{verdict}: coverage {} touched, {} written, {} missed, {} mismatched; {} points, {} skipped, {} stray texels, {} fixed channels wrong, {} not finite; {} changed by more than 1 % against the entry's volume (p95 {:.4} %, max {:.4} %)",
            self.must, self.written, self.missed, self.mismatched, v.points, v.skipped, v.stray, v.alphas, v.unfinite, v.changed, 100.0 * v.p95, 100.0 * v.most
        );
        if v.as_entry {
            let _ = write!(s, "; the entry's light: within {:.0} % at p95 and {:.0} % at most: {}", 100.0 * P95, 100.0 * MOST, if self.passed() { "yes" } else { "no" });
        }
        s
    }
}
