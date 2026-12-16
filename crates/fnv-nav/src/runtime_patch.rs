//! Runtime dynamic navmesh region baking and patching for Code Mods 0.3 Pillar 2
//! (`world-builder`: `bake-navmesh-region` / `clear-navmesh-region`).
//!
//! Appends validated walkable triangles (explicit quads and/or `.glb` surfaces) as
//! a synthetic [`NavMesh`] in [`NavGraph`], builds shared-edge internal adjacency,
//! optionally stitches seam portals to nearby usable triangles in the same
//! [`Space`], and supports clean O(region) removal that restores vanilla boundary
//! edges without shifting any existing triangle indices.

use crate::graph::{
    bucket, sane_corners, slope_cos, EdgeKind, NavGraph, NavMesh, NavTri, Space, NONE,
};
use std::collections::{HashMap, HashSet};

/// Hard cap on walkable triangles accepted in a single runtime navmesh region.
pub const MAX_RUNTIME_REGION_TRIS: usize = 4096;

/// Minimum upward normal Z component for a triangle to be considered walkable.
pub const MIN_WALKABLE_NORMAL_Z: f32 = 0.65;

/// Minimum squared cross-product magnitude (2× triangle area squared) to reject
/// degenerate/collinear triangles without panicking.
const MIN_CROSS_LEN_SQ: f32 = 1e-4;

/// Horizontal tolerance (game units) when stitching a runtime region's boundary
/// edge to a nearby existing usable triangle in the same space.
const SEAM_LINK_HORIZ: f32 = 24.0;

/// Vertical tolerance (game units) when stitching a runtime region's boundary
/// edge to a nearby existing usable triangle in the same space.
const SEAM_LINK_VERT: f32 = 32.0;

/// Quantization scale for vertex welding within a single runtime navmesh region
/// (0.5 game-unit grid).
const VERTEX_WELD_SCALE: f32 = 2.0;

/// A runtime-baked navmesh region targeting one [`Space`] (an exterior worldspace
/// or a Zero-ESP interior cell).
#[derive(Clone, Debug)]
pub struct RuntimeNavRegion {
    /// Collision-free synthetic NAVM FormID (e.g. `0xFE7F_D000..0xFE7F_E000`).
    pub form_id: u32,
    pub space: Space,
    /// Candidate world-space triangles `[p0, p1, p2]`. Degenerate, non-finite, or
    /// steep (`|normal.z| < 0.65`) triangles are filtered out cleanly.
    pub triangles: Vec<[[f32; 3]; 3]>,
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn quantize_vertex(p: [f32; 3]) -> (i64, i64, i64) {
    (
        (p[0] * VERTEX_WELD_SCALE).round() as i64,
        (p[1] * VERTEX_WELD_SCALE).round() as i64,
        (p[2] * VERTEX_WELD_SCALE).round() as i64,
    )
}

fn edge_midpoint(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, (a[2] + b[2]) * 0.5]
}

fn horiz_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

impl NavGraph {
    /// Insert or replace a runtime navmesh region in this [`NavGraph`].
    ///
    /// Returns the number of walkable triangles accepted (bounded by
    /// [`MAX_RUNTIME_REGION_TRIS`]). Degenerate, non-finite, or non-walkable
    /// (`|normal.z| < 0.65`) triangles are skipped without panicking.
    pub fn upsert_runtime_region(&mut self, region: &RuntimeNavRegion) -> usize {
        // Remove any previous version of this region first so re-baking is idempotent.
        if self.by_form.contains_key(&region.form_id) {
            self.remove_runtime_region(region.form_id);
        }

        // Filter & orient walkable triangles (CCW from above, normal.z >= 0.65).
        let mut accepted: Vec<[[f32; 3]; 3]> = Vec::new();
        for &tri in &region.triangles {
            if accepted.len() >= MAX_RUNTIME_REGION_TRIS {
                break;
            }
            if !sane_corners(tri) {
                continue;
            }
            let u = sub3(tri[1], tri[0]);
            let v = sub3(tri[2], tri[0]);
            let n = cross3(u, v);
            let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
            if !len_sq.is_finite() || len_sq < MIN_CROSS_LEN_SQ {
                continue;
            }
            let nz = n[2] / len_sq.sqrt();
            if nz.abs() < MIN_WALKABLE_NORMAL_Z {
                continue;
            }
            // Enforce counter-clockwise winding when viewed from +Z so funnel portals work.
            let oriented = if nz < 0.0 {
                [tri[0], tri[2], tri[1]]
            } else {
                tri
            };
            accepted.push(oriented);
        }

        if accepted.is_empty() {
            return 0;
        }

        let mesh_index = self.meshes.len() as u32;
        let first_tri = self.tris.len() as u32;
        let first_vertex = self.vertices.len() as u32;

        // Weld shared vertices within this region so shared edges match cleanly.
        let mut weld_map: HashMap<(i64, i64, i64), u32> = HashMap::new();
        let mut tri_verts: Vec<[u32; 3]> = Vec::with_capacity(accepted.len());
        for tri in &accepted {
            let mut vidx = [0u32; 3];
            for (slot, &p) in tri.iter().enumerate() {
                let key = quantize_vertex(p);
                let idx = *weld_map.entry(key).or_insert_with(|| {
                    let id = self.vertices.len() as u32;
                    self.vertices.push(p);
                    self.boundary_vertex.push(false);
                    id
                });
                vidx[slot] = idx;
            }
            // Skip if vertex welding collapsed two corners together.
            if vidx[0] == vidx[1] || vidx[1] == vidx[2] || vidx[2] == vidx[0] {
                continue;
            }
            tri_verts.push(vidx);
        }

        if tri_verts.is_empty() {
            return 0;
        }

        let tri_count = tri_verts.len() as u32;

        // Append NavTri entries with default Boundary edges; we wire adjacency below.
        for &v in &tri_verts {
            let corners = [
                self.vertices[v[0] as usize],
                self.vertices[v[1] as usize],
                self.vertices[v[2] as usize],
            ];
            self.tris.push(NavTri {
                mesh: mesh_index,
                v,
                next: [NONE; 3],
                kind: [EdgeKind::Boundary; 3],
                flags: 0,
                cover: false,
            });
            self.up.push(slope_cos(corners));
            self.area.push(NONE);
            if !self.cut.is_empty() {
                self.cut.push(0);
            }
        }

        // Build shared-edge internal adjacency within the new region.
        let mut edge_owner: HashMap<(u32, u32), (u32, usize)> = HashMap::new();
        for local_i in 0..tri_count {
            let t = first_tri + local_i;
            let v = self.tris[t as usize].v;
            for e in 0..3 {
                let a = v[e];
                let b = v[(e + 1) % 3];
                let undirected = if a < b { (a, b) } else { (b, a) };
                if let Some((other_t, other_e)) = edge_owner.remove(&undirected) {
                    self.tris[t as usize].next[e] = other_t;
                    self.tris[t as usize].kind[e] = EdgeKind::Internal;
                    self.tris[other_t as usize].next[other_e] = t;
                    self.tris[other_t as usize].kind[other_e] = EdgeKind::Internal;
                } else {
                    edge_owner.insert(undirected, (t, e));
                }
            }
        }

        let cell = match region.space {
            Space::Interior(c) => Some(c),
            Space::World(_) => None,
        };
        self.meshes.push(NavMesh {
            form_id: region.form_id,
            cell,
            space: Some(region.space),
            first_tri,
            tri_count,
            first_vertex,
            enabled: true,
            initially_enabled: true,
        });
        self.by_form.insert(region.form_id, mesh_index);

        // Stitch boundary edges of this runtime region to nearby existing usable
        // boundary edges in the same space (e.g. Goodsprings terrain -> custom ramp).
        let mut patched_external: Vec<(u32, usize)> = Vec::new();
        let mut used_external: HashSet<(u32, usize)> = HashSet::new();
        for local_i in 0..tri_count {
            let t = first_tri + local_i;
            for e in 0..3 {
                if self.tris[t as usize].kind[e] != EdgeKind::Boundary {
                    continue;
                }
                let v = self.tris[t as usize].v;
                let mid = edge_midpoint(
                    self.vertices[v[e] as usize],
                    self.vertices[v[(e + 1) % 3] as usize],
                );
                let mut best: Option<(f32, u32, usize)> = None;
                for cand in self.triangles_near(region.space, mid[0], mid[1], SEAM_LINK_HORIZ) {
                    if cand >= first_tri || !self.usable(cand) {
                        continue;
                    }
                    let ctri = self.tris[cand as usize];
                    for ce in 0..3 {
                        if ctri.kind[ce] != EdgeKind::Boundary || used_external.contains(&(cand, ce))
                        {
                            continue;
                        }
                        let cmid = edge_midpoint(
                            self.vertices[ctri.v[ce] as usize],
                            self.vertices[ctri.v[(ce + 1) % 3] as usize],
                        );
                        let dz = (cmid[2] - mid[2]).abs();
                        if dz > SEAM_LINK_VERT {
                            continue;
                        }
                        let h2 = horiz_dist_sq(cmid, mid);
                        if h2 <= SEAM_LINK_HORIZ * SEAM_LINK_HORIZ {
                            let score = h2 + dz * dz * 4.0;
                            if best.is_none_or(|(b, ..)| score < b) {
                                best = Some((score, cand, ce));
                            }
                        }
                    }
                }
                if let Some((_, cand, ce)) = best {
                    self.tris[t as usize].next[e] = cand;
                    self.tris[t as usize].kind[e] = EdgeKind::Portal;
                    self.tris[cand as usize].next[ce] = t;
                    self.tris[cand as usize].kind[ce] = EdgeKind::Portal;
                    patched_external.push((cand, ce));
                    used_external.insert((cand, ce));
                }
            }
        }
        if !patched_external.is_empty() {
            self.runtime_portals
                .insert(region.form_id, patched_external);
        }

        // Mark boundary vertices for the new triangles.
        for local_i in 0..tri_count {
            let t = first_tri + local_i;
            let tri = self.tris[t as usize];
            for e in 0..3 {
                if tri.kind[e] == EdgeKind::Boundary {
                    self.boundary_vertex[tri.v[e] as usize] = true;
                    self.boundary_vertex[tri.v[(e + 1) % 3] as usize] = true;
                }
            }
        }

        // Register triangles in space buckets and `area_triangles`.
        let space_buckets = self.buckets.entry(region.space).or_default();
        let area_list = self.area_triangles.entry(region.space).or_default();
        for local_i in 0..tri_count {
            let t = first_tri + local_i;
            area_list.push(t);
            let v = self.tris[t as usize].v;
            let c = [
                self.vertices[v[0] as usize],
                self.vertices[v[1] as usize],
                self.vertices[v[2] as usize],
            ];
            let min_x = bucket(c[0][0].min(c[1][0]).min(c[2][0]));
            let max_x = bucket(c[0][0].max(c[1][0]).max(c[2][0]));
            let min_y = bucket(c[0][1].min(c[1][1]).min(c[2][1]));
            let max_y = bucket(c[0][1].max(c[1][1]).max(c[2][1]));
            for by in min_y..=max_y {
                for bx in min_x..=max_x {
                    space_buckets.entry((bx, by)).or_default().push(t);
                }
            }
        }

        self.recompute_areas_for_spaces(&[region.space]);
        tri_count as usize
    }

    /// Remove a previously inserted runtime navmesh region by its synthetic FormID.
    ///
    /// Restores any vanilla boundary edges that were stitched to it and removes
    /// all region triangles from spatial buckets and walkable areas without
    /// shifting any existing triangle indices.
    pub fn remove_runtime_region(&mut self, form_id: u32) -> bool {
        let Some(mesh_index) = self.by_form.remove(&form_id) else {
            return false;
        };
        let (space, first_tri, tri_count) = {
            let mesh = &mut self.meshes[mesh_index as usize];
            mesh.enabled = false;
            (mesh.space, mesh.first_tri, mesh.tri_count)
        };
        let end_tri = first_tri + tri_count;

        // Restore any external vanilla triangles that linked into this runtime region.
        if let Some(patched) = self.runtime_portals.remove(&form_id) {
            for (ext_tri, ext_edge) in patched {
                if let Some(tri) = self.tris.get_mut(ext_tri as usize) {
                    if tri.next[ext_edge] >= first_tri && tri.next[ext_edge] < end_tri {
                        tri.next[ext_edge] = NONE;
                        tri.kind[ext_edge] = EdgeKind::Boundary;
                    }
                }
            }
        }

        if let Some(space) = space {
            if let Some(space_buckets) = self.buckets.get_mut(&space) {
                for list in space_buckets.values_mut() {
                    list.retain(|&t| t < first_tri || t >= end_tri);
                }
                space_buckets.retain(|_, list| !list.is_empty());
            }
            if let Some(area_list) = self.area_triangles.get_mut(&space) {
                area_list.retain(|&t| t < first_tri || t >= end_tri);
            }
            for t in first_tri..end_tri {
                if let Some(a) = self.area.get_mut(t as usize) {
                    *a = NONE;
                }
            }
            self.recompute_areas_for_spaces(&[space]);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{PathParams, Place};

    #[test]
    fn runtime_region_floor_and_ramp_find_path_and_clean_revert() {
        let mut graph = NavGraph::default();
        let space = Space::Interior(0xFE7F_B001);

        // Floor quad (z = 0): (0,0)-(200,200) split into 2 triangles
        // Ramp quad sloping up from x=200 (z=0) to x=400 (z=80) (slope ~21.8 deg, nz ~ 0.93 >= 0.65)
        // Plus one vertical wall (nz = 0) and one degenerate triangle (must be skipped cleanly).
        let region = RuntimeNavRegion {
            form_id: 0xFE7F_D001,
            space,
            triangles: vec![
                // Floor tri 1 & 2
                [[0.0, 0.0, 0.0], [200.0, 0.0, 0.0], [200.0, 200.0, 0.0]],
                [[0.0, 0.0, 0.0], [200.0, 200.0, 0.0], [0.0, 200.0, 0.0]],
                // Ramp tri 1 & 2 (connected at x=200, y=0..200)
                [[200.0, 0.0, 0.0], [400.0, 0.0, 80.0], [400.0, 200.0, 80.0]],
                [[200.0, 0.0, 0.0], [400.0, 200.0, 80.0], [200.0, 200.0, 0.0]],
                // Vertical wall (should be rejected: normal.z == 0)
                [[0.0, 0.0, 0.0], [0.0, 200.0, 0.0], [0.0, 200.0, 200.0]],
                // Degenerate zero-area triangle (must not panic)
                [[10.0, 10.0, 0.0], [10.0, 10.0, 0.0], [50.0, 10.0, 0.0]],
                // Non-finite triangle (must not panic)
                [[f32::NAN, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            ],
        };

        let accepted = graph.upsert_runtime_region(&region);
        assert_eq!(accepted, 4, "only the 4 walkable floor+ramp triangles should be accepted");

        let path = graph
            .find_path(
                Place { space, pos: [20.0, 100.0, 0.0] },
                Place { space, pos: [380.0, 100.0, 72.0] },
                &PathParams::default(),
            )
            .expect("find_path should traverse custom floor + ramp");
        let points: Vec<[f32; 3]> = path.legs.into_iter().flat_map(|l| l.points).collect();
        assert!(points.len() >= 2, "expected at least start and end waypoints");
        assert!(points.last().unwrap()[2] > 60.0, "end waypoint should be up the ramp");

        // Remove region and confirm pathfinding no longer sees it.
        assert!(graph.remove_runtime_region(0xFE7F_D001));
        assert!(!graph.remove_runtime_region(0xFE7F_D001));
        assert!(
            graph
                .find_path(
                    Place { space, pos: [20.0, 100.0, 0.0] },
                    Place { space, pos: [380.0, 100.0, 72.0] },
                    &PathParams::default(),
                )
                .is_err(),
            "removed runtime navmesh region must not remain pathable"
        );
    }

    #[test]
    fn runtime_region_stitches_seam_to_existing_space_and_restores_on_remove() {
        let mut graph = NavGraph::default();
        let space = Space::World(0x000D_A726);

        // Base region (simulating vanilla Goodsprings ground)
        let base = RuntimeNavRegion {
            form_id: 0xFE7F_D010,
            space,
            triangles: vec![
                [[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 100.0, 0.0]],
                [[0.0, 0.0, 0.0], [100.0, 100.0, 0.0], [0.0, 100.0, 0.0]],
            ],
        };
        assert_eq!(graph.upsert_runtime_region(&base), 2);

        // Extension region placed adjacent at x=104 reaching out to x=450 (past default snap radius)
        let ext = RuntimeNavRegion {
            form_id: 0xFE7F_D011,
            space,
            triangles: vec![
                [[104.0, 0.0, 4.0], [450.0, 0.0, 4.0], [450.0, 100.0, 4.0]],
                [[104.0, 0.0, 4.0], [450.0, 100.0, 4.0], [104.0, 100.0, 4.0]],
            ],
        };
        assert_eq!(graph.upsert_runtime_region(&ext), 2);

        // Cross-region path should succeed via stitched portal edge.
        let path = graph
            .find_path(
                Place { space, pos: [20.0, 50.0, 0.0] },
                Place { space, pos: [420.0, 50.0, 4.0] },
                &PathParams::default(),
            )
            .expect("path should cross stitched portal seam into runtime extension");
        let pts: Vec<[f32; 3]> = path.legs.into_iter().flat_map(|l| l.points).collect();
        assert!(pts.last().unwrap()[0] > 400.0);

        // Remove extension -> base boundary edge restored cleanly.
        assert!(graph.remove_runtime_region(0xFE7F_D011));
        assert!(
            graph.locate(space, [420.0, 50.0, 4.0], 32.0).is_none(),
            "removed extension must not be locatable"
        );
        if let Ok(snapped) = graph.find_path(
            Place { space, pos: [20.0, 50.0, 0.0] },
            Place { space, pos: [420.0, 50.0, 4.0] },
            &PathParams::default(),
        ) {
            let pts: Vec<[f32; 3]> = snapped.legs.into_iter().flat_map(|l| l.points).collect();
            assert!(
                pts.last().unwrap()[0] <= 100.5,
                "path must not enter removed extension"
            );
        }
        // Base region itself must still be completely functional.
        assert!(
            graph
                .find_path(
                    Place { space, pos: [20.0, 20.0, 0.0] },
                    Place { space, pos: [80.0, 80.0, 0.0] },
                    &PathParams::default(),
                )
                .is_ok()
        );
    }
}
