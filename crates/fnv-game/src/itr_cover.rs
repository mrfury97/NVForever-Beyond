//! Cell-local NAVM lookup for ITR's actor-cover queries.
use fnv_esm::Record;
use fnv_nav::graph::area2;
use fnv_nav::record::{
    read_navm_mapped, tri_flags, NavMeshRecord, NAVM_INITIALLY_DISABLED, RECORD_DELETED,
};
use fnv_sim::FormId;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use crate::game::Game;

/// Lightweight winning NAVM record metadata retained from the load order so
/// `CoverMeshes` can be built lazily on the first `GetActorCoverInfo` call
/// without decompressing any `NAVM` records or walking plugin groups at startup.
#[derive(Default)]
pub struct CoverMeshSource {
    master_maps: Vec<Vec<u8>>,
    raw: Vec<RawCoverMesh>,
}

pub(crate) struct RawCoverMesh {
    form: FormId,
    plugin: u8,
    containing_cell: Option<FormId>,
    record: Record,
}

impl CoverMeshSource {
    pub(crate) fn new(master_maps: Vec<Vec<u8>>, raw: Vec<RawCoverMesh>) -> Self {
        Self { master_maps, raw }
    }

    pub(crate) fn raw_entry(
        form: FormId,
        plugin: usize,
        containing_cell: Option<FormId>,
        record: &Record,
    ) -> Option<RawCoverMesh> {
        if record.header.flags & RECORD_DELETED != 0 {
            return None;
        }
        Some(RawCoverMesh {
            form,
            plugin: u8::try_from(plugin).ok()?,
            containing_cell,
            record: record.clone(),
        })
    }

    fn to_global(&self, plugin: usize, local: u32) -> Option<u32> {
        let masters = self.master_maps.get(plugin)?;
        let idx = (local >> 24) as usize;
        let target = if idx < masters.len() { masters[idx] } else { plugin as u8 };
        Some(((target as u32) << 24) | (local & 0x00FF_FFFF))
    }
}

impl crate::GameData {
    /// Whether the lazy ITR cover navmesh index has been built yet.
    #[doc(hidden)]
    pub fn itr_cover_meshes_initialized(&self) -> bool {
        self.itr_cover_meshes.get().is_some()
    }
}

/// Retain the winning records by cell, decoding the geometry only on its first query.
pub struct CoverMeshes(BTreeMap<FormId, Vec<Mesh>>);

struct Mesh {
    form: FormId,
    record: Record,
    decoded: OnceLock<Option<NavMeshRecord>>,
}

impl CoverMeshes {
    pub fn build(source: &CoverMeshSource, sigs: &HashMap<FormId, [u8; 4]>) -> Self {
        let mut cells: BTreeMap<FormId, Vec<Mesh>> = BTreeMap::new();
        for raw in &source.raw {
            let mut cell = None;
            let read = raw.record.visit_subrecords(|sig, bytes| {
                if sig == b"DATA" {
                    cell = bytes
                        .get(..4)
                        .and_then(|b| b.try_into().ok())
                        .map(u32::from_le_bytes);
                }
            });
            let Some(cell) = read
                .ok()
                .and(cell)
                .filter(|&c| c != 0)
                .and_then(|c| source.to_global(raw.plugin as usize, c))
                .map(FormId)
                .filter(|c| sigs.get(c) == Some(b"CELL"))
                .or(raw.containing_cell)
            else {
                continue;
            };
            cells.entry(cell).or_default().push(Mesh {
                form: raw.form,
                record: raw.record.clone(),
                decoded: OnceLock::new(),
            });
        }
        Self(cells)
    }

    pub fn locate(&self, g: &Game, actor: FormId) -> Option<(FormId, usize)> {
        let cell = g.cell_of(actor)?;
        if !g.loaded_cells.contains(&cell) {
            return None;
        }
        let position = crate::awareness::position(g, actor)?;
        let mut best = None;
        for mesh in self.0.get(&cell)? {
            let enabled = g
                .nav_switches
                .navmeshes
                .get(&mesh.form)
                .copied()
                .unwrap_or(mesh.record.header.flags & NAVM_INITIALLY_DISABLED == 0);
            if !enabled {
                continue;
            }
            // This query uses only local triangle indices and vertices.
            let Some(record) = mesh
                .decoded
                .get_or_init(|| read_navm_mapped(mesh.form.0, 0, &mesh.record, |_| None).ok())
            else {
                continue;
            };
            for (index, triangle) in record.triangles.iter().enumerate() {
                if triangle.flags & tri_flags::DELETED != 0 {
                    continue;
                }
                let [a, b, c] = triangle.v.map(|i| record.vertices.get(usize::from(i)));
                let [Some(&a), Some(&b), Some(&c)] = [a, b, c] else {
                    continue;
                };
                let Some(height) = height_at(position, [a, b, c]) else {
                    continue;
                };
                let dz = (height - position[2]).abs();
                if dz <= 64.0 && best.is_none_or(|(distance, _, _)| dz < distance) {
                    best = Some((dz, mesh.form, index));
                }
            }
        }
        best.map(|(_, mesh, index)| (mesh, index))
    }
}

fn height_at(point: [f32; 3], [a, b, c]: [[f32; 3]; 3]) -> Option<f32> {
    let area = area2(a, b, c);
    if !area.is_finite() || area.abs() < 1e-6 {
        return None;
    }
    let weights = [area2(point, b, c), area2(a, point, c), area2(a, b, point)].map(|w| w / area);
    weights
        .iter()
        .all(|&w| w >= -1e-6)
        .then_some(weights[0] * a[2] + weights[1] * b[2] + weights[2] * c[2])
}
