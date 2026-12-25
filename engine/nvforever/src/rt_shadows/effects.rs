//! The RT effects' own structure (slice S2, docs/design/rt-shadows.md "S2") [design]: a top level
//! structure of their own beside the bounce light's, whose structure, tables and three ray masks stay
//! as they are. Over the room's shared corner table (no corner is uploaded again) it holds:
//!
//! - **the static copy**: one bottom level structure of every primitive of a shape that does not move
//!   and is no fixture's, its runs of the room's tables as geometries ([`super::split`]), and after
//!   them the **housings'** (every small unmarked static shape, ALC's size test; its 16-unit test is the
//!   shader's, against each slotted lamp where it is then, ALC's per-lamp rule):
//!   each housing's geometries have every primitive a candidate, and a ray toward a lamp within 16
//!   units of the housing's box passes it while any other lamp's ray meets it (the housing table,
//!   binding 10; the geometry's housing in the geometry table);
//! - **the fixtures**: the lamps' housings, shades and bulbs marked as such (light_shadows.rs
//!   `LightFixture`), under [`MASK_FIXTURE`], which shadow rays skip, so a lamp does not shadow itself;
//! - **each shape that may move** (a door, another rig, clutter physics moves, an item, a reference
//!   repositioned since) as a structure of its own runs, placed where its entity is now relative to
//!   where it was captured; one taken, hidden or of no invertible transform has none. Under
//!   [`MASK_MOVABLE`]; one that is now a housing of a slotted lamp (the same rule, at its pose and the
//!   lamp's now) under the slot bits of the other slots alone ([`mask_of`]), so that lamp's rays pass it.
//!
//! The pass finds a candidate's primitive through the geometry table ([`Layout`]): each structure's
//! geometries' first primitives, the instance's custom data its start (the static copy's, where it has
//! housings, with [`HOUSING_BIT`], its geometries' count first and their housings after). Built once a
//! visit in a submit of its own (again when a reference is repositioned); the top level built again
//! (never refitted) in the frame's encoder before the pass, only when an instance changed, its time on
//! the CPU (instance writes and recording) and, on a device with timestamps in encoders, on the GPU
//! taken. Its bytes are reserved on the bounce light's budget under one lock with room left for the
//! bounce light: each structure's and its build's scratch as the driver gives them (rtgi_volume/budget.rs
//! `driver_sizes`, for the bounce light's own structures too), else nvf-rtgi-live's allowance
//! (`accel.rs` `allowance`) with [`ALLOWANCE_BLAS_BYTES`] a structure (#3009 S6); the driver's with
//! [`DRIVER_SLACK_BYTES`] a structure.

use super::choose::K;
use super::split::{Classes, RoomParts, Run, Shape};
use crate::rtgi_collect::assemble::Moves;
use bevy::camera::primitives::Aabb;
use bevy::math::{Affine3A, Mat3A, Vec3, Vec3A};
use nvf_rtgi_live::{scoped, Asked, Budget, BuildSizes, Measure, Reservation, Room};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

/// Instance masks of the effects' structure: the static copy (its housings in it), the fixtures, the
/// movables; a slot's bit (`MASK_SLOT << k`), carried by a movable that is a housing of other slots'
/// lamps only.
pub(crate) const MASK_STATIC: u8 = 0x01;
pub(crate) const MASK_FIXTURE: u8 = 0x02;
pub(crate) const MASK_MOVABLE: u8 = 0x04;
// Only the half-resolution contact ray sees an otherwise masked-out instance.
const MASK_CONTACT_ONLY: u8 = 0x08;
pub(crate) const MASK_SLOT: u8 = 0x10;
/// All four slots' bits.
pub(crate) const MASK_SLOTS: u8 = 0xF0;
/// What every shadow ray meets: the static copy and the movables; a ray toward slot `k`'s lamp adds
/// `MASK_SLOT << k` (pass.wgsl), never the fixtures.
pub(crate) const SHADOW_MASK: u32 = (MASK_STATIC | MASK_MOVABLE) as u32;
/// The door check's rays: everything a shadow ray of any slot meets.
pub(crate) const CHECK_MASK: u32 = (MASK_STATIC | MASK_MOVABLE | MASK_SLOTS) as u32;
/// The bounce light's structure (one instance, mask 0xff) traced as it is: the comparison's arm alone
/// (`NVF_PLAY_DEBUG_RT_SHADOWS_SCENE=room`).
pub(crate) const ROOM_MASK: u32 = 0xff;
/// The bit of the static copy's custom data that says its segment holds housings.
pub(crate) const HOUSING_BIT: u32 = 1 << 23;
/// No housing (a geometry of the static copy's own).
const NO_HOUSING: u32 = u32::MAX;

const FLAGS: wgpu::AccelerationStructureFlags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
pub(crate) const SAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
/// Where the driver did not give a bottom level structure's sizes (nvf-rtgi-live's allowance, 256 bytes
/// a triangle for each of the structure and its scratch): an allowance for each structure's allocation
/// on top [hypothesis: the driver's granularity and a small structure's fixed part, not known without
/// the driver; kept as S2 had it for every structure]. With the driver's sizes [`DRIVER_SLACK_BYTES`]
/// is added instead.
pub(crate) const ALLOWANCE_BLAS_BYTES: u64 = 64 << 10;
/// Where the driver gave a structure's sizes (each bottom level one and the top level one): bytes
/// charged beyond them. The driver's size is the structure's buffer as wgpu-core asks for it,
/// rounded up to nvf-rtgi-live's `ROUND` (4 KiB); the memory the backend binds to that buffer may be
/// more (its requirements' size and alignment, the allocator's placement), and with 577 small
/// structures in the large cave by Lake Mead that adds up where one structure's would not
/// [hypothesis: 16 KiB, four times that rounding; Vulkan devices report a buffer's alignment from a
/// few hundred bytes up; not measured, so the charge line says the slack apart for a later
/// calibration]. The large cave's effects (578 bottom level structures and the top level one,
/// observed 2026-11-28: 32,399,520 kept with the tables, 15,691,776 of first build scratch, 102,592
/// kept for builds again) are charged 9,486,336 more: 57,680,224 in all (55.0 MiB) beside the
/// 115.7 MiB the entry held and the 64 MiB headroom, within the 512 MiB ceiling.
pub(crate) const DRIVER_SLACK_BYTES: u64 = 16 << 10;
/// [design] What the bounce light's budget keeps free beyond the effects' structure, for the live
/// updates' later reservations (a light's buffers, its uploads).
pub(crate) const HEADROOM: u64 = 64 << 20;
/// Floats of a housing's row of the housing table: world-to-local rows (3), its box's centre, its
/// transform's scale, its box's half sides scaled (each a vec4).
pub(crate) const HOUSING_FLOATS: usize = 24;

/// The mask of a shape placed on its own; `housed`: the slots (bit k) whose lamps it is a housing of
/// now.
pub(crate) fn mask_of(s: &Shape, housed: u8) -> u8 {
    if s.fixture {
        MASK_FIXTURE
    } else if housed & 0x0F != 0 {
        MASK_SLOTS & !((housed & 0x0F) * MASK_SLOT)
    } else {
        MASK_MOVABLE
    }
}

fn contact_instance_mask(mask: u8, half_contact: bool) -> u8 {
    // A movable housing all four lamps has no direct slot bit. Keep that surface
    // visible to contact without making any lamp ray or door check meet it.
    if mask == 0 && half_contact { MASK_CONTACT_ONLY } else { mask }
}

/// The geometry table: of each bottom level structure in turn (the static copy, the fixtures, each
/// movable) its geometries' first primitives; where each structure's begin (an instance's custom
/// data). The static copy's, where it has housings: the count of its geometries, their first
/// primitives (its own runs, then each housing's), then each geometry's housing ([`NO_HOUSING`] for its
/// own), its custom data with [`HOUSING_BIT`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) firsts: Vec<u32>,
    pub(crate) statics: u32,
    pub(crate) fixtures: u32,
    pub(crate) movables: Vec<u32>,
}

/// The static copy's geometries: its runs, then each housing's, with the housing's number (none for
/// its own) and whether every primitive is a candidate.
pub(crate) fn static_geometries(parts: &RoomParts, c: &Classes) -> Vec<(Run, Option<u32>)> {
    let own = c.statics.iter().map(|r| (*r, None));
    let housed = c.housings.iter().enumerate().flat_map(|(h, i)| parts.shapes[*i].runs.iter().map(move |r| (*r, Some(h as u32))));
    own.chain(housed).collect()
}

pub(crate) fn layout(parts: &RoomParts, c: &Classes) -> Result<Layout, String> {
    let mut firsts = Vec::new();
    let geometries = static_geometries(parts, c);
    let statics = if c.housings.is_empty() {
        firsts.extend(geometries.iter().map(|(r, _)| r.first));
        0
    } else {
        firsts.push(geometries.len() as u32);
        firsts.extend(geometries.iter().map(|(r, _)| r.first));
        firsts.extend(geometries.iter().map(|(_, h)| h.unwrap_or(NO_HOUSING)));
        HOUSING_BIT
    };
    let mut segment = |runs: &[Run]| {
        let at = firsts.len() as u32;
        firsts.extend(runs.iter().map(|r| r.first));
        at
    };
    let fixtures = segment(&c.fixtures);
    let movables = c.movables.iter().map(|i| segment(&parts.shapes[*i].runs)).collect();
    if firsts.len() >= HOUSING_BIT as usize {
        return Err(format!("{} geometries, more than an instance's custom data holds", firsts.len()));
    }
    Ok(Layout { firsts, statics, fixtures, movables })
}

/// The geometry table of the bounce light's own structure (accel.rs: its geometries are the opaque
/// primitives, then the alpha-tested ones, each only where there are any; its instance's custom data
/// 0).
pub(crate) fn room_firsts(opaque: u32, primitives: u32) -> Vec<u32> {
    match (opaque > 0, opaque < primitives) {
        (true, true) => vec![0, opaque],
        _ => vec![0],
    }
}

/// A housing's row of the housing table (binding 10), as pass.wgsl `housing_gap` reads it.
pub(crate) fn housing_row(s: &Shape) -> [f32; HOUSING_FLOATS] {
    let mut out = [0.0; HOUSING_FLOATS];
    let Some((lo, hi)) = s.local_box else { return out };
    let to_world = affine(&s.then);
    let inv = to_world.inverse();
    let m = to_world.matrix3;
    let scale = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    let centre = (Vec3::from(lo) + Vec3::from(hi)) * 0.5;
    let half = (Vec3::from(hi) - Vec3::from(lo)) * 0.5 * scale;
    let (im, it) = (inv.matrix3, inv.translation);
    let rows = [[im.x_axis.x, im.y_axis.x, im.z_axis.x, it.x], [im.x_axis.y, im.y_axis.y, im.z_axis.y, it.y], [im.x_axis.z, im.y_axis.z, im.z_axis.z, it.z]];
    for (k, r) in rows.iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(r);
    }
    out[12..15].copy_from_slice(&centre.to_array());
    out[16..19].copy_from_slice(&scale.to_array());
    out[20..23].copy_from_slice(&half.to_array());
    out
}

/// How far a lamp lies outside a housing's box (pass.wgsl `housing_gap`, the same arithmetic as ALC's
/// box test, light_shadows.rs `fixture_gap`): a shadow ray toward the lamp passes the housing where it
/// is at most light_shadows.rs `FIXTURE_MARGIN`. The shader's arithmetic, kept here for its tests.
#[cfg(test)]
pub(crate) fn housing_gap(row: &[f32; HOUSING_FLOATS], lamp: Vec3) -> f32 {
    let r = |k: usize| bevy::math::Vec4::from_slice(&row[4 * k..4 * k + 4]);
    let p = lamp.extend(1.0);
    let local = Vec3::new(r(0).dot(p), r(1).dot(p), r(2).dot(p)) - Vec3::from_slice(&row[12..15]);
    let outside = (local.abs() * Vec3::from_slice(&row[16..19]) - Vec3::from_slice(&row[20..23])).max(Vec3::ZERO);
    outside.length()
}

/// Whether a ray toward `lamp` passes a housing.
#[cfg(test)]
pub(crate) fn housing_skips(row: &[f32; HOUSING_FLOATS], lamp: Vec3) -> bool {
    housing_gap(row, lamp) <= crate::light_shadows::FIXTURE_MARGIN
}

/// The slots (bit k) whose lamps (`lamps`, where they are now) a shape that may move is a housing of
/// where it is now (`now`: its instance's rows): ALC's rule (light_shadows.rs `fixture_gap`, its size
/// and 16-unit box tests) at the current poses. None for a fixture's (skipped by every lamp anyway).
pub(crate) fn housed_slots(s: &Shape, now: Option<[f32; 12]>, lamps: &[Option<Vec3>; K]) -> u8 {
    let (Some(t), Some((lo, hi)), false) = (now, s.local_box, s.fixture) else { return 0 };
    let world = rows_affine(&t) * affine(&s.then);
    let aabb = Aabb::from_min_max(Vec3::from(lo), Vec3::from(hi));
    let mut out = 0;
    for (k, lamp) in lamps.iter().enumerate() {
        if lamp.is_some_and(|l| crate::light_shadows::fixture_gap(l, &world, &aabb).is_some_and(|g| g <= crate::light_shadows::FIXTURE_MARGIN)) {
            out |= 1 << k;
        }
    }
    out
}

/// Which structure an instance places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    Static,
    Fixtures,
    Movable(usize),
}

/// An instance of the effects' structure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) which: Which,
    pub(crate) transform: [f32; 12],
    pub(crate) custom: u32,
    pub(crate) mask: u8,
}

/// The instances, slot by slot: the static copy (with its housings), the fixtures (each none where it
/// has nothing), then `count` movables' (all of them where none is asked; past their number, copies of
/// them in turn, a measuring aid's), each at `now` (none: taken, hidden, or no invertible transform)
/// under its mask (`housed`: the slots it is a housing of).
pub(crate) fn rows(parts: &RoomParts, c: &Classes, layout: &Layout, now: &[Option<[f32; 12]>], housed: &[u8], count: Option<usize>) -> Vec<Option<Row>> {
    let mut out = vec![
        (!c.statics.is_empty() || !c.housings.is_empty()).then_some(Row { which: Which::Static, transform: SAME, custom: layout.statics, mask: MASK_STATIC }),
        (!c.fixtures.is_empty()).then_some(Row { which: Which::Fixtures, transform: SAME, custom: layout.fixtures, mask: MASK_FIXTURE }),
    ];
    let n = c.movables.len();
    let slots = if n == 0 { 0 } else { count.unwrap_or(n) };
    out.extend((0..slots).map(|j| {
        let m = j % n;
        let transform = now.get(m).copied().flatten()?;
        Some(Row { which: Which::Movable(m), transform, custom: layout.movables[m], mask: mask_of(&parts.shapes[c.movables[m]], housed.get(m).copied().unwrap_or(0)) })
    }));
    out
}

/// An affine transform of three rows of four.
pub(crate) fn affine(rows: &[[f32; 4]; 3]) -> Affine3A {
    let col = |c: usize| Vec3A::new(rows[0][c], rows[1][c], rows[2][c]);
    Affine3A { matrix3: Mat3A::from_cols(col(0), col(1), col(2)), translation: col(3) }
}

/// The least determinant of a transform taken as invertible [design].
const SINGULAR: f32 = 1e-12;

/// A movable's instance transform (three rows of four, row major, as the structure takes it): where
/// its entity is now relative to where it was captured, `now` x `then`^-1 (its corners are in the room
/// as captured); none where it has no place now, either is no number, or either is not invertible (a
/// scale animated to zero: the instance comes back when the scale does).
pub(crate) fn moved_rows(then: &[[f32; 4]; 3], now: Option<Affine3A>) -> Option<[f32; 12]> {
    let then = affine(then);
    let now = now?;
    if !then.is_finite() || !now.is_finite() || then.matrix3.determinant().abs() < SINGULAR || now.matrix3.determinant().abs() < SINGULAR {
        return None;
    }
    let d = now * then.inverse();
    let m = d.matrix3;
    let t = d.translation;
    let out = [m.x_axis.x, m.y_axis.x, m.z_axis.x, t.x, m.x_axis.y, m.y_axis.y, m.z_axis.y, t.y, m.x_axis.z, m.y_axis.z, m.z_axis.z, t.z];
    (out.iter().all(|v| v.is_finite()) && d.matrix3.determinant().abs() >= SINGULAR).then_some(out)
}

/// Whether an instance moved: any part of its transform by more than a ten-thousandth (of itself
/// where it is larger than 1, a translation in game units).
pub(crate) fn moved(a: &[f32; 12], b: &[f32; 12]) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() > 1e-4 * (1.0 + y.abs()))
}

/// The affine transform of an instance's rows.
pub(crate) fn rows_affine(t: &[f32; 12]) -> Affine3A {
    affine(&[[t[0], t[1], t[2], t[3]], [t[4], t[5], t[6], t[7]], [t[8], t[9], t[10], t[11]]])
}

/// A ray through a door's leaf (the door check, a test aid's): from one side of its thinnest local
/// axis to the other through its box's centre, `far` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Probe {
    pub(crate) origin: Vec3,
    pub(crate) dir: Vec3,
    pub(crate) far: f32,
}

impl Probe {
    pub(crate) fn centre(&self) -> Vec3 {
        self.origin + self.dir * (0.5 * self.far)
    }
}

/// Units beyond each face of the plate the probe begins and ends [design].
pub(crate) const PROBE_MARGIN: f32 = 2.0;

/// The probe of a leaf as captured; none for a shape that is no plate (its thinnest side not under
/// half the others).
pub(crate) fn door_probe(then: &[[f32; 4]; 3], local_box: Option<([f32; 3], [f32; 3])>) -> Option<Probe> {
    let (lo, hi) = local_box?;
    let size = Vec3::from(hi) - Vec3::from(lo);
    let k = (0..3).min_by(|a, b| size[*a].total_cmp(&size[*b]))?;
    let others = (0..3).filter(|i| *i != k).map(|i| size[i]).fold(f32::INFINITY, f32::min);
    let plate = size[k] < 0.5 * others;
    if !plate || !size.is_finite() {
        return None;
    }
    let t = affine(then);
    let centre = t.transform_point3((Vec3::from(lo) + Vec3::from(hi)) * 0.5);
    let axis = Vec3::from(t.matrix3.col(k));
    let scale = axis.length();
    let turned = scale > 0.0;
    if !turned || !centre.is_finite() {
        return None;
    }
    let half = 0.5 * size[k] * scale + PROBE_MARGIN;
    let dir = axis / scale;
    Some(Probe { origin: centre - dir * half, dir, far: 2.0 * half })
}

/// The probe of a leaf where its instance places it now (`t`: its rows): through the same part of it.
pub(crate) fn moved_probe(p: &Probe, t: &[f32; 12]) -> Probe {
    let a = rows_affine(t);
    let along = a.transform_vector3(p.dir);
    let scale = along.length().max(1e-6);
    Probe { origin: a.transform_point3(p.origin), dir: along / scale, far: p.far * scale }
}

/// Whether a leaf left its opening between where its instance was at the opening and where it is now:
/// its probe's centre moved by more than half the probe (out of the slab the probe crosses), or it is
/// gone.
pub(crate) fn left_opening(p: &Probe, at_open: Option<[f32; 12]>, now: Option<[f32; 12]>) -> bool {
    match (at_open, now) {
        (Some(a), Some(b)) => rows_affine(&b).transform_point3(p.centre()).distance(rows_affine(&a).transform_point3(p.centre())) > 0.5 * p.far,
        (Some(_), None) => true,
        _ => false,
    }
}

/// What the effects' structure reserves on the budget: the structures (each bottom level structure as
/// sized, the top level one and its instance buffer) with the geometry and housing tables, kept; the
/// first build's scratch (one buffer for the call, the larger of the bottom levels' summed scratch and
/// the top level's [documented: wgpu-core 30.0.1 `command/ray_tracing.rs`]), let go once the first
/// build is done; a build again's scratch and its instances' staging, kept for its builds again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bytes {
    pub(crate) structures: u64,
    pub(crate) bottom_scratch: u64,
    pub(crate) top_scratch: u64,
    /// Driver where every size was the driver's.
    pub(crate) measure: Measure,
    /// Of `structures`: the slack charged beyond the driver's sizes ([`DRIVER_SLACK_BYTES`] a
    /// structure the driver sized), said apart in the charge line.
    pub(crate) slack: u64,
}

impl Bytes {
    /// `bottoms` and the top level structure of `instances` slots as sized (nvf-rtgi-live `sizes`),
    /// with the tables' bytes.
    pub(crate) fn of(bottoms: &[(BuildSizes, Measure)], top: (BuildSizes, Measure), instances: usize, table_bytes: u64) -> Bytes {
        let allowance = |m: Measure| if m == Measure::Driver { DRIVER_SLACK_BYTES } else { ALLOWANCE_BLAS_BYTES };
        let slack = bottoms.iter().chain([&top]).filter(|(_, m)| *m == Measure::Driver).count() as u64 * DRIVER_SLACK_BYTES;
        let bottom: u64 = bottoms.iter().map(|(s, m)| s.structure + allowance(*m)).sum();
        let top_structure = top.0.structure + if top.1 == Measure::Driver { DRIVER_SLACK_BYTES } else { 0 };
        let bottom_scratch: u64 = bottoms.iter().map(|(s, _)| s.scratch).sum();
        let staged = instances.max(1) as u64 * nvf_rtgi_live::INSTANCE_BYTES;
        let measure = if bottoms.iter().all(|b| b.1 == Measure::Driver) && top.1 == Measure::Driver { Measure::Driver } else { Measure::Allowance };
        Bytes { structures: bottom + top_structure + staged + table_bytes, bottom_scratch: bottom_scratch.max(top.0.scratch), top_scratch: top.0.scratch + staged, measure, slack }
    }

    pub(crate) fn kept(&self) -> u64 {
        self.structures + self.top_scratch
    }

    #[cfg(test)]
    pub(crate) fn all(&self) -> u64 {
        self.kept() + self.bottom_scratch
    }
}

/// A bottom level structure of runs of the room's corner table, with its geometries' sizes.
struct Bottom {
    blas: wgpu::Blas,
    /// With the first corner of each.
    geometries: Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)>,
}

/// A bottom level structure's geometries: each run (with whether every primitive of it is a candidate,
/// a housing's, which the shader may pass; else those without an alpha test are opaque) with its first
/// corner.
fn geometries(runs: &[(Run, bool)]) -> Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)> {
    let flags = |alpha: bool| if alpha { wgpu::AccelerationStructureGeometryFlags::empty() } else { wgpu::AccelerationStructureGeometryFlags::OPAQUE };
    runs.iter()
        .map(|(r, candidates)| (3 * r.first, wgpu::BlasTriangleGeometrySizeDescriptor { vertex_format: wgpu::VertexFormat::Float32x3, vertex_count: 3 * r.count, index_format: None, index_count: None, flags: flags(r.alpha || *candidates) }))
        .collect()
}

impl Bottom {
    /// Not built yet; its geometries ([`geometries`]).
    fn new(device: &wgpu::Device, label: &str, geometries: Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)>) -> Bottom {
        let blas = device.create_blas(
            &wgpu::CreateBlasDescriptor { label: Some(label), flags: FLAGS, update_mode: wgpu::AccelerationStructureUpdateMode::Build },
            wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: geometries.iter().map(|g| g.1.clone()).collect() },
        );
        Bottom { blas, geometries }
    }

    fn entry<'a>(&'a self, corners: &'a wgpu::Buffer) -> wgpu::BlasBuildEntry<'a> {
        let geometries = self.geometries.iter().map(|(first, size)| wgpu::BlasTriangleGeometry {
            size,
            vertex_buffer: corners,
            first_vertex: *first,
            vertex_stride: 12,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        });
        wgpu::BlasBuildEntry { blas: &self.blas, geometry: wgpu::BlasGeometries::TriangleGeometries(geometries.collect()) }
    }
}

/// Runs, none of them all candidates.
fn plain(runs: &[Run]) -> Vec<(Run, bool)> {
    runs.iter().map(|r| (*r, false)).collect()
}

/// Why a device cannot hold the effects' structure of a room.
pub(crate) fn fits(limits: &wgpu::Limits, parts: &RoomParts, c: &Classes, instances: usize) -> Result<(), String> {
    let statics = static_geometries(parts, c);
    let static_corners: u32 = statics.iter().map(|(r, _)| r.count).sum();
    let own = c.movables.iter().map(|i| &parts.shapes[*i].runs);
    let most_runs = own.clone().map(Vec::len).chain([statics.len(), c.fixtures.len()]).max().unwrap_or(0);
    let most_corners = own.map(|r| RoomParts::count(r)).chain([static_corners, RoomParts::count(&c.fixtures)]).max().unwrap_or(0);
    let needs = [
        ("geometries in a structure", most_runs as u64, u64::from(limits.max_blas_geometry_count)),
        // wgpu-core holds the corners to the primitives' limit too (accel.rs `fits`).
        ("corners in a structure", 3 * u64::from(most_corners), u64::from(limits.max_blas_primitive_count)),
        ("instances", instances as u64, u64::from(limits.max_tlas_instance_count)),
    ];
    match needs.iter().find(|(_, n, most)| n > most) {
        Some((what, n, most)) => Err(format!("{n} {what}, the device allows {most}")),
        None => Ok(()),
    }
}

/// The times of the top level's builds again over a visit: on the CPU (the instances written and the
/// build recorded), and on the GPU where timestamps were read (diagnostic).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rebuilds {
    pub(crate) count: u32,
    pub(crate) ms: f64,
    pub(crate) most_ms: f64,
    pub(crate) gpu_count: u32,
    pub(crate) gpu_ms: f64,
}

impl Rebuilds {
    pub(crate) fn add(&mut self, ms: f64) {
        self.count += 1;
        self.ms += ms;
        self.most_ms = self.most_ms.max(ms);
    }

    pub(crate) fn mean(&self) -> Option<f64> {
        (self.count > 0).then(|| self.ms / f64::from(self.count))
    }

    pub(crate) fn gpu_mean(&self) -> Option<f64> {
        (self.gpu_count > 0).then(|| self.gpu_ms / f64::from(self.gpu_count))
    }
}

/// GPU timestamps around a build of the top level again (a device with timestamps inside encoders):
/// one build timed at a time, its answer read without waiting.
pub(crate) struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Nanoseconds a tick.
    period: f32,
    copied: bool,
    mapping: Option<Arc<Mutex<Option<bool>>>>,
}

impl GpuTimer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuTimer> {
        let needs = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(needs) {
            return None;
        }
        let buffer = |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: 16, usage, mapped_at_creation: false });
        Some(GpuTimer {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("rt_effects_build_time"), ty: wgpu::QueryType::Timestamp, count: 2 }),
            resolve: buffer("rt_effects_build_time_resolve", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer("rt_effects_build_time_readback", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            period: queue.get_timestamp_period(),
            copied: false,
            mapping: None,
        })
    }

    fn idle(&self) -> bool {
        !self.copied && self.mapping.is_none()
    }

    /// Cleanup: the copied answer mapped; a mapped one read (nanoseconds).
    fn poll(&mut self) -> Option<f64> {
        if self.copied {
            self.copied = false;
            let flag = Arc::new(Mutex::new(None));
            let set = flag.clone();
            self.readback.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
            self.mapping = Some(flag);
            return None;
        }
        let ok = (*self.mapping.as_ref()?.lock().unwrap_or_else(PoisonError::into_inner))?;
        self.mapping = None;
        if !ok {
            return None;
        }
        let ticks = self.readback.get_mapped_range(..).ok().map(|b| {
            let w = b.as_chunks::<8>().0;
            (u64::from_le_bytes(w[0]), u64::from_le_bytes(w[1]))
        });
        self.readback.unmap();
        let (a, b) = ticks?;
        (b >= a).then(|| (b - a) as f64 * f64::from(self.period))
    }
}

/// The effects' charge line, before the reservation (so a refusal has it too): whence the sizes came,
/// the structures' bytes in all and a triangle, the first build's scratch; the shapes placed (the
/// room's capture places each reference's own copy of its mesh: no structure is shared between
/// references of one mesh, so the movables' structures are as many as the shapes placed on their own).
pub(crate) fn bytes_line(parts: &RoomParts, c: &Classes, bottoms: usize, slots: usize, b: &Bytes) -> String {
    let per = |n: u64| n as f64 / f64::from(parts.primitives.max(1));
    format!(
        "rt shadows: the effects' structure charged by {}: {} bytes kept with its tables ({:.1} a triangle), {} of first build scratch ({:.1} a triangle), {} kept for builds again, for {} primitives in {bottoms} bottom level structures ({} shapes placed on their own of {} shapes) and {slots} slots; of the bytes kept {} the slack of {DRIVER_SLACK_BYTES} a structure the driver sized",
        b.measure.word(),
        b.structures,
        per(b.structures),
        b.bottom_scratch,
        per(b.bottom_scratch),
        b.top_scratch,
        parts.primitives,
        c.movables.len(),
        parts.shapes.len(),
        b.slack,
    )
}

/// The effects' structure of a visit on the device.
pub(crate) struct Scene {
    pub(crate) parts: Arc<RoomParts>,
    /// References repositioned since the capture, placed on their own.
    pub(crate) promoted: BTreeSet<u32>,
    pub(crate) classes: Classes,
    layout: Layout,
    tlas: wgpu::Tlas,
    statics: Option<Bottom>,
    fixtures: Option<Bottom>,
    movables: Vec<Bottom>,
    /// The geometry table (binding 9 of the pass) and the housing table (binding 10).
    pub(crate) firsts: wgpu::Buffer,
    pub(crate) housing_table: wgpu::Buffer,
    /// Each movable's transform now (none: taken, hidden or singular), by its place in `classes`.
    pub(crate) now: Vec<Option<[f32; 12]>>,
    /// Each movable's slots it is a housing of now; the slotted lamps they were judged against; they
    /// are to be judged again (a movable moved).
    housed: Vec<u8>,
    housed_lamps: Option<[Option<Vec3>; K]>,
    housed_stale: bool,
    pub(crate) half_contact: bool,
    /// Movables asked of the measuring aid (none: all of them).
    count: Option<usize>,
    /// The instances last written; an instance changed since the last build.
    rows: Vec<Option<Row>>,
    pub(crate) dirty: bool,
    /// Movables' instances changed, summed over the frames.
    pub(crate) changes: u64,
    pub(crate) rebuilds: Rebuilds,
    /// CPU milliseconds of instance writes not yet counted with a build.
    pending_ms: f64,
    timer: Option<GpuTimer>,
    /// The first build's CPU time, and what it reserved.
    pub(crate) built_ms: f64,
    pub(crate) bytes: Bytes,
    /// Frames of the pass since the structure was given (for the visit's line).
    pub(crate) frames: u32,
    pub(crate) said: bool,
    held: Vec<Reservation>,
}

impl Scene {
    /// Instances of the top level structure.
    pub(crate) fn instances(&self) -> usize {
        self.rows.iter().flatten().count()
    }

    /// Slots of the top level structure.
    pub(crate) fn slots(&self) -> usize {
        self.rows.len()
    }

    /// Slots of movables (past the static copy's and the fixtures').
    pub(crate) fn movable_slots(&self) -> usize {
        self.rows.len().saturating_sub(2)
    }

    /// Movables now a housing of a slotted lamp.
    pub(crate) fn housing_movables(&self) -> usize {
        self.housed.iter().filter(|h| **h != 0).count()
    }

    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }

    pub(crate) fn tlas(&self) -> &wgpu::Tlas {
        &self.tlas
    }

    /// Whether GPU timestamps time its builds again.
    pub(crate) fn timed(&self) -> bool {
        self.timer.is_some()
    }

    /// A shape's place among the movables.
    pub(crate) fn slot_of(&self, shape: usize) -> Option<usize> {
        self.classes.movables.iter().position(|i| *i == shape)
    }

    /// Made and built (every bottom level structure and the top level one) in a submit of its own;
    /// refused past the most movables. Its bytes reserved on `budget` under one lock where
    /// [`HEADROOM`] stays free beside them; the bottom level builds' scratch let go once that work is
    /// done. Every movable at its captured place.
    pub(crate) fn build(device: &wgpu::Device, queue: &wgpu::Queue, room: &Room, parts: Arc<RoomParts>, promoted: BTreeSet<u32>, budget: &Budget, count: Option<usize>) -> Result<Scene, String> {
        let start = std::time::Instant::now();
        let classes = parts.classes(&promoted, super::split::MOST_MOVABLES);
        if classes.left > 0 {
            return Err(format!("{} shapes that may move past the {} placed on their own", classes.left, super::split::MOST_MOVABLES));
        }
        let layout = layout(&parts, &classes)?;
        let now: Vec<_> = classes.movables.iter().map(|_| Some(SAME)).collect();
        let housed = vec![0; classes.movables.len()];
        let rows = rows(&parts, &classes, &layout, &now, &housed, count);
        fits(&device.limits(), &parts, &classes, rows.len())?;
        if parts.primitives != room.view().triangles {
            return Err(format!("parts of {} primitives for a room of {}", parts.primitives, room.view().triangles));
        }
        let table: Vec<f32> = classes.housings.iter().flat_map(|i| housing_row(&parts.shapes[*i])).collect();
        // Each structure's geometries, then their sizes (asked of the driver, nothing made yet).
        let statics: Vec<(Run, bool)> = static_geometries(&parts, &classes).into_iter().map(|(r, h)| (r, h.is_some())).collect();
        let statics = (!statics.is_empty()).then(|| geometries(&statics));
        let fixtures = (!classes.fixtures.is_empty()).then(|| geometries(&plain(&classes.fixtures)));
        let movables: Vec<_> = classes.movables.iter().map(|i| geometries(&plain(&parts.shapes[*i].runs))).collect();
        let sized = |g: &[(u32, wgpu::BlasTriangleGeometrySizeDescriptor)]| {
            let d: Vec<_> = g.iter().map(|x| x.1.clone()).collect();
            nvf_rtgi_live::sizes(device, FLAGS, Asked::Bottom(&d))
        };
        let bottoms: Vec<(BuildSizes, Measure)> = statics.iter().chain(&fixtures).chain(&movables).map(|g| sized(g)).collect();
        let top = nvf_rtgi_live::sizes(device, FLAGS, Asked::Top(rows.len().max(1) as u32));
        let bytes = Bytes::of(&bottoms, top, rows.len(), 4 * (layout.firsts.len() + table.len()) as u64);
        bevy::log::info!("{}", bytes_line(&parts, &classes, bottoms.len(), rows.len(), &bytes));
        // The bounce light keeps its room: all three under one lock, refused unless the headroom stays
        // free beside them.
        let mut held = budget
            .reserve_leaving(&[("RT effects structures", bytes.structures), ("RT effects top level scratch", bytes.top_scratch), ("RT effects bottom level scratch", bytes.bottom_scratch)], HEADROOM)
            .map_err(|e| format!("{e} (the bounce light's headroom of {} MiB kept)", HEADROOM >> 20))?;
        let scratch = held.pop().expect("three reservations");
        let corners = room.view().corners;
        let made = scoped(device, "the RT effects' structure", || {
            use wgpu::util::DeviceExt;
            let statics = statics.map(|g| Bottom::new(device, "rt_effects_static", g));
            let fixtures = fixtures.map(|g| Bottom::new(device, "rt_effects_fixtures", g));
            let movables: Vec<Bottom> = movables.into_iter().map(|g| Bottom::new(device, "rt_effects_movable", g)).collect();
            let words = |w: Vec<u8>| if w.is_empty() { vec![0; 16] } else { w };
            let firsts = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_firsts"), contents: &words(layout.firsts.iter().flat_map(|w| w.to_le_bytes()).collect()), usage: wgpu::BufferUsages::STORAGE });
            let housing_table = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_housings"), contents: &words(table.iter().flat_map(|w| w.to_le_bytes()).collect()), usage: wgpu::BufferUsages::STORAGE });
            let tlas = device.create_tlas(&wgpu::CreateTlasDescriptor { label: Some("rt_effects_tlas"), max_instances: rows.len().max(1) as u32, flags: FLAGS, update_mode: wgpu::AccelerationStructureUpdateMode::Build });
            let mut scene = Scene {
                parts: parts.clone(),
                promoted: promoted.clone(),
                classes: classes.clone(),
                layout: layout.clone(),
                tlas,
                statics,
                fixtures,
                movables,
                firsts,
                housing_table,
                now,
                housed,
                housed_lamps: None,
                housed_stale: true,
                half_contact: false,
                count,
                rows: Vec::new(),
                dirty: false,
                changes: 0,
                rebuilds: Rebuilds::default(),
                pending_ms: 0.0,
                timer: GpuTimer::new(device, queue),
                built_ms: 0.0,
                bytes,
                frames: 0,
                said: false,
                held,
            };
            scene.write(rows.clone());
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rt_effects_build") });
            {
                let entries: Vec<wgpu::BlasBuildEntry> = scene.statics.iter().chain(&scene.fixtures).chain(&scene.movables).map(|b| b.entry(corners)).collect();
                encoder.build_acceleration_structures(entries.iter(), [&scene.tlas]);
            }
            encoder.on_submitted_work_done(move || drop(scratch));
            queue.submit([encoder.finish()]);
            scene
        });
        let mut scene = made?;
        scene.built_ms = start.elapsed().as_secs_f64() * 1e3;
        Ok(scene)
    }

    /// The instances written into the top level structure (not built).
    fn write(&mut self, rows: Vec<Option<Row>>) {
        for (i, row) in rows.iter().enumerate() {
            let bottom = |w: Which| match w {
                Which::Static => self.statics.as_ref(),
                Which::Fixtures => self.fixtures.as_ref(),
                Which::Movable(m) => self.movables.get(m),
            };
            self.tlas[i] = row.and_then(|r| Some(wgpu::TlasInstance::new(&bottom(r.which)?.blas, r.transform, r.custom, contact_instance_mask(r.mask, self.half_contact))));
        }
        self.rows = rows;
    }

    /// The instances written again from the movables' places and housings.
    fn rewrite(&mut self) {
        let rows = rows(&self.parts, &self.classes, &self.layout, &self.now, &self.housed, self.count);
        self.write(rows);
        self.dirty = true;
    }

    /// Each movable's place now (`at`: its entity's world transform, none where it is gone or not
    /// shown): an instance that changed is written and the structure marked to be built again; the
    /// writes' time counted with the next build.
    pub(crate) fn follow(&mut self, at: impl Fn(bevy::prelude::Entity) -> Option<Affine3A>) -> usize {
        let start = std::time::Instant::now();
        let mut changed = 0;
        for (m, i) in self.classes.movables.iter().enumerate() {
            let shape = &self.parts.shapes[*i];
            let next = moved_rows(&shape.then, at(shape.entity));
            let differs = match (self.now[m], next) {
                (Some(a), Some(b)) => moved(&b, &a),
                (None, None) => false,
                _ => true,
            };
            if differs {
                self.now[m] = next;
                changed += 1;
            }
        }
        if changed > 0 {
            self.changes += changed as u64;
            self.housed_stale = true;
            self.rewrite();
            self.pending_ms += start.elapsed().as_secs_f64() * 1e3;
        }
        changed
    }

    /// The movables judged again against the slotted lamps where they are now (ALC's housing rule,
    /// [`housed_slots`]) where a movable or a lamp moved since; a movable whose housings changed gets
    /// its mask anew. How many changed.
    pub(crate) fn house(&mut self, lamps: &[Option<Vec3>; K]) -> usize {
        let same_lamps = self.housed_lamps.is_some_and(|was| was.iter().zip(lamps).all(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => a.distance(*b) < 1e-3,
            (None, None) => true,
            _ => false,
        }));
        if same_lamps && !self.housed_stale {
            return 0;
        }
        let start = std::time::Instant::now();
        self.housed_lamps = Some(*lamps);
        self.housed_stale = false;
        let mut changed = 0;
        for (m, i) in self.classes.movables.iter().enumerate() {
            let h = housed_slots(&self.parts.shapes[*i], self.now[m], lamps);
            if h != self.housed[m] {
                self.housed[m] = h;
                changed += 1;
            }
        }
        if changed > 0 {
            self.rewrite();
            self.pending_ms += start.elapsed().as_secs_f64() * 1e3;
        }
        changed
    }

    /// Let go: its driver objects now (wgpu keeps them while submitted work uses them), its
    /// reservations once the work submitted so far is done.
    ///
    /// The flag returned is set once the queue is past the structure's work and its bytes have left
    /// the budget: a structure made again in their place waits for it (#8341).
    pub(crate) fn retire(mut self, queue: &wgpu::Queue) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        let held = std::mem::take(&mut self.held);
        let drained = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let set = drained.clone();
        queue.on_submitted_work_done(move || {
            drop(held);
            set.store(true, std::sync::atomic::Ordering::Release);
        });
        drained
    }

    /// The top level structure built again into `encoder` where an instance changed (or always, the
    /// measuring aid's): its CPU time (with the writes since the last) taken, and its GPU time where
    /// timestamps are free.
    pub(crate) fn rebuild(&mut self, encoder: &mut wgpu::CommandEncoder, always: bool) {
        if !(self.dirty || always) {
            return;
        }
        let start = std::time::Instant::now();
        let timed = self.timer.as_ref().is_some_and(GpuTimer::idle);
        if let (true, Some(t)) = (timed, self.timer.as_ref()) {
            encoder.write_timestamp(&t.set, 0);
        }
        encoder.build_acceleration_structures(std::iter::empty::<&wgpu::BlasBuildEntry>(), [&self.tlas]);
        if let (true, Some(t)) = (timed, self.timer.as_mut()) {
            encoder.write_timestamp(&t.set, 1);
            encoder.resolve_query_set(&t.set, 0..2, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.readback, 0, 16);
            t.copied = true;
        }
        self.rebuilds.add(start.elapsed().as_secs_f64() * 1e3 + self.pending_ms);
        self.pending_ms = 0.0;
        self.dirty = false;
    }

    /// Cleanup: the GPU timer's answer, where one came.
    pub(crate) fn heard(&mut self) {
        if let Some(ns) = self.timer.as_mut().and_then(GpuTimer::poll) {
            self.rebuilds.gpu_count += 1;
            self.rebuilds.gpu_ms += ns / 1e6;
        }
    }
}

/// The door check (a test aid's, `NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS`): rays through DOOR leaves
/// against the effects' structure under everything a shadow ray meets ([`CHECK_MASK`]): before, each
/// through its leaf as captured meets that leaf; once the doors opened by the aid came to rest, the
/// ray through the old opening meets nothing (no closed door left in the structure, in the static copy
/// or elsewhere) and the ray through the leaf where it is now meets the leaf.
pub(crate) const CHECK: &str = include_str!("check.wgsl");
/// Rays of one check at most, and doors probed (two rays each after).
pub(crate) const CHECK_RAYS: usize = 16;
pub(crate) const CHECK_DOORS: usize = CHECK_RAYS / 2;
/// Frames a moved door holds still before the check after; frames after the opening the check waits
/// at the most (then it fails: no PASS without rest) [design].
pub(crate) const REST_FRAMES: u32 = 60;
pub(crate) const OPEN_FRAMES: u32 = 1200;
const CHECK_BYTES: u64 = 16 * CHECK_RAYS as u64;

/// The probes of a room's DOOR leaves among its movables: of each shape of a DOOR record placed on its
/// own (moved as a door, no fixture) that is a plate, its shape and ray, at most [`CHECK_DOORS`]: one
/// leaf of each door first, so that as many doors as can be are covered, then more leaves of them.
pub(crate) fn door_probes(parts: &RoomParts, c: &Classes) -> Vec<(usize, Probe)> {
    let all: Vec<(usize, Probe)> = c
        .movables
        .iter()
        .map(|i| (*i, &parts.shapes[*i]))
        .filter(|(_, s)| s.door && s.moves == Moves::Door && !s.fixture)
        .filter_map(|(i, s)| Some((i, door_probe(&s.then, s.local_box)?)))
        .collect();
    let mut seen = BTreeSet::new();
    let (first, more): (Vec<_>, Vec<_>) = all.into_iter().partition(|(i, _)| seen.insert(parts.shapes[*i].reference));
    first.into_iter().chain(more).take(CHECK_DOORS).collect()
}

/// Of the doors the aid opened (`opened`), how many have a probed leaf (`probe_refs`: each probe's
/// door) whose every ray held (`held`: it left its opening, met its leaf before, its old opening clear
/// after and the leaf met where it is now): every opened door must be covered.
pub(crate) fn doors_covered(opened: &[u32], probe_refs: &[u32], held: &[bool]) -> usize {
    opened.iter().filter(|r| probe_refs.iter().zip(held).any(|(p, h)| p == *r && *h)).count()
}

/// The words of a check's uniform: the rays and the mask; per ray (origin, far), (direction, the
/// custom data of the instance it is to meet, as bits).
pub(crate) fn check_words(rays: &[(Probe, u32)], mask: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity(8 * CHECK_RAYS + 4);
    out.extend([rays.len().min(CHECK_RAYS) as u32, mask, 0, 0]);
    for k in 0..CHECK_RAYS {
        let (o, d, far, custom) = match rays.get(k) {
            Some((p, custom)) => (p.origin, p.dir, p.far, *custom),
            None => (Vec3::ZERO, Vec3::Z, 0.0, u32::MAX),
        };
        out.extend([o.x, o.y, o.z, far, d.x, d.y, d.z].map(f32::to_bits));
        out.push(custom);
    }
    out
}

/// A door check's verdict: the probed leaves of the doors the aid opened, those that left their
/// opening, met before, whose old opening is clear after and that are met where they are now, and
/// whether they came to rest: every opened leaf must have left, all the rest hold, and rest came.
pub(crate) fn check_verdict(opened: usize, left: usize, before: usize, clear: usize, met: usize, rested: bool) -> bool {
    opened > 0 && left == opened && before == opened && clear == opened && met == opened && rested
}

/// The check's pipeline (check.wgsl) and its group's layout.
pub(crate) struct CheckPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl CheckPipeline {
    pub(crate) fn new(device: &wgpu::Device) -> Result<CheckPipeline, String> {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let entries = [
            entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }),
            entry(1, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(16 + 32 * CHECK_RAYS as u64) }),
            entry(2, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(CHECK_BYTES) }),
        ];
        scoped(device, "the RT effects' door check", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("rt_effects_check"), source: wgpu::ShaderSource::Wgsl(CHECK.into()) });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("rt_effects_check"), entries: &entries });
            let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("rt_effects_check"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("rt_effects_check"), layout: Some(&whole), module: &module, entry_point: Some("check"), compilation_options: Default::default(), cache: None });
            CheckPipeline { layout, pipeline }
        })
    }

    /// The check dispatched into `encoder` against `tlas` and copied to `readback` (mapped later).
    pub(crate) fn record(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, tlas: &wgpu::Tlas, words: &[u32], readback: &wgpu::Buffer) {
        use wgpu::util::DeviceExt;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("rt_effects_check_rays"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM });
        let out = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rt_effects_check_out"), size: CHECK_BYTES, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: tlas.as_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: out.as_entire_binding() },
        ];
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("rt_effects_check"), layout: &self.layout, entries: &entries });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rt_effects_check"), timestamp_writes: None });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, readback, 0, CHECK_BYTES);
    }

    pub(crate) fn readback(device: &wgpu::Device) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("rt_effects_check_readback"), size: CHECK_BYTES, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }
}

/// Of a check's answer (per ray: met the instance it is to meet, met another, the distance, 0), of each
/// ray whether it met anything and whether it met its own.
pub(crate) fn met(bytes: &[u8], rays: usize) -> Vec<(bool, bool)> {
    let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
    (0..rays.min(CHECK_RAYS)).map(|k| (words.get(4 * k) == Some(&1) || words.get(4 * k + 1) == Some(&1), words.get(4 * k) == Some(&1))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light_shadows::{fixture_gap, FIXTURE_MARGIN};
    use bevy::math::Quat;
    use bevy::prelude::Entity;

    fn run(first: u32, count: u32, alpha: bool) -> Run {
        Run { first, count, alpha }
    }

    fn shape(n: u32, moves: Moves, fixture: bool, housing: bool, runs: Vec<Run>) -> Shape {
        let then = [[1.0, 0.0, 0.0, 10.0 * n as f32], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        Shape { entity: Entity::from_raw_u32(n + 1).unwrap(), reference: 0x100 + n, moves, fixture, door: moves == Moves::Door, housing, runs, then, local_box: Some(([0.0, 0.0, 0.0], [40.0, 2.0, 80.0])) }
    }

    /// Static shapes of two runs, a fixture, a housing, a door of two runs, clutter and a movable
    /// fixture.
    fn parts() -> RoomParts {
        RoomParts {
            shapes: vec![
                shape(0, Moves::No, false, false, vec![run(0, 10, false), run(30, 5, true)]),
                shape(1, Moves::No, true, false, vec![run(12, 3, false)]),
                shape(2, Moves::No, false, true, vec![run(40, 2, false)]),
                shape(3, Moves::Door, false, false, vec![run(10, 2, false), run(35, 1, true)]),
                shape(4, Moves::Physics, false, false, vec![run(15, 15, false)]),
                shape(5, Moves::Rig, true, false, vec![run(36, 4, true)]),
            ],
            primitives: 42,
            by_reference: (0..6).map(|n| (0x100 + n, vec![n as usize])).collect(),
        }
    }

    fn classes(p: &RoomParts) -> Classes {
        p.classes(&BTreeSet::new(), super::super::split::MOST_MOVABLES)
    }

    /// The geometry table: the static copy's segment with its housings (the count, the firsts, each
    /// geometry's housing), then each structure's firsts; a candidate's primitive is its geometry's
    /// first plus its number, and a housing geometry names its housing, as the pass reads them.
    #[test]
    fn the_geometry_table_finds_each_candidates_primitive_and_housing() {
        let p = parts();
        let c = classes(&p);
        let l = layout(&p, &c).unwrap();
        assert_eq!(l.firsts, vec![3, 0, 30, 40, u32::MAX, u32::MAX, 0, 12, 10, 35, 15, 36]);
        assert_eq!((l.statics, l.fixtures, l.movables.clone()), (HOUSING_BIT, 7, vec![8, 10, 11]));
        // The shader's reading: with the bit, the count first, the firsts, then the housings.
        let read = |custom: u32, geometry: u32, n: u32| -> (u32, Option<u32>) {
            let seg = custom & (HOUSING_BIT - 1);
            if custom & HOUSING_BIT != 0 {
                let count = l.firsts[seg as usize];
                let h = l.firsts[(seg + 1 + count + geometry) as usize];
                (l.firsts[(seg + 1 + geometry) as usize] + n, (h != u32::MAX).then_some(h))
            } else {
                (l.firsts[(seg + geometry) as usize] + n, None)
            }
        };
        assert_eq!(read(l.statics, 1, 4), (34, None));
        assert_eq!(read(l.statics, 2, 1), (41, Some(0)), "the housing's geometry and number");
        assert_eq!(read(l.movables[0], 1, 0), (35, None));
        assert_eq!(read(l.movables[2], 0, 3), (39, None));
        // Without housings the static copy's segment is its firsts alone.
        let mut bare = parts();
        bare.shapes[2].housing = false;
        let cb = classes(&bare);
        let lb = layout(&bare, &cb).unwrap();
        assert_eq!((lb.statics, &lb.firsts[..3]), (0, &[0, 30, 40][..]));
        assert_eq!(room_firsts(7, 10), vec![0, 7]);
        assert_eq!(room_firsts(10, 10), vec![0]);
        assert_eq!(room_firsts(0, 10), vec![0]);
    }

    /// The masks: one bit each; a shadow ray meets the static copy and the movables, never a fixture;
    /// a movable that is a housing of slot k's lamp carries the other slots' bits alone, so slot k's
    /// rays pass it and the other slots' rays meet it.
    #[test]
    fn shadow_rays_skip_fixtures_and_a_movable_housing_of_their_own_lamp() {
        let p = parts();
        let c = classes(&p);
        assert_eq!(c.movables.iter().map(|i| mask_of(&p.shapes[*i], 0)).collect::<Vec<_>>(), vec![MASK_MOVABLE, MASK_MOVABLE, MASK_FIXTURE]);
        let ray = |k: u32| SHADOW_MASK | (u32::from(MASK_SLOT) << k);
        for k in 0..4 {
            assert_ne!(ray(k) & u32::from(MASK_STATIC), 0);
            assert_ne!(ray(k) & u32::from(MASK_MOVABLE), 0);
            assert_eq!(ray(k) & u32::from(MASK_FIXTURE), 0);
        }
        let housing_of_1 = mask_of(&p.shapes[4], 0b0010);
        assert_eq!(ray(1) & u32::from(housing_of_1), 0, "slot 1's lamp passes its housing");
        assert!([0, 2, 3].iter().all(|k| ray(*k) & u32::from(housing_of_1) != 0), "the other slots' lamps meet it");
        assert_eq!(mask_of(&p.shapes[5], 0b0010), MASK_FIXTURE, "a fixture stays a fixture");
        assert_ne!(CHECK_MASK & u32::from(housing_of_1), 0, "the door check meets every non-fixture");
        assert_eq!(CHECK_MASK & u32::from(MASK_FIXTURE), 0);
        // Test every housing combination against all original ray masks.
        for housed in 0..16 {
            let old = mask_of(&p.shapes[4], housed);
            let with_contact = contact_instance_mask(old, true);
            assert_eq!(contact_instance_mask(old, false), old);
            assert_ne!(with_contact, 0, "the contact ray's 0xff mask meets every housing");
            for k in 0..4 {
                assert_eq!(ray(k) & u32::from(with_contact), ray(k) & u32::from(old));
            }
            assert_eq!(CHECK_MASK & u32::from(with_contact), CHECK_MASK & u32::from(old));
        }
        let masks = [MASK_STATIC, MASK_FIXTURE, MASK_MOVABLE, MASK_CONTACT_ONLY, MASK_SLOTS];
        assert!(masks.iter().enumerate().all(|(i, a)| masks[i + 1..].iter().all(|b| a & b == 0)), "one bit each");
    }

    /// ALC's per-lamp rule in the shader's arithmetic: the housing table's gap is ALC's box gap; a ray
    /// toward the lamp it sits at passes it, a ray toward another lamp meets it.
    #[test]
    fn a_housing_is_passed_by_its_own_lamp_alone() {
        let mut s = shape(0, Moves::No, false, true, vec![run(0, 1, false)]);
        s.then = [[0.0, -2.0, 0.0, 100.0], [2.0, 0.0, 0.0, 50.0], [0.0, 0.0, 2.0, 10.0]];
        s.local_box = Some(([-4.0, -4.0, 0.0], [4.0, 4.0, 3.0]));
        let row = housing_row(&s);
        let to_world = affine(&s.then);
        let aabb = Aabb::from_min_max(Vec3::new(-4.0, -4.0, 0.0), Vec3::new(4.0, 4.0, 3.0));
        let own = Vec3::new(100.0, 50.0, 10.0 + 6.0 + 10.0);
        let other = Vec3::new(100.0, 50.0, 10.0 + 6.0 + 40.0);
        for lamp in [own, other, Vec3::new(130.0, 20.0, 0.0)] {
            let alc = fixture_gap(lamp, &to_world, &aabb).unwrap();
            if alc <= FIXTURE_MARGIN {
                assert!((housing_gap(&row, lamp) - alc).abs() < 1e-3, "{lamp:?}");
            } else {
                assert!(housing_gap(&row, lamp) > FIXTURE_MARGIN, "{lamp:?}");
            }
        }
        assert!(housing_skips(&row, own), "10 units over its box: its lamp passes it");
        assert!(!housing_skips(&row, other), "40 units over: another lamp's ray meets it");
        let pass = include_str!("pass.wgsl");
        assert!(pass.contains(&format!("const HOUSING_MARGIN: f32 = {FIXTURE_MARGIN:.1};")), "the shader's margin is ALC's");
        assert!(pass.contains(&format!("const HOUSING_BIT: u32 = {HOUSING_BIT}u;")));
        assert!(pass.contains(&format!("const MASK_SLOT: u32 = {MASK_SLOT}u;")));
    }

    /// The housing rule at current poses: a small movable carried next to a slotted lamp is its
    /// housing (that slot alone), moved away it is none; a lamp moved next to it makes it one; a
    /// fixture, a gone movable or a large one never is.
    #[test]
    fn a_movable_is_a_housing_of_the_lamps_beside_it_now() {
        let mut s = shape(9, Moves::Physics, false, false, vec![run(0, 1, false)]);
        s.then = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        s.local_box = Some(([0.0; 3], [4.0; 3]));
        let lamps = [None, Some(Vec3::new(500.0, 2.0, 2.0)), Some(Vec3::new(2.0, 2.0, 900.0)), None];
        assert_eq!(housed_slots(&s, Some(SAME), &lamps), 0, "captured far from every lamp");
        let mut carried = SAME;
        carried[3] = 490.0;
        assert_eq!(housed_slots(&s, Some(carried), &lamps), 0b0010, "carried 6 units from slot 1's lamp");
        let moved_lamps = [None, Some(Vec3::new(500.0, 2.0, 2.0)), Some(Vec3::new(2.0, 2.0, 10.0)), None];
        assert_eq!(housed_slots(&s, Some(SAME), &moved_lamps), 0b0100, "slot 2's lamp moved beside it");
        assert_eq!(housed_slots(&s, None, &lamps), 0, "gone");
        s.fixture = true;
        assert_eq!(housed_slots(&s, Some(carried), &lamps), 0);
        s.fixture = false;
        s.local_box = Some(([0.0; 3], [400.0; 3]));
        assert_eq!(housed_slots(&s, Some(carried), &lamps), 0, "larger than ALC's radius");
    }

    /// The instances: the static copy (its housings in it), the fixtures, then each movable at its
    /// transform now (none: taken, hidden, singular) under its mask; the measuring aid's count takes
    /// the first N or copies; no housing takes a slot.
    #[test]
    fn the_instance_list_follows_the_movables() {
        let p = parts();
        let c = classes(&p);
        let l = layout(&p, &c).unwrap();
        let turned = [0.0, -1.0, 0.0, 5.0, 1.0, 0.0, 0.0, 6.0, 0.0, 0.0, 1.0, 0.0];
        let now = vec![Some(turned), None, Some(SAME)];
        let r = rows(&p, &c, &l, &now, &[0, 0, 0], None);
        assert_eq!(r.len(), 5, "two and the three movables: the housing is in the static copy's");
        assert_eq!(r[0], Some(Row { which: Which::Static, transform: SAME, custom: HOUSING_BIT, mask: MASK_STATIC }));
        assert_eq!(r[1], Some(Row { which: Which::Fixtures, transform: SAME, custom: 7, mask: MASK_FIXTURE }));
        assert_eq!(r[2], Some(Row { which: Which::Movable(0), transform: turned, custom: 8, mask: MASK_MOVABLE }));
        assert_eq!(r[3], None, "taken: no instance");
        assert_eq!(r[4].map(|x| (x.which, x.mask)), Some((Which::Movable(2), MASK_FIXTURE)));
        assert_eq!(rows(&p, &c, &l, &now, &[0b0001, 0, 0], None)[2].map(|x| x.mask), Some(MASK_SLOTS & !MASK_SLOT));
        assert_eq!(rows(&p, &c, &l, &now, &[0; 3], Some(0)).len(), 2);
        let seven = rows(&p, &c, &l, &now, &[0; 3], Some(7));
        assert_eq!(seven.len(), 9, "two and exactly the seven movables' slots");
        assert_eq!(seven[2 + 3].map(|x| x.which), Some(Which::Movable(0)), "copies in turn past their number");
    }

    fn rows_of(a: Affine3A) -> [[f32; 4]; 3] {
        let m = a.matrix3;
        let t = a.translation;
        [[m.x_axis.x, m.y_axis.x, m.z_axis.x, t.x], [m.x_axis.y, m.y_axis.y, m.z_axis.y, t.y], [m.x_axis.z, m.y_axis.z, m.z_axis.z, t.z]]
    }

    /// A movable's transform is where it is now relative to where it was captured: its captured
    /// corners land where its mesh is now; unmoved it is the identity; gone, none.
    #[test]
    fn a_movables_transform_takes_its_captured_corners_where_it_is_now() {
        let then = Affine3A::from_scale_rotation_translation(Vec3::splat(1.5), Quat::from_rotation_y(0.3), Vec3::new(100.0, 20.0, -40.0));
        let now = Affine3A::from_scale_rotation_translation(Vec3::splat(1.5), Quat::from_rotation_y(1.9), Vec3::new(110.0, 20.0, -30.0));
        let rows = moved_rows(&rows_of(then), Some(now)).unwrap();
        let d = rows_affine(&rows);
        for local in [Vec3::ZERO, Vec3::new(40.0, 2.0, 80.0), Vec3::new(-3.0, 7.0, 1.0)] {
            assert!((d.transform_point3(then.transform_point3(local)) - now.transform_point3(local)).length() < 1e-3);
        }
        assert!(!moved(&moved_rows(&rows_of(then), Some(then)).unwrap(), &SAME), "unmoved: the identity");
        assert!(moved(&rows, &SAME));
        assert_eq!(moved_rows(&rows_of(then), None), None);
        assert_eq!(moved_rows(&rows_of(Affine3A::from_scale(Vec3::ZERO)), Some(now)), None, "captured singular");
        let mut nudged = SAME;
        nudged[3] += 1e-5;
        assert!(!moved(&nudged, &SAME));
        nudged[3] += 0.1;
        assert!(moved(&nudged, &SAME));
    }

    /// A transform animated to zero scale has no instance (no singular instance in the structure); it
    /// comes back with its scale.
    #[test]
    fn a_singular_transform_now_leaves_out_its_instance_until_it_recovers() {
        let then = Affine3A::from_translation(Vec3::new(5.0, 0.0, 0.0));
        let flat = Affine3A::from_scale_rotation_translation(Vec3::new(1.0, 0.0, 1.0), Quat::IDENTITY, Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(moved_rows(&rows_of(then), Some(flat)), None);
        assert_eq!(moved_rows(&rows_of(then), Some(Affine3A::from_scale(Vec3::ZERO))), None);
        let back = moved_rows(&rows_of(then), Some(then)).unwrap();
        assert!(!moved(&back, &SAME));
        let p = parts();
        let c = classes(&p);
        let l = layout(&p, &c).unwrap();
        let gone = rows(&p, &c, &l, &[moved_rows(&rows_of(then), Some(flat)), Some(SAME), Some(SAME)], &[0; 3], None);
        assert_eq!(gone[2], None);
        let again = rows(&p, &c, &l, &[Some(back), Some(SAME), Some(SAME)], &[0; 3], None);
        assert_eq!(again[2].map(|r| r.which), Some(Which::Movable(0)));
    }

    /// A door's probe crosses its plate at its centre along its thinnest side; placed by its instance
    /// it crosses the leaf where it is now; a leaf turned about its hinge leaves its opening, one moved
    /// a little does not.
    #[test]
    fn a_doors_probe_crosses_its_plate_and_follows_it() {
        let then = Affine3A::from_rotation_translation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::new(10.0, 0.0, 0.0));
        let p = door_probe(&rows_of(then), Some(([0.0, 0.0, 0.0], [40.0, 2.0, 80.0]))).unwrap();
        assert!((p.dir - Vec3::NEG_X).length() < 1e-5, "{:?}", p.dir);
        assert!((p.centre() - Vec3::new(9.0, 20.0, 40.0)).length() < 1e-4);
        assert!((p.far - (2.0 + 2.0 * PROBE_MARGIN)).abs() < 1e-5);
        assert_eq!(door_probe(&rows_of(then), Some(([0.0; 3], [40.0, 30.0, 80.0]))), None, "no plate");
        let hinge = Vec3::new(10.0, 0.0, 0.0);
        let open = Affine3A::from_translation(hinge) * Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_2) * Affine3A::from_translation(-hinge);
        let t = moved_rows(&rows_of(then), Some(open * then)).unwrap();
        let q = moved_probe(&p, &t);
        assert!((q.centre() - open.transform_point3(p.centre())).length() < 1e-3);
        assert!((q.dir - open.transform_vector3(p.dir)).length() < 1e-4);
        assert!((q.far - p.far).abs() < 1e-4);
        assert!(left_opening(&p, Some(SAME), Some(t)));
        let mut nudge = SAME;
        nudge[3] = 1.0;
        assert!(!left_opening(&p, Some(SAME), Some(nudge)), "a unit's nudge stays in the slab");
        assert!(left_opening(&p, Some(SAME), None), "gone");
        assert!(!left_opening(&p, None, Some(t)), "not opened yet");
    }

    /// The probes: DOOR leaves among the movables alone (a container's or terminal's door rig, clutter
    /// and a moving fixture are none), at most four; the verdict wants every opened leaf moved, rest,
    /// and each ray's answer.
    #[test]
    fn the_door_check_probes_door_leaves_alone() {
        let mut p = parts();
        let c = classes(&p);
        assert_eq!(door_probes(&p, &c).iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![3]);
        p.shapes[3].door = false;
        assert!(door_probes(&p, &c).is_empty(), "a container's or terminal's rig is not probed");
        let w = check_words(&[(door_probe(&p.shapes[3].then, p.shapes[3].local_box).unwrap(), 5)], CHECK_MASK);
        assert_eq!(w.len(), 4 + 8 * CHECK_RAYS);
        // Every opened door covered by a probe that held; one opened door without one fails.
        assert_eq!(doors_covered(&[7, 9], &[7, 9, 7], &[true, true, false]), 2);
        assert_eq!(doors_covered(&[7, 9], &[7, 7], &[true, true]), 1, "door 9 opened, none of its leaves probed");
        assert_eq!(doors_covered(&[7], &[7], &[false]), 0);
        assert_eq!(w[..2], [1, CHECK_MASK]);
        assert_eq!(w[4 + 7], 5);
        assert_eq!(w[4 + 8 + 7], u32::MAX);
        let answer: Vec<u8> = [1u32, 0, 7, 0, 0, 1, 9, 0, 0, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(met(&answer, 3), vec![(true, true), (true, false), (false, false)]);
        assert!(check_verdict(2, 2, 2, 2, 2, true));
        assert!(!check_verdict(2, 2, 2, 2, 2, false), "no PASS without rest (the wait ran out)");
        assert!(!check_verdict(2, 1, 2, 2, 2, true), "an opened leaf that did not move");
        assert!(!check_verdict(0, 0, 0, 0, 0, true), "nothing opened");
        assert!(!check_verdict(2, 2, 1, 2, 2, true), "a probe that did not see its leaf before proves nothing");
        assert!(!check_verdict(2, 2, 2, 1, 2, true), "something still in the old opening (a closed copy)");
        assert!(!check_verdict(2, 2, 2, 2, 1, true), "the leaf not met where it is now");
    }

    /// The device's limits: the most geometries of one structure (the static copy with its housings),
    /// its corners, the instances.
    #[test]
    fn the_device_must_hold_the_structures() {
        let p = parts();
        let c = classes(&p);
        let wide = wgpu::Limits { max_blas_geometry_count: 1 << 20, max_blas_primitive_count: 1 << 28, max_tlas_instance_count: 1 << 20, ..wgpu::Limits::default() };
        assert_eq!(fits(&wide, &p, &c, 5), Ok(()));
        assert!(fits(&wgpu::Limits { max_blas_geometry_count: 2, ..wide.clone() }, &p, &c, 5).is_err(), "the static copy's 3 geometries");
        assert!(fits(&wgpu::Limits { max_tlas_instance_count: 4, ..wide.clone() }, &p, &c, 5).is_err());
        assert!(fits(&wgpu::Limits { max_blas_primitive_count: 50, ..wide }, &p, &c, 5).is_err(), "the static copy's 17 primitives are 51 corners");
    }

    /// The bytes without the driver (nvf-rtgi-live's allowance): each structure's 256 bytes a triangle
    /// and its allowance, the top level's 64 KiB and its instances, the tables, kept; the first build's
    /// scratch the bottom levels' (larger than the top's); the top level's scratch and its instances'
    /// staging kept for its builds again. Was `Bytes::of(40, 5, 6, 100)`: the same structures, tables
    /// and top scratch; the first build's scratch was 40 x 256 beside the top's, now the larger of the
    /// two (one scratch buffer for the call, S6).
    #[test]
    fn the_bytes_take_every_structure_and_table() {
        let bottom = |triangles: u32| {
            let g = geometries(&[(run(0, triangles, false), false)]);
            nvf_rtgi_live::sized(None, Asked::Bottom(&g.into_iter().map(|x| x.1).collect::<Vec<_>>()))
        };
        let bottoms = [bottom(10), bottom(10), bottom(10), bottom(5), bottom(5)];
        let b = Bytes::of(&bottoms, nvf_rtgi_live::sized(None, Asked::Top(6)), 6, 100);
        assert_eq!(b.structures, 40 * 256 + 5 * (64 << 10) + 6 * 64 + (64 << 10) + 100);
        assert_eq!(b.bottom_scratch, 64 << 10, "the first build call's one scratch: the top's 64 KiB, larger than the bottoms' 40 x 256");
        assert_eq!(b.top_scratch, 6 * 64 + (64 << 10));
        assert_eq!(b.measure, Measure::Allowance);
        assert_eq!(b.kept(), b.structures + b.top_scratch);
        assert_eq!(b.all(), b.kept() + b.bottom_scratch);
    }

    /// With the driver's sizes the slack is added a structure, not the allowance: 577 movables of a
    /// few KiB each are charged what the driver says and 16 KiB, not 64 KiB each, and the top level
    /// structure its 16 KiB too; the scratch takes none (one buffer a build call); the first build's
    /// scratch is the larger of the bottoms' sum and the top's. The large cave's figures as logged
    /// (2026-11-28, 578 bottom level structures and the top level one) with the slack.
    #[test]
    fn the_drivers_sizes_add_a_slack_a_structure() {
        let d = |structure, scratch| (BuildSizes { structure, scratch }, Measure::Driver);
        let bottoms: Vec<_> = std::iter::once(d(40 << 20, 20 << 20)).chain((0..577).map(|_| d(4 << 10, 4 << 10))).collect();
        let b = Bytes::of(&bottoms, d(64 << 10, 8 << 20), 579, 12_256);
        assert_eq!(b.slack, 579 * DRIVER_SLACK_BYTES);
        assert_eq!(b.structures, (40 << 20) + 577 * (4 << 10) + (64 << 10) + 579 * 64 + 12_256 + 579 * (16 << 10));
        assert_eq!(b.bottom_scratch, (20 << 20) + 577 * (4 << 10));
        assert_eq!(b.top_scratch, (8 << 20) + 579 * 64);
        assert_eq!(b.measure, Measure::Driver);
        let mixed = Bytes::of(&[d(10, 10), (BuildSizes { structure: 10, scratch: 10 }, Measure::Allowance)], d(1, 1 << 20), 0, 0);
        assert_eq!((mixed.structures, mixed.bottom_scratch, mixed.measure), (10 + (16 << 10) + 10 + (64 << 10) + 1 + (16 << 10) + 64, 1 << 20, Measure::Allowance), "the top's larger scratch; one empty slot's instance");
        assert_eq!(mixed.slack, 2 * (16 << 10), "the driver's bottom level structure and the top level one");
        // The cave's logged charge, the slack on its 579 structures: 9,486,336 more, 57,680,224 in all.
        let (kept, scratch, again) = (32_399_520u64, 15_691_776u64, 102_592u64);
        let with = kept + 579 * DRIVER_SLACK_BYTES + again + scratch;
        assert_eq!((579 * DRIVER_SLACK_BYTES, with), (9_486_336, 57_680_224));
        assert!((115.7 * f64::from(1 << 20)) as u64 + with + HEADROOM <= nvf_rtgi_live::DEFAULT_CEILING, "admitted beside what the entry held");
    }

    /// The charge line names whence the sizes came and the shapes placed against the structures.
    #[test]
    fn the_charge_line_counts_shapes_and_structures() {
        let p = parts();
        let c = classes(&p);
        let b = Bytes { structures: 4200, bottom_scratch: 840, top_scratch: 64, measure: Measure::Driver, slack: 96 };
        let line = bytes_line(&p, &c, 5, 5, &b);
        assert!(line.contains("charged by the driver's sizes: 4200 bytes kept with its tables (100.0 a triangle), 840 of first build scratch (20.0 a triangle)"), "{line}");
        assert!(line.contains("for 42 primitives in 5 bottom level structures (3 shapes placed on their own of 6 shapes) and 5 slots"), "{line}");
        assert!(line.ends_with("; of the bytes kept 96 the slack of 16384 a structure the driver sized"), "{line}");
    }

    /// The rebuilds' times: their count, mean and most; the GPU's apart.
    #[test]
    fn rebuild_times_add_up() {
        let mut r = Rebuilds::default();
        assert_eq!((r.mean(), r.gpu_mean()), (None, None));
        r.add(0.5);
        r.add(1.5);
        assert_eq!((r.count, r.mean(), r.most_ms), (2, Some(1.0), 1.5));
    }
}
