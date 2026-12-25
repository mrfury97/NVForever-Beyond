//! [design] Optional weather field for Code Mods. Simulation coordinates are
//! Bevy XZ. Guest positions, physics and the save's world ID are game-space.
use crate::anim_sounds::AnimSounds;
use crate::surface_sim::{SurfaceCell, SurfaceControls, SurfaceInput, SurfaceSim, GRID, SPACING};
use bevy::prelude::*;
use bevy::render::globals::{SurfaceField, SurfaceWeather};
use fnv_phys::{Filter, Owner};
use nvf_play::codemods::{SurfaceWeatherBridge, SurfaceWeatherLayer, SurfaceWeatherSample};
use nvf_play::phys::PhysState;
use nvf_play::{Location, PlayWorld};

const COUNT: usize = GRID * GRID;
const INTERVAL: f32 = 0.1;

#[derive(Clone, Copy, Default)]
struct Probe {
    center: [f32; 2],
    ground: f32,
    open: bool,
    family: &'static str,
    valid: bool,
    ceiling: f32,
}

#[derive(Resource, Default)]
pub(crate) struct WeatherField {
    world: Option<u32>,
    epoch: Option<u64>,
    active: bool,
    elapsed: f32,
    sim: Box<SurfaceSim>,
    probes: [[Probe; GRID]; GRID],
    phase: usize,
    clothing: f32,
    next_ring: usize,
    pub(crate) wind: [f32; 2],
    pub(crate) fronts: Vec<Front>,
    local_rain: f32,
    pub(crate) impacts: Vec<Vec3>,
    pub(crate) drips: Vec<Vec3>,
}

#[derive(Clone, Copy)]
pub(crate) struct Front {
    pub(crate) center: [f32; 2],
    pub(crate) radius: f32,
    pub(crate) rain: f32,
}

impl WeatherField {
    pub(crate) fn local(&self, pos: Vec3) -> Option<SurfaceCell> {
        self.active
            .then(|| self.sim.sample([pos.x, pos.z]))
            .flatten()
    }

    pub(crate) fn nearby_rain(&self) -> Option<f32> {
        (self.local_rain > 0.).then_some(self.local_rain)
    }
    pub(crate) fn enabled(&self) -> bool {
        self.active
    }
}

pub(crate) const SAVE_HOOK: nvf_play::save::SaveHook = nvf_play::save::SaveHook {
    key: "codemod_surface_weather_1",
    save: |w| {
        let f = w.get_resource::<WeatherField>()?;
        let id = f.world?;
        serde_json::to_value((id, &*f.sim, f.clothing)).ok()
    },
    load: |w, v| {
        let mut field = WeatherField::default();
        if let Ok((id, mut sim, clothing)) =
            serde_json::from_value::<(u32, Box<SurfaceSim>, f32)>(v.clone())
        {
            // Storm ownership belongs to live mods. Only the water and deposits survive.
            sim.clear_storms();
            field.epoch = SurfaceWeatherBridge::session_epoch(w.get_resource());
            field.world = Some(id);
            field.sim = sim;
            field.clothing = clothing.clamp(0., 1.);
        }
        w.insert_resource(field);
    },
    remap: Some(|v, map| {
        if let Some(id) = v
            .get(0)
            .and_then(|n| n.as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .and_then(|id| map.map(id))
        {
            v[0] = id.into();
        } else {
            *v = serde_json::Value::Null;
        }
    }),
};

// Texture names are not material identifiers. Reuse the game's existing
// footstep family so visual and audible responses agree on replacement meshes.
fn profile(family: &str) -> (&'static str, f32, f32) {
    match family {
        "Sand" => ("sand", 0.92, 0.08),
        "Grass" => ("grass", 0.78, 0.21),
        "Dirt" => ("dirt", 0.65, 0.46),
        "Wood" => ("wood", 0.42, 0.34),
        "Snow" => ("snow", 0.48, 0.22),
        "Water" => ("water", 0., 0.),
        "MetalHollow" | "MetalSheet" | "MetalSolid" => ("metal", 0.02, 0.85),
        _ => ("concrete", 0.09, 0.95),
    }
}

fn weight(layer: &SurfaceWeatherLayer, xy: [f32; 2]) -> f32 {
    match (layer.center, layer.radius) {
        (Some([x, y]), Some(r)) if r > 0. => {
            let t = (1. - (xy[0] - x).hypot(xy[1] - y) / r).clamp(0., 1.);
            t * t * (3. - 2. * t)
        }
        (None, None) => 1.,
        _ => 0.,
    }
}
// [design] An authored 8x8 attenuation mask follows the moving layer.
// Bilinear interpolation avoids snapping when a front crosses a cell.
fn authored_mask(layer: &SurfaceWeatherLayer, xy: [f32; 2]) -> f32 {
    let (Some(m), Some(center), Some(radius)) = (&layer.mask, layer.center, layer.radius) else {
        return 1.;
    };
    let [u, v] =
        [xy[0] - center[0], xy[1] - center[1]].map(|a| ((a / radius + 1.) * 3.5).clamp(0., 7.));
    let at = |x: usize, y: usize| {
        m.as_bytes()
            .get(y.min(7) * 8 + x.min(7))
            .and_then(|&c| (c as char).to_digit(16))
            .unwrap_or(15) as f32
            / 15.
    };
    let x = u as usize;
    let y = v as usize;
    let row = |j| at(x, j) + (at(x + 1, j) - at(x, j)) * u.fract();
    row(y) + (row(y + 1) - row(y)) * v.fract()
}
fn blend(a: f32, b: Option<f32>, w: f32) -> f32 {
    b.map_or(a, |b| a + (b - a) * w)
}

fn input(
    probe: Probe,
    layers: &[SurfaceWeatherLayer],
    wet: f32,
    rain: f32,
    k: SurfaceControls,
) -> SurfaceInput {
    let (family, absorption, pooling) = profile(probe.family);
    let mut v = SurfaceInput {
        wetness: wet,
        rain,
        absorption,
        pooling,
        ground_height: probe.ground,
        exposure: f32::from(probe.open),
        roof: f32::from(!probe.open && probe.valid),
        ..default()
    };
    for l in layers {
        let w = weight(l, [probe.center[0], -probe.center[1]]);
        if w <= 0.
            || l.material.as_deref().is_some_and(|m| {
                !m.eq_ignore_ascii_case(family) && !m.eq_ignore_ascii_case(probe.family)
            })
        {
            continue;
        }
        v.wetness = v.wetness.max(l.wetness.unwrap_or_default() * w);
        v.rain = v.rain.max(l.rain.unwrap_or_default() * w);
        v.snow = v.snow.max(l.snow.unwrap_or_default() * w);
        v.dust = v.dust.max(l.dust.unwrap_or_default() * w);
        v.absorption = blend(v.absorption, l.absorption, w);
        v.pooling = blend(v.pooling, l.pooling, w);
        let mask = authored_mask(l, [probe.center[0], -probe.center[1]]);
        v.mask = blend(v.mask, l.mask_influence, w) * (1. - (1. - mask) * w);
        v.accumulation = Some(blend(
            v.accumulation.unwrap_or(k.accumulation),
            l.accumulation,
            w,
        ));
        v.drainage = Some(blend(v.drainage.unwrap_or(k.drainage), l.drainage, w));
        v.evaporation = Some(blend(
            v.evaporation.unwrap_or(k.evaporation),
            l.evaporation,
            w,
        ));
        v.flood = Some(blend(
            v.flood.unwrap_or(0.),
            l.flood.map(|on| f32::from(on) * 0.1),
            w,
        ));
    }
    v
}

fn pack(xs: [f32; 4]) -> u32 {
    u32::from_le_bytes(xs.map(|x| (x.clamp(0., 1.) * 255.).round() as u8))
}
fn encode(c: SurfaceCell) -> UVec4 {
    UVec4::new(
        pack([c.wetness, c.pool, c.rain, c.exposure]),
        pack([c.mud, c.snow, c.dust, c.track]),
        pack([c.absorption, c.mask, c.runoff, c.flood]),
        c.ground_height.to_bits(),
    )
}

fn sample(c: SurfaceCell, wind: [f32; 2]) -> SurfaceWeatherSample {
    SurfaceWeatherSample {
        wetness: c.wetness,
        pool: c.pool,
        rain: c.rain,
        exposure: c.exposure,
        mud: c.mud,
        snow: c.snow,
        dust: c.dust,
        runoff: c.runoff,
        flood: c.flood,
        track: c.track,
        wind,
    }
}

// [design] Feed the audio system by value once per simulation tick. Reuse
// its existing walk/run/side sound selection and physical material fallback.
pub(crate) struct Footfalls {
    origin: [f32; 2],
    beds: [(f32, f32, f32); COUNT],
    events: Vec<Vec3>,
}
impl Default for Footfalls {
    fn default() -> Self {
        Self {
            origin: [0.; 2],
            beds: [(0., 0., 0.); COUNT],
            events: Vec::new(),
        }
    }
}
impl Footfalls {
    pub(crate) fn contact(&mut self, feet: [f32; 3], family: &'static str) -> &'static str {
        let p = nvf_play::space::to_bevy(feet);
        if !p.is_finite() {
            return family;
        }
        let [x, z] =
            [p.x - self.origin[0], p.z - self.origin[1]].map(|d| (d / SPACING).round() as i32);
        if !(0..GRID as i32).contains(&x) || !(0..GRID as i32).contains(&z) {
            return family;
        }
        let (height, water, snow) = self.beds[z as usize * GRID + x as usize];
        if !height.is_finite() || (height - p.y).abs() > 48. {
            return family;
        }
        if self.events.len() < 8 {
            self.events.push(p);
        }
        if water > 0.35 {
            "Water"
        } else if snow > 0.4 {
            "Snow"
        } else {
            family
        }
    }
}

// A ring of world-space slots makes a one-tile move replace a single
// strip. Misses also have a center and get retried on their normal turn.
fn slot([x, z]: [f32; 2]) -> (usize, usize) {
    let index = |a: f32| ((a / SPACING).floor() as i32).rem_euclid(GRID as i32) as usize;
    (index(x), index(z))
}
fn probe_at(
    at: [f32; 2],
    y: f32,
    queries: Option<&fnv_phys::world::Queries<'_>>,
    filter: &Filter,
    world: u32,
    data: Option<&PlayWorld>,
    sounds: Option<&mut AnimSounds>,
) -> Probe {
    let [x, z] = at;
    let mut probe = Probe {
        center: at,
        ground: y - 64.,
        family: "Dirt",
        ..default()
    };
    let Some(q) = queries else { return probe };
    // Prefer the walkable surface below the camera to a canopy. Uphill
    // terrain may start above the eye, so retry a miss from above the grid.
    let down = |height| q.ray([x, -z, height], [0., 0., -1.], 4096., filter);
    let Some(hit) = down(y + 8.).or_else(|| down(y + 2048.)) else {
        return probe;
    };
    probe.ground = hit.point[2];
    let mat = match (hit.owner, data, sounds) {
        (Owner::Terrain { x, y }, Some(d), Some(s)) => {
            crate::anim_sounds::terrain_material(s, d, world, x, y, hit.point)
        }
        _ => hit.material,
    };
    probe.family = mat.map_or(
        if matches!(hit.owner, Owner::Terrain { .. }) {
            "Dirt"
        } else {
            "ConcSolid"
        },
        |m| fnv_actor::anim_sounds::footstep_family(m).0,
    );
    let cover = q.ray([x, -z, probe.ground + 4.], [0., 0., 1.], 4096., filter);
    probe.open = cover.is_none();
    probe.ceiling = cover.map_or(probe.ground, |h| h.point[2]);
    probe.valid = true;
    probe
}

fn ring(
    field: &mut WeatherField,
    gpu: &mut SurfaceField,
    p: Vec3,
    strength: f32,
    radius: f32,
    foot: bool,
) {
    if !p.is_finite() || strength <= 0. {
        return;
    }
    let Some(cell) = field.local(p) else { return };
    if (p.y - cell.ground_height).abs() > 64. {
        return;
    }
    if foot && cell.mud.max(cell.snow).max(cell.dust) > 0.03 {
        field.sim.footprint([p.x, p.z], strength);
    }
    if cell.pool.max(cell.flood) < 0.01 {
        return;
    }
    gpu.radii[field.next_ring / 4][field.next_ring % 4] = radius.clamp(1., 512.);
    gpu.impulses[field.next_ring] = Vec4::new(p.x, p.z, 0., strength);
    field.next_ring = (field.next_ring + 1) % gpu.impulses.len();
    if field.impacts.len() < 8 {
        field.impacts.push(Vec3::new(p.x, cell.ground_height, p.z));
    }
}

fn publish(
    f: &mut WeatherField,
    gpu: &mut SurfaceField,
    bridge: &SurfaceWeatherBridge,
    sounds: Option<&mut AnimSounds>,
) {
    let [x, z] = f.sim.origin();
    gpu.grid = Vec4::new(x, z, 1. / SPACING, f.clothing);
    let mut samples = vec![SurfaceWeatherSample::default(); COUNT];
    let mut contacts = sounds.map(|s| s.surface.get_or_insert_with(default));
    if let Some(c) = contacts.as_mut() {
        c.origin = [x, z];
    }
    f.drips.clear();
    for (i, &c) in f.sim.cells().iter().enumerate() {
        let col = i % GRID;
        let row = i / GRID;
        gpu.cells[row][col] = encode(c);
        // Guest Y increases north. Bevy Z increases south.
        samples[(GRID - 1 - row) * GRID + col] = sample(c, f.wind);
        if let Some(foot) = contacts.as_mut() {
            foot.beds[i] = (c.ground_height, c.pool.max(c.flood), c.snow);
        }
        if c.runoff > 0.0001 && c.exposure > 0. && f.drips.len() < 16 {
            for j in [i.wrapping_sub(GRID), i + GRID, i.wrapping_sub(1), i + 1] {
                if j >= COUNT || col.abs_diff(j % GRID) > 1 {
                    continue;
                }
                let (px, pz) = slot([
                    x + (j % GRID) as f32 * SPACING,
                    z + (j / GRID) as f32 * SPACING,
                ]);
                let p = f.probes[pz][px];
                if p.valid && !p.open {
                    f.drips.push(Vec3::new(
                        (p.center[0] + x + col as f32 * SPACING) * 0.5,
                        p.ceiling,
                        (p.center[1] + z + row as f32 * SPACING) * 0.5,
                    ));
                    break;
                }
            }
        }
    }
    bridge.set_samples(
        [x, -z - (GRID - 1) as f32 * SPACING],
        SPACING,
        GRID,
        samples,
    );
}

fn precipitation(sky: Option<&crate::sky::SkyState>) -> [f32; 3] {
    use nvf_play::codemod_p2a::fnv_codemod::phase2a::PrecipitationKind as Kind;
    let Some(s) = sky else { return [0.; 3] };
    let Some(p) = s.codemod_override.as_deref().and_then(|o| o.precipitation) else {
        return [f32::from(s.raining()), 0., 0.];
    };
    let d = p.density.clamp(0., 1.);
    match p.kind {
        Kind::Rain | Kind::RadStorm => [d, 0., 0.],
        Kind::Snow => [0., d, 0.],
        Kind::Ash | Kind::Sandstorm => [0., 0., d],
        Kind::None => [0.; 3],
    }
}

fn has_residue(f: &WeatherField) -> bool {
    const MIN: f32 = 1. / 255.;
    f.clothing > MIN
        || f.sim.cells().iter().any(|c| {
            c.wetness
                .max(c.pool)
                .max(c.mud)
                .max(c.snow)
                .max(c.dust)
                .max(c.flood)
                > MIN
        })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    time: Res<Time>,
    bridge: Option<Res<SurfaceWeatherBridge>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    sky: Option<Res<crate::sky::SkyState>>,
    location: Option<Res<Location>>,
    data: Option<Res<PlayWorld>>,
    cameras: Query<&GlobalTransform, With<crate::FlyCam>>,
    mut phys: Option<ResMut<PhysState>>,
    mut sounds: Option<ResMut<AnimSounds>>,
    mut field: ResMut<WeatherField>,
    mut gpu: ResMut<SurfaceField>,
    mut legacy: ResMut<SurfaceWeather>,
) {
    let Some(b) = bridge.as_deref() else { return };
    let f = &mut *field;
    let epoch = SurfaceWeatherBridge::session_epoch(script.as_deref());
    if f.epoch != epoch {
        *f = WeatherField { epoch, ..default() };
        *gpu = default();
        if let Some(s) = sounds.as_deref_mut() {
            s.surface = None;
        }
        b.set_samples([0.; 2], SPACING, GRID, vec![]);
    }
    f.impacts.clear();
    let dt = time.delta_secs().clamp(0., 0.25);
    f.elapsed += dt;
    let world = location.as_deref().map_or(0, |l| l.world);
    let camera = cameras
        .single()
        .ok()
        .map(GlobalTransform::translation)
        .filter(|p| p.is_finite());
    let indoor = location.as_deref().is_some_and(|l| l.interior.is_some())
        || sky.as_deref().is_some_and(|s| s.interior.is_some());
    if indoor || camera.is_none() || f.world.is_some_and(|id| id != world) {
        if !f.active && (indoor || camera.is_none()) {
            if f.elapsed >= INTERVAL {
                f.elapsed = 0.;
                b.drain_impulses();
            }
            return;
        }
        if !indoor && f.world.is_some_and(|id| id != world) {
            *f = WeatherField { epoch, ..default() };
        }
        f.active = false;
        f.elapsed = INTERVAL;
        f.fronts.clear();
        f.drips.clear();
        *gpu = default();
        if let Some(s) = sounds.as_deref_mut() {
            s.surface = None;
        }
        b.set_samples([0.; 2], SPACING, GRID, vec![]);
        b.drain_impulses();
        return;
    }
    let camera = camera.unwrap();
    let tick = f.elapsed >= INTERVAL;
    if tick {
        let elapsed = std::mem::take(&mut f.elapsed).min(1.);
        b.advance(elapsed);
        let layers = b.layers();
        let retiring = layers.is_empty();
        if retiring && !has_residue(f) {
            if f.active || f.world.is_some() {
                *f = WeatherField { epoch, ..default() };
                *gpu = default();
                if let Some(s) = sounds.as_deref_mut() {
                    s.surface = None;
                }
                b.set_samples([0.; 2], SPACING, GRID, vec![]);
            }
            b.drain_impulses();
            return;
        }
        f.world = Some(world);

        f.active = true;
        let [rain, snow, dust] = if retiring {
            [0.; 3]
        } else {
            precipitation(sky.as_deref())
        };
        let wet = if retiring {
            0.
        } else {
            (legacy.0 & 65535) as f32 / 65535.
        };
        let mut wind = sky
            .as_deref()
            .and_then(crate::wind_dust::wind_velocity)
            .unwrap_or_default();
        if let Some(v) = sky
            .as_deref()
            .and_then(|s| s.codemod_override.as_deref())
            .and_then(|p| p.wind_vector_game)
        {
            wind = Vec2::new(v[0], -v[1]);
        }
        f.fronts.clear();
        f.local_rain = 0.;
        let mut params = Vec4::new(1., 0., 1., 1.);
        for l in &layers {
            if l.material.is_some() {
                continue;
            }
            if let (Some([x, y]), Some(radius), Some(rain)) =
                (l.center, l.radius, l.rain.filter(|&r| r > 0.))
            {
                f.fronts.push(Front {
                    center: [x, -y],
                    radius,
                    rain,
                });
            }
            let w = weight(l, [camera.x, -camera.z]);
            f.local_rain = f.local_rain.max(l.rain.unwrap_or_default() * w);
            if let Some([x, y]) = l.wind {
                wind = wind.lerp(Vec2::new(x, -y), w);
            }
            params.x = blend(params.x, l.height_influence, w);
            params.y = blend(params.y, l.diffuse_influence, w);
        }
        gpu.params = params;
        f.wind = [wind.x, -wind.y];
        let k = SurfaceControls {
            wind: wind.to_array(),
            ..default()
        };
        let q = phys.as_deref_mut().map(|p| p.world.queries_no_hitvol());
        let filter = Filter {
            no_actors: true,
            no_dynamic: true,
            ..default()
        };
        let probes = &mut f.probes;
        let phase = f.phase;
        f.sim.step([camera.x, camera.z], elapsed, k, |xz| {
            let (px, pz) = slot(xz);
            let probe = &mut probes[pz][px];
            // [design] Recast one eighth of the grid per tick. A newly
            // streamed or displaced cell cannot inherit the previous roof.
            if probe.center != xz || (px + 3 * pz) % 8 == phase {
                *probe = probe_at(
                    xz,
                    camera.y,
                    q.as_ref(),
                    &filter,
                    world,
                    data.as_deref(),
                    sounds.as_deref_mut(),
                );
            }
            let mut v = input(*probe, &layers, wet, rain, k);
            v.snow = v.snow.max(snow);
            v.dust = v.dust.max(dust);
            v
        });
        f.phase = (phase + 1) % 8;
        let local = f.sim.sample([camera.x, camera.z]).unwrap_or_default();
        f.clothing = (f.clothing + elapsed * (local.rain * 0.22 - 0.012)).clamp(0., 1.);
        publish(f, &mut gpu, b, sounds.as_deref_mut());
    }
    if !f.active {
        return;
    }
    // Make the existing uniform gate include snow, dust and residual water.
    if legacy.0 == 0 {
        legacy.0 = 1;
    }
    for impulse in &mut gpu.impulses {
        impulse.z += dt;
        if impulse.z > 1.5 {
            *impulse = Vec4::ZERO;
        }
    }
    if let Some(steps) = sounds.as_mut().and_then(|s| s.surface.as_deref_mut()) {
        for p in steps.events.drain(..) {
            ring(f, &mut gpu, p, 0.85, 57., true);
        }
    }
    for impulse in b.drain_impulses() {
        let p = nvf_play::space::to_bevy(impulse.position);
        ring(f, &mut gpu, p, impulse.strength, impulse.radius, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_tile_recenter_only_invalidates_the_incoming_strip() {
        let mut probes = [[Probe::default(); GRID]; GRID];
        let mut refresh = |origin: f32| {
            let mut count = 0;
            for z in 0..GRID {
                for x in 0..GRID {
                    let at = [
                        origin + (x as f32 - 7.5) * SPACING,
                        (z as f32 - 7.5) * SPACING,
                    ];
                    let (col, row) = slot(at);
                    let p = &mut probes[row][col];
                    if p.center != at {
                        count += 1;
                        p.center = at;
                    }
                }
            }
            count
        };
        assert_eq!(refresh(0.), COUNT);
        assert_eq!(refresh(0.), 0);
        assert_eq!(refresh(SPACING), GRID);
        assert_eq!(refresh(0.), GRID);
    }

    #[test]
    fn clearing_input_leaves_a_film_and_eventually_retires() {
        let mut f = WeatherField::default();
        f.sim.step([0.; 2], 1., default(), |_| SurfaceInput {
            wetness: 0.25,
            ..default()
        });
        assert!(has_residue(&f));
        for _ in 0..8 {
            f.sim.step([0.; 2], 10., default(), |_| default());
        }
        assert!(!has_residue(&f));
    }

    #[test]
    fn artist_mask_matches_game_y_and_material_selection() {
        let mut layer = SurfaceWeatherLayer {
            center: Some([10., 20.]),
            radius: Some(400.),
            mask: Some(format!("{}{}", "0".repeat(32), "f".repeat(32))),
            absorption: Some(0.),
            material: Some("metal".into()),
            ..default()
        };
        assert_eq!(authored_mask(&layer, [10., -200.]), 0.);
        assert_eq!(authored_mask(&layer, [10., 240.]), 1.);
        assert_eq!(authored_mask(&layer, [10., 20.]), 0.5);
        let mut p = Probe {
            center: [10., -20.],
            family: "MetalSheet",
            open: true,
            ..default()
        };
        let settings = SurfaceControls::default();
        let response = input(p, std::slice::from_ref(&layer), 0., 1., settings);
        assert_eq!((response.mask, response.absorption), (0.5, 0.));
        p.family = "Sand";
        assert_eq!(
            input(p, std::slice::from_ref(&layer), 0., 1., settings).mask,
            1.
        );
        layer.material = None;
        p.center = [10., -421.];
        assert_eq!(input(p, &[layer], 0., 1., settings).mask, 1.);
    }

    #[test]
    fn pack_matches_shader_byte_order_and_negative_ground() {
        let packed = encode(SurfaceCell {
            wetness: 1.,
            pool: 0.5,
            rain: 0.25,
            exposure: 0.,
            ground_height: -137.25,
            ..default()
        });
        assert_eq!(packed.x.to_le_bytes(), [255, 128, 64, 0]);
        assert_eq!(f32::from_bits(packed.w), -137.25);
    }

    #[test]
    fn contacts_use_game_coordinates_and_ignore_other_floors() {
        let mut footsteps = Footfalls {
            origin: [48., -240.],
            ..default()
        };
        footsteps.beds[GRID + 1] = (22., 0.8, 0.);
        assert_eq!(footsteps.contact([144., 144., 22.], "Dirt"), "Water");
        assert_eq!(footsteps.contact([144., 144., 170.], "Wood"), "Wood");
        assert_eq!(footsteps.events, vec![Vec3::new(144., 22., -144.)]);
        for _ in 0..30 {
            footsteps.contact([144., 144., 22.], "Sand");
        }
        assert_eq!(footsteps.events.len(), 8);
    }

    #[test]
    fn save_hook_roundtrip_preserves_water_but_does_not_activate_mods() {
        let mut w = World::new();
        let mut f = WeatherField {
            world: Some(17),
            active: true,
            clothing: 0.6,
            ..default()
        };
        f.sim.step([0., 0.], 0., default(), |_| SurfaceInput {
            wetness: 0.7,
            ..default()
        });
        w.insert_resource(f);
        let snapshot = (SAVE_HOOK.save)(&w).unwrap();
        (SAVE_HOOK.load)(&mut w, &snapshot);
        let restored = w.resource::<WeatherField>();
        assert_eq!(restored.world, Some(17));
        assert!(!restored.active);
        assert_eq!(restored.sim.cells()[0].wetness, 0.7);
        assert_eq!(restored.clothing, 0.6);
        (SAVE_HOOK.load)(&mut w, &serde_json::Value::Null);
        assert!((SAVE_HOOK.save)(&w).is_none());
    }
}
