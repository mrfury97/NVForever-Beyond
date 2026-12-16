//! `pbr survey` on packs written by the tests: NIFs built in code (20.2.0.7, user version 11,
//! BS version 34, the layout of `crates/fnv-nif/tests/synthetic.rs` and `schemas/nif`), DDS
//! headers and blocks built in code, archives written with fnv-bsa. No game data, no file of
//! any mod.

use super::*;
use crate::pbr_check::dx10_dds;

fn schema() -> Schema {
    Schema::load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap()
}

fn esm_schema() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")
}

/// A test's temporary folder, removed when the test ends.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fresh(tag: &str) -> Temp {
    let root = std::env::temp_dir().join(format!("nvf-fnvtool-survey-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Temp(root)
}

fn put(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// An archive at `dir\name` holding `files` (game path with `\`, contents), uncompressed.
fn archive(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) {
    use fnv_bsa::{encode_block, flags, write_archive, WriteFile, WriteFolder};
    let mut folders: Vec<WriteFolder> = Vec::new();
    for (path, bytes) in files {
        let (folder, file) = path.rsplit_once('\\').unwrap();
        let f = WriteFile { name: file.as_bytes().to_vec(), size_flag_bits: 0, data: encode_block(bytes, false, None) };
        match folders.iter_mut().find(|w| w.name == folder.as_bytes()) {
            Some(w) => w.files.push(f),
            None => folders.push(WriteFolder { name: folder.as_bytes().to_vec(), files: vec![f] }),
        }
    }
    let mut out = Vec::new();
    write_archive(&mut out, flags::DIR_NAMES | flags::FILE_NAMES, 0x3, 0, &folders).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), out).unwrap();
}

// --- DDS files [documented: Microsoft, "DDS_HEADER", "DDS_HEADER_DXT10", "Block Compression"].

/// A legacy DDS of one level with FourCC `fourcc`, `w`×`h`, then `payload`.
fn legacy(fourcc: &[u8; 4], w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (at, v) in [(4usize, 124u32), (8, 0x1007), (12, h), (16, w), (28, 1), (76, 32), (80, 4), (108, 0x1000)] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[84..88].copy_from_slice(fourcc);
    b.extend_from_slice(payload);
    b
}

/// A DXT1 cube map of 4×4 faces (DDS caps2 0xFE00: six faces).
fn cube() -> Vec<u8> {
    let mut c = legacy(b"DXT1", 4, 4, &[0x55; 6 * 8]);
    c[112..116].copy_from_slice(&0xFE00u32.to_le_bytes());
    c
}

/// An opaque DXT1 of 4×4 (colour 0 above colour 1).
fn dxt1() -> Vec<u8> {
    legacy(b"DXT1", 4, 4, &[0xFF, 0xFF, 0, 0, 0, 0, 0, 0])
}

/// A DXT5 of 4×4 whose alpha endpoints are `a0`, `a1`: every texel on `a0`, the last on `a1`.
fn dxt5(a0: u8, a1: u8) -> Vec<u8> {
    let mut blk = [0u8; 16];
    blk[0] = a0;
    blk[1] = a1;
    blk[7] = 0b0010_0000;
    legacy(b"DXT5", 4, 4, &blk)
}

const BC4_UNORM: u32 = 80;
const BC5_UNORM: u32 = 83;

// --- NIF files.

fn words(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}

fn nif(blocks: &[(&str, Vec<u8>)], strings: &[&str]) -> Vec<u8> {
    fn string(out: &mut Vec<u8>, s: &str) {
        words(out, &[s.len() as u32]);
        out.extend(s.as_bytes());
    }
    let mut out = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    words(&mut out, &[0x1402_0007]);
    out.push(1);
    words(&mut out, &[11, blocks.len() as u32, 34]);
    out.extend([1, 0, 1, 0, 1, 0]);
    let mut types: Vec<&str> = vec![];
    for (kind, _) in blocks {
        if !types.contains(kind) {
            types.push(kind);
        }
    }
    out.extend((types.len() as u16).to_le_bytes());
    for kind in &types {
        string(&mut out, kind);
    }
    for (kind, _) in blocks {
        out.extend((types.iter().position(|t| t == kind).unwrap() as u16).to_le_bytes());
    }
    for (_, block) in blocks {
        words(&mut out, &[block.len() as u32]);
    }
    words(&mut out, &[strings.len() as u32, strings.iter().map(|s| s.len()).max().unwrap_or(0) as u32]);
    for s in strings {
        string(&mut out, s);
    }
    words(&mut out, &[0]);
    for (_, block) in blocks {
        out.extend(block);
    }
    words(&mut out, &[1, 0]);
    out
}

/// NiAVObject fields: name (string index), no extra data or controller, flags 14, identity
/// transform, these properties, no collision.
fn av_object(name: u32, properties: &[u32]) -> Vec<u8> {
    let mut out = vec![];
    words(&mut out, &[name, 0, u32::MAX, 14]);
    floats(&mut out, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    words(&mut out, &[properties.len() as u32]);
    words(&mut out, properties);
    words(&mut out, &[u32::MAX]);
    out
}

fn node(children: &[u32]) -> Vec<u8> {
    let mut out = av_object(0, &[]);
    words(&mut out, &[children.len() as u32]);
    words(&mut out, children);
    words(&mut out, &[0]);
    out
}

fn strips(properties: &[u32], data: u32) -> Vec<u8> {
    let mut out = av_object(1, properties);
    words(&mut out, &[data, u32::MAX, 0, u32::MAX]);
    out.push(0);
    out
}

/// A square of one strip, with texture coordinates and normals as asked.
fn strips_data(uv: bool, normals: bool) -> Vec<u8> {
    let mut out = vec![];
    words(&mut out, &[0]);
    out.extend(4u16.to_le_bytes());
    out.extend([0, 0, 1]);
    floats(&mut out, &[0.0, 0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 100.0, 0.0, 100.0, 100.0, 0.0]);
    out.extend(u16::from(uv).to_le_bytes());
    out.push(u8::from(normals));
    if normals {
        floats(&mut out, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    }
    floats(&mut out, &[50.0, 50.0, 0.0, 71.0]);
    out.push(0);
    if uv {
        floats(&mut out, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    }
    out.extend(0u16.to_le_bytes());
    words(&mut out, &[u32::MAX]);
    for v in [2u16, 1, 4] {
        out.extend(v.to_le_bytes());
    }
    out.push(1);
    for v in [0u16, 1, 2, 3] {
        out.extend(v.to_le_bytes());
    }
    out
}

/// BSShaderPPLightingProperty of this shader type with these shader flags and its texture set
/// at block `set`.
fn lit_shader(shader_type: u32, flags: u32, set: u32) -> Vec<u8> {
    let mut out = vec![];
    words(&mut out, &[u32::MAX, 0, u32::MAX]);
    out.extend(1u16.to_le_bytes());
    words(&mut out, &[shader_type, flags, 0]);
    floats(&mut out, &[1.0]);
    words(&mut out, &[3, set]);
    floats(&mut out, &[0.0]);
    words(&mut out, &[0]);
    floats(&mut out, &[4.0, 1.0]);
    out
}

fn texture_set(paths: &[&str]) -> Vec<u8> {
    let mut out = vec![];
    words(&mut out, &[paths.len() as u32]);
    for p in paths {
        words(&mut out, &[p.len() as u32]);
        out.extend(p.as_bytes());
    }
    out
}

/// NiAlphaProperty with these flags and threshold.
fn alpha_property(flags: u16, threshold: u8) -> (&'static str, Vec<u8>) {
    let mut out = vec![];
    words(&mut out, &[u32::MAX, 0, u32::MAX]);
    out.extend(flags.to_le_bytes());
    out.push(threshold);
    ("NiAlphaProperty", out)
}

/// NiStencilProperty (20.1.0.3+ layout) drawing both faces.
fn both_faces() -> (&'static str, Vec<u8>) {
    let mut out = vec![];
    words(&mut out, &[u32::MAX, 0, u32::MAX]);
    out.extend((3u16 << 10).to_le_bytes());
    words(&mut out, &[0, u32::MAX]);
    ("NiStencilProperty", out)
}

/// A model of one shape: a lit shader with `flags` and texture set `slots`, the `extra`
/// properties, and a square with texture coordinates and normals as asked.
fn model(flags: u32, slots: &[&str], extra: &[(&'static str, Vec<u8>)], uv: bool, normals: bool) -> Vec<u8> {
    model_typed(1, flags, slots, extra, uv, normals)
}

/// [`model`] with a lit shader of `shader_type` (14 is the skin shader).
fn model_typed(shader_type: u32, flags: u32, slots: &[&str], extra: &[(&'static str, Vec<u8>)], uv: bool, normals: bool) -> Vec<u8> {
    let n = extra.len() as u32;
    let mut props = vec![2u32];
    props.extend((0..n).map(|i| 4 + i));
    let mut blocks: Vec<(&str, Vec<u8>)> = vec![
        ("BSFadeNode", node(&[1])),
        ("NiTriStrips", strips(&props, 4 + n)),
        ("BSShaderPPLightingProperty", lit_shader(shader_type, flags, 3)),
        ("BSShaderTextureSet", texture_set(slots)),
    ];
    blocks.extend(extra.iter().cloned());
    blocks.push(("NiTriStripsData", strips_data(uv, normals)));
    nif(&blocks, &["Root", "Shape"])
}

const PARALLAX: u32 = 1 << 11;

/// A model whose one shape names only `diffuse` in slot 0 (no slot 3).
fn plain(diffuse: &str) -> Vec<u8> {
    model(0, &[diffuse, "", "", ""], &[], true, true)
}

/// The fixture pack, its archive, and a Data folder with one archive of "game" files.
fn fixture(tag: &str) -> (Temp, PathBuf, PathBuf) {
    let root = fresh(tag);
    let (pack, data) = (root.0.join("pack"), root.0.join("Data"));
    fixture_in(&pack, &data);
    (root, pack, data)
}

/// The fixture's files written into `pack` and `data` (which may be one folder).
fn fixture_in(pack: &Path, data: &Path) {
    let slots = |d: &str, h: &str| [format!(r"textures\t\{d}.dds"), format!(r"textures\t\{d}_n.dds"), String::new(), h.to_string()];
    let m = |name: &str, flags: u32, s: [String; 4], extra: &[(&'static str, Vec<u8>)], uv: bool, normals: bool| {
        let refs: Vec<&str> = s.iter().map(String::as_str).collect();
        put(pack, &format!("meshes/t/{name}.nif"), &model(flags, &refs, extra, uv, normals));
    };
    let p = r"textures\t\rock_p.dds";
    m("opaque", PARALLAX, slots("rock", p), &[], true, true);
    m("blended", PARALLAX, slots("glass", p), &[alpha_property(0x10ED, 0)], true, true);
    m("blendopaque", PARALLAX, slots("rock", p), &[alpha_property(0x10ED, 0)], true, true);
    m("tested", PARALLAX, slots("rock", p), &[alpha_property(0x12EC, 128)], true, true);
    m("twosided", PARALLAX, slots("rock", p), &[both_faces()], true, true);
    m("decal", PARALLAX | 1 << 26, slots("rock", p), &[], true, true);
    m("refract", PARALLAX | 1 << 15, slots("rock", p), &[], true, true);
    m("nonormals", PARALLAX, slots("rock", p), &[], true, false);
    m("nouv", PARALLAX, slots("rock", p), &[], false, true);
    m("gone", PARALLAX, slots("rock", r"textures\t\gone_p.dds"), &[], true, true);
    m("cut", PARALLAX, slots("rock", r"textures\t\cut_p.dds"), &[], true, true);
    m("noflag", 0, slots("rock", r"textures\t\noflag_p.dds"), &[], true, true);
    m("gameheight", PARALLAX, slots("rock", r"textures\t\vanilla_p.dds"), &[], true, true);
    // Skin (shader type 14, with the face-gen flag), an eye (flag 17) and hair (flag 18, here
    // alpha-tested too) never take the game's height map (#5134).
    let refs = slots("rock", p);
    let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
    put(pack, "meshes/t/skin.nif", &model_typed(fnv_pbr::shape::SHADER_SKIN as u32, PARALLAX | 1 << 10, &refs, &[], true, true));
    m("eye", PARALLAX | 1 << 17, slots("rock", p), &[], true, true);
    m("hair", PARALLAX | 1 << 18, slots("rock", p), &[alpha_property(0x12EC, 128)], true, true);
    m("rubble", 0, [r"textures\landscape\rubble01.dds".into(), String::new(), String::new(), String::new()], &[], true, true);
    // A slot-3 path ending in a newline: found by neither the engine nor the survey.
    m("newline", PARALLAX, slots("rock", "textures\\t\\rock_p.dds\n"), &[], true, true);
    // A one-channel file and a cube map named as diffuses: refused in that role.
    put(pack, "meshes/t/bc4diffuse.nif", &plain(r"textures\t\onechannel.dds"));
    put(pack, "meshes/t/cubediffuse.nif", &plain(r"textures\t\cube.dds"));

    put(pack, "textures/t/rock.dds", &dxt1());
    put(pack, "textures/t/rock_n.dds", &dx10_dds(BC5_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/rock_p.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/glass.dds", &dxt5(0, 0));
    put(pack, "textures/t/cut_p.dds", &dx10_dds(BC4_UNORM, 8, 8, 4, -16));
    put(pack, "textures/t/noflag_p.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/loose_p.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/metal_rmaos.dds", &dxt1());
    put(pack, "textures/t/onechannel.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/bc4loose.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/t/cube.dds", &cube());
    put(pack, "textures/landscape/sand01.dds", &dxt5(200, 255));
    put(pack, "textures/landscape/gravel01.dds", &dxt5(200, 205));
    put(pack, "textures/landscape/dirt01.dds", &dxt1());
    put(pack, "textures/landscape/dirt01_n.dds", &dxt1());
    put(pack, "textures/landscape/rubble01.dds", &dxt1());
    put(pack, "textures/landscape/stone01.dds", &dxt5(0, 255));
    put(pack, "textures/landscape/lod/far01.dds", &dxt1());
    put(pack, "textures/pbr/landscape/stone01_p.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/pbr/t/crate_orm.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(pack, "textures/pbr/t/lonely_n.dds", &dx10_dds(BC5_UNORM, 4, 4, 3, 0));
    archive(pack, "Pack - Textures.bsa", &[(r"textures\t\fromarchive.dds", dxt1())]);

    archive(data, "Fallout - Textures.bsa", &[(r"textures\t\rock.dds", dxt1()), (r"textures\t\vanilla_p.dds", dx10_dds(BC4_UNORM, 4, 4, 3, 0))]);
}

fn reasons(v: &Value, nif: &str) -> (String, String) {
    let s = v["game_heights"]["shapes_list"].as_array().unwrap().iter().find(|s| s["nif"] == format!(r"meshes\t\{nif}.nif")).unwrap_or_else(|| panic!("{nif}"));
    (s["result"].as_str().unwrap().to_string(), s["reason"].as_str().unwrap().to_string())
}

#[test]
fn a_fixture_pack_reports_every_group() {
    let (_temp, pack, data) = fixture("all");
    let m = mount(std::slice::from_ref(&pack), Some(&data), Some(&esm_schema())).unwrap();
    let s = survey(&m, &schema());
    let v = s.json();
    assert_eq!(v["schema"], SCHEMA);
    assert_eq!(v["warnings"], json!([]));
    assert_eq!(v["nifs"]["total"], 20);
    assert_eq!(v["nifs"]["unreadable"], 0, "{}", v["nifs"]["errors"]);

    // 2. Game height maps: one reason per fixture shape.
    for (nif, result, reason) in [
        ("opaque", "drawn", "drawn"),
        ("blended", "flat", "blended"),
        // Blended over a diffuse whose every texel is opaque: drawn opaque, so it may.
        ("blendopaque", "drawn", "drawn"),
        ("tested", "flat", "alpha-tested"),
        ("twosided", "flat", "double-sided"),
        ("decal", "flat", "decal"),
        ("refract", "flat", "other"),
        // No stored normals: the engine computes them, so tangents can be made.
        ("nonormals", "drawn", "drawn"),
        ("nouv", "flat", "no-texture-coordinates"),
        ("gone", "not-loaded", "missing"),
        ("cut", "not-loaded", "does-not-load"),
        ("noflag", "not-asked", "no-parallax-flag"),
        ("gameheight", "drawn", "drawn"),
        ("newline", "not-loaded", "missing"),
        // #5134: the engine never loads it on skin, eyes or hair, whatever else they are (the
        // hair shape is alpha-tested too, and named for its hair).
        ("skin", "flat", "skin"),
        ("eye", "flat", "eye"),
        ("hair", "flat", "hair"),
    ] {
        assert_eq!(reasons(&v, nif), (result.to_string(), reason.to_string()), "{nif}");
    }
    let gh = &v["game_heights"];
    assert_eq!(gh["shapes"], 17);
    assert_eq!(gh["drawn"], 4);
    let newline = gh["shapes_list"].as_array().unwrap().iter().find(|s| s["nif"] == r"meshes\t\newline.nif").unwrap();
    assert_eq!(newline["detail"], "the slot's path ends in a control or space character");
    assert_eq!(gh["not_asked"], 1);
    assert_eq!(gh["flat"]["blended"], 1);

    // 1. Textures: the replacer is told by the game's archive; the BC4 colour file and the
    // truncated height map are refused; the archive's file is read.
    let t = &v["textures"];
    assert_eq!(t["replacers"], 1);
    let file = |p: &str| t["files"].as_array().unwrap().iter().find(|f| f["path"] == p).unwrap_or_else(|| panic!("{p}")).clone();
    assert_eq!(file(r"textures\t\rock.dds")["in_game"], true);
    assert_eq!(file(r"textures\t\rock.dds")["loads"], true);
    assert_eq!(file(r"textures\t\fromarchive.dds")["loads"], true);
    assert_eq!(file(r"textures\t\fromarchive.dds")["in_game"], false);
    assert_eq!(file(r"textures\t\rock_n.dds")["loads"], true, "BC5 as a normal map");
    assert_eq!(file(r"textures\t\rock_n.dds")["roles"], json!(["normal"]), "the role of the slot that names it");
    assert_eq!(file(r"textures\t\onechannel.dds")["loads"], false, "BC4 named as a diffuse");
    assert!(file(r"textures\t\onechannel.dds")["why"].as_str().unwrap().starts_with("as colour: BC4"));
    assert_eq!(file(r"textures\t\cube.dds")["loads"], false, "a cube map in a flat slot");
    assert_eq!(file(r"textures\t\bc4loose.dds")["loads"], Value::Null, "BC4 that no NIF names: depends on the slot");
    assert_eq!(file(r"textures\t\bc4loose.dds")["roles_from"], "none");
    assert_eq!(file(r"textures\t\loose_p.dds")["roles_from"], "name");
    assert_eq!(file(r"textures\t\loose_p.dds")["loads"], true, "BC4 named `_p`: linear");
    assert_eq!(file(r"textures\t\cut_p.dds")["loads"], false, "truncated");

    // 3. Ground: the alpha read where it varies; the rubble texture a NIF names is not ground;
    // the LOD folder is not; an authored set wins.
    let g = &v["ground"];
    assert_eq!(g["told_by"], "folder", "no master in this Data");
    let ground: BTreeMap<String, String> = g["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap().to_string(), f["result"].as_str().unwrap().to_string())).collect();
    let want: BTreeMap<String, String> = [
        (r"textures\landscape\dirt01.dds", "no-alpha"),
        (r"textures\landscape\gravel01.dds", "flat"),
        (r"textures\landscape\sand01.dds", "height"),
        (r"textures\landscape\stone01.dds", "authored-set"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(ground, want);
    assert_eq!(g["heights"], 1);

    // 4. Authored sets: pbr check's findings, and the `_orm` the engine refuses too.
    let a = &v["authored"];
    assert_eq!(a["totals"]["sets"]["height_only"], 1);
    assert_eq!(a["totals"]["sets"]["incomplete"], 1);
    assert_eq!(a["findings_by_code"]["format-not-allowed"], 1);
    assert_eq!(a["engine_refuses_orm"][0]["path"], r"textures\pbr\t\crate_orm.dds");

    // 5. Unread: the `_p` beside no NIF, the one under a shape without the flag, the
    // `_rmaos`, the LOD texture, the incomplete set's `_n`; never a file something reads.
    let u = &v["unread"]["by_suffix"];
    let ex = |k: &str| u[k]["examples"].as_array().unwrap().iter().map(|e| e.as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ex("_p"), [r"textures\t\loose_p.dds", r"textures\t\noflag_p.dds"]);
    assert_eq!(ex("_rmaos"), [r"textures\t\metal_rmaos.dds"]);
    assert!(ex("(none)").contains(&r"textures\landscape\lod\far01.dds".to_string()));
    assert!(ex("_n").contains(&r"textures\pbr\t\lonely_n.dds".to_string()));
    assert!(ex("_n").contains(&r"textures\landscape\dirt01_n.dds".to_string()));
    let all: Vec<String> = u.as_object().unwrap().values().flat_map(|s| s["examples"].as_array().unwrap().iter().map(|e| e.as_str().unwrap().to_string())).collect();
    for read in [r"textures\t\rock_p.dds", r"textures\t\rock.dds", r"textures\landscape\sand01.dds", r"textures\pbr\landscape\stone01_p.dds"] {
        assert!(!all.contains(&read.to_string()), "{read} is read");
    }

    // The text report names each group, and shows a stray newline escaped.
    let text = s.text();
    assert!(text.contains(r"rock_p.dds\n"), "{text}");
    // A ground height found: since #7343 anti-tiling no longer keeps it from loading, so the
    // report has no such caveat (#5135 had one).
    assert!(text.contains("alpha read as terrain height (Terrain parallax and Authored materials on): 1"), "{text}");
    assert!(!text.contains("these heights are not loaded"), "{text}");
    for group in ["1. Textures", "2. Game height maps", "3. Ground packs", "4. Authored sets", "5. Files nothing reads"] {
        assert!(text.contains(group), "{group}\n{text}");
    }
}

/// Without `--data` nothing is told a replacer, a height map only the game has is missing, and
/// files that may be the game's are counted as unread (the report says so).
#[test]
fn without_game_data_the_game_files_are_unknown() {
    let (_temp, pack, _) = fixture("nodata");
    let m = mount(&[pack], None, None).unwrap();
    let v = survey(&m, &schema()).json();
    assert_eq!(v["data"], Value::Null);
    assert_eq!(v["textures"]["replacers"], Value::Null);
    assert_eq!(reasons(&v, "gameheight"), ("not-loaded".to_string(), "missing".to_string()));
    let t = v["textures"]["files"].as_array().unwrap();
    assert!(t.iter().all(|f| f["in_game"].is_null()));
}

/// Later folders lie over earlier ones: a second pack's loose file replaces the first's.
#[test]
fn later_folders_win() {
    let root = fresh("layers");
    let (a, b) = (root.0.join("a"), root.0.join("b"));
    put(&a, "textures/t/x.dds", &dx10_dds(BC4_UNORM, 4, 4, 3, 0));
    put(&b, "textures/t/x.dds", &dxt1());
    let m = mount(&[a, b], None, None).unwrap();
    let v = survey(&m, &schema()).json();
    assert_eq!(v["textures"]["files"][0]["loads"], true, "the second folder's DXT1 is read");
}

/// Files under `textures\` that are not DDS and that no NIF names (fonts, source images,
/// readmes) are listed apart, not counted as refused textures.
#[test]
fn files_that_are_not_dds_are_listed_apart() {
    let root = fresh("other");
    let pack = root.0.join("p");
    put(&pack, "textures/t/x.dds", &dxt1());
    put(&pack, "textures/fonts/glow.fnt", b"font");
    put(&pack, "textures/t/source.png", b"png");
    put(&pack, "textures/t/b.png", b"png");
    put(&pack, "textures/readme", b"text");
    let m = mount(&[pack], None, None).unwrap();
    let s = survey(&m, &schema());
    let v = s.json();
    assert_eq!(v["textures"]["total"], 1);
    assert_eq!(v["textures"]["refused"], 0);
    let o = &v["other_files"];
    assert_eq!(o["total"], 4);
    assert_eq!(o["by_extension"], json!({".png": 2, "(no extension)": 1, ".fnt": 1}));
    assert_eq!(o["files"][0], r"textures\fonts\glow.fnt");
    assert!(s.text().contains("other files, not DDS and named by no pack NIF"), "{}", s.text());
}

#[test]
fn suffixes_count_map_names_only() {
    assert_eq!(suffix_of(r"textures\a\rock_p.dds"), "_p");
    assert_eq!(suffix_of(r"textures\a\metal_RMAOS.dds"), "_rmaos");
    assert_eq!(suffix_of(r"textures\a\sand_01.dds"), "(none)");
    assert_eq!(suffix_of(r"textures\a\dirt01.dds"), "(none)");
    assert_eq!(suffix_of(r"textures\a\_p.dds"), "(none)", "no name before the suffix");
    assert_eq!(suffix_of(r"textures\a\long_toolong.dds"), "(none)");
    assert_eq!(suffix_of(r"textures\a\notes.txt"), ".txt");
    assert_eq!(Role::by_name(r"textures\a\rock_n.dds"), Some(Role::Normal));
    assert_eq!(Role::by_name(r"textures\a\rock_m.dds"), Some(Role::Linear));
    assert_eq!(Role::by_name(r"textures\a\rock_g.dds"), None);
    assert_eq!((Role::of_slot(0), Role::of_slot(1), Role::of_slot(3), Role::of_slot(4), Role::of_slot(5)), (Role::Colour, Role::Normal, Role::Linear, Role::Cube, Role::Linear));
}

#[test]
fn the_load_check_follows_the_loader() {
    let check = |b: &[u8], roles: &[Role]| load_check(b, b.len() as u64, roles).1;
    assert_eq!(check(&dxt1(), &[Role::Colour]), Loads::Yes);
    assert_eq!(check(&dx10_dds(BC4_UNORM, 4, 4, 3, 0), &[Role::Linear]), Loads::Yes);
    assert!(matches!(check(&dx10_dds(BC4_UNORM, 4, 4, 3, 0), &[Role::Normal]), Loads::No(_)));
    assert!(matches!(check(&dx10_dds(BC5_UNORM, 4, 4, 3, 0), &[Role::Colour]), Loads::No(_)));
    assert_eq!(check(&dx10_dds(BC5_UNORM, 4, 4, 3, 0), &[Role::Normal]), Loads::Yes);
    // Every role a file is named in is judged.
    assert!(matches!(check(&dx10_dds(BC5_UNORM, 4, 4, 3, 0), &[Role::Normal, Role::Colour]), Loads::No(_)));
    assert_eq!(check(&dx10_dds(BC4_UNORM, 4, 4, 3, 0), &[]), Loads::DependsOnSlot);
    assert_eq!(check(&dxt1(), &[]), Loads::Yes);
    match check(&dx10_dds(98, 6, 6, 1, 0), &[]) {
        Loads::No(why) => assert!(why.contains("BC7"), "BC7 off the block grid: refused in every role"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(check(&cube(), &[Role::Colour]), Loads::No(_)));
    assert_eq!(check(&cube(), &[Role::Cube]), Loads::Yes);
    // The head alone and the length judge as the whole file would.
    let truncated = dx10_dds(BC4_UNORM, 8, 8, 4, -16);
    assert!(matches!(load_check(&truncated[..148], truncated.len() as u64, &[Role::Linear]).1, Loads::No(_)));
    let whole = dx10_dds(BC4_UNORM, 8, 8, 4, 0);
    assert_eq!(load_check(&whole[..148], whole.len() as u64, &[Role::Linear]).1, Loads::Yes);
    assert!(matches!(load_check(b"not a dds", 9, &[Role::Colour]).1, Loads::No(_)));
    // Uncompressed 24-bit (`R8G8B8`), 5x3 with three levels of tight rows (45 + 6 + 3 bytes):
    // taken in every role, as the engine's loader takes it; a byte short is cut off.
    let mut rgb = vec![0u8; 128];
    rgb[..4].copy_from_slice(b"DDS ");
    for (at, v) in [(4usize, 124u32), (8, 0x2_1007), (12, 3), (16, 5), (28, 3), (76, 32), (80, 0x40), (88, 24), (92, 0xFF_0000), (96, 0xFF00), (100, 0xFF), (108, 0x1000)] {
        rgb[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    rgb.resize(128 + 54, 0x40);
    let (header, loads) = load_check(&rgb, rgb.len() as u64, &[Role::Colour, Role::Normal, Role::Linear]);
    assert_eq!((header.unwrap().format, loads), ("R8G8B8".to_string(), Loads::Yes));
    assert_eq!(check(&rgb, &[]), Loads::Yes);
    assert!(matches!(load_check(&rgb, rgb.len() as u64 - 1, &[Role::Colour]).1, Loads::No(_)));
    assert_eq!(fnv_pbr::orm_refusal(fnv_dds::Format::R8G8B8), None, "the survey lists no 24-bit `_orm` as refused");
    // The DX10 codes of the legacy uncompressed layouts load as those layouts (dds.md §6.2).
    for (code, name) in [(85, "B5G6R5_UNORM"), (86, "B5G5R5A1_UNORM"), (88, "B8G8R8X8_UNORM"), (93, "B8G8R8X8_UNORM_SRGB"), (115, "B4G4R4A4_UNORM")] {
        let (header, loads) = load_check(&dx10_dds(code, 5, 3, 3, 0), dx10_dds(code, 5, 3, 3, 0).len() as u64, &[Role::Colour, Role::Normal, Role::Linear]);
        assert_eq!((header.unwrap().format, loads), (name.to_string(), Loads::Yes), "dxgi {code}");
    }
}

/// A pack installed loose into Data (the surveyed folder is the Data folder): replacers are
/// the files in the game's archives only, the report warns, and the unread group still shows.
#[test]
fn a_pack_inside_data_is_judged_by_the_archives() {
    let root = fresh("inside");
    let data = root.0.join("Data");
    fixture_in(&data, &data);
    let m = mount(std::slice::from_ref(&data), Some(&data), None).unwrap();
    let v = survey(&m, &schema()).json();
    assert!(v["warnings"][0].as_str().unwrap().contains("inside the Data folder"), "{}", v["warnings"]);
    // rock.dds, and vanilla_p.dds read through the archive the folder also holds.
    assert_eq!(v["textures"]["replacers"], 2);
    assert!(v["unread"]["by_suffix"]["_p"]["count"].as_u64().unwrap() >= 1);
}

/// A master written here holding one TXST (`TX00` = `diffuse`) and one LTEX naming it
/// [documented: the record and group layouts, docs/spec-notes/esm.md].
fn master_with_ltex(dir: &Path, diffuse: &str) {
    use fnv_esm::raw::{write_subrecords, Subrecord};
    let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
    let record = |sig: &[u8; 4], fid: u32, subs: &[Subrecord]| {
        let payload = write_subrecords(subs);
        [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    };
    let group = |label: &[u8; 4], body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label[..], &0i32.to_le_bytes(), &[0; 8], body].concat();
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let tes4 = record(b"TES4", 0, &[sub(b"HEDR", hedr)]);
    let txst = record(b"TXST", 0x800, &[sub(b"EDID", b"SurveySand\0".to_vec()), sub(b"TX00", [diffuse.as_bytes(), &[0]].concat())]);
    let ltex = record(b"LTEX", 0x801, &[sub(b"EDID", b"SurveySandLand\0".to_vec()), sub(b"TNAM", 0x800u32.to_le_bytes().to_vec())]);
    let bytes = [tes4, group(b"TXST", &txst), group(b"LTEX", &ltex)].concat();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("FalloutNV.esm"), bytes).unwrap();
}

/// With a master in Data, the ground diffuses are the ones its LTEX records name (and the
/// default ground texture), not every file in the landscape folder.
#[test]
fn ltex_records_tell_the_ground_diffuses() {
    let (_temp, pack, data) = fixture("ltex");
    master_with_ltex(&data, r"landscape\sand01.dds");
    let m = mount(std::slice::from_ref(&pack), Some(&data), Some(&esm_schema())).unwrap();
    assert_eq!(m.plugins, ["FalloutNV.esm"]);
    let v = survey(&m, &schema()).json();
    let g = &v["ground"];
    assert_eq!(g["told_by"], "ltex");
    assert_eq!(g["ltex_diffuses"], 2, "the record's and the default ground texture");
    let files: Vec<(&str, &str)> = g["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["result"].as_str().unwrap())).collect();
    assert_eq!(files, [(r"textures\landscape\sand01.dds", "height")]);
    // The others in the folder are no layer: read by nothing.
    let none = v["unread"]["by_suffix"]["(none)"]["examples"].as_array().unwrap();
    assert!(none.iter().any(|e| e == r"textures\landscape\gravel01.dds"));
}
