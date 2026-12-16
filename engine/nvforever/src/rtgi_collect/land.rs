//! The landscape as the exterior bounce light's rays meet it (#3009, the exterior window) [design]:
//! one mesh a cell, the LAND grid as stored (33 x 33 heights 128 units apart, each square split
//! south-west to north-east, `fnv_world::land_surface`), in Bevy's world space as the drawn terrain
//! is placed, with one flat colour. The drawn quadrants cannot be read back (their meshes are the
//! render world's alone, terrain.rs), so the heights are read again from the records, as physics
//! reads them (fnv_phys terrain.rs).
//!
//! The stored grid, not the smoothed surface that is drawn by default (#2149): the smoothed one
//! stays within `land_surface::DEFAULT_MAX_DEVIATION` (8 units) of it [documented:
//! crates/fnv-world/src/land_surface.rs], far under the window's 64-unit spacing, and needs the
//! neighbours' heights.

use super::capture::Bounds;
use fnv_world::land::{load_land, LandParts, SIDE, SPACING};
use fnv_world::land_surface::grid_triangles;
use fnv_world::CELL_SIZE;
use nvf_rtgi::{Cull, Material, Mesh};

/// [design] The landscape's one linear colour: a plain dusty ground, chosen, not measured. The
/// texture's own colour could be had later from the quadrants' layers (terrain.rs `CellCover`
/// reads each layer's share at a point): each LTEX diffuse's mean colour at its smallest level,
/// mixed by the layers' opacities per vertex, as vertex colours of this mesh.
pub(crate) const ALBEDO: [f32; 3] = [0.30, 0.26, 0.21];

/// [design] The reference the landscape's instances carry: no placed reference has FormID 0.
pub(crate) const REFERENCE: u32 = 0;

/// [design] The most cells a window's box may meet: a window 4,096 units wide grown by 2,048 a
/// side meets 3 x 3 cells (4 x 4 where it touches their edges exactly).
pub(crate) const MOST_CELLS: usize = 16;

/// The material of the landscape: its colour, one-sided, its front up.
pub(crate) fn material() -> Material {
    Material { base: [ALBEDO[0], ALBEDO[1], ALBEDO[2], 1.0], cull: Cull::Back, ..Material::default() }
}

/// The exterior grid squares whose ground (x, y in the game's space) has more than an edge in
/// common with the box's (Bevy's x and -z), west to east within south to north. Refused: a box
/// that is no number, and more than [`MOST_CELLS`].
pub(crate) fn cells_meeting(b: &Bounds) -> Result<Vec<(i32, i32)>, String> {
    // Bevy (x, y, z) is the game's (x, -z, y) (world.rs `bevy_to_game`).
    let (x0, x1, y0, y1) = (b.min.x, b.max.x, -b.max.z, -b.min.z);
    if ![x0, x1, y0, y1].iter().all(|v| v.is_finite()) || x0 > x1 || y0 > y1 {
        return Err("a window box that is no number".into());
    }
    // Wider than the most cells side by side: refused before any square is counted.
    let widest = MOST_CELLS as f32 * CELL_SIZE;
    if x1 - x0 > widest || y1 - y0 > widest {
        return Err(format!("a window box wider than {MOST_CELLS} cells"));
    }
    let span = |lo: f32, hi: f32| {
        let (first, last) = ((lo / CELL_SIZE).floor() as i64, (hi / CELL_SIZE).floor() as i64);
        // Only squares with more than an edge inside: the open intervals overlap.
        (first..=last).filter(move |g| (*g as f32) * CELL_SIZE < hi && ((*g + 1) as f32) * CELL_SIZE > lo)
    };
    let (xs, ys): (Vec<i64>, Vec<i64>) = (span(x0, x1).collect(), span(y0, y1).collect());
    if xs.len().saturating_mul(ys.len()) > MOST_CELLS {
        return Err(format!("a window box over {} x {} cells, more than {MOST_CELLS}", xs.len(), ys.len()));
    }
    let to_i32 = |g: i64| i32::try_from(g).map_err(|_| format!("grid square {g} is out of range"));
    let mut out = Vec::with_capacity(xs.len() * ys.len());
    for y in &ys {
        for x in &xs {
            out.push((to_i32(*x)?, to_i32(*y)?));
        }
    }
    Ok(out)
}

/// The landscape of the exterior cell at grid square `grid` as one mesh in Bevy's world space:
/// `heights` the LAND's ([`fnv_world::Land::heights`]: 33 x 33 world-unit heights, rows south to
/// north, columns west to east, from the cell's south-west corner), its triangles counter-clockwise
/// seen from above (`grid_triangles`), so their front faces up. The cell's corner is where the
/// drawn terrain puts it, (x, y) x 4096 in the game's space under `game_to_bevy` (world.rs
/// `begin_cell`, terrain.rs `prepare_land_on`). Refused: heights of another count.
pub(crate) fn cell_mesh(grid: (i32, i32), heights: &[f32]) -> Result<Mesh, String> {
    if heights.len() != SIDE * SIDE {
        return Err(format!("cell ({}, {}): {} heights, not {SIDE} x {SIDE}", grid.0, grid.1, heights.len()));
    }
    let to_world = crate::world::game_to_bevy();
    let corner = bevy::math::Vec2::new(grid.0 as f32, grid.1 as f32) * CELL_SIZE;
    let positions = heights
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let (r, c) = (i / SIDE, i % SIDE);
            let game = bevy::math::Vec3::new(corner.x + c as f32 * SPACING, corner.y + r as f32 * SPACING, *h);
            to_world.transform_point(game).to_array()
        })
        .collect();
    let indices = grid_triangles(SIDE).into_iter().flatten().collect();
    Ok(Mesh { positions, indices, ..Mesh::default() })
}

/// The heights of a LAND record, read again (on a worker).
pub(crate) trait LandHeights {
    /// `None` where the record or its heights are not there.
    fn heights(&self, land: u32) -> Option<Vec<f32>>;
}

impl LandHeights for super::Disk {
    fn heights(&self, land: u32) -> Option<Vec<f32>> {
        load_land(self.world.0, self.world.1, land, LandParts::HEIGHTS).and_then(|l| l.heights)
    }
}
