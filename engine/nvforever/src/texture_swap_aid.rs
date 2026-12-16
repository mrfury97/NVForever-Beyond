//! Texture swap (test aid `NVF_PLAY_TEST_TEXTURE_SWAP=<n>[,<seconds>]`): changes the
//! resolution of `n` loaded world textures in place and back, and logs what it cost. It
//! exercises `nvf_assets::texture::TextureCache::reload_at` (the image reloaded with one more
//! or one fewer of its file's levels under the same handle) and the render world's follower
//! that points the materials at the new texture (nvf-assets `texture/view_swap.rs`). Nothing
//! without the variable.
//!
//! `<seconds>` (default [`DEFAULT_SECS`]) after the world streamer first reports the place
//! settled (`world::Streamer::settled`), the `n` largest textures by GPU bytes that a material
//! holds and that may lose their largest level (`TextureCache::reload_candidates`) are asked,
//! in one frame, to reload one level smaller. When all have landed (the cache puts them in
//! together, in one frame), it waits [`HOLD_SECS`], then asks them back at their own level,
//! and does the same again. For each direction the log has:
//!
//! - `texture swap: <n> textures down|up, <MB> MB before -> <MB> MB after (ledger)`: the
//!   texture cache's bytes by `nvf_assets::release::GpuLedger`, counted when asked and when
//!   landed;
//! - `texture swap: at <label>: gpu allocated <MB> MB, gpu reserved <MB> MB, blocks <n>,
//!   driver <MB> of <MB> MB` at `before`, `+3 frames`, `+2 s` and `+10 s` (counted from the
//!   frame they landed in): the GPU allocator's report as stress_sample.rs takes it, and the
//!   driver's figure for this process as memory_budget.rs reads it (`?` where not given);
//! - `texture swap: frame <i> <ms> ms` for the frame they landed in (0) and the four after;
//! - `texture swap: read <ms> ms, decode <ms> ms`: the reloads' time on the read pool, added up;
//! - `texture swap: <k> material slots took the new view`, at `+10 s`: what the render world's
//!   follower changed.
//!
//! A texture refused or failed is logged (`texture swap: <path> not reloaded: <why>`) and left
//! out of the way back; `texture swap: done` ends it.

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use nvf_assets::release::GpuLedger;
use nvf_assets::texture::{TextureCache, TextureUsage};

/// Seconds after the place settled before the first swap, unless the variable says.
const DEFAULT_SECS: f64 = 20.0;

/// Seconds the smaller textures stay before they are asked back, and the last sample's time.
const HOLD_SECS: f64 = 10.0;

/// Frames after the landing frame whose times are logged.
const TIMED_FRAMES: u32 = 4;

pub struct TextureSwapAidPlugin;

impl Plugin for TextureSwapAidPlugin {
    fn build(&self, app: &mut App) {
        let Ok(v) = std::env::var("NVF_PLAY_TEST_TEXTURE_SWAP") else { return };
        let Some((count, secs)) = parse(&v) else {
            warn!("NVF_PLAY_TEST_TEXTURE_SWAP={v}: expected <textures>[,<seconds>], a whole number over 0");
            return;
        };
        info!("test aid NVF_PLAY_TEST_TEXTURE_SWAP: {count} textures, {secs} s after the place settles");
        app.insert_resource(Swap { count, secs, stage: Stage::Settling { since: None } }).add_systems(Update, run);
    }
}

/// `<n>[,<seconds>]`: the count (over 0) and the seconds (0 or more, default [`DEFAULT_SECS`]).
fn parse(v: &str) -> Option<(usize, f64)> {
    let mut parts = v.split(',').map(str::trim);
    let count = parts.next()?.parse::<usize>().ok().filter(|&n| n > 0)?;
    let secs = match parts.next() {
        None => DEFAULT_SECS,
        Some(s) => s.parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0)?,
    };
    parts.next().is_none().then_some((count, secs))
}

/// The way a swap goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Down,
    Up,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Way::Down => "down",
            Way::Up => "up",
        }
    }
}

/// A texture picked: its cache key and the level it was at first.
#[derive(Clone, Debug, PartialEq)]
struct Pick {
    path: String,
    usage: TextureUsage,
    level: u32,
}

#[derive(Debug)]
enum Stage {
    /// Waiting for the place to settle, then `secs` (since when it settled).
    Settling { since: Option<f64> },
    /// The reloads asked for, not landed yet; the ledger's bytes when asked.
    Asked { way: Way, picks: Vec<Pick>, before: u64 },
    /// Landed at `at` (real seconds); the frames since and the samples taken.
    Landed { way: Way, picks: Vec<Pick>, at: f64, frames: u32, two_secs: bool },
    Done,
}

#[derive(Resource, Debug)]
struct Swap {
    count: usize,
    secs: f64,
    stage: Stage,
}

/// The texture cache's bytes by the GPU ledger.
fn ledger_bytes(cache: &TextureCache, images: &Assets<Image>) -> u64 {
    let mut l = GpuLedger::default();
    l.count_textures(cache.handles(), &cache.worker_copies(), images);
    l.texture_bytes()
}

const MB: f64 = 1024.0 * 1024.0;

/// One `texture swap: at <label>: ...` line.
fn sample(label: &str, device: Option<&RenderDevice>, adapter: Option<&RenderAdapterInfo>) {
    let allocator = device.and_then(|d| d.wgpu_device().generate_allocator_report()).map_or_else(
        || "gpu allocated ? MB, gpu reserved ? MB, blocks ?".to_string(),
        |r| format!("gpu allocated {:.1} MB, gpu reserved {:.1} MB, blocks {}", r.total_allocated_bytes as f64 / MB, r.total_reserved_bytes as f64 / MB, r.blocks.len()),
    );
    let driver = crate::memory_budget::driver_use_mb(device, adapter).map_or_else(|| "driver ? of ? MB".to_string(), |(used, budget)| format!("driver {used} of {budget} MB"));
    info!("texture swap: at {label}: {allocator}, {driver}");
}

/// Ask each pick's reload at its level for `way` (one smaller down, its own up); the picks
/// asked. Refusals are logged and left out.
fn ask(way: Way, picks: Vec<Pick>, cache: &mut TextureCache, images: &Assets<Image>, data: &nvf_assets::GameData, formats: Option<&CompressedImageFormatSupport>) -> Vec<Pick> {
    let mut asked = Vec::new();
    for pick in picks {
        let level = if way == Way::Down { pick.level + 1 } else { pick.level };
        match cache.reload_at(&pick.path, pick.usage, level, data, images, formats) {
            Ok(_) => asked.push(pick),
            Err(why) => info!("texture swap: {} not reloaded: {why}", pick.path),
        }
    }
    asked
}

/// The aid's frame (module notes).
#[allow(clippy::too_many_arguments)]
fn run(
    real: Res<Time<Real>>,
    mut swap: ResMut<Swap>,
    streamer: Option<Res<crate::world::Streamer>>,
    cache: Option<ResMut<TextureCache>>,
    images: Res<Assets<Image>>,
    data: Option<Res<nvf_assets::GameData>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    (device, adapter): (Option<Res<RenderDevice>>, Option<Res<RenderAdapterInfo>>),
) {
    let (Some(mut cache), Some(data)) = (cache, data) else { return };
    let now = real.elapsed_secs_f64();
    let (device, adapter, formats) = (device.as_deref(), adapter.as_deref(), formats.as_deref());
    let count = swap.count;
    let secs = swap.secs;
    match &mut swap.stage {
        Stage::Settling { since } => {
            if since.is_none() && streamer.as_deref().is_some_and(|s| s.settled) {
                *since = Some(now);
            }
            if since.is_none_or(|t| now - t < secs) {
                return;
            }
            let mut candidates: Vec<_> = cache.reload_candidates(&images).into_iter().filter(|c| c.in_use && c.levels.contains(&(c.top_level + 1))).collect();
            candidates.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
            let picks: Vec<Pick> = candidates.into_iter().take(count).map(|c| Pick { path: c.path, usage: c.usage, level: c.top_level }).collect();
            if picks.is_empty() {
                info!("texture swap: no texture in use can be reloaded smaller; done");
                swap.stage = Stage::Done;
                return;
            }
            // The aid measures each way's reloads as one: they land together.
            cache.land_reloads_together(true);
            swap.stage = start(Way::Down, picks, &mut cache, &images, &data, formats, device, adapter);
        }
        Stage::Asked { way, picks, before } => {
            let landed = cache.take_reloaded();
            if landed.is_empty() && cache.reloading() {
                return;
            }
            let ok = landed.iter().filter(|r| r.result.is_ok()).count();
            for r in landed.iter().filter(|r| r.result.is_err()) {
                info!("texture swap: {} not reloaded: {}", r.path, r.result.as_ref().err().map_or("", String::as_str));
            }
            let after = ledger_bytes(&cache, &images);
            info!("texture swap: {ok} textures {}, {:.1} MB before -> {:.1} MB after (ledger)", way.name(), *before as f64 / MB, after as f64 / MB);
            let (read, decode) = landed.iter().fold((0.0, 0.0), |(r, d), t| (r + t.read.as_secs_f64() * 1000.0, d + t.decode.as_secs_f64() * 1000.0));
            info!("texture swap: read {read:.1} ms, decode {decode:.1} ms");
            // The way back takes only what went down.
            let kept: Vec<Pick> = picks.iter().filter(|p| landed.iter().any(|r| r.result.is_ok() && r.path == p.path && r.usage == p.usage)).cloned().collect();
            swap.stage = Stage::Landed { way: *way, picks: kept, at: now, frames: 0, two_secs: false };
        }
        Stage::Landed { way, picks, at, frames, two_secs } => {
            *frames += 1;
            if *frames <= TIMED_FRAMES + 1 {
                info!("texture swap: frame {} {:.2} ms", *frames - 1, real.delta_secs_f64() * 1000.0);
            }
            if *frames == 3 {
                sample("+3 frames", device, adapter);
            }
            if !*two_secs && now - *at >= 2.0 {
                *two_secs = true;
                sample("+2 s", device, adapter);
            }
            if now - *at < HOLD_SECS {
                return;
            }
            sample("+10 s", device, adapter);
            info!("texture swap: {} material slots took the new view", cache.view_swaps().take_slots_changed());
            if *way == Way::Up || picks.is_empty() {
                info!("texture swap: done");
                swap.stage = Stage::Done;
                return;
            }
            let picks = std::mem::take(picks);
            swap.stage = start(Way::Up, picks, &mut cache, &images, &data, formats, device, adapter);
        }
        Stage::Done => {}
    }
}

/// Sample `before`, count the ledger and ask the reloads for `way`.
#[allow(clippy::too_many_arguments)]
fn start(
    way: Way,
    picks: Vec<Pick>,
    cache: &mut TextureCache,
    images: &Assets<Image>,
    data: &nvf_assets::GameData,
    formats: Option<&CompressedImageFormatSupport>,
    device: Option<&RenderDevice>,
    adapter: Option<&RenderAdapterInfo>,
) -> Stage {
    sample("before", device, adapter);
    let before = ledger_bytes(cache, images);
    // What the follower counted before this swap is not this swap's.
    cache.view_swaps().take_slots_changed();
    let picks = ask(way, picks, cache, images, data, formats);
    if picks.is_empty() {
        info!("texture swap: nothing reloaded {}; done", way.name());
        return Stage::Done;
    }
    Stage::Asked { way, picks, before }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_is_a_count_and_seconds() {
        assert_eq!(parse("8"), Some((8, DEFAULT_SECS)));
        assert_eq!(parse(" 4 , 5.5 "), Some((4, 5.5)));
        assert_eq!(parse("3,0"), Some((3, 0.0)));
        for bad in ["", "0", "-1", "x", "2,-1", "2,x", "2,3,4", "2,inf"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
