//! `fnvtool pbr survey`: what NVForever does with a texture pack's files, before the game is
//! run (docs/cli-contract.md `fnv.pbr.survey/1`; docs/spec-notes/pbr-materials.md "Surveying
//! a pack"). Read-only: nothing is written but the `--json` file.
//!
//! A pack is one or more folders of loose `textures\...` and `meshes\...` files and `.bsa`
//! archives at their top, mounted as one namespace (later folders over earlier ones, loose
//! files over archives, as the engine layers mods). The survey reports five groups:
//!
//! 1. **textures**: every texture outside `textures\pbr\`, whether it replaces one of the
//!    game's (with `--data`: its path is in the game's archives) and whether the engine's
//!    texture loader takes it in the roles the pack's NIFs give it ([`load_check`]);
//! 2. **game heights**: every shape of a pack NIF with a slot-3 texture: drawn, flat (and
//!    why) or not loaded, as the engine decides when it builds the shape's material;
//! 3. **ground**: landscape diffuses, whether their alpha becomes terrain heights (#3829);
//! 4. **authored**: the sets under `textures\pbr\`, `pbr check`'s findings summarised and the
//!    `_orm` files the engine refuses;
//! 5. **unread**: files nothing reads, counted by name suffix.
//!
//! The decisions are the engine's own where they are pure and shared: fnv-pbr
//! `height::height_gate` and `height::game_height_part` (no game height map on skin, eyes or
//! hair), `shape` (the NiAlphaProperty mode and the LOD rule, the vertex-alpha cut, the
//! opaque-blend rule, the shader-flag readers, slot 3, the glow slot, the skin, eye and hair
//! readers),
//! `ground::ground_alpha`, `orm_refusal`, `PbrIndex`; fnv-dds `DdsHeader::check_layout` (the
//! checks of `Dds::parse`), `flat_shape_refusal` and `loader_refusal` (the texture loader's
//! rules), `alpha_all_opaque`; fnv-world `land::ltex_diffuses`. Where the engine's code is tied
//! to its own types (Bevy's meshes, its `Props`), the survey follows the same documented rules
//! here, each place naming the engine function it mirrors ("Mirrors ..."). Memory stays
//! bounded: NIFs are read one at a time per worker; a texture's head is read alone from a
//! loose file and whole (then cut) from an archive; a texture whose pixels a rule needs (a
//! ground diffuse's alpha, a blended shape's diffuse) is read whole, alone, and let go.

use crate::pbr_check;
use fnv_dds::{DdsHeader, Usage};
use fnv_nif::scene::{mesh_data, scene_objects, Decoded, SceneObject};
use fnv_nif::{NifFile, Schema, Struct};
use fnv_pbr::ground::{ground_alpha, GroundAlpha};
use fnv_pbr::height::{game_height_part, height_gate, HeightInputs};
use fnv_pbr::shape::{base_alpha, blend_cut, blend_is_opaque, game_height_slot, NifAlpha, Thinning};
use fnv_pbr::{classify, Member, PbrIndex, SetState, PBR_DIR};
use fnv_vfs::Vfs;
use rayon::prelude::*;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The schema name of the JSON document.
pub const SCHEMA: &str = "fnv.pbr.survey/1";

/// How many example paths the text output shows per line.
const TEXT_EXAMPLES: usize = 3;

/// How many example paths the JSON keeps per name suffix of the unread files.
const JSON_EXAMPLES: usize = 10;

/// The folder of landscape textures, as a normalised VFS prefix.
const LANDSCAPE_DIR: &str = "textures\\landscape\\";

/// Landscape LOD textures: not layers of the terrain.
const LANDSCAPE_LOD_DIR: &str = "textures\\landscape\\lod\\";

/// The files a survey reads: the pack's namespace, the game's (with `--data`) for presence and
/// for files a rule must read.
pub struct Mounts {
    pub pack: Vfs,
    /// The game's archives and Data's loose files: where a game file a rule reads is found.
    pub game: Option<Vfs>,
    /// The paths in the game's archives (not Data's loose files): what a replacer replaces.
    pub game_archived: Option<HashSet<String>>,
    /// The pack folders as given.
    pub folders: Vec<PathBuf>,
    /// The archives mounted, as (display name, file).
    pub archives: Vec<(String, PathBuf)>,
    /// The landscape layers' diffuses (`fnv_vfs::texture_path` form) the LTEX records of the
    /// game's masters and the pack's own plugins name, and the default ground texture
    /// ([`ltex_diffuses`]); `None` without `--data`, without a master in it or when the ESM
    /// schema cannot be read: the ground diffuses are then told by their folder.
    pub ground_list: Option<BTreeSet<String>>,
    /// Plugins read for the LTEX list (file names), and those left out with why.
    pub plugins: Vec<String>,
    pub plugins_dropped: Vec<String>,
    /// What the report must say about its inputs (a pack folder inside `--data`, an ESM
    /// schema that could not be read).
    pub warnings: Vec<String>,
}

/// Mount the pack folders: every `.bsa` at the top of each (folder order, then name order)
/// below every loose file, later folders' loose files over earlier ones'. `data`: the game's
/// Data folder, mounted with its archives in the shipped order for the masters it holds and its
/// loose files; with `esm_schema` (the ESM schema folder) its masters' and the pack's plugins'
/// LTEX records are read for the ground diffuses ([`ltex_diffuses`]).
pub fn mount(folders: &[PathBuf], data: Option<&Path>, esm_schema: Option<&Path>) -> anyhow::Result<Mounts> {
    anyhow::ensure!(!folders.is_empty(), "no pack folder given");
    let mut archives = Vec::new();
    let mut warnings = Vec::new();
    for f in folders {
        anyhow::ensure!(f.is_dir(), "{}: not a folder", f.display());
        let mut names: Vec<String> = std::fs::read_dir(f)?
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
            .collect();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        for n in names {
            archives.push((n.clone(), f.join(&n)));
        }
        if let (Some(d), Ok(fc)) = (data, f.canonicalize()) {
            if d.canonicalize().is_ok_and(|dc| fc.starts_with(dc)) {
                warnings.push(format!(
                    "{} is inside the Data folder: replacers are told by the game's archives only, but a game file a rule reads may be the pack's own loose copy",
                    f.display()
                ));
            }
        }
    }
    let mut pack = Vfs::open_files(&folders[0], &archives)?;
    for f in &folders[1..] {
        pack.add_loose_root(f);
    }
    let (game, game_archived) = match data {
        None => (None, None),
        Some(d) => {
            anyhow::ensure!(d.is_dir(), "{}: not a folder", d.display());
            let masters: Vec<&str> = fnv_vfs::DEFAULT_PLUGINS.iter().copied().filter(|p| d.join(p).is_file()).collect();
            let files: Vec<(String, PathBuf)> = Vfs::archive_order(d, &fnv_vfs::DEFAULT_ARCHIVE_LIST, &masters)
                .into_iter()
                .map(|n| {
                    let p = d.join(&n);
                    (n, p)
                })
                .filter(|(_, p)| p.is_file())
                .collect();
            let mut archived = HashSet::new();
            for (n, p) in &files {
                match fnv_bsa::Archive::open(p) {
                    Ok(a) => archived.extend(a.entries().map(|e| fnv_vfs::normalize(&e.path()))),
                    Err(e) => warnings.push(format!("game archive {n} not read: {e}")),
                }
            }
            (Some(Vfs::open_files(d, &files)?), Some(archived))
        }
    };
    let (ground_list, plugins, plugins_dropped) = match (data, esm_schema) {
        (Some(d), Some(schema)) => match ltex_diffuses(d, folders, schema) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("the LTEX records were not read ({e:#}); ground diffuses are told by their folder"));
                (None, Vec::new(), Vec::new())
            }
        },
        _ => (None, Vec::new(), Vec::new()),
    };
    Ok(Mounts { pack, game, game_archived, folders: folders.to_vec(), archives, ground_list, plugins, plugins_dropped, warnings })
}

/// The landscape layers' diffuses: the TX00 of every LTEX record (`fnv_world::land::ltex_diffuses`,
/// the list nvforever's `terrain::ground_pack_diffuses` reads) of the base game's and add-ons'
/// masters in `data` and the plugins at the top of the pack folders (after them, in folder
/// and name order; one whose masters are missing is left out, `fnv_esm::loadorder::drop_unloadable`),
/// and the default ground texture (`fnv_world::land::DEFAULT_DIFFUSE`), as texture paths;
/// `None` when no master is in `data`. Then the plugins read and those left out.
#[allow(clippy::type_complexity)]
fn ltex_diffuses(data: &Path, folders: &[PathBuf], esm_schema: &Path) -> anyhow::Result<(Option<BTreeSet<String>>, Vec<String>, Vec<String>)> {
    use anyhow::Context;
    let mut opened = Vec::new();
    for m in fnv_vfs::DEFAULT_PLUGINS {
        let p = data.join(m);
        if p.is_file() {
            opened.push(fnv_esm::Plugin::open(&p).with_context(|| p.display().to_string())?);
        }
    }
    if opened.is_empty() {
        return Ok((None, Vec::new(), Vec::new()));
    }
    let schema = fnv_esm::Schema::load_dir(esm_schema).with_context(|| format!("{}: the ESM schema folder (--esm-schema)", esm_schema.display()))?;
    let mut dropped = Vec::new();
    for f in folders {
        let mut names: Vec<PathBuf> = std::fs::read_dir(f)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| ["esm", "esp", "esl"].iter().any(|x| e.eq_ignore_ascii_case(x))))
            .collect();
        names.sort();
        for p in names {
            match fnv_esm::Plugin::open(&p) {
                Ok(pl) => opened.push(pl),
                Err(e) => dropped.push(format!("{}: {e}", p.display())),
            }
        }
    }
    let (kept, refused) = fnv_esm::loadorder::drop_unloadable(opened);
    dropped.extend(refused.into_iter().map(|d| format!("{}: {}", d.plugin, d.reason)));
    let lo = fnv_esm::LoadOrder::new(&kept).map_err(|e| anyhow::anyhow!("{e}"))?;
    let list = fnv_world::land::ltex_diffuses(&lo, &schema).into_iter().flatten().chain([fnv_world::land::DEFAULT_DIFFUSE.to_string()]).map(|d| fnv_vfs::texture_path(&d)).collect();
    Ok((Some(list), kept.iter().map(|p| p.name.clone()).collect(), dropped))
}

/// The first `n` bytes of `path` and its whole length: a loose file's head alone, an archived
/// file read whole (an archive stores it compressed or not) and cut.
fn head(vfs: &Vfs, path: &str, n: usize) -> Option<(Vec<u8>, u64)> {
    use std::io::Read;
    if let Some(file) = vfs.loose_path(path) {
        let len = std::fs::metadata(&file).ok()?.len();
        let mut buf = Vec::with_capacity(n);
        std::fs::File::open(&file).ok()?.take(n as u64).read_to_end(&mut buf).ok()?;
        return Some((buf, len));
    }
    let mut bytes = vfs.read(path)?.ok()?;
    let len = bytes.len() as u64;
    bytes.truncate(n);
    Some((bytes, len))
}

fn whole(vfs: &Vfs, path: &str) -> Option<Vec<u8>> {
    vfs.read(path)?.ok()
}

/// The name suffix a survey counts files by: the last `_` part of the file name without its
/// extension when it is one to six ASCII letters (`rock_p.dds` → `_p`, `metal_rmaos.dds` →
/// `_rmaos`), else `(none)` (`dirt01.dds`, `sand_01.dds`). A file that is not `.dds` is counted
/// by its extension (`.tga`, `.txt`).
pub fn suffix_of(path: &str) -> String {
    let name = &path[path.rfind('\\').map_or(0, |i| i + 1)..];
    let (stem, ext) = name.rfind('.').map_or((name, ""), |i| (&name[..i], &name[i..]));
    if !ext.eq_ignore_ascii_case(".dds") {
        return if ext.is_empty() { "(no extension)".to_string() } else { ext.to_ascii_lowercase() };
    }
    match stem.rfind('_') {
        Some(i) if (2..=7).contains(&(stem.len() - i)) && i > 0 && stem[i + 1..].bytes().all(|b| b.is_ascii_alphabetic()) => stem[i..].to_ascii_lowercase(),
        _ => "(none)".to_string(),
    }
}

/// The role a texture is loaded in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// A flat texture loaded as a colour (slots 0 and 2, an unlit shader's file).
    Colour,
    /// A game normal map (slot 1).
    Normal,
    /// Linear data (slot 3, the height map; slot 5, the environment mask).
    Linear,
    /// A cube map (slot 4, the environment cube): judged by its layout only.
    Cube,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Colour => "colour",
            Role::Normal => "normal",
            Role::Linear => "linear",
            Role::Cube => "cube",
        }
    }

    /// The role of a texture-set slot, as the engine's loaders take it (nvf-assets
    /// `nif_spawn::shape_material_inner`: slots 0 and 2 `texture(_, true)`, slot 1 `normal`,
    /// slots 3 and 5 `texture(_, false)`, slot 4 `cube_path`).
    pub fn of_slot(slot: usize) -> Role {
        match slot {
            1 => Role::Normal,
            3 | 5 => Role::Linear,
            4 => Role::Cube,
            _ => Role::Colour,
        }
    }

    /// The role of a file no pack NIF names, by its name: `_n` normal, `_p` and `_m` linear;
    /// `None` otherwise (the slot that names it decides).
    pub fn by_name(path: &str) -> Option<Role> {
        match suffix_of(path).as_str() {
            "_n" => Some(Role::Normal),
            "_p" | "_m" => Some(Role::Linear),
            _ => None,
        }
    }

    fn usage(self) -> Usage {
        match self {
            Role::Colour => Usage::Color,
            Role::Normal => Usage::Normal,
            Role::Linear | Role::Cube => Usage::Linear,
        }
    }
}

/// What the header of a texture says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub cube: bool,
}

/// Whether the engine's loader takes a texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loads {
    /// Taken in every role judged.
    Yes,
    /// Refused, with the reason (and the role, when one was judged).
    No(String),
    /// A format whose loading depends on the slot (BC4 only as linear data, BC5 never as a
    /// colour) in a file no NIF of the pack names and whose name says no role.
    DependsOnSlot,
}

/// Whether the engine's texture loader takes a DDS file in `roles` (empty: no role known),
/// from its head (at least the 148 bytes of the headers, or the whole file when shorter) and
/// its length: the layout checks of `fnv_dds::Dds::parse` (`DdsHeader::check_layout`), then
/// per role the loader's own rules, shared with the engine: `fnv_dds::flat_shape_refusal` (no
/// cube map in a flat slot, sides and levels in range) and `loader_refusal` (BC7 on the
/// 4-texel grid, BC4 only as linear data, BC5 never as a colour), for a GPU that samples BC
/// formats. A cube slot is judged by the layout only (the cube loader is not shared).
pub fn load_check(head: &[u8], len: u64, roles: &[Role]) -> (Option<Header>, Loads) {
    let h = match DdsHeader::parse(head) {
        Ok(h) => h,
        Err(e) => return (None, Loads::No(e.to_string())),
    };
    let payload = len.saturating_sub(h.data_offset() as u64);
    let header = Header { format: h.format_name().map_or_else(|d| d, str::to_string), width: h.width, height: h.height, levels: h.levels(), cube: h.is_cubemap() };
    let format = match h.check_layout(payload) {
        Ok(f) => f,
        Err(e) => return (Some(header), Loads::No(e.to_string())),
    };
    let judge = |role: Role| -> Option<String> {
        if role == Role::Cube {
            return None;
        }
        fnv_dds::flat_shape_refusal(&h, h.levels()).or_else(|| fnv_dds::loader_refusal(&h, format, role.usage(), true))
    };
    if roles.is_empty() {
        // No role known: a refusal that holds in every flat role is one; one that depends on
        // the role is not.
        let refusals: Vec<Option<String>> = [Role::Colour, Role::Normal, Role::Linear].into_iter().map(judge).collect();
        return match &refusals[..] {
            [Some(why), Some(_), Some(_)] => (Some(header), Loads::No(why.clone())),
            _ if refusals.iter().any(Option::is_some) => (Some(header), Loads::DependsOnSlot),
            _ => (Some(header), Loads::Yes),
        };
    }
    for &role in roles {
        if let Some(why) = judge(role) {
            return (Some(header), Loads::No(format!("as {}: {why}", role.name())));
        }
    }
    (Some(header), Loads::Yes)
}

/// The properties of a shape the survey reads, accumulated from its ancestors' and its own
/// property lists in that order. Mirrors the subset of nvf-assets `nif_spawn::apply_property`
/// and `shape_props` that the height decisions and the texture references ask.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapeProps {
    /// The texture slots as written (a BSShaderTextureSet's, a no-lighting shader's file name,
    /// or an NiTexturingProperty's base texture).
    pub textures: Vec<String>,
    /// A lit shader property's parallax flag (bit 11).
    pub parallax: bool,
    /// A BSShaderNoLightingProperty.
    pub unlit: bool,
    shader_texture: bool,
    /// NiAlphaProperty flags and threshold.
    pub alpha: Option<(i64, i64)>,
    pub material_alpha: Option<f32>,
    pub double_sided: bool,
    pub decal: bool,
    pub refract: bool,
    /// The skin shader (`fnv_pbr::shape::skin_shader`).
    pub skin: bool,
    /// The hair flag (`fnv_pbr::shape::hair_flag`).
    pub hair: bool,
    /// An eye (`fnv_pbr::shape::is_eye_shape`).
    pub eye: bool,
    pub vertex_alpha: bool,
    pub lod_building: bool,
    /// The glow map a lit shader reads from slot 2 (`fnv_pbr::shape::glow_map`).
    pub glow: Option<String>,
    /// A lit shader's Environment_Mapping flag (bit 7) and its scale.
    pub env: Option<f32>,
    /// ... with Window_Environment_Mapping (bit 21).
    pub env_window: bool,
}

/// One shape of a pack NIF, as the engine builds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The shape's name, or `#<block>` without one.
    pub name: String,
    pub props: ShapeProps,
    /// The first UV set has a coordinate per vertex (the mesh gets `UV_0`; nvf-assets
    /// `nif_spawn::build_mesh`).
    pub has_uv: bool,
    /// The colours are one per vertex and some alpha is below 1.
    pub vertex_alpha_below_one: bool,
}

fn text_list(s: &Struct, name: &str) -> Vec<String> {
    s.list(name)
        .unwrap_or_default()
        .iter()
        .map(|v| match v {
            fnv_nif::Value::Str { text: Some(t), .. } => t.clone(),
            _ => String::new(),
        })
        .collect()
}

/// Mirrors nvf-assets `nif_spawn::apply_property` for the fields of [`ShapeProps`].
fn apply_property(file: &NifFile, dec: &Decoded, r: i32, p: &mut ShapeProps) {
    let Some(s) = dec.get(r) else { return };
    let ty = file.blocks[r as usize].type_name.as_str();
    if let Some(ts) = s.block_ref("texture_set").and_then(|t| dec.get(t)) {
        p.textures = text_list(ts, "textures");
    }
    let shader = dec.is_a(r as usize, "BSShaderProperty");
    if shader || ty == "NiTexturingProperty" {
        p.glow = None;
    }
    if shader {
        let flags = s.int("shader_flags").unwrap_or(0);
        p.vertex_alpha = flags & (1 << 3) != 0 || (ty == "BSShaderNoLightingProperty" && flags & (1 << 19) != 0);
        p.hair = fnv_pbr::shape::hair_flag(flags);
        p.skin = fnv_pbr::shape::skin_shader(s.int("shader_type"));
        p.eye = fnv_pbr::shape::is_eye_shape(flags, &p.textures);
        p.decal = fnv_pbr::shape::is_decal(flags);
        p.refract = fnv_pbr::shape::refracts(flags);
        p.lod_building = s.int("shader_flags_2").unwrap_or(0) & (1 << 2) != 0;
        let lit = dec.is_a(r as usize, "BSShaderPPLightingProperty");
        p.parallax = lit && fnv_pbr::shape::parallax_flag(flags);
        p.env = (lit && fnv_pbr::shape::env_flags(flags)).then(|| s.float("environment_map_scale").unwrap_or(1.0));
        p.env_window = p.env.is_some() && fnv_pbr::shape::window_env_flags(flags);
        if lit {
            p.glow = fnv_pbr::shape::glow_map(flags, &p.textures);
        }
    }
    match ty {
        "BSShaderNoLightingProperty" => {
            p.unlit = true;
            if let Some(f) = s.text("file_name") {
                p.textures = vec![f.to_string()];
                p.shader_texture = !f.is_empty();
            }
        }
        "NiTexturingProperty" if p.shader_texture => {}
        "NiTexturingProperty" => {
            let src = s.strukt("base_texture").and_then(|b| b.block_ref("source")).and_then(|r| dec.get(r));
            if let Some(f) = src.and_then(|t| t.text("file_name")) {
                p.textures = vec![f.to_string()];
                p.eye |= fnv_pbr::shape::is_eye_shape(0, &p.textures);
            }
        }
        "NiAlphaProperty" => p.alpha = Some((s.int("flags").unwrap_or(0), s.int("threshold").unwrap_or(128))),
        "NiMaterialProperty" => p.material_alpha = s.float("alpha"),
        "NiStencilProperty" => {
            let mode = s.int("draw_mode").or_else(|| s.int("flags").map(|f| (f >> 10) & 3)).unwrap_or(0);
            p.double_sided = fnv_pbr::shape::stencil_double_sided(mode);
        }
        _ => {}
    }
}

/// The shapes of a NIF file with their properties and the mesh facts the height rules ask.
/// Shapes the engine builds no mesh for (no data block, no vertices or no triangles: nvf-assets
/// `nif_spawn::build_mesh`) are left out.
pub fn nif_shapes(bytes: &[u8], schema: &Schema) -> Result<Vec<Shape>, String> {
    let file = NifFile::parse(bytes, Some(schema)).map_err(|e| e.to_string())?;
    let dec = Decoded::new(&file, bytes, schema);
    let objects = scene_objects(&file, &dec);
    let by_block: HashMap<usize, &SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    let mut out = Vec::new();
    for o in objects.iter().filter(|o| !o.is_node) {
        let Ok(shape) = &dec.blocks[o.block] else { continue };
        let Some(data) = shape.block_ref("data").and_then(|r| dec.get(r)) else { continue };
        let md = mesh_data(data);
        if md.positions.is_empty() || md.triangles.is_empty() {
            continue;
        }
        let n = md.positions.len();
        let mut chain = vec![o.block];
        let mut cur = o.parent;
        while let Some(p) = cur {
            if chain.len() > 512 {
                break;
            }
            chain.push(p);
            cur = by_block.get(&p).and_then(|x| x.parent);
        }
        let mut props = ShapeProps::default();
        for b in chain.iter().rev() {
            if let Some(refs) = dec.blocks[*b].as_ref().ok().and_then(|s| s.refs("properties")) {
                for &r in refs {
                    apply_property(&file, &dec, r, &mut props);
                }
            }
        }
        out.push(Shape {
            name: o.name.clone().unwrap_or_else(|| format!("#{}", o.block)),
            props,
            has_uv: md.uv_sets.first().is_some_and(|u| u.len() == n),
            vertex_alpha_below_one: md.colors.len() == n && md.colors.iter().any(|c| c[3] < 1.0),
        });
    }
    Ok(out)
}

/// The textures (as the engine looks them up: `fnv_vfs::texture_path`) a shape's material
/// reads, each with its role: an unlit shader's file or a texturing property's base (colour);
/// a lit shader's diffuse (slot 0) and normal map (slot 1), its glow map (slot 2 without the
/// face-gen or hair flag), its own height map (slot 3 with the parallax flag), the
/// environment cube and mask (slots 4 and 5) as nvf-assets `nif_spawn::shape_env` reads them
/// (the flag, a scale above 0, not an eye, and for a non-window map not object LOD geometry).
pub fn shape_reads(p: &ShapeProps) -> Vec<(String, Role)> {
    let t = &p.textures;
    let slot = |i: usize| t.get(i).filter(|s| !s.is_empty()).map(String::as_str);
    let mut out: Vec<(&str, usize)> = Vec::new();
    out.extend(slot(0).map(|s| (s, 0)));
    if !p.unlit {
        out.extend(slot(1).map(|s| (s, 1)));
        out.extend(p.glow.as_deref().map(|s| (s, 2)));
        out.extend(game_height_slot(t, p.parallax, p.unlit).map(|s| (s, 3)));
        if p.env.is_some_and(|scale| scale > 0.0) && !p.eye && (p.env_window || !p.lod_building) {
            out.extend(slot(4).map(|s| (s, 4)));
            out.extend(slot(5).map(|s| (s, 5)));
        }
    }
    out.into_iter().map(|(s, i)| (fnv_vfs::texture_path(s), Role::of_slot(i))).collect()
}

/// The alpha a lit shape is drawn with, as far as the height gate asks: the shared rules of
/// fnv-pbr `shape` in the engine's order (nvf-assets `nif_spawn::shape_material_inner`):
/// [`base_alpha`] (its unlit branches do not reach a lit shape), [`blend_cut`], then
/// [`blend_is_opaque`] (`diffuse_opaque` is asked last, and only then). A model's own clips
/// driving the material's alpha are not read: taken as none.
pub fn shape_alpha(s: &Shape, diffuse_opaque: impl FnOnce() -> bool) -> NifAlpha {
    let p = &s.props;
    let cut = blend_cut(p.alpha, p.vertex_alpha, || s.vertex_alpha_below_one);
    let mode = if cut.is_some() { NifAlpha::Blend } else { base_alpha(p.alpha, p.lod_building, None) };
    let thinning = Thinning {
        cut: cut.is_some(),
        vertex_alpha: p.vertex_alpha,
        material_alpha: p.material_alpha.unwrap_or(1.0),
        animated_alpha: false,
        falloff: false,
        unlit: p.unlit,
        decal: p.decal,
        refract: p.refract,
        hair: p.hair,
        window_env: p.env_window,
    };
    if blend_is_opaque(p.alpha, mode == NifAlpha::Blend, &thinning, diffuse_opaque) {
        NifAlpha::Opaque
    } else {
        mode
    }
}

/// What becomes of a shape's own height map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameHeight {
    /// Drawn: the shape passes the gate and the file loads.
    Drawn,
    /// Left flat, with the reason: an [`fnv_pbr::height::ActorPart`] name (`skin`, `eye`,
    /// `hair`), `no-texture-coordinates`, or a [`fnv_pbr::height::HeightSkip`] name.
    Flat(&'static str),
    /// The shape may draw it, but the file is `missing` (neither in the pack nor, with
    /// `--data`, the game) or `does-not-load` (with the loader's reason).
    NotLoaded(&'static str, Option<String>),
    /// Slot 3 is set, but the shader has no parallax flag (or is unlit): never read.
    NotAsked,
}

impl GameHeight {
    pub fn result(&self) -> &'static str {
        match self {
            GameHeight::Drawn => "drawn",
            GameHeight::Flat(_) => "flat",
            GameHeight::NotLoaded(..) => "not-loaded",
            GameHeight::NotAsked => "not-asked",
        }
    }

    pub fn reason(&self) -> &'static str {
        match self {
            GameHeight::Drawn => "drawn",
            GameHeight::Flat(r) | GameHeight::NotLoaded(r, _) => r,
            GameHeight::NotAsked => "no-parallax-flag",
        }
    }
}

/// The gate's inputs for a lit shape drawn with `alpha`: tangents can be made wherever the mesh
/// has texture coordinates (the engine computes normals for a mesh without them, nvf-assets
/// `nif_spawn::build_mesh`, and the shape has triangles, or it is not built), the alpha-tested
/// switch off (its default), no holes (a NIF's material has none when built).
pub fn gate_inputs(s: &Shape, alpha: NifAlpha) -> HeightInputs {
    HeightInputs {
        unlit: s.props.unlit,
        refract: s.props.refract,
        holes: false,
        alpha: alpha.class(),
        mask_switch: false,
        double_sided: s.props.double_sided,
        decal: s.props.decal,
        tangents: s.has_uv,
    }
}

/// The decision on a shape with slot 3 set. `alpha` is asked only for a shape with the flag;
/// `file` only for one that passes the gate, and says whether the height file loads: `None`
/// missing, `Some(Err)` refused by the loader. Mirrors the order of nvf-assets
/// `nif_spawn::shape_material_inner` (the slot, skin, eye or hair, texture coordinates, the
/// gate before tangents, then the gate with them) and `authored::apply_game_height` (drawn,
/// flat, not loaded). Skin, eye and hair come first: they hold whatever the switches and the
/// mesh, so a hair shape that is also blended is reported as `hair`.
pub fn game_height(s: &Shape, alpha: impl FnOnce() -> NifAlpha, file: impl FnOnce() -> Option<Result<(), String>>) -> GameHeight {
    let Some(slot) = game_height_slot(&s.props.textures, s.props.parallax, s.props.unlit) else { return GameHeight::NotAsked };
    if let Err(part) = game_height_part(s.props.skin, s.props.eye, s.props.hair) {
        return GameHeight::Flat(part.name());
    }
    if !s.has_uv {
        return GameHeight::Flat("no-texture-coordinates");
    }
    if let Err(why) = height_gate(&gate_inputs(s, alpha())) {
        return GameHeight::Flat(why.name());
    }
    match file() {
        None if slot.ends_with(|c: char| c.is_control() || c.is_whitespace()) => GameHeight::NotLoaded("missing", Some("the slot's path ends in a control or space character".into())),
        None => GameHeight::NotLoaded("missing", None),
        Some(Err(why)) => GameHeight::NotLoaded("does-not-load", Some(why)),
        Some(Ok(())) => GameHeight::Drawn,
    }
}

/// One texture of the pack outside `textures\pbr\`.
#[derive(Clone, Debug)]
struct TextureRow {
    path: String,
    /// With `--data`: in the game's archives.
    in_game: Option<bool>,
    /// The roles judged: those the pack's NIFs give it, else its name's.
    roles: Vec<Role>,
    /// The roles came from the pack's NIFs.
    named: bool,
    header: Option<Header>,
    loads: Loads,
}

/// One shape with slot 3 set.
#[derive(Clone, Debug)]
struct HeightRow {
    nif: String,
    shape: String,
    height: String,
    diffuse: String,
    verdict: GameHeight,
}

/// One landscape diffuse.
#[derive(Clone, Debug)]
struct GroundRow {
    path: String,
    in_game: Option<bool>,
    /// `authored-set` when an authored set covers it, else the [`GroundAlpha`] verdict.
    verdict: String,
    detail: Option<String>,
}

/// The survey's findings.
pub struct Survey {
    folders: Vec<String>,
    archives: Vec<String>,
    broken_archives: Vec<String>,
    warnings: Vec<String>,
    data: Option<String>,
    nifs: usize,
    nif_errors: Vec<(String, String)>,
    shapes: usize,
    textures: Vec<TextureRow>,
    /// Files under `textures\` (outside `textures\pbr\`) that are not DDS and that no NIF of
    /// the pack names: UI fonts, source images, readmes. Not textures the loader is asked for,
    /// so neither loaded nor refused.
    other_files: Vec<String>,
    heights: Vec<HeightRow>,
    ground: Vec<GroundRow>,
    authored: Option<(pbr_check::PackCheck, Vec<(String, String)>)>,
    unread: BTreeMap<String, Vec<String>>,
    /// The ground diffuses were told by the LTEX records (`ltex`) or by folder (`folder`).
    ground_by: &'static str,
    ltex_diffuses: Option<usize>,
    plugins: Vec<String>,
    plugins_dropped: Vec<String>,
}

/// Survey the mounted pack (`m`) with the NIF `schema`.
pub fn survey(m: &Mounts, schema: &Schema) -> Survey {
    let pack = &m.pack;
    let game = m.game.as_ref();
    let all = pack.paths(|k| k.starts_with("textures\\") || k.starts_with("meshes\\"));
    let nif_paths: Vec<&String> = all.iter().filter(|k| k.starts_with("meshes\\") && k.ends_with(".nif")).collect();
    let texture_paths: Vec<&String> = all.iter().filter(|k| k.starts_with("textures\\")).collect();
    let in_game = |p: &str| m.game_archived.as_ref().map(|g| g.contains(p));
    let exists = |p: &str| pack.exists(p) || game.is_some_and(|g| g.exists(p));

    // The NIFs, one at a time per worker; only their shapes are kept.
    let parsed: Vec<(String, Result<Vec<Shape>, String>)> = nif_paths
        .par_iter()
        .map(|p| {
            let shapes = match whole(pack, p) {
                Some(bytes) => nif_shapes(&bytes, schema),
                None => Err("cannot be read".to_string()),
            };
            ((*p).clone(), shapes)
        })
        .collect();
    let mut nif_errors = Vec::new();
    // Every texture a pack NIF reads, with the roles it is read in.
    let mut refs: BTreeMap<String, BTreeSet<Role>> = BTreeMap::new();
    let mut shapes = 0;
    let mut heights = Vec::new();
    // Per diffuse: every texel opaque (asked for blended shapes only); per height file: loads.
    let mut opaque: HashMap<String, bool> = HashMap::new();
    let mut loads: HashMap<String, Option<Result<(), String>>> = HashMap::new();
    for (nif, result) in parsed {
        let list = match result {
            Ok(l) => l,
            Err(e) => {
                nif_errors.push((nif, e));
                continue;
            }
        };
        for s in list {
            shapes += 1;
            for (path, role) in shape_reads(&s.props) {
                refs.entry(path).or_default().insert(role);
            }
            let Some(slot3) = s.props.textures.get(3).filter(|t| !t.is_empty()) else { continue };
            let height = fnv_vfs::texture_path(slot3);
            let diffuse = s.props.textures.first().filter(|t| !t.is_empty()).map(|d| fnv_vfs::texture_path(d)).unwrap_or_default();
            let verdict = game_height(
                &s,
                || {
                    shape_alpha(&s, || {
                        *opaque.entry(diffuse.clone()).or_insert_with(|| {
                            let bytes = whole(pack, &diffuse).or_else(|| game.and_then(|g| whole(g, &diffuse)));
                            bytes.and_then(|b| fnv_dds::alpha_all_opaque(&b)).unwrap_or(false)
                        })
                    })
                },
                || {
                    loads
                        .entry(height.clone())
                        .or_insert_with(|| {
                            if pack.exists(&height) {
                                Some(match head(pack, &height, pbr_check::DDS_HEAD_LEN) {
                                    None => Err("cannot be read".to_string()),
                                    Some((h, len)) => match load_check(&h, len, &[Role::Linear]).1 {
                                        Loads::No(why) => Err(why),
                                        _ => Ok(()),
                                    },
                                })
                            } else {
                                // A game file is taken to load: the game's own do.
                                exists(&height).then_some(Ok(()))
                            }
                        })
                        .clone()
                },
            );
            heights.push(HeightRow { nif: nif.clone(), shape: s.name.clone(), height, diffuse, verdict });
        }
    }

    // The authored sets: the pack's index, `pbr check` over its files.
    let pbr_paths: Vec<&String> = texture_paths.iter().copied().filter(|k| k.starts_with(PBR_DIR)).collect();
    let index = PbrIndex::build(pbr_paths.iter().map(|s| s.as_str()));
    let authored = (!pbr_paths.is_empty()).then(|| {
        let mut orm_refused = Vec::new();
        let inputs: Vec<(String, Vec<u8>, u64)> = pbr_paths
            .iter()
            .map(|p| {
                let (h, len) = match pbr_check::head_len(p) {
                    Some(n) => head(pack, p, n).unwrap_or_default(),
                    None => whole(pack, p)
                        .map(|b| {
                            let l = b.len() as u64;
                            (b, l)
                        })
                        .unwrap_or_default(),
                };
                if classify(p).is_some_and(|(_, m)| m == Member::Orm) {
                    if let Some(why) = DdsHeader::parse(&h).ok().and_then(|hd| hd.format().ok()).and_then(fnv_pbr::orm_refusal) {
                        orm_refused.push(((*p).clone(), why));
                    }
                }
                ((*p).clone(), h, len)
            })
            .collect();
        (pbr_check::check_pack(inputs), orm_refused)
    });

    // Landscape diffuses: those the LTEX records name, when they were read; else by folder:
    // under textures\landscape\ (not its LOD folder), no map suffix, named by no pack NIF
    // (those are object textures: rocks, rubble).
    let ground_paths: Vec<&String> = texture_paths
        .iter()
        .copied()
        .filter(|p| match &m.ground_list {
            Some(list) => list.contains(p.as_str()),
            None => p.starts_with(LANDSCAPE_DIR) && !p.starts_with(LANDSCAPE_LOD_DIR) && suffix_of(p) == "(none)" && !refs.contains_key(p.as_str()),
        })
        .collect();
    let ground_set: BTreeSet<String> = ground_paths.iter().map(|p| (*p).clone()).collect();
    let ground: Vec<GroundRow> = ground_paths
        .par_iter()
        .map(|p| {
            let (verdict, detail) = if index.lookup(p).is_some() {
                ("authored-set".to_string(), Some("an authored set covers this layer, so its alpha is not read".to_string()))
            } else {
                match whole(pack, p).map(|b| ground_alpha(&b)) {
                    None => ("unreadable".to_string(), Some("cannot be read".to_string())),
                    Some(g) => {
                        let detail = match &g {
                            GroundAlpha::Height { least, most, level } => Some(format!("alpha {least}..{most} on level {level}")),
                            GroundAlpha::Flat { least, most } => Some(format!("alpha {least}..{most}, less than {} apart", fnv_pbr::ground::ALPHA_HEIGHT_RANGE)),
                            GroundAlpha::Refused(why) => Some(why.clone()),
                            _ => None,
                        };
                        (g.name().to_string(), detail)
                    }
                }
            };
            GroundRow { path: (*p).clone(), in_game: in_game(p), verdict, detail }
        })
        .collect();

    // Files outside textures\pbr\ that are not DDS and that no pack NIF names are not asked
    // of the texture loader (fonts, source images, readmes): listed apart, not refused.
    let is_other = |p: &str| !p.ends_with(".dds") && !refs.contains_key(p);
    let other_files: Vec<String> = texture_paths.iter().filter(|p| !p.starts_with(PBR_DIR) && is_other(p)).map(|p| (*p).clone()).collect();
    // Every other file outside textures\pbr\: its roles and whether it loads in them.
    let textures: Vec<TextureRow> = texture_paths
        .par_iter()
        .filter(|p| !p.starts_with(PBR_DIR) && !is_other(p))
        .map(|p| {
            let named = refs.get(p.as_str());
            let mut roles: Vec<Role> = named.map(|r| r.iter().copied().collect()).unwrap_or_else(|| Role::by_name(p).into_iter().collect());
            if named.is_none() && ground_set.contains(p.as_str()) {
                roles = vec![Role::Colour];
            }
            let (header, loads) = if p.ends_with(".dds") {
                match head(pack, p, pbr_check::DDS_HEAD_LEN) {
                    Some((h, len)) => load_check(&h, len, &roles),
                    None => (None, Loads::No("cannot be read".to_string())),
                }
            } else {
                (None, Loads::No("not a DDS file, named by a NIF (the engine loads DDS textures only)".to_string()))
            };
            TextureRow { path: (*p).clone(), in_game: in_game(p), roles, named: named.is_some(), header, loads }
        })
        .collect();

    // Files nothing reads.
    let mut unread: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in &texture_paths {
        let read = if p.starts_with(PBR_DIR) {
            match classify(p) {
                None | Some((_, Member::Albedo)) => false,
                Some((stem, _)) => index.get(&stem).is_some_and(|s| s.state() != SetState::Incomplete),
            }
        } else {
            refs.contains_key(p.as_str()) || in_game(p) == Some(true) || ground_set.contains(p.as_str())
        };
        if !read {
            unread.entry(suffix_of(p)).or_default().push((*p).clone());
        }
    }

    Survey {
        folders: m.folders.iter().map(|f| f.display().to_string()).collect(),
        archives: m.archives.iter().map(|(_, p)| p.display().to_string()).collect(),
        broken_archives: pack.broken_archives().iter().map(|(n, why)| format!("{n}: {why}")).collect(),
        warnings: m.warnings.clone(),
        data: game.map(|g| g.data_dir().display().to_string()),
        nifs: nif_paths.len(),
        nif_errors,
        shapes,
        textures,
        other_files,
        heights,
        ground,
        authored,
        unread,
        ground_by: if m.ground_list.is_some() { "ltex" } else { "folder" },
        ltex_diffuses: m.ground_list.as_ref().map(BTreeSet::len),
        plugins: m.plugins.clone(),
        plugins_dropped: m.plugins_dropped.clone(),
    }
}

/// An other file's extension as counted (`.png`, `.fnt`; `(no extension)`).
fn other_extension(path: &str) -> &str {
    let name = &path[path.rfind('\\').map_or(0, |i| i + 1)..];
    name.rfind('.').map_or("(no extension)", |i| &name[i..])
}

/// Counts by key, sorted by count (highest first), then key.
fn ranked<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for k in keys {
        *m.entry(k).or_default() += 1;
    }
    let mut v: Vec<(&str, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v
}

fn counts_json(v: &[(&str, usize)]) -> Value {
    Value::Object(v.iter().map(|(k, n)| (k.to_string(), json!(n))).collect::<Map<String, Value>>())
}

/// A path for the text report: its control characters escaped (a newline as `\n`), so a stray
/// one shows; backslashes stay as they are.
fn shown(p: &str) -> String {
    p.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

impl TextureRow {
    fn loads_json(&self) -> Value {
        match self.loads {
            Loads::Yes => json!(true),
            Loads::No(_) => json!(false),
            Loads::DependsOnSlot => Value::Null,
        }
    }

    fn why(&self) -> Option<&str> {
        match &self.loads {
            Loads::No(why) => Some(why),
            Loads::DependsOnSlot => Some("depends on the slot: BC4 loads only as linear data, BC5 never as a colour"),
            Loads::Yes => None,
        }
    }
}

impl Survey {
    fn replacers(&self) -> impl Iterator<Item = &TextureRow> {
        self.textures.iter().filter(|t| t.in_game == Some(true))
    }

    fn refused(&self) -> impl Iterator<Item = &TextureRow> {
        self.textures.iter().filter(|t| matches!(t.loads, Loads::No(_)))
    }

    /// The `fnv.pbr.survey/1` document.
    pub fn json(&self) -> Value {
        let texture = |t: &TextureRow| {
            let h = t.header.as_ref();
            json!({
                "path": t.path,
                "in_game": t.in_game,
                "roles": t.roles.iter().map(|r| r.name()).collect::<Vec<_>>(),
                "roles_from": if t.named { "nif" } else if t.roles.is_empty() { "none" } else { "name" },
                "loads": t.loads_json(),
                "why": t.why(),
                "format": h.map(|h| h.format.clone()),
                "width": h.map(|h| h.width),
                "height": h.map(|h| h.height),
                "levels": h.map(|h| h.levels),
                "cube": h.map(|h| h.cube),
            })
        };
        let refused: Vec<&str> = self.refused().filter_map(TextureRow::why).collect();
        let heights: Vec<Value> = self
            .heights
            .iter()
            .map(|h| {
                json!({
                    "nif": h.nif, "shape": h.shape, "height_map": h.height, "diffuse": h.diffuse,
                    "result": h.verdict.result(), "reason": h.verdict.reason(),
                    "detail": match &h.verdict { GameHeight::NotLoaded(_, d) => d.clone(), _ => None },
                })
            })
            .collect();
        let by = |r: &str| ranked(self.heights.iter().filter(|h| h.verdict.result() == r).map(|h| h.verdict.reason()));
        let ground: Vec<Value> = self.ground.iter().map(|g| json!({"path": g.path, "in_game": g.in_game, "result": g.verdict, "detail": g.detail})).collect();
        let authored = self.authored.as_ref().map(|(pack, orm)| {
            let doc = pack.json(json!(null));
            let codes = ranked(pack.findings().iter().map(|f| f.code));
            json!({
                "totals": doc["totals"],
                "findings_by_code": counts_json(&codes),
                "findings": doc["findings"],
                "engine_refuses_orm": orm.iter().map(|(p, why)| json!({"path": p, "why": why})).collect::<Vec<_>>(),
            })
        });
        let unread: Map<String, Value> = self
            .unread
            .iter()
            .map(|(k, v)| (k.clone(), json!({"count": v.len(), "examples": v.iter().take(JSON_EXAMPLES).collect::<Vec<_>>()})))
            .collect();
        json!({
            "schema": SCHEMA,
            "packs": self.folders,
            "archives": self.archives,
            "broken_archives": self.broken_archives,
            "warnings": self.warnings,
            "data": self.data,
            "nifs": {"total": self.nifs, "unreadable": self.nif_errors.len(), "errors": self.nif_errors.iter().map(|(p, e)| json!({"path": p, "error": e})).collect::<Vec<_>>(), "shapes": self.shapes},
            "textures": {
                "total": self.textures.len(),
                "replacers": self.data.as_ref().map(|_| self.replacers().count()),
                "replacers_refused": self.data.as_ref().map(|_| self.replacers().filter(|t| matches!(t.loads, Loads::No(_))).count()),
                "loads": self.textures.iter().filter(|t| t.loads == Loads::Yes).count(),
                "refused": refused.len(),
                "depends_on_slot": self.textures.iter().filter(|t| t.loads == Loads::DependsOnSlot).count(),
                "refused_by_reason": counts_json(&ranked(refused.into_iter())),
                "files": self.textures.iter().map(texture).collect::<Vec<_>>(),
            },
            "other_files": {
                "total": self.other_files.len(),
                "by_extension": counts_json(&ranked(self.other_files.iter().map(|p| other_extension(p)))),
                "files": self.other_files,
            },
            "game_heights": {
                "shapes": self.heights.len(),
                "drawn": self.heights.iter().filter(|h| h.verdict == GameHeight::Drawn).count(),
                "flat": counts_json(&by("flat")),
                "not_loaded": counts_json(&by("not-loaded")),
                "not_asked": self.heights.iter().filter(|h| h.verdict == GameHeight::NotAsked).count(),
                "nifs_drawing": self.heights.iter().filter(|h| h.verdict == GameHeight::Drawn).map(|h| h.nif.as_str()).collect::<BTreeSet<_>>().len(),
                "shapes_list": heights,
            },
            "ground": {
                "told_by": self.ground_by,
                "ltex_diffuses": self.ltex_diffuses,
                "plugins": self.plugins,
                "plugins_dropped": self.plugins_dropped,
                "diffuses": self.ground.len(),
                "heights": self.ground.iter().filter(|g| g.verdict == "height").count(),
                "by_result": counts_json(&ranked(self.ground.iter().map(|g| g.verdict.as_str()))),
                "files": ground,
            },
            "authored": authored,
            "unread": {"files": self.unread.values().map(Vec::len).sum::<usize>(), "by_suffix": unread},
        })
    }

    /// The text report: one block per group. Control characters in paths are escaped ([`shown`]).
    pub fn text(&self) -> String {
        use std::fmt::Write;
        let mut o = String::new();
        let examples = |v: &mut dyn Iterator<Item = String>| v.take(TEXT_EXAMPLES).collect::<Vec<_>>().join(", ");
        let _ = writeln!(o, "pbr survey: {} pack folder(s), {} archive(s); {} NIFs ({} unreadable), {} shapes; {} textures", self.folders.len(), self.archives.len(), self.nifs, self.nif_errors.len(), self.shapes, self.textures.len() + self.authored.as_ref().map_or(0, |(p, _)| p.files.len()));
        let _ = writeln!(o, "game data: {}", self.data.as_deref().unwrap_or("not given (--data): replacers and game files are not told apart"));
        for w in &self.warnings {
            let _ = writeln!(o, "warning: {w}");
        }
        for b in &self.broken_archives {
            let _ = writeln!(o, "warning: damaged archive (the engine refuses to start with it): {b}");
        }
        for (p, e) in self.nif_errors.iter().take(TEXT_EXAMPLES) {
            let _ = writeln!(o, "warning: NIF not read: {}: {e}", shown(p));
        }

        let _ = writeln!(o, "\n1. Textures outside textures\\pbr\\ (does the engine's loader take them, in the roles the pack's NIFs give them)");
        let loads = self.textures.iter().filter(|t| t.loads == Loads::Yes).count();
        let depends = self.textures.iter().filter(|t| t.loads == Loads::DependsOnSlot).count();
        if self.data.is_some() {
            let r: Vec<&TextureRow> = self.replacers().collect();
            let _ = writeln!(o, "   replacers of the game's textures (in its archives): {} ({} load, {} refused); new paths: {}", r.len(), r.iter().filter(|t| t.loads == Loads::Yes).count(), r.iter().filter(|t| matches!(t.loads, Loads::No(_))).count(), self.textures.len() - r.len());
        }
        let _ = writeln!(o, "   all: {} ({loads} load, {} refused, {depends} depend on the slot that names them)", self.textures.len(), self.refused().count());
        for (why, n) in ranked(self.refused().filter_map(TextureRow::why)) {
            let ex = examples(&mut self.refused().filter(|t| t.why() == Some(why)).map(|t| shown(&t.path)));
            let _ = writeln!(o, "   refused {n:>5}  {why}  e.g. {ex}");
        }
        if !self.other_files.is_empty() {
            let by: Vec<String> = ranked(self.other_files.iter().map(|p| other_extension(p))).iter().map(|(e, n)| format!("{e} {n}")).collect();
            let ex = examples(&mut self.other_files.iter().map(|p| shown(p)));
            let _ = writeln!(o, "   other files, not DDS and named by no pack NIF (fonts, source images, readmes; not judged): {} ({})  e.g. {ex}", self.other_files.len(), by.join(", "));
        }

        let _ = writeln!(o, "\n2. Game height maps (texture-set slot 3) per NIF shape");
        let drawn = self.heights.iter().filter(|h| h.verdict == GameHeight::Drawn).count();
        let nifs_drawing = self.heights.iter().filter(|h| h.verdict == GameHeight::Drawn).map(|h| h.nif.as_str()).collect::<BTreeSet<_>>().len();
        let _ = writeln!(o, "   shapes with slot 3: {}; drawn {drawn} (in {nifs_drawing} NIFs)", self.heights.len());
        for r in ["flat", "not-loaded", "not-asked"] {
            for (why, n) in ranked(self.heights.iter().filter(|h| h.verdict.result() == r).map(|h| h.verdict.reason())) {
                let ex = examples(&mut self.heights.iter().filter(|h| h.verdict.result() == r && h.verdict.reason() == why).map(|h| match &h.verdict {
                    GameHeight::NotLoaded(..) => format!("{} [{}] {}", shown(&h.nif), shown(&h.shape), shown(&h.height)),
                    _ => format!("{} [{}]", shown(&h.nif), shown(&h.shape)),
                }));
                let _ = writeln!(o, "   {r:<10} {n:>5}  {why}  e.g. {ex}");
            }
        }

        match self.ltex_diffuses {
            Some(n) => {
                let _ = writeln!(o, "\n3. Ground packs: the pack's textures among the {n} landscape diffuses the LTEX records of {} plugin(s) name", self.plugins.len());
            }
            None => {
                let _ = writeln!(o, "\n3. Ground packs: landscape diffuses told by folder (textures\\landscape\\, not lod\\, no map suffix, no pack NIF names them; --data with a master reads the LTEX records instead)");
            }
        }
        for d in self.plugins_dropped.iter().take(TEXT_EXAMPLES) {
            let _ = writeln!(o, "   plugin left out: {d}");
        }
        let ground_heights = self.ground.iter().filter(|g| g.verdict == "height").count();
        // With terrain anti-tiling on too since #7343 (engine terrain.rs `alpha_heights_wanted`;
        // #5135 had them not loaded there, and this report said so).
        let _ = writeln!(o, "   diffuses: {}; alpha read as terrain height (Terrain parallax and Authored materials on): {ground_heights}", self.ground.len());
        for (v, n) in ranked(self.ground.iter().map(|g| g.verdict.as_str())) {
            let ex = examples(&mut self.ground.iter().filter(|g| g.verdict == v).map(|g| shown(&g.path)));
            let _ = writeln!(o, "   {v:<16} {n:>5}  e.g. {ex}");
        }

        let _ = writeln!(o, "\n4. Authored sets (textures\\pbr\\)");
        match &self.authored {
            None => {
                let _ = writeln!(o, "   none");
            }
            Some((pack, orm)) => {
                let c = pack.index.counts();
                let _ = writeln!(o, "   sets: {} ({} authored, {} height only, {} incomplete); files {}; pbr check: {} errors, {} warnings", c.sets, c.authored, c.height_only, c.incomplete, pack.files.len(), pack.errors(), pack.warnings());
                for (code, n) in ranked(pack.findings().iter().map(|f| f.code)) {
                    let ex = examples(&mut pack.findings().iter().filter(|f| f.code == code).map(|f| shown(&f.path)));
                    let _ = writeln!(o, "   {code:<26} {n:>5}  e.g. {ex}");
                }
                if !orm.is_empty() {
                    let _ = writeln!(o, "   _orm the engine refuses: {}  e.g. {}", orm.len(), examples(&mut orm.iter().map(|(p, w)| format!("{} {w}", shown(p)))));
                }
            }
        }

        let _ = writeln!(o, "\n5. Files nothing reads (no pack NIF names them{}; not a ground diffuse; not a member of an active set)", if self.data.is_some() { ", not in the game's archives" } else { "" });
        let total: usize = self.unread.values().map(Vec::len).sum();
        let _ = writeln!(o, "   files: {total}");
        let mut by: Vec<(&String, &Vec<String>)> = self.unread.iter().collect();
        by.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
        for (suffix, v) in by {
            let _ = writeln!(o, "   {suffix:<16} {:>5}  e.g. {}", v.len(), examples(&mut v.iter().map(|p| shown(p))));
        }
        o
    }
}

#[cfg(test)]
#[path = "pbr_survey_tests.rs"]
mod tests;
