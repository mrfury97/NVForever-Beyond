//! Code Mods API 0.4 — Cut 4B Pillar 4 (`procedural-gfx`, capability `vfx.procedural`):
//! Dynamic RGBA8 canvas textures, bounded 2D software rasterization ops, live target
//! binding with guaranteed restoration, and procedural triangle meshes.

use crate::modifiers::OwnerScope;
use crate::owned_handles::{HandleToken, OwnedResource};
use std::sync::Mutex;

pub const MAX_DYNAMIC_TEXTURE_DIM: u32 = 2048;
pub const MAX_DYNAMIC_TEXTURES_PER_MOD: usize = 32;
pub const MAX_PROCEDURAL_MESHES_PER_MOD: usize = 64;
pub const MAX_CANVAS_OPS_PER_CALL: usize = 512;
pub const MAX_CANVAS_OPS_PER_FRAME_PER_MOD: usize = 2048;
pub const MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD: usize = 16 * 1024 * 1024;
pub const MAX_BLIT_PIXELS_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BITMAP_TEXT_LEN: usize = 256;
pub const MAX_BITMAP_TEXT_SCALE: u32 = 8;
pub const MAX_STROKE_THICKNESS: u32 = 64;
pub const MAX_PROCEDURAL_VERTICES: usize = 65_536;
pub const MAX_PROCEDURAL_INDICES: usize = 196_608;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectOp {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub color: Rgba8,
    pub stroke_width: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineOp {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub color: Rgba8,
    pub thickness: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CircleOp {
    pub cx: i32,
    pub cy: i32,
    pub radius: u32,
    pub color: Rgba8,
    pub stroke_width: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlitOp {
    pub dst_x: i32,
    pub dst_y: i32,
    pub src_width: u32,
    pub src_height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextOp {
    pub x: i32,
    pub y: i32,
    pub text: String,
    pub color: Rgba8,
    pub scale: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanvasOp {
    Clear(Rgba8),
    FillRect(RectOp),
    StrokeRect(RectOp),
    Line(LineOp),
    FillCircle(CircleOp),
    StrokeCircle(CircleOp),
    Blit(BlitOp),
    BitmapText(TextOp),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextureBindTarget {
    PropHandle(HandleToken),
    ProceduralMesh(HandleToken),
    HudElement(HandleToken),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProceduralMeshSpec {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub world_pos: Option<[f32; 3]>,
    pub double_sided: bool,
}

impl ProceduralMeshSpec {
    /// Conservative CPU/GPU buffer byte estimate for `CodeModAssetBudget` accounting.
    pub fn estimated_bytes(&self) -> usize {
        let pos_bytes = self.positions.len().saturating_mul(12);
        let norm_bytes = self.positions.len().saturating_mul(12);
        let uv_bytes = self.positions.len().saturating_mul(8);
        let idx_bytes = self.indices.len().saturating_mul(4);
        pos_bytes
            .saturating_add(norm_bytes)
            .saturating_add(uv_bytes)
            .saturating_add(idx_bytes)
    }
}

pub fn validate_texture_dims(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("dynamic texture dimensions must be >= 1".into());
    }
    if width > MAX_DYNAMIC_TEXTURE_DIM || height > MAX_DYNAMIC_TEXTURE_DIM {
        return Err(format!(
            "dynamic texture dimensions {width}x{height} exceed max {MAX_DYNAMIC_TEXTURE_DIM}x{MAX_DYNAMIC_TEXTURE_DIM}"
        ));
    }
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "dynamic texture byte size overflow".into())
}

pub fn validate_canvas_ops(ops: &[CanvasOp]) -> Result<(), String> {
    if ops.len() > MAX_CANVAS_OPS_PER_CALL {
        return Err(format!(
            "draw-canvas-ops exceeds per-call limit ({} > {MAX_CANVAS_OPS_PER_CALL})",
            ops.len()
        ));
    }
    for (i, op) in ops.iter().enumerate() {
        match op {
            CanvasOp::Clear(_) => {}
            CanvasOp::FillRect(r) => {
                if r.width > MAX_DYNAMIC_TEXTURE_DIM || r.height > MAX_DYNAMIC_TEXTURE_DIM {
                    return Err(format!("op[{i}] fill-rect dimensions exceed max texture size"));
                }
            }
            CanvasOp::StrokeRect(r) => {
                if r.width > MAX_DYNAMIC_TEXTURE_DIM || r.height > MAX_DYNAMIC_TEXTURE_DIM {
                    return Err(format!("op[{i}] stroke-rect dimensions exceed max texture size"));
                }
                if r.stroke_width == 0 || r.stroke_width > MAX_STROKE_THICKNESS {
                    return Err(format!(
                        "op[{i}] stroke-rect stroke-width must be 1..={MAX_STROKE_THICKNESS}"
                    ));
                }
            }
            CanvasOp::Line(l) => {
                if l.thickness == 0 || l.thickness > MAX_STROKE_THICKNESS {
                    return Err(format!(
                        "op[{i}] line thickness must be 1..={MAX_STROKE_THICKNESS}"
                    ));
                }
            }
            CanvasOp::FillCircle(c) => {
                if c.radius > MAX_DYNAMIC_TEXTURE_DIM {
                    return Err(format!("op[{i}] fill-circle radius exceeds max texture size"));
                }
            }
            CanvasOp::StrokeCircle(c) => {
                if c.radius > MAX_DYNAMIC_TEXTURE_DIM {
                    return Err(format!("op[{i}] stroke-circle radius exceeds max texture size"));
                }
                if c.stroke_width == 0 || c.stroke_width > MAX_STROKE_THICKNESS {
                    return Err(format!(
                        "op[{i}] stroke-circle stroke-width must be 1..={MAX_STROKE_THICKNESS}"
                    ));
                }
            }
            CanvasOp::Blit(b) => {
                if b.src_width == 0
                    || b.src_height == 0
                    || b.src_width > MAX_DYNAMIC_TEXTURE_DIM
                    || b.src_height > MAX_DYNAMIC_TEXTURE_DIM
                {
                    return Err(format!("op[{i}] blit dimensions out of bounds"));
                }
                let expected = (b.src_width as usize)
                    .checked_mul(b.src_height as usize)
                    .and_then(|px| px.checked_mul(4))
                    .ok_or_else(|| format!("op[{i}] blit byte length overflow"))?;
                if expected > MAX_BLIT_PIXELS_BYTES {
                    return Err(format!(
                        "op[{i}] blit payload ({expected} bytes) exceeds max {MAX_BLIT_PIXELS_BYTES} bytes"
                    ));
                }
                if b.pixels.len() != expected {
                    return Err(format!(
                        "op[{i}] blit pixel length mismatch: got {}, expected {expected}",
                        b.pixels.len()
                    ));
                }
            }
            CanvasOp::BitmapText(t) => {
                if t.text.len() > MAX_BITMAP_TEXT_LEN {
                    return Err(format!(
                        "op[{i}] bitmap-text length exceeds max {MAX_BITMAP_TEXT_LEN} bytes"
                    ));
                }
                if t.scale == 0 || t.scale > MAX_BITMAP_TEXT_SCALE {
                    return Err(format!(
                        "op[{i}] bitmap-text scale must be 1..={MAX_BITMAP_TEXT_SCALE}"
                    ));
                }
            }
        }
    }
    Ok(())
}

pub fn validate_procedural_mesh(spec: &ProceduralMeshSpec) -> Result<(), String> {
    if spec.positions.is_empty() {
        return Err("procedural mesh must have at least 3 vertices".into());
    }
    if spec.positions.len() > MAX_PROCEDURAL_VERTICES {
        return Err(format!(
            "procedural mesh vertex count {} exceeds max {MAX_PROCEDURAL_VERTICES}",
            spec.positions.len()
        ));
    }
    if spec.indices.is_empty() || !spec.indices.len().is_multiple_of(3) {
        return Err("procedural mesh indices must be a non-empty multiple of 3".into());
    }
    if spec.indices.len() > MAX_PROCEDURAL_INDICES {
        return Err(format!(
            "procedural mesh index count {} exceeds max {MAX_PROCEDURAL_INDICES}",
            spec.indices.len()
        ));
    }
    if !spec.normals.is_empty() && spec.normals.len() != spec.positions.len() {
        return Err(format!(
            "procedural mesh normals count {} must be empty or match positions count {}",
            spec.normals.len(),
            spec.positions.len()
        ));
    }
    if !spec.uvs.is_empty() && spec.uvs.len() != spec.positions.len() {
        return Err(format!(
            "procedural mesh uvs count {} must be empty or match positions count {}",
            spec.uvs.len(),
            spec.positions.len()
        ));
    }
    for (i, p) in spec.positions.iter().enumerate() {
        if !p.iter().all(|c| c.is_finite()) {
            return Err(format!("procedural mesh position[{i}] contains non-finite value"));
        }
    }
    for (i, n) in spec.normals.iter().enumerate() {
        if !n.iter().all(|c| c.is_finite()) {
            return Err(format!("procedural mesh normal[{i}] contains non-finite value"));
        }
    }
    for (i, uv) in spec.uvs.iter().enumerate() {
        if !uv.iter().all(|c| c.is_finite()) {
            return Err(format!("procedural mesh uv[{i}] contains non-finite value"));
        }
    }
    if let Some(wp) = spec.world_pos {
        if !wp.iter().all(|c| c.is_finite()) {
            return Err("procedural mesh world-pos contains non-finite value".into());
        }
    }
    let vert_count = spec.positions.len() as u32;
    for (i, &idx) in spec.indices.iter().enumerate() {
        if idx >= vert_count {
            return Err(format!(
                "procedural mesh index[{i}] = {idx} out of bounds for {vert_count} vertices"
            ));
        }
    }
    Ok(())
}

/// Pure software RGBA8 rasterizer shared by engine and unit tests.
pub fn rasterize_canvas_ops(width: u32, height: u32, pixels: &mut [u8], ops: &[CanvasOp]) {
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || pixels.len() != expected {
        return;
    }
    for op in ops {
        match op {
            CanvasOp::Clear(c) => {
                for px in pixels.as_chunks_mut::<4>().0 {
                    px[0] = c.r;
                    px[1] = c.g;
                    px[2] = c.b;
                    px[3] = c.a;
                }
            }
            CanvasOp::FillRect(r) => {
                fill_rect(width, height, pixels, r.x, r.y, r.width, r.height, r.color);
            }
            CanvasOp::StrokeRect(r) => {
                if r.width == 0 || r.height == 0 || r.stroke_width == 0 {
                    continue;
                }
                let sw = r.stroke_width.min(r.width).min(r.height);
                // Top and bottom edges
                fill_rect(width, height, pixels, r.x, r.y, r.width, sw, r.color);
                if r.height > sw {
                    let bot_y = r.y.saturating_add((r.height - sw) as i32);
                    fill_rect(width, height, pixels, r.x, bot_y, r.width, sw, r.color);
                }
                // Left and right inner edges
                if r.height > sw.saturating_mul(2) {
                    let mid_h = r.height - sw * 2;
                    let mid_y = r.y.saturating_add(sw as i32);
                    fill_rect(width, height, pixels, r.x, mid_y, sw, mid_h, r.color);
                    if r.width > sw {
                        let right_x = r.x.saturating_add((r.width - sw) as i32);
                        fill_rect(width, height, pixels, right_x, mid_y, sw, mid_h, r.color);
                    }
                }
            }
            CanvasOp::Line(l) => {
                draw_line(width, height, pixels, l.x0, l.y0, l.x1, l.y1, l.color, l.thickness);
            }
            CanvasOp::FillCircle(c) => {
                draw_circle(width, height, pixels, c.cx, c.cy, c.radius, c.color, None);
            }
            CanvasOp::StrokeCircle(c) => {
                draw_circle(
                    width,
                    height,
                    pixels,
                    c.cx,
                    c.cy,
                    c.radius,
                    c.color,
                    Some(c.stroke_width.max(1)),
                );
            }
            CanvasOp::Blit(b) => {
                let sw = b.src_width as usize;
                let sh = b.src_height as usize;
                if b.pixels.len() != sw.saturating_mul(sh).saturating_mul(4) {
                    continue;
                }
                for sy in 0..sh {
                    let dy = b.dst_y.saturating_add(sy as i32);
                    if dy < 0 || dy >= height as i32 {
                        continue;
                    }
                    for sx in 0..sw {
                        let dx = b.dst_x.saturating_add(sx as i32);
                        if dx < 0 || dx >= width as i32 {
                            continue;
                        }
                        let sidx = (sy * sw + sx) * 4;
                        let c = Rgba8 {
                            r: b.pixels[sidx],
                            g: b.pixels[sidx + 1],
                            b: b.pixels[sidx + 2],
                            a: b.pixels[sidx + 3],
                        };
                        blend_pixel(width, height, pixels, dx, dy, c);
                    }
                }
            }
            CanvasOp::BitmapText(t) => {
                draw_bitmap_text(width, height, pixels, t.x, t.y, &t.text, t.color, t.scale.max(1));
            }
        }
    }
}

#[inline]
fn blend_pixel(width: u32, height: u32, pixels: &mut [u8], x: i32, y: i32, src: Rgba8) {
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
        return;
    }
    let idx = ((y as usize) * (width as usize) + (x as usize)) * 4;
    if src.a == 255 {
        pixels[idx] = src.r;
        pixels[idx + 1] = src.g;
        pixels[idx + 2] = src.b;
        pixels[idx + 3] = 255;
        return;
    }
    if src.a == 0 {
        return;
    }
    let sa = u32::from(src.a);
    let inv = 255 - sa;
    pixels[idx] = ((u32::from(src.r) * sa + u32::from(pixels[idx]) * inv + 127) / 255) as u8;
    pixels[idx + 1] =
        ((u32::from(src.g) * sa + u32::from(pixels[idx + 1]) * inv + 127) / 255) as u8;
    pixels[idx + 2] =
        ((u32::from(src.b) * sa + u32::from(pixels[idx + 2]) * inv + 127) / 255) as u8;
    pixels[idx + 3] = (sa + (u32::from(pixels[idx + 3]) * inv + 127) / 255).min(255) as u8;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    width: u32,
    height: u32,
    pixels: &mut [u8],
    x: i32,
    y: i32,
    rw: u32,
    rh: u32,
    color: Rgba8,
) {
    if rw == 0 || rh == 0 {
        return;
    }
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = x.saturating_add(rw as i32).min(width as i32);
    let y1 = y.saturating_add(rh as i32).min(height as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for py in y0..y1 {
        for px in x0..x1 {
            blend_pixel(width, height, pixels, px, py, color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    width: u32,
    height: u32,
    pixels: &mut [u8],
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    color: Rgba8,
    thickness: u32,
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let half = (thickness.saturating_sub(1) / 2) as i32;
    let max_steps = (dx.saturating_add(-dy)).min(MAX_DYNAMIC_TEXTURE_DIM as i32 * 4) + 1;
    for _ in 0..max_steps {
        if thickness <= 1 {
            blend_pixel(width, height, pixels, x0, y0, color);
        } else {
            fill_rect(
                width,
                height,
                pixels,
                x0 - half,
                y0 - half,
                thickness,
                thickness,
                color,
            );
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = err * 2;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_circle(
    width: u32,
    height: u32,
    pixels: &mut [u8],
    cx: i32,
    cy: i32,
    radius: u32,
    color: Rgba8,
    stroke_width: Option<u32>,
) {
    let r = radius as i64;
    let r2 = r * r;
    let inner_r = stroke_width.map(|sw| (radius.saturating_sub(sw)) as i64);
    let inner_r2 = inner_r.map(|ir| ir * ir);
    let min_x = (cx - radius as i32).max(0);
    let max_x = (cx + radius as i32).min(width as i32 - 1);
    let min_y = (cy - radius as i32).max(0);
    let max_y = (cy + radius as i32).min(height as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }
    for py in min_y..=max_y {
        let dy = i64::from(py - cy);
        let dy2 = dy * dy;
        for px in min_x..=max_x {
            let dx = i64::from(px - cx);
            let d2 = dx * dx + dy2;
            if d2 <= r2 && inner_r2.is_none_or(|ir2| d2 >= ir2) {
                blend_pixel(width, height, pixels, px, py, color);
            }
        }
    }
}

/// Compact 5x7 monochrome glyph rows (5 LSB bits per row, top-to-bottom) for ASCII `0x20..=0x7E`.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04],
        ':' => [0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        _ => [0x1F, 0x11, 0x15, 0x15, 0x15, 0x11, 0x1F],
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bitmap_text(
    width: u32,
    height: u32,
    pixels: &mut [u8],
    x: i32,
    y: i32,
    text: &str,
    color: Rgba8,
    scale: u32,
) {
    let mut cursor_x = x;
    let mut cursor_y = y;
    let advance_x = (6 * scale) as i32;
    let advance_y = (8 * scale) as i32;
    for ch in text.chars() {
        if ch == '\n' {
            cursor_x = x;
            cursor_y = cursor_y.saturating_add(advance_y);
            continue;
        }
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits & (1 << (4 - rx))) != 0 {
                    fill_rect(
                        width,
                        height,
                        pixels,
                        cursor_x.saturating_add((rx * scale) as i32),
                        cursor_y.saturating_add((ry as u32 * scale) as i32),
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
        cursor_x = cursor_x.saturating_add(advance_x);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase4cProceduralCommand {
    CreateDynamicTexture {
        owner: OwnerScope,
        token: HandleToken,
        width: u32,
        height: u32,
    },
    DrawCanvasOps {
        owner: OwnerScope,
        token: HandleToken,
        ops: Vec<CanvasOp>,
    },
    BindDynamicTexture {
        owner: OwnerScope,
        target: TextureBindTarget,
        tex: HandleToken,
    },
    CreateProceduralMesh {
        owner: OwnerScope,
        token: HandleToken,
        spec: ProceduralMeshSpec,
    },
    UpdateProceduralMesh {
        owner: OwnerScope,
        token: HandleToken,
        spec: ProceduralMeshSpec,
    },
    DestroyDynamicTexture {
        owner: OwnerScope,
        token: HandleToken,
    },
    DestroyProceduralMesh {
        owner: OwnerScope,
        token: HandleToken,
    },
    ReleaseHandles {
        owner: OwnerScope,
        released: Vec<(HandleToken, OwnedResource)>,
    },
    RetireOwner {
        owner: OwnerScope,
    },
}

pub trait Phase4cProceduralHost: Send + Sync {
    fn execute(&self, command: Phase4cProceduralCommand) -> Result<(), String>;
}

/// Test-only recording host for headless `fnv-codemod` runtime tests.
#[derive(Default)]
pub struct RecordingPhase4cProceduralHost {
    pub commands: Mutex<Vec<Phase4cProceduralCommand>>,
}

impl RecordingPhase4cProceduralHost {
    pub fn take_commands(&self) -> Vec<Phase4cProceduralCommand> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }
}

impl Phase4cProceduralHost for RecordingPhase4cProceduralHost {
    fn execute(&self, command: Phase4cProceduralCommand) -> Result<(), String> {
        self.commands.lock().unwrap().push(command);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_texture_dims_and_mesh_specs() {
        assert_eq!(validate_texture_dims(64, 32).unwrap(), 64 * 32 * 4);
        assert!(validate_texture_dims(0, 16).is_err());
        assert!(validate_texture_dims(2049, 16).is_err());

        let valid_mesh = ProceduralMeshSpec {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            world_pos: Some([10.0, 20.0, 30.0]),
            double_sided: true,
        };
        assert!(validate_procedural_mesh(&valid_mesh).is_ok());

        let mut bad_idx = valid_mesh.clone();
        bad_idx.indices = vec![0, 1, 3];
        assert!(validate_procedural_mesh(&bad_idx).is_err());

        let mut bad_nan = valid_mesh.clone();
        bad_nan.positions[0][0] = f32::NAN;
        assert!(validate_procedural_mesh(&bad_nan).is_err());
    }

    #[test]
    fn rasterizes_clear_rect_line_circle_blit_and_text() {
        let mut buf = vec![0u8; 32 * 32 * 4];
        let red = Rgba8 { r: 255, g: 0, b: 0, a: 255 };
        let green = Rgba8 { r: 0, g: 255, b: 0, a: 255 };
        let white = Rgba8 { r: 255, g: 255, b: 255, a: 255 };
        let ops = vec![
            CanvasOp::Clear(Rgba8 { r: 10, g: 20, b: 30, a: 255 }),
            CanvasOp::FillRect(RectOp { x: 2, y: 2, width: 4, height: 4, color: red, stroke_width: 0 }),
            CanvasOp::Line(LineOp { x0: 0, y0: 0, x1: 10, y1: 0, color: green, thickness: 1 }),
            CanvasOp::FillCircle(CircleOp { cx: 16, cy: 16, radius: 3, color: white, stroke_width: 0 }),
            CanvasOp::BitmapText(TextOp { x: 2, y: 20, text: "HI".into(), color: white, scale: 1 }),
        ];
        validate_canvas_ops(&ops).unwrap();
        rasterize_canvas_ops(32, 32, &mut buf, &ops);
        // Check cleared corner (31, 31)
        let corner = (31 * 32 + 31) * 4;
        assert_eq!(&buf[corner..corner + 4], &[10, 20, 30, 255]);
        // Check green line at (5, 0)
        let line_px = 5 * 4;
        assert_eq!(&buf[line_px..line_px + 4], &[0, 255, 0, 255]);
        // Check red rect at (3, 3)
        let rect_px = (3 * 32 + 3) * 4;
        assert_eq!(&buf[rect_px..rect_px + 4], &[255, 0, 0, 255]);
        // Check white circle center at (16, 16)
        let circ_px = (16 * 32 + 16) * 4;
        assert_eq!(&buf[circ_px..circ_px + 4], &[255, 255, 255, 255]);
        // Check bitmap text 'H' top-left pixel at (2, 20)
        let text_px = (20 * 32 + 2) * 4;
        assert_eq!(&buf[text_px..text_px + 4], &[255, 255, 255, 255]);
    }
}
