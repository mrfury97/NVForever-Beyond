//! The aid's dump of a collected room (`NVF_PLAY_DEBUG_RTGI_COLLECT_DUMP=<folder>`): `scene.json`
//! and `scene.bin` in the scene dump's format (`nvf.scene-dump/1`, the private lab's), so that a
//! collection can be compared with others off the game [design]. What it holds is game data: it is
//! written only where the user points, never into the game's folders, and never committed.
//!
//! A visit's dump goes into a folder of its own, `<CELL>-visit-<travels>-game-<game>`, once the
//! visit has taken the result: both files are written into a staging folder beside it that this
//! writer makes alone, every path asked of `fnv_install::guard_write` then, and one rename of the
//! folder publishes the pair.
//!
//! It is written from the solver's input itself: materials with their one cutoff (as `alpha_cut`),
//! textures as RGBA8 with only the levels rays read (a level between two that are read is zeros:
//! nothing reads it), the floor as one navmesh of its triangles.

use super::assemble::Collected;
use crate::rtgi_volume::Place;
use nvf_rtgi::{Cull, Texture, Wrap};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// The raw blocks, each starting on 16 bytes.
struct Blocks<W: Write> {
    out: W,
    at: u64,
}

impl<W: Write> Blocks<W> {
    fn put(&mut self, bytes: &[u8]) -> Result<Value, String> {
        let pad = (16 - self.at % 16) % 16;
        self.out.write_all(&[0; 16][..pad as usize]).and_then(|()| self.out.write_all(bytes)).map_err(|e| format!("scene.bin: {e}"))?;
        let offset = self.at + pad;
        self.at = offset + bytes.len() as u64;
        Ok(json!({"offset": offset, "bytes": bytes.len()}))
    }

    fn words(&mut self, words: impl Iterator<Item = u32>) -> Result<Value, String> {
        self.put(&words.flat_map(u32::to_le_bytes).collect::<Vec<u8>>())
    }

    fn floats<const N: usize>(&mut self, v: &[[f32; N]]) -> Result<Value, String> {
        self.words(v.iter().flatten().map(|f| f.to_bits()))
    }
}

/// A texture's levels as one chain from its first: the sides halve, levels that are not read are
/// zeros. `None` where the levels are no such chain.
pub(super) fn chain(t: &Texture) -> Option<(usize, usize, usize, Vec<u8>)> {
    let first = t.levels.first()?;
    let (mut w, mut h, mut mips, mut data) = (first.width, first.height, 0, Vec::new());
    for l in &t.levels {
        while (w, h) != (l.width, l.height) {
            if (w, h) == (1, 1) || mips > 32 {
                return None;
            }
            data.extend(std::iter::repeat_n(0, 4 * w * h));
            (w, h, mips) = ((w / 2).max(1), (h / 2).max(1), mips + 1);
        }
        data.extend(l.texels.iter().flatten());
        (w, h, mips) = ((w / 2).max(1), (h / 2).max(1), mips + 1);
    }
    Some((first.width, first.height, mips, data))
}

fn address(w: Wrap) -> &'static str {
    match w {
        Wrap::Repeat => "Repeat",
        Wrap::Mirror => "MirrorRepeat",
        Wrap::Clamp => "ClampToEdge",
    }
}

/// Dumps staged by this run so far: each stage's folder is its own.
static STAGED: AtomicU64 = AtomicU64::new(0);

/// The folder of a visit's dump: its cell, travels and game.
fn key(place: Place) -> String {
    let game = place.game.map_or_else(|| "none".to_string(), |g| format!("{g:016X}"));
    format!("{:08X}-visit-{}-game-{game}", place.cell, place.travels)
}

/// The most numbered names a dump of one visit is tried under.
const NAMES: u32 = 1000;

fn guarded(path: &Path) -> Result<(), String> {
    fnv_install::guard_write(path, None).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write the dump of `c`, the room of `place`, into a folder of its own under `folder`; the line
/// that says where and what. Both files are written into a staging folder beside it that this
/// call makes and owns (an existing one is an error, never reused or removed), and one rename
/// makes it the dump: under the visit's name, the next number where that is taken (by another
/// run, or a writer that renamed first). What fails leaves nothing but the earlier dumps.
pub(crate) fn publish(folder: &Path, place: Place, c: &Collected) -> Result<String, String> {
    let key = key(place);
    let stage = folder.join(format!(".{key}.part-{}-{}", std::process::id(), STAGED.fetch_add(1, Ordering::Relaxed)));
    let (bin, json) = (stage.join("scene.bin"), stage.join("scene.json"));
    for path in [&stage, &bin, &json] {
        guarded(path)?;
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    std::fs::create_dir(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    let published = put(&stage, &bin, &json, place.cell, c).and_then(|line| rename_fresh(folder, &key, &stage).map(|dest| format!("{line}; {}", dest.display())));
    if published.is_err() {
        // Only the stage this call made.
        let _ = std::fs::remove_dir_all(&stage);
    }
    published
}

/// `stage` renamed to `folder/key`, else `key-2`, `key-3` …: a name another writer took first,
/// even between the look and the rename, is passed over.
fn rename_fresh(folder: &Path, key: &str, stage: &Path) -> Result<std::path::PathBuf, String> {
    for n in 1..=NAMES {
        let dest = if n == 1 { folder.join(key) } else { folder.join(format!("{key}-{n}")) };
        if dest.exists() {
            continue;
        }
        for path in [&dest, &dest.join("scene.bin"), &dest.join("scene.json")] {
            guarded(path)?;
        }
        match std::fs::rename(stage, &dest) {
            Ok(()) => return Ok(dest),
            Err(_) if dest.exists() => continue,
            Err(e) => return Err(format!("{}: {e}", dest.display())),
        }
    }
    Err(format!("{}: {NAMES} dumps of this visit are there already", folder.join(key).display()))
}

/// Write the binary and the manifest of `c`, the room of `cell`, under these names in `dir`.
fn put(dir: &Path, bin_path: &Path, json_path: &Path, cell: u32, c: &Collected) -> Result<String, String> {
    let says = |e: std::io::Error| format!("{}: {e}", dir.display());
    let file = std::fs::File::create(bin_path).map_err(says)?;
    let mut bin = Blocks { out: std::io::BufWriter::new(file), at: 0 };
    let mut meshes = Vec::new();
    for m in &c.scene.meshes {
        let mut out = json!({"positions": bin.floats(&m.positions)?, "indices": bin.words(m.indices.iter().copied())?});
        for (name, block) in [("normals", (!m.normals.is_empty()).then(|| bin.floats(&m.normals))), ("uv0", (!m.uv0.is_empty()).then(|| bin.floats(&m.uv0))), ("colors", (!m.colors.is_empty()).then(|| bin.floats(&m.colors)))] {
            if let Some(block) = block {
                out[name] = block?;
            }
        }
        meshes.push(out);
    }
    let mut textures = Vec::new();
    for t in &c.scene.textures {
        textures.push(match t.as_ref().and_then(|t| Some((t, chain(t)?))) {
            Some((t, (width, height, mips, data))) => json!({
                "missing": false, "format": if t.srgb { "Rgba8UnormSrgb" } else { "Rgba8Unorm" }, "srgb": t.srgb, "width": width, "height": height,
                "mips": mips, "address": t.wrap.map(address), "data": bin.put(&data)?,
            }),
            None => json!({"missing": true}),
        });
    }
    let corners: Vec<[f32; 3]> = c.floor.iter().flatten().map(|v| v.0).collect();
    let nav = json!([{"disabled": false, "vertices": bin.floats(&corners)?, "triangles": bin.words(0..corners.len() as u32)?}]);
    bin.out.flush().map_err(says)?;

    let cull = |m: &nvf_rtgi::Material| match m.cull {
        Cull::Back => Some("back"),
        Cull::Front => Some("front"),
        Cull::None => None,
    };
    let materials: Vec<Value> = c.scene.materials.iter().map(|m| json!({
        "base_color": m.base, "texture": m.texture, "emission": m.emission, "glow": m.glow, "alpha_mode": "opaque", "cutoff": 0.0, "alpha_cut": m.cutoff, "double_sided": m.double_sided,
        "cull": cull(m), "unlit": m.unlit, "vertex_colors_display": m.display_colors, "uv_transform": m.uv,
    })).collect();
    let instances: Vec<Value> = c.scene.instances.iter().map(|i| json!({"mesh": i.mesh, "material": i.material, "world_from_local": i.world_from_local})).collect();
    let lights: Vec<Value> = c.lamps.iter().map(|l| json!({
        "kind": if l.cone.is_some() { "spot" } else { "point" }, "on": true, "display": l.display, "range": l.range, "position": l.position,
        "direction": l.cone.map_or([0.0; 3], |c| c.0), "inner_angle": l.cone.map(|c| c.1), "outer_angle": l.cone.map(|c| c.2),
    })).collect();
    let directional: Vec<Value> = c.light.directionals.iter().map(|d| json!({"display": d.display.0, "to_source": d.to_source.0, "on": true})).collect();
    let rooms: Vec<Value> = c.rooms.iter().map(|r| json!({"center": r.center.0, "axes": r.axes.map(|a| a.0), "half": r.half})).collect();
    let doc = json!({
        "schema": "nvf.scene-dump/1", "bin": "scene.bin", "bin_bytes": bin.at, "made_by": "rtgi collect (the solver's input)",
        "space": "bevy world: game (x, y, z) is (x, z, -y), game units", "cell": {"form_id": format!("0x{cell:08X}")},
        "ambient": {"display": c.light.ambient.0}, "directional": directional, "lights": lights, "instances": instances, "meshes": meshes,
        "materials": materials, "textures": textures, "rooms": rooms, "nav": nav,
    });
    std::fs::write(json_path, serde_json::to_vec(&doc).map_err(|e| e.to_string())?).map_err(says)?;
    Ok(format!("{} instances, {} meshes, {} textures, {:.1} MB", c.scene.instances.len(), c.scene.meshes.len(), c.scene.textures.len(), bin.at as f64 / 1e6))
}
