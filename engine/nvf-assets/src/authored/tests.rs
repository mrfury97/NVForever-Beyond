//! Authored set lookup (#2981). Every file is generated here, in a folder of the test's own.

use super::*;
use crate::nif_spawn::{StoreTextures, TextureSource};
use crate::texture::TextureCache;
use bevy::render::render_resource::TextureFormat;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A legacy DDS file (FourCC `tag`) of one level.
pub(crate) fn legacy(tag: &[u8; 4], w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (at, v) in [(4, 124u32), (8, 0x1007), (12, h), (16, w), (28, 1), (76, 32), (80, 4), (108, 0x1000)] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[84..88].copy_from_slice(tag);
    b.extend_from_slice(payload);
    b
}

/// A DX10 DDS file (DXGI code `dxgi`, 2D, one array element) of one level.
pub(crate) fn dx10(dxgi: u32, w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = legacy(b"DX10", w, h, &[]);
    for v in [dxgi, 3, 0, 1, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(payload);
    b
}

/// A load order of generated files with authored sets (module notes of the cases below).
pub(crate) struct Pack {
    root: PathBuf,
    pub(crate) data: GameData,
}

impl Pack {
    pub(crate) fn new() -> Pack {
        let dxt1 = legacy(b"DXT1", 4, 4, &[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
        let files: Vec<(&str, Vec<u8>)> = vec![
            // A full set: an 8x8 BC7 `_orm` whose header says sRGB, an 8x4 BC5 `_n`, scalars.
            ("textures/walls/brick.dds", dxt1.clone()),
            ("textures/pbr/walls/brick_orm.dds", dx10(99, 8, 8, &[0; 64])),
            ("textures/pbr/walls/brick_n.dds", legacy(b"ATI2", 8, 4, &[0; 32])),
            ("textures/pbr/walls/brick.toml", b"roughness_scale = 0.5\nreflectance = 0.25\n".to_vec()),
            // `_orm` alone.
            ("textures/walls/nonormal.dds", dxt1.clone()),
            ("textures/pbr/walls/nonormal_orm.dds", dx10(98, 4, 4, &[0; 16])),
            // A set whose scalar file sets its metal gain.
            ("textures/walls/steel.dds", dxt1.clone()),
            ("textures/pbr/walls/steel_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/walls/steel.toml", b"metal_gain = 3\n".to_vec()),
            // Height only: no authored set.
            ("textures/walls/stone.dds", dxt1.clone()),
            ("textures/pbr/walls/stone_p.dds", legacy(b"BC4U", 4, 4, &[0; 8])),
            // An authored set with `_p` and a depth; a height-only set of depth 0; an
            // authored set whose `_p` is no DDS file.
            ("textures/walls/relief.dds", dxt1.clone()),
            ("textures/pbr/walls/relief_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/walls/relief_p.dds", dx10(80, 4, 4, &[255, 0, 0, 0, 0, 0, 0, 0])),
            ("textures/pbr/walls/relief.toml", b"parallax_depth = 0.05\n".to_vec()),
            ("textures/walls/flat.dds", dxt1.clone()),
            ("textures/pbr/walls/flat_p.dds", legacy(b"BC4U", 4, 4, &[0; 8])),
            ("textures/pbr/walls/flat.toml", b"parallax_depth = 0\n".to_vec()),
            ("textures/walls/brokenheight.dds", dxt1.clone()),
            ("textures/pbr/walls/brokenheight_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/walls/brokenheight_p.dds", b"not a dds".to_vec()),
            // Signed BC4 `_p`: refused, legacy FourCC and DX10 (BC4_SNORM, 81) alike.
            ("textures/walls/signed.dds", dxt1.clone()),
            ("textures/pbr/walls/signed_p.dds", legacy(b"BC4S", 4, 4, &[0; 8])),
            ("textures/walls/signedrelief.dds", dxt1.clone()),
            ("textures/pbr/walls/signedrelief_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/walls/signedrelief_p.dds", dx10(81, 4, 4, &[0; 8])),
            // A `_p` in a format no height map takes (unsigned BC5): refused too.
            ("textures/walls/twochannel.dds", dxt1.clone()),
            ("textures/pbr/walls/twochannel_p.dds", legacy(b"ATI2", 4, 4, &[0; 16])),
            // DXT3 `_p`, on the 4-texel grid (BC2 blocks) and off it (decoded to RGBA8 on the
            // CPU): refused alike, as `fnvtool pbr check` refuses DXT3; a DXT1 off the grid
            // (decoded the same way) is an allowed format but refused by its size, as the
            // validator refuses it, and so is an unsigned BC4 off the grid (6x6, decoded to R8
            // on the CPU); signed BC5: refused.
            ("textures/walls/dxt3.dds", dxt1.clone()),
            ("textures/pbr/walls/dxt3_p.dds", legacy(b"DXT3", 4, 4, &[0; 16])),
            ("textures/walls/odddxt3.dds", dxt1.clone()),
            ("textures/pbr/walls/odddxt3_p.dds", legacy(b"DXT3", 3, 3, &[0; 16])),
            ("textures/walls/odddxt1.dds", dxt1.clone()),
            ("textures/pbr/walls/odddxt1_p.dds", legacy(b"DXT1", 3, 3, &[0; 8])),
            ("textures/walls/oddbc4.dds", dxt1.clone()),
            ("textures/pbr/walls/oddbc4_p.dds", legacy(b"BC4U", 6, 6, &[0; 32])),
            ("textures/walls/signedtwo.dds", dxt1.clone()),
            ("textures/pbr/walls/signedtwo_p.dds", legacy(b"BC5S", 4, 4, &[0; 16])),
            // A first-person twin whose own set is height only, and the plain texture's set.
            ("textures/weapons/gun.dds", dxt1.clone()),
            ("textures/weapons/1stpersongun.dds", dxt1.clone()),
            ("textures/pbr/weapons/gun_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/weapons/1stpersongun_p.dds", legacy(b"BC4U", 4, 4, &[0; 8])),
            // An `_orm` that is no DDS file.
            ("textures/walls/bad.dds", dxt1.clone()),
            ("textures/pbr/walls/bad_orm.dds", b"not a dds".to_vec()),
            // A console folder: the member under `\xbox\` and another set's under `\pc\`.
            ("textures/walls/xbox/tile.dds", dxt1.clone()),
            ("textures/pbr/walls/xbox/tile_orm.dds", dx10(98, 4, 4, &[0; 16])),
            ("textures/pbr/walls/pc/tile_orm.dds", dxt1.clone()),
            // No set at all.
            ("textures/walls/plain.dds", dxt1),
        ];
        Pack::of(files)
    }

    /// A load order of these generated files alone.
    pub(crate) fn of(files: Vec<(&str, Vec<u8>)>) -> Pack {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("nvf-authored-{}-{stamp}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        for (rel, bytes) in files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(&root, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
        Pack { root, data }
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        // The folder is this test's own (a fresh name under the temp folder).
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_synchronous_source_loads_a_set_by_its_exact_member_paths() {
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let mut source = StoreTextures { textures: &mut cache, data: &pack.data, images: &mut images, formats: None };
    let key = source.resolve("Walls/Brick.dds");
    assert_eq!(key, r"textures\walls\brick.dds");
    let authored = |s: Option<PbrSet>| match s {
        Some(PbrSet::Authored(a)) => Some(a),
        _ => None,
    };
    let set = authored(source.pbr_set(&key)).expect("authored set");
    assert_eq!(set.stem, r"textures\pbr\walls\brick");
    assert_eq!(set.scalars, Scalars { parallax_depth: None, roughness_scale: Some(0.5), reflectance: Some(0.25), metal_gain: None });
    assert!(set.height.is_none(), "brick has no _p");
    if std::env::var_os(METAL_GAIN_ENV).is_none() {
        assert_eq!(set.metal_gain, fnv_pbr::DEFAULT_METAL_GAIN, "no metal_gain: the default");
    }
    let normal = set.normal.clone().expect("_n");
    let none = authored(source.pbr_set(&source.resolve("walls/nonormal.dds"))).expect("set without _n");
    assert!(none.normal.is_none());
    assert_eq!(none.scalars, Scalars::default());
    // Height only: the `_p` alone, at the default depth.
    let stone = source.pbr_set(&source.resolve("walls/stone.dds")).expect("height-only set");
    assert!(stone.authored().is_none(), "height only is no authored set");
    let stone_height = stone.height().cloned().expect("its height map");
    assert_eq!(
        (stone.stem(), stone_height.depth_scale, stone_height.method, stone_height.max_layers),
        (r"textures\pbr\walls\stone", fnv_pbr::DEFAULT_PARALLAX_DEPTH, parallax_method(), parallax_layers())
    );
    // An authored set with `_p` and a depth in its scalar file.
    let relief = authored(source.pbr_set(&source.resolve("walls/relief.dds"))).expect("authored set with _p");
    let relief_height = relief.height.clone().expect("_p");
    assert_eq!(relief_height.depth_scale, 0.05);
    // A depth of 0: no height map, so a height-only set is no set at all and its `_p` is not read.
    assert!(source.pbr_set(&source.resolve("walls/flat.dds")).is_none(), "depth 0: nothing to draw");
    // A `_p` that does not load: an authored set keeps the rest.
    let broken = authored(source.pbr_set(&source.resolve("walls/brokenheight.dds"))).expect("the _orm still applies");
    assert!(broken.height.is_none());
    // Signed BC4: a height-only set gives nothing; an authored one keeps the rest.
    assert!(source.pbr_set(&source.resolve("walls/signed.dds")).is_none(), "a signed _p is refused");
    let signed = authored(source.pbr_set(&source.resolve("walls/signedrelief.dds"))).expect("the _orm still applies");
    assert!(signed.height.is_none(), "a signed _p is refused");
    assert!(source.pbr_set(&source.resolve("walls/twochannel.dds")).is_none(), "a _p in no unsigned height format is refused");
    // The file's own format decides, as the validator's does: DXT3 on or off the block grid.
    assert!(source.pbr_set(&source.resolve("walls/dxt3.dds")).is_none(), "an aligned DXT3 _p (BC2) is refused");
    assert!(source.pbr_set(&source.resolve("walls/odddxt3.dds")).is_none(), "an odd-sized DXT3 _p is refused though it went up as Rgba8Unorm");
    // Off the 4-texel grid: refused by size, though the format is allowed and decodes on the
    // CPU (the validator's rule, `not-block-aligned`).
    assert!(source.pbr_set(&source.resolve("walls/odddxt1.dds")).is_none(), "an odd-sized DXT1 _p is refused by its size");
    assert!(source.pbr_set(&source.resolve("walls/oddbc4.dds")).is_none(), "a 6x6 BC4 _p is refused by its size");
    assert!(source.pbr_set(&source.resolve("walls/signedtwo.dds")).is_none(), "a signed BC5 _p is refused");
    assert!(source.pbr_set(&source.resolve("walls/plain.dds")).is_none());
    assert!(source.pbr_set(&source.resolve("walls/bad.dds")).is_none(), "an _orm that does not load leaves the shape legacy");
    let twin = source.pbr_set(&source.resolve("weapons/1stpersongun.dds")).expect("the twin's own height-only set");
    assert_eq!((twin.stem(), twin.authored().is_none()), (r"textures\pbr\weapons\1stpersongun", true), "a height-only twin wins the lookup: no authored set, not the plain one's");
    assert_eq!(source.pbr_set(&source.resolve("weapons/gun.dds")).map(|s| s.stem().to_string()).as_deref(), Some(r"textures\pbr\weapons\gun"));
    // The console folder: the member the index names, not the PC file `get` would choose.
    let xbox_key = source.resolve(r"walls\xbox\tile.dds");
    assert_eq!(xbox_key, r"textures\walls\xbox\tile.dds", "no PC diffuse: the key stays");
    let xbox = authored(source.pbr_set(&xbox_key)).expect("xbox set");
    let resolved = source.texture(r"textures\pbr\walls\xbox\tile_orm.dds", false).unwrap();
    // Every member is in place and in its role.
    let (orm, xbox_orm) = (set.orm.clone(), xbox.orm.clone());
    let warned: std::collections::HashSet<String> = cache.workers.authored.warned.lock().unwrap().iter().map(|(path, _)| path.clone()).collect();
    assert_eq!(images.get(&orm).unwrap().texture_descriptor.format, TextureFormat::Bc7RgbaUnorm, "linear, whatever the header says");
    assert_eq!(images.get(&orm).unwrap().size(), UVec2::new(8, 8));
    assert_eq!(images.get(&normal).unwrap().texture_descriptor.format, TextureFormat::Bc5RgUnorm);
    assert_eq!(images.get(&normal).unwrap().size(), UVec2::new(8, 4));
    assert_eq!(images.get(&xbox_orm).unwrap().texture_descriptor.format, TextureFormat::Bc7RgbaUnorm, "the \\xbox\\ member, exactly");
    assert_eq!(images.get(&resolved).unwrap().texture_descriptor.format, TextureFormat::Bc1RgbaUnorm, "the resolving load picks the PC file");
    assert!(warned.contains(r"textures\pbr\walls\brick_orm.dds"), "the _SRGB code is warned about: {warned:?}");
    assert!(warned.contains(r"textures\pbr\walls\bad_orm.dds"), "{warned:?}");
    assert!(!warned.contains(r"textures\pbr\walls\nonormal_orm.dds"));
    assert!(warned.contains(r"textures\pbr\walls\brokenheight_p.dds"), "{warned:?}");
    assert!(warned.contains(r"textures\pbr\walls\signed_p.dds") && warned.contains(r"textures\pbr\walls\signedrelief_p.dds"), "{warned:?}");
    assert!(signed_format(TextureFormat::Bc4RSnorm) && signed_format(TextureFormat::R8Snorm) && !signed_format(TextureFormat::Bc4RUnorm) && !signed_format(TextureFormat::R8Unorm));
    assert!(warned.contains(r"textures\pbr\walls\twochannel_p.dds"), "{warned:?}");
    for refused in ["dxt3", "odddxt3", "signedtwo"] {
        assert!(warned.contains(&format!(r"textures\pbr\walls\{refused}_p.dds")), "{refused}: {warned:?}");
    }
    for odd in ["odddxt1", "oddbc4"] {
        assert!(warned.contains(&format!(r"textures\pbr\walls\{odd}_p.dds")), "{odd}: one warning naming the file: {warned:?}");
    }
    // The size rule: each side a multiple of 4, as `fnvtool pbr check` wants.
    assert_eq!(height_size_refusal(4, 4), None);
    assert_eq!(height_size_refusal(512, 8), None);
    assert_eq!(height_size_refusal(3, 3).as_deref(), Some("is 3x3, a side not a multiple of 4"));
    assert_eq!(height_size_refusal(8, 6).as_deref(), Some("is 8x6, a side not a multiple of 4"));
    assert_eq!(height_size_refusal(6, 8).as_deref(), Some("is 6x8, a side not a multiple of 4"));
    // The refusal names the file's own format, signed BC5 as BC5, and judges by it.
    use fnv_dds::Format;
    assert_eq!(height_refusal(Some(Format::Bc5S), Some(TextureFormat::Bc5RgSnorm)), "is signed (BC5_SNORM); a height map is unsigned (0 low, 1 high)");
    assert_eq!(height_refusal(Some(Format::Bc4S), Some(TextureFormat::R8Snorm)), "is signed (BC4_SNORM); a height map is unsigned (0 low, 1 high)");
    assert_eq!(height_refusal(Some(Format::Dxt3), Some(TextureFormat::Rgba8Unorm)), "is in DXT3, not in a height map's format (BC4_UNORM, DXT1 or DXT5)");
    assert_eq!(height_refusal(None, Some(TextureFormat::Bc2RgbaUnorm)), "is in Bc2RgbaUnorm, not in a height map's format (BC4_UNORM, DXT1 or DXT5)");
    assert!(!height_source_ok(Some(Format::Dxt3), Some(TextureFormat::Rgba8Unorm)) && height_source_ok(Some(Format::Dxt1), Some(TextureFormat::Rgba8Unorm)));
    assert!(!height_source_ok(None, Some(TextureFormat::Rgba8Unorm)) && height_source_ok(None, Some(TextureFormat::Bc4RUnorm)), "an unknown source: only formats that name it");
    // Unknown format metadata is refused, not accepted by default.
    assert!(!height_format_ok(None) && !height_format_ok(Some(TextureFormat::Bc5RgUnorm)) && !height_format_ok(Some(TextureFormat::Bc4RSnorm)));
    assert!(height_format_ok(Some(TextureFormat::Bc4RUnorm)) && height_format_ok(Some(TextureFormat::R8Unorm)) && height_format_ok(Some(TextureFormat::Bc1RgbaUnorm)));
    assert!(!cache.has_or_ahead(r"textures\pbr\walls\flat_p.dds"), "a depth of 0 loads no _p");
    // `_p` in the linear role, as unsigned BC4.
    for h in [stone_height, relief_height] {
        assert_eq!(images.get(h.depth_map.as_ref().unwrap()).unwrap().texture_descriptor.format, TextureFormat::Bc4RUnorm);
    }
}

#[test]
fn a_texture_outside_the_shapes_takes_only_its_sets_height_map() {
    // #3322: the landscape's layers ask for the `_p` alone (TextureCache::authored_height).
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    // Off: nothing is asked of the index.
    assert!(cache.authored_height_with(false, "walls/stone.dds", &pack.data, &mut images, None).is_none());
    assert!(!pack.data.pbr_index_built(), "the index is never built while the setting is off");
    // A height-only set: its `_p` at the default depth, by the raw path as the layers name it.
    let (stone, depth) = cache.authored_height_with(true, r"Walls\Stone.dds", &pack.data, &mut images, None).expect("height-only set");
    assert_eq!(depth, fnv_pbr::DEFAULT_PARALLAX_DEPTH);
    assert_eq!(images.get(&stone).unwrap().texture_descriptor.format, TextureFormat::Bc4RUnorm);
    // An authored set: its `_p` at the scalar file's depth, and its `_orm` not loaded.
    let (_, depth) = cache.authored_height_with(true, "walls/relief.dds", &pack.data, &mut images, None).expect("authored set with _p");
    assert_eq!(depth, 0.05);
    assert!(!cache.has_or_ahead(r"textures\pbr\walls\relief_orm.dds"), "only the height map is loaded");
    // No `_p`, a depth of 0, a refused `_p`, a `_p` that does not load, no set at all: none.
    for none in ["walls/brick.dds", "walls/flat.dds", "walls/signed.dds", "walls/brokenheight.dds", "walls/plain.dds"] {
        assert!(cache.authored_height_with(true, none, &pack.data, &mut images, None).is_none(), "{none}");
    }
}

/// #5132: each kind of warning is logged once per file, so the sRGB note of a `_p` (a
/// BC2_UNORM_SRGB file decoded as DXT3) does not hide its refusal for the same file.
#[test]
fn each_warning_kind_is_logged_once_per_file() {
    let memo = Memo::default();
    let p = r"textures\pbr\walls\a_p.dds";
    srgb_warning(&memo, p, TextureUsage::Linear, true);
    assert!(memo.warned.lock().unwrap().contains(&(p.to_string(), Warned::Srgb)), "the sRGB note is logged");
    assert!(memo.warn_once(p, Warned::Refused, || "refused".into()), "the refusal is still named");
    assert!(!memo.warn_once(p, Warned::Refused, || "again".into()), "once per file and kind");
    assert!(!memo.warn_once(p, Warned::Srgb, || "again".into()));
    assert!(memo.warn_once(r"textures\pbr\walls\b_p.dds", Warned::Refused, || "another file".into()));
}

/// #5132: the engine refuses the `_p` formats `fnvtool pbr check` refuses and an `_orm` whose
/// channels it would misread, a loose file by its header before it is loaded (the load is
/// never asked for it), one warning naming the file; a BC7 `_orm` is loaded and used.
#[test]
fn members_in_formats_the_check_refuses_are_refused_before_they_load() {
    let dxt1 = legacy(b"DXT1", 4, 4, &[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
    let pack = Pack::of(vec![
        // A one-channel BC4 `_orm` (it would read as roughness 0) beside a usable `_p`.
        ("textures/walls/mirror.dds", dxt1.clone()),
        ("textures/pbr/walls/mirror_orm.dds", legacy(b"BC4U", 4, 4, &[0; 8])),
        ("textures/pbr/walls/mirror_n.dds", legacy(b"ATI2", 4, 4, &[0; 16])),
        ("textures/pbr/walls/mirror_p.dds", legacy(b"BC4U", 4, 4, &[0; 8])),
        // A BC2_UNORM_SRGB (DXT3) `_p` of a height-only set, and a DXT1 one off the block grid.
        ("textures/walls/srgbdxt3.dds", dxt1.clone()),
        ("textures/pbr/walls/srgbdxt3_p.dds", dx10(75, 4, 4, &[0; 16])),
        ("textures/walls/odd.dds", dxt1.clone()),
        ("textures/pbr/walls/odd_p.dds", legacy(b"DXT1", 3, 3, &[0; 8])),
        // An allowed BC7 `_orm`.
        ("textures/walls/good.dds", dxt1),
        ("textures/pbr/walls/good_orm.dds", dx10(98, 4, 4, &[0; 16])),
    ]);
    let memo = Memo::default();
    let loaded = Mutex::new(Vec::<String>::new());
    let load = |path: &str, _: TextureUsage| {
        loaded.lock().unwrap().push(path.to_string());
        Some((Handle::<Image>::default(), Some(TextureFormat::Bc7RgbaUnorm)))
    };
    let warned = |memo: &Memo, path: &str| memo.warned.lock().unwrap().contains(&(path.to_string(), Warned::Refused));
    assert!(find(&pack.data, true, r"textures\walls\mirror.dds", &memo, load).is_none(), "a BC4 `_orm`: the shape keeps the game's material");
    assert!(warned(&memo, r"textures\pbr\walls\mirror_orm.dds"));
    assert!(loaded.lock().unwrap().is_empty(), "nothing of the set is loaded: {:?}", loaded.lock().unwrap());
    for p in ["srgbdxt3", "odd"] {
        assert!(find(&pack.data, true, &format!(r"textures\walls\{p}.dds"), &memo, load).is_none(), "{p}");
        assert!(warned(&memo, &format!(r"textures\pbr\walls\{p}_p.dds")), "{p}");
    }
    assert!(loaded.lock().unwrap().is_empty(), "a refused `_p` is never loaded: {:?}", loaded.lock().unwrap());
    assert!(matches!(find(&pack.data, true, r"textures\walls\good.dds", &memo, load), Some(PbrSet::Authored(_))));
    assert_eq!(*loaded.lock().unwrap(), [r"textures\pbr\walls\good_orm.dds"]);
    // The `_orm` refusal by the file's own format, wherever it was learnt.
    let source = |format| Source { format, width: 4, height: 4 };
    assert!(orm_refusal(source(fnv_dds::Format::Bc4U)).is_some_and(|w| w.contains("BC4_UNORM")));
    // Every format whose red, green and blue read right is taken (DXT3 and the uncompressed
    // colour layouts too, though the check refuses them); those without three colour
    // channels are refused.
    for ok in [fnv_dds::Format::Bc7, fnv_dds::Format::Dxt1, fnv_dds::Format::Dxt3, fnv_dds::Format::Dxt5, fnv_dds::Format::A8B8G8R8, fnv_dds::Format::A8R8G8B8] {
        assert_eq!(orm_refusal(source(ok)), None, "{ok:?}");
    }
    for refused in [fnv_dds::Format::Bc4U, fnv_dds::Format::Bc4S, fnv_dds::Format::Bc5U, fnv_dds::Format::Bc5S, fnv_dds::Format::L8, fnv_dds::Format::A8L8] {
        assert!(orm_refusal(source(refused)).is_some(), "{refused:?}");
    }
}

/// Uncompressed 24-bit members (`R8G8B8`, a legacy header): an `_orm` and an `_n` load and the
/// set applies, the `_orm` at a size off the 4-texel grid too (the engine sets no size rule
/// for it; `fnvtool pbr check` refuses both, its publishing rule); a 24-bit `_p` is refused
/// by its format, one warning, as the check refuses it (#5132). Pins what the engine does
/// with 24-bit packs (docs/handoff/pbr-loader-gaps-2026-12-11.md).
#[test]
fn uncompressed_24_bit_orm_and_normal_maps_apply_and_a_24_bit_height_map_is_refused() {
    use crate::texture::bc5_tests::r8g8b8;
    let dxt1 = legacy(b"DXT1", 4, 4, &[0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
    let pack = Pack::of(vec![
        ("textures/walls/rgb.dds", dxt1.clone()),
        ("textures/pbr/walls/rgb_orm.dds", r8g8b8(6, 5, 1, &[0x40; 90])),
        ("textures/pbr/walls/rgb_n.dds", r8g8b8(4, 4, 3, &[0x80; 63])),
        ("textures/walls/rgbheight.dds", dxt1),
        ("textures/pbr/walls/rgbheight_p.dds", r8g8b8(4, 4, 1, &[0x80; 48])),
    ]);
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let mut source = StoreTextures { textures: &mut cache, data: &pack.data, images: &mut images, formats: None };
    let Some(PbrSet::Authored(set)) = source.pbr_set(&source.resolve("walls/rgb.dds")) else { panic!("a 24-bit `_orm` makes an authored set") };
    let normal = set.normal.clone().expect("a 24-bit `_n` loads");
    assert!(source.pbr_set(&source.resolve("walls/rgbheight.dds")).is_none(), "a 24-bit `_p` is refused: nothing to draw");
    let warned: std::collections::HashSet<(String, Warned)> = cache.workers.authored.warned.lock().unwrap().clone();
    let orm = images.get(&set.orm).unwrap();
    assert_eq!((orm.texture_descriptor.format, orm.size()), (TextureFormat::Rgba8Unorm, UVec2::new(6, 5)), "linear, off the grid");
    assert_eq!(&orm.data.as_deref().unwrap()[..4], &[0x40, 0x40, 0x40, 255]);
    let n = images.get(&normal).unwrap();
    assert_eq!((n.texture_descriptor.format, n.texture_descriptor.mip_level_count), (TextureFormat::Rgba8Unorm, 3), "three channels, as the game's normal maps");
    assert!(!warned.iter().any(|(p, _)| p.contains("rgb_orm") || p.contains("rgb_n")), "no warning for the `_orm` or `_n`: {warned:?}");
    assert!(warned.contains(&(r"textures\pbr\walls\rgbheight_p.dds".to_string(), Warned::Refused)), "{warned:?}");
}

/// #5132: a loose member whose header cannot be read is noted, and its header is not read
/// again on the next lookup (here: the file made valid afterwards still gives nothing).
#[test]
fn an_unreadable_header_is_read_once() {
    let pack = Pack::of(vec![("textures/pbr/walls/junk_orm.dds", b"not a dds".to_vec())]);
    let memo = Memo::default();
    let junk = r"textures\pbr\walls\junk_orm.dds";
    assert_eq!(header_source(&pack.data, &memo, junk), None);
    assert!(memo.unread_heads.lock().unwrap().contains(junk));
    std::fs::write(pack.root.join("textures/pbr/walls/junk_orm.dds"), dx10(98, 4, 4, &[0; 16])).unwrap();
    assert_eq!(header_source(&pack.data, &memo, junk), None, "not read again");
    assert!(header_source(&pack.data, &Memo::default(), junk).is_some_and(|s| s.format == fnv_dds::Format::Bc7), "a fresh memo reads it");
}

#[test]
fn off_asks_nothing_of_the_index() {
    let pack = Pack::new();
    let memo = Memo::default();
    assert!(find(&pack.data, false, r"textures\walls\brick.dds", &memo, |_, _| panic!("no file is loaded when off")).is_none());
    assert!(!pack.data.pbr_index_built(), "the index is never built while the setting is off");
    assert!(find(&pack.data, true, r"textures\walls\plain.dds", &memo, |_, _| panic!("no set")).is_none());
    assert!(pack.data.pbr_index_built());
}

#[test]
fn a_scalar_file_is_parsed_once_per_file() {
    let cache = ScalarCache::default();
    let reads = AtomicU64::new(0);
    let read = || {
        reads.fetch_add(1, Ordering::Relaxed);
        Some(b"reflectance = 0.1\nbogus = 1\n".to_vec())
    };
    let a = scalars_cached(&cache, "textures/pbr/a.toml", read);
    let b = scalars_cached(&cache, "textures/pbr/a.toml", || panic!("read again"));
    assert_eq!((a, a.reflectance), (b, Some(0.1)));
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(scalars_cached(&cache, "textures/pbr/gone.toml", || None), Scalars::default());
}

/// Workers asking for the same file at once: one reads (and warns), the rest wait for it.
#[test]
fn simultaneous_first_reads_of_a_scalar_file_read_it_once() {
    let cache = ScalarCache::default();
    let reads = AtomicU64::new(0);
    let start = std::sync::Barrier::new(8);
    let got: Vec<Scalars> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    scalars_cached(&cache, "textures/pbr/walls/brick.toml", || {
                        reads.fetch_add(1, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        Some(b"roughness_scale = 0.5\nunknown = 2\n".to_vec())
                    })
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    assert_eq!(reads.load(Ordering::Relaxed), 1, "one read and one set of warnings");
    assert!(got.iter().all(|s| s.roughness_scale == Some(0.5)));
}

/// The scalar files belong to the mount: another VFS mounted in place reads them afresh.
#[test]
fn scalars_are_read_per_mount() {
    let pack = Pack::new();
    let path = r"textures\pbr\walls\brick.toml";
    assert_eq!(pack.data.pbr_scalars(path).roughness_scale, Some(0.5));
    let other = Pack::new();
    let mut moved = pack.data.clone();
    moved.set_vfs(other.data.vfs.clone());
    std::fs::write(other.root.join("textures/pbr/walls/brick.toml"), b"roughness_scale = 0.25\n").unwrap();
    assert_eq!(moved.pbr_scalars(path).roughness_scale, Some(0.25), "not the old mount's value");
    assert_eq!(pack.data.pbr_scalars(path).roughness_scale, Some(0.5), "the old mount keeps its own");
}

#[test]
fn a_height_only_set_is_no_authored_set_even_as_a_first_person_twin() {
    let index = PbrIndex::build([r"textures\pbr\a\stone_p.dds", r"textures\pbr\a\1stpersongun_p.dds", r"textures\pbr\a\gun_orm.dds", r"textures\pbr\a\knife_orm.dds", r"textures\pbr\a\1stpersonknife_n.dds"]);
    assert!(authored_found(&index, r"textures\a\stone.dds").is_none());
    assert!(authored_found(&index, r"textures\a\1stpersongun.dds").is_none(), "the height-only twin wins; the plain set is not used behind it");
    assert!(authored_found(&index, r"textures\a\gun.dds").is_some());
    // An incomplete twin is no active set, so the plain set serves first person.
    let knife = authored_found(&index, r"textures\a\1stpersonknife.dds").unwrap();
    assert_eq!((knife.stem.as_str(), knife.first_person_fallback), (r"textures\pbr\a\knife", true));
}

/// The swap rule (`retexture`): authored → another set → no set, always from the legacy look,
/// for a shape whose drawn mesh has tangents and for one without (its later `_n` is not
/// applied); a material that takes no set is left alone.
#[test]
fn retexturing_goes_from_set_to_set_to_legacy_from_the_legacy_look() {
    use crate::nif_spawn::{shape_material, Props};
    use crate::texture::bc5_tests::triangle;
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let props = |t: &str| {
        let mut p = Props::default();
        p.textures = vec![t.into()];
        p
    };
    // Drawn with brick (its `_n` gives the mesh tangents), then with plain (no set, no tangents).
    let (with_n, _) = shape_material(&props(r"walls\brick.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    let (bare, _) = shape_material(&props(r"walls\plain.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(is_authored(&with_n) && with_n.base.normal_map_texture.is_some());
    assert!(!is_authored(&bare) && !bare.extension.legacy.as_ref().unwrap().tangents);
    let brick_n = with_n.base.normal_map_texture.clone();
    for (start, tangents) in [(with_n, true), (bare, false)] {
        let legacy = start.extension.legacy.clone().unwrap();
        let mut m = start.clone();
        // Card A: brick's set.
        assert_eq!(retexture(&mut m, r"walls\brick.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
        assert_eq!(m.base.normal_map_texture.is_some(), tangents, "brick's _n only where the drawn mesh has tangents");
        assert_eq!((m.base.reflectance, m.base.perceptual_roughness), (0.25, 0.5));
        // Card B, from the copy card A wore: its own set, nothing of brick's.
        let mut b = m.clone();
        assert_eq!(retexture(&mut b, r"walls\nonormal.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
        assert_eq!(b.base.normal_map_texture, legacy.normal, "no _n: the legacy normal state, never brick's");
        assert_ne!(b.base.metallic_roughness_texture, m.base.metallic_roughness_texture);
        assert_eq!((b.base.reflectance, b.base.perceptual_roughness), (0.5, 1.0), "the scalars' defaults");
        // No set: the legacy look back, mark and maps gone.
        assert_eq!(retexture(&mut b, r"walls\plain.dds", &mut cache, &pack.data, &mut images, None), Retextured::Legacy);
        assert!(!is_authored(&b) && b.base.metallic_roughness_texture.is_none() && b.base.occlusion_texture.is_none());
        assert_eq!((b.base.normal_map_texture.clone(), b.base.specular_texture.clone(), b.base.reflectance, b.base.perceptual_roughness, b.base.metallic), (legacy.normal.clone(), legacy.specular.clone(), legacy.reflectance, legacy.roughness, legacy.metallic));
        assert_eq!(b.extension.legacy, Some(legacy), "the legacy look itself never changes");
    }
    assert!(brick_n.is_some());
    // A material that takes no set (no legacy look): untouched.
    let mut fx = crate::nif_material::nif_material(StandardMaterial { unlit: true, ..default() });
    assert_eq!(retexture(&mut fx, r"walls\brick.dds", &mut cache, &pack.data, &mut images, None), Retextured::Untouched);
    assert!(fx.base.metallic_roughness_texture.is_none());
    // Made legacy for good (a FaceGen target, the hair model): no later set either.
    let (mut skin, _) = shape_material(&props(r"walls\brick.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(make_legacy(&mut skin) && !is_authored(&skin));
    assert_eq!(retexture(&mut skin, r"walls\brick.dds", &mut cache, &pack.data, &mut images, None), Retextured::Untouched);
}

/// Review of stage 3 (#2981): a specular colour a script set itself stays drawn when a swap
/// puts another set on the copy, and when it puts the legacy look back; the stored colour the
/// mirror writes back with another value's edit does not, and the next set draws white.
#[test]
fn a_scripted_specular_colour_survives_a_swap_to_another_set_and_back_to_legacy() {
    use crate::nif_spawn::{shape_material, Props};
    use crate::texture::bc5_tests::triangle;
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let mut props = Props::default();
    props.textures = vec![r"walls\brick.dds".into()];
    let (built, _) = shape_material(&props, &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(is_authored(&built));
    let red = Color::linear_rgb(1.0, 0.25, 0.25);
    let mut scripted = built.clone();
    set_legacy_specular_tint(&mut scripted, red, true);
    assert_eq!(scripted.base.specular_tint, red, "drawn at once");
    // Another value's edit writes the same colour back, not as the change.
    set_legacy_specular_tint(&mut scripted, red, false);
    assert_eq!(scripted.extension.legacy.as_ref().unwrap().scripted_tint, Some(red));
    let mut swapped = scripted.clone();
    assert_eq!(retexture(&mut swapped, r"walls\nonormal.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert_eq!(swapped.base.specular_tint, red, "another set keeps the scripted colour");
    assert_eq!(retexture(&mut swapped, r"walls\plain.dds", &mut cache, &pack.data, &mut images, None), Retextured::Legacy);
    assert_eq!(swapped.base.specular_tint, red, "the legacy look keeps it too");
    // Only written back (a stored black with an alpha edit): the next set draws white.
    let mut stored = built.clone();
    set_legacy_specular_tint(&mut stored, Color::linear_rgb(0.0, 0.0, 0.0), false);
    assert_eq!(stored.base.specular_tint, Color::WHITE);
    assert_eq!(retexture(&mut stored, r"walls\nonormal.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert_eq!(stored.base.specular_tint, Color::WHITE, "a stored colour does not scale a set's highlight");
}

#[test]
fn channel_views_parse_and_name_their_defs() {
    assert_eq!(PbrView::parse(""), Some(PbrView::Off));
    assert_eq!(PbrView::parse(" Roughness "), Some(PbrView::Roughness));
    assert_eq!(PbrView::parse("bogus"), None);
    for v in PbrView::ALL {
        assert_eq!(PbrView::parse(v.name()), Some(v));
        let defs = v.shader_defs();
        assert_eq!(defs[0], "NVF_PBR_VIEW");
        assert!(defs[1].ends_with(&v.name().to_ascii_uppercase()));
    }
    assert!(PbrView::Off.shader_defs().is_empty());
    // The tests run without the variables: no view, no metallic switch, metallic held at 0.
    if std::env::var_os(VIEW_ENV).is_none() && std::env::var_os(METALLIC_ENV).is_none() {
        assert!(!metallic_debug());
        assert_eq!((view(), authored_metallic()), (PbrView::Off, 0.0));
    }
}

/// Landscape LOD models take no set, through the model loader and the direct spawn alike.
#[test]
fn landscape_lod_models_are_recognised_whatever_the_spelling() {
    assert!(crate::model::is_lod_model("Meshes/Landscape/LOD/WastelandNV/WastelandNV.level4.x0.y0.nif"));
    assert!(crate::model::is_lod_model("meshes/landscape/lod/wastelandnv/blocks/wastelandnv.level4.x0.y0.nif"));
    assert!(!crate::model::is_lod_model("meshes/architecture/goodsprings/house01.nif"));
}

/// The exit summary's counts read back in its line (a run's own counters are global; this
/// one is fresh).
#[test]
fn the_summary_line_names_every_count() {
    let s = Stats::default();
    for (c, n) in [
        (&s.built, 3),
        (&s.not_eligible, 5),
        (&s.excluded_texture, 1),
        (&s.orm_failed, 2),
        (&s.normal_without_tangents, 4),
        (&s.made_legacy, 6),
        (&s.swaps_authored, 7),
        (&s.swaps_legacy, 8),
        (&s.swaps_height, 9),
        (&s.swaps_height_applied, 20),
        (&s.height_built, 10),
        (&s.height_only_built, 11),
        (&s.height_alpha_tested, 12),
        (&s.height_blended, 21),
        (&s.height_double_sided, 13),
        (&s.height_decal, 14),
        (&s.height_no_tangents, 15),
        (&s.height_other, 16),
        (&s.height_failed, 17),
        (&s.height_refused, 18),
        (&s.height_dropped, 19),
    ] {
        for _ in 0..n {
            Stats::add(c);
        }
    }
    s.stems.lock().unwrap().extend(["a".to_string(), "b".to_string()]);
    assert_eq!(
        s.line(),
        "3 material builds applied an ORM set (2 distinct ORM set stems at build), 11 a height-only set's height map; builds without one: 5 not eligible, 1 on excluded textures; 2 ORM load failures or refusals at build or swap; 4 applied without their _n (no tangents); 6 role copies made legacy; 24 retexture calls (7 to an ORM set, 9 to a loaded height-only set (20 with its height map applied), 8 to the legacy look); height maps: 10 material builds applied one; not put on at build or swap: 12 alpha-tested, 21 blended, 13 double-sided, 14 decals, 15 without tangents, 16 unlit, refracting or holed; 17 _p not loaded, 18 _p refused (signed, in no height map's format or a side not a multiple of 4); 19 later copies dropped one"
    );
}

/// The role pass's gate: off, or a mount without active sets, means no shape can take one; a
/// mount with only height-only sets has them (its shapes' roles must still be excluded).
#[test]
fn a_mount_has_sets_only_with_the_setting_on_and_an_active_set() {
    let pack = Pack::new();
    assert!(!mount_has_sets_when(&pack.data, false));
    assert!(!pack.data.pbr_index_built(), "off asks nothing of the index");
    assert!(mount_has_sets_when(&pack.data, true));
    let empty = std::env::temp_dir().join(format!("nvf-authored-empty-{}", std::process::id()));
    std::fs::create_dir_all(empty.join("textures")).unwrap();
    let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(&empty, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
    assert!(!mount_has_sets_when(&data, true), "no set in the mount");
    let _ = std::fs::remove_dir_all(&empty);
    let heights = std::env::temp_dir().join(format!("nvf-authored-heights-{}", std::process::id()));
    std::fs::create_dir_all(heights.join("textures/pbr/walls")).unwrap();
    std::fs::write(heights.join("textures/pbr/walls/stone_p.dds"), legacy(b"BC4U", 4, 4, &[0; 8])).unwrap();
    let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(&heights, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
    assert!(mount_has_sets_when(&data, true), "height-only sets count");
    let _ = std::fs::remove_dir_all(&heights);
}

/// The reflection cube's reader (#5131): only a set with an `_orm` puts the authored mark on a
/// material, so a mount of height-only sets has none, and the setting off asks nothing.
#[test]
fn a_mount_has_reflecting_sets_only_with_an_orm_set() {
    let pack = Pack::new();
    assert!(!mount_has_reflecting_sets_when(&pack.data, false));
    assert!(!pack.data.pbr_index_built(), "off asks nothing of the index");
    assert!(pack.data.pbr_index().counts().authored > 0, "the pack has an ORM set");
    assert!(mount_has_reflecting_sets_when(&pack.data, true));
    let heights = std::env::temp_dir().join(format!("nvf-authored-reflect-heights-{}", std::process::id()));
    std::fs::create_dir_all(heights.join("textures/pbr/landscape")).unwrap();
    std::fs::write(heights.join("textures/pbr/landscape/dirt02_p.dds"), legacy(b"BC4U", 4, 4, &[0; 8])).unwrap();
    let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(&heights, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
    assert!(mount_has_sets_when(&data, true), "an active set for the role pass");
    assert!(!mount_has_reflecting_sets_when(&data, true), "height-only sets put no mark on a material");
    let _ = std::fs::remove_dir_all(&heights);
}

/// The swap rule with height maps (#2981 stage 4): authored with `_p` → height only → none
/// → authored without `_p`, each from the legacy look, the old overlay taken off first; on a
/// drawn mesh without tangents no height map goes on; a blended copy takes none.
#[test]
fn retexturing_moves_height_maps_with_the_sets() {
    use crate::nif_spawn::{shape_material, Props};
    use crate::texture::bc5_tests::triangle;
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let props = |t: &str| {
        let mut p = Props::default();
        p.textures = vec![t.into()];
        p
    };
    // relief: `_orm` and `_p` (tangents made for the `_p`); plain: no set, no tangents.
    let (relief, _) = shape_material(&props(r"walls\relief.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    let (bare, _) = shape_material(&props(r"walls\plain.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(is_authored(&relief) && relief.base.depth_map.is_some() && relief.base.parallax_depth_scale == 0.05);
    assert!(relief.extension.legacy.as_ref().unwrap().tangents && !bare.extension.legacy.as_ref().unwrap().tangents);
    let legacy = relief.extension.legacy.clone().unwrap();
    let mut m = relief.clone();
    // Authored with `_p` → height only: the ORM off, stone's height map on, the mark clear.
    assert_eq!(retexture(&mut m, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert!(!is_authored(&m) && m.base.metallic_roughness_texture.is_none());
    assert!(m.base.depth_map.is_some() && m.base.depth_map != relief.base.depth_map);
    assert_eq!(m.base.parallax_depth_scale, fnv_pbr::DEFAULT_PARALLAX_DEPTH);
    assert_eq!((m.base.reflectance, m.base.perceptual_roughness), (legacy.reflectance, legacy.roughness), "the game's values");
    // Height only → none: the baseline back.
    assert_eq!(retexture(&mut m, r"walls\plain.dds", &mut cache, &pack.data, &mut images, None), Retextured::Legacy);
    assert_eq!(Parallax::of(&m.base), legacy.parallax);
    // None → authored without `_p` → back to relief: no stale height map, then relief's.
    assert_eq!(retexture(&mut m, r"walls\nonormal.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert!(m.base.depth_map.is_none());
    assert_eq!(retexture(&mut m, r"walls\relief.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert_eq!(m.base.depth_map, relief.base.depth_map);
    // Height only → authored without `_p`: the height map off.
    assert_eq!(retexture(&mut m, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert_eq!(retexture(&mut m, r"walls\nonormal.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert!(m.base.depth_map.is_none() && is_authored(&m));
    assert_eq!(m.extension.legacy.as_ref(), Some(&legacy), "the legacy look itself never changes");
    // A drawn mesh without tangents: no height map from a swap (the recorded tangents).
    // `HeightOnly` says the new diffuse's height-only set loaded; the gate refused its map,
    // which the summary counts apart ("to a loaded height-only set (N with its height map
    // applied)": this call adds to the first count only).
    let mut b = bare.clone();
    assert_eq!(retexture(&mut b, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert!(b.base.depth_map.is_none() && !height_on(&b), "matched, not applied");
    assert_eq!(retexture(&mut b, r"walls\relief.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert!(b.base.depth_map.is_none() && is_authored(&b));
    // A blended copy (a fade's) takes none either.
    let mut faded = relief.clone();
    faded.base.alpha_mode = AlphaMode::Blend;
    assert_eq!(retexture(&mut faded, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert!(faded.base.depth_map.is_none());
    // A height-only material made legacy for good (a role found later): the height map off.
    let (mut skin, _) = shape_material(&props(r"walls\stone.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(skin.base.depth_map.is_some() && !is_authored(&skin));
    assert!(make_legacy(&mut skin) && skin.base.depth_map.is_none());
}

/// The layer switch (`NVF_PBR_PARALLAX_LAYERS`): whole numbers 2 to 64; anything else is refused.
#[test]
fn the_layer_switch_takes_whole_numbers_from_2_to_64() {
    assert_eq!(parse_parallax_layers("2"), Ok(2.0));
    assert_eq!(parse_parallax_layers(" 16 "), Ok(16.0));
    assert_eq!(parse_parallax_layers("64"), Ok(64.0));
    for bad in ["1", "0", "65", "-4", "8.5", "eight", ""] {
        assert!(parse_parallax_layers(bad).is_err(), "{bad:?}");
    }
    assert!(parse_parallax_layers("65").unwrap_err().contains("outside 2 to 64"));
}

/// The method switch (`NVF_PBR_PARALLAX_METHOD`): `occlusion` or `relief:<1..8>`, any case.
#[test]
fn the_method_switch_takes_occlusion_or_relief_with_its_steps() {
    assert_eq!(parse_parallax_method("occlusion"), Ok(ParallaxMappingMethod::Occlusion));
    assert_eq!(parse_parallax_method(" Occlusion "), Ok(ParallaxMappingMethod::Occlusion));
    assert_eq!(parse_parallax_method("relief:1"), Ok(ParallaxMappingMethod::Relief { max_steps: 1 }));
    assert_eq!(parse_parallax_method("RELIEF:8"), Ok(ParallaxMappingMethod::Relief { max_steps: 8 }));
    for bad in ["relief", "relief:0", "relief:9", "relief:x", "relief5", "steep", ""] {
        assert!(parse_parallax_method(bad).is_err(), "{bad:?}");
    }
    assert_eq!(parallax_method_name(ParallaxMappingMethod::Relief { max_steps: 5 }), "relief:5");
    // The default: relief with 4 halvings after the march (the occlusion method stays the
    // switch's comparison).
    assert_eq!(PARALLAX_METHOD, ParallaxMappingMethod::Relief { max_steps: 4 });
    assert_eq!(parallax_method_name(PARALLAX_METHOD), "relief:4");
    assert_eq!(parse_parallax_method(&parallax_method_name(PARALLAX_METHOD)), Ok(PARALLAX_METHOD), "the default is a value the switch takes");
}

/// The alpha-tested switch (`NVF_PBR_PARALLAX_MASK`): `1` on, `0` off, nothing else.
#[test]
fn the_mask_switch_takes_1_or_0() {
    assert_eq!(parse_parallax_mask("1"), Ok(true));
    assert_eq!(parse_parallax_mask(" 0 "), Ok(false));
    for bad in ["yes", "true", "2", ""] {
        assert!(parse_parallax_mask(bad).is_err(), "{bad:?}");
    }
}

/// A switch's text: unset or empty keeps the default quietly; a taken value is logged as
/// information (but for a value marked quiet); garbage and out-of-range text keep the
/// default with a warning naming the variable and the text. Without the variables, the
/// process-wide switches must use the defaults.
#[test]
fn a_switch_logs_what_it_took_or_refused_and_keeps_the_default_otherwise() {
    let layers = |text: Option<&str>| switch_value(PARALLAX_LAYERS_ENV, text, MAX_PARALLAX_LAYERS, parse_parallax_layers, |n| format!("{n} layers"), |_| false);
    assert_eq!(layers(None), (MAX_PARALLAX_LAYERS, SwitchLog::Quiet));
    assert_eq!(layers(Some("  ")), (MAX_PARALLAX_LAYERS, SwitchLog::Quiet));
    assert_eq!(layers(Some("16")), (16.0, SwitchLog::Taken("authored materials: NVF_PBR_PARALLAX_LAYERS=16: 16 layers".into())));
    for bad in ["99", "lots"] {
        let (v, log) = layers(Some(bad));
        assert_eq!(v, MAX_PARALLAX_LAYERS, "{bad}");
        assert!(matches!(&log, SwitchLog::Refused(l) if l.starts_with(&format!("authored materials: NVF_PBR_PARALLAX_LAYERS={bad} ")) && l.ends_with("; the default is kept")), "{bad}: {log:?}");
    }
    let method = |text: Option<&str>| switch_value(PARALLAX_METHOD_ENV, text, PARALLAX_METHOD, parse_parallax_method, parallax_method_name, |_| false);
    assert_eq!(method(Some("relief:3")).0, ParallaxMappingMethod::Relief { max_steps: 3 });
    assert!(matches!(method(Some("relief:12")), (m, SwitchLog::Refused(_)) if m == PARALLAX_METHOD), "out of range keeps the default");
    assert!(matches!(method(Some("occlusion")), (ParallaxMappingMethod::Occlusion, SwitchLog::Taken(_))), "the comparison method is taken");
    let mask = |text: Option<&str>| switch_value(PARALLAX_MASK_ENV, text, false, parse_parallax_mask, |_| "on".to_string(), |on| !on);
    assert_eq!(mask(Some("0")), (false, SwitchLog::Quiet));
    assert!(matches!(mask(Some("1")), (true, SwitchLog::Taken(_))));
    assert!(matches!(mask(Some("on")), (false, SwitchLog::Refused(_))));
    if [PARALLAX_LAYERS_ENV, PARALLAX_METHOD_ENV, PARALLAX_MASK_ENV].iter().all(|v| std::env::var_os(v).is_none()) {
        assert_eq!((parallax_layers(), parallax_method(), parallax_mask()), (MAX_PARALLAX_LAYERS, PARALLAX_METHOD, false));
    }
}

/// Which alpha modes may take a height map: opaque always; alpha-tested only under the
/// switch; blends never. A refusal says which kind it was.
#[test]
fn alpha_tested_and_blended_shapes_are_refused_apart() {
    for mask in [false, true] {
        assert_eq!(height_alpha(AlphaMode::Opaque, mask), Ok(()));
        for blended in [AlphaMode::Blend, AlphaMode::Premultiplied, AlphaMode::AlphaToCoverage, AlphaMode::Add, AlphaMode::Multiply] {
            assert_eq!(height_alpha(blended, mask), Err(HeightSkip::Blended), "{blended:?} mask={mask}");
        }
    }
    assert_eq!(height_alpha(AlphaMode::Mask(0.5), false), Err(HeightSkip::AlphaTested));
    assert_eq!(height_alpha(AlphaMode::Mask(0.5), true), Ok(()));
}

/// #2979: the game depth switch takes a depth in the scalar file's range, 0 included (no
/// game height map); garbage and out-of-range text keep the default.
#[test]
fn the_game_depth_switch_takes_0_to_0_08() {
    assert_eq!(parse_game_parallax_depth("0.05"), Ok(0.05));
    assert_eq!(parse_game_parallax_depth(" 0 "), Ok(0.0));
    assert_eq!(parse_game_parallax_depth("0.08"), Ok(0.08));
    for bad in ["0.1", "-0.01", "NaN", "inf", "deep", ""] {
        assert!(parse_game_parallax_depth(bad).is_err(), "{bad}");
    }
    let depth = |text: Option<&str>| switch_value(GAME_PARALLAX_DEPTH_ENV, text, GAME_PARALLAX_DEPTH, parse_game_parallax_depth, |d| format!("{d}"), |_| false);
    assert_eq!(depth(None), (GAME_PARALLAX_DEPTH, SwitchLog::Quiet));
    assert!(matches!(depth(Some("0")), (0.0, SwitchLog::Taken(_))));
    assert!(matches!(depth(Some("0.5")), (d, SwitchLog::Refused(_)) if d == GAME_PARALLAX_DEPTH));
    assert!(fnv_pbr::PARALLAX_DEPTH_RANGE.contains(&GAME_PARALLAX_DEPTH) && GAME_PARALLAX_DEPTH > 0.0);
    if std::env::var_os(GAME_PARALLAX_DEPTH_ENV).is_none() {
        assert_eq!(game_parallax_depth(), GAME_PARALLAX_DEPTH);
    }
}

/// #2979: the game height maps' exit line reads its counts back, and says when the switch
/// turned them off.
#[test]
fn the_game_height_line_names_every_count() {
    let s = Stats::default();
    for (c, n) in [(&s.game_height_drawn, 5), (&s.game_height_flat, 2), (&s.game_height_not_loaded, 1), (&s.game_height_replaced, 3), (&s.game_height_dropped, 4)] {
        for _ in 0..n {
            Stats::add(c);
        }
    }
    let shape = format!("{}, {} layers", parallax_method_name(parallax_method()), parallax_layers());
    assert_eq!(
        s.game_line(0.03),
        format!("depth 0.03 ({shape}); 2 material builds draw a NIF's own height map (texture-set slot 3, shader flag 11), 3 more had it replaced by an authored _p, 2 left it flat (alpha-tested, blended, double-sided, decal, unlit, refracting, a holes effect or without tangents on the drawn mesh), 1 could not load it; 4 later copies dropped one")
    );
    let off = Stats::default();
    assert_eq!(off.game_line(0.0), format!("off (NVF_GAME_PARALLAX_DEPTH=0) ({shape}); 0 material builds draw a NIF's own height map (texture-set slot 3, shader flag 11), 0 more had it replaced by an authored _p, 0 left it flat (alpha-tested, blended, double-sided, decal, unlit, refracting, a holes effect or without tangents on the drawn mesh), 0 could not load it; 0 later copies dropped one"));
}

/// #2979 / #6375 / #8229: the march's step is strictly monotonic from head-on (0 deg) to
/// silhouettes (90 deg), bounded by `depth_scale / sqrt(PARALLAX_GRAZING_K)` with no backward
/// reversal across curved rock shoulders, and the vendored shader carries the exact constants
/// and formulas.
#[test]
fn the_grazing_clamp_bounds_the_parallax_shift() {
    let d = 0.03;
    let limit = d / PARALLAX_GRAZING_K.sqrt();
    let head_on = Parallax::full_depth_shift(d, Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(head_on, Vec2::ZERO, "head-on view shifts nothing");
    let silhouette = Parallax::full_depth_shift(d, Vec3::new(1.0, 0.0, 0.0));
    assert!(silhouette.is_finite() && (silhouette.x - limit).abs() < 1e-6, "silhouette plateaus cleanly at 1/sqrt(k): {silhouette:?}");
    let flipped_y = Parallax::full_depth_shift(d, Vec3::new(0.0, 0.5, -0.866_025_4));
    assert!(flipped_y.is_finite() && flipped_y.y < 0.0, "y is flipped: {flipped_y:?}");
    // Strictly monotonic from 0 deg to 90 deg (no rubber-band reversal).
    let mut prev = -1.0f32;
    for deg in 0..=90 {
        let th = (deg as f32).to_radians();
        let vt = Vec3::new(th.sin(), 0.0, -th.cos());
        let shift = Parallax::full_depth_shift(d, vt);
        assert!(shift.is_finite() && shift.length() <= limit + 1e-6, "{deg} deg: {shift:?}");
        assert!(shift.x >= prev - 1e-6, "non-monotonic reversal at {deg} deg: {} < {prev}", shift.x);
        prev = shift.x;
    }
    let shader = include_str!("../../../vendor/bevy_pbr/src/render/parallax_mapping.wesl");
    assert!(shader.contains(&format!("const PARALLAX_GRAZING_K: f32 = {PARALLAX_GRAZING_K:.2};")), "the vendored march carries PARALLAX_GRAZING_K");
    assert!(shader.contains(&format!("const PARALLAX_MAX_WORLD_DEPTH: f32 = {PARALLAX_MAX_WORLD_DEPTH:.1};")), "the vendored march carries PARALLAX_MAX_WORLD_DEPTH");
    assert!(shader.contains("return sqrt(c * c + PARALLAX_GRAZING_K * s2 * s2);"), "the vendored march uses the monotonic denominator");
    let frag = include_str!("../../../vendor/bevy_pbr/src/render/pbr_fragment.wesl");
    assert!(frag.contains("let p_shift = parallax_full_shift("), "pbr_fragment uses the UV-Jacobian shift helper");
}

/// #8229: the smooth-normal screen-space UV Jacobian handles stretched/skewed UVs, flipped
/// stored tangents, mixed handedness, world-depth capping on coarse rocks, and degenerate
/// triangle fallback cleanly.
#[test]
fn the_jacobian_shift_handles_rocks_stretch_flips_and_fallback() {
    let view = Vec3::new(0.6, 0.0, 0.8).normalize();
    let n = Vec3::Z;
    // 1. Standard wall (256 gu/UV, unstretched): matches full_depth_shift exactly (uncapped).
    let (shift, steep) = Parallax::full_shift_jacobian(
        0.03,
        view,
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 256.0, 0.0),
        Vec2::new(0.0, -2.0 / 256.0),
    );
    let expected = Parallax::full_depth_shift(0.03, -Vec3::new(0.6, 0.0, 0.8));
    assert!((steep - 0.8).abs() < 1e-6);
    assert!((shift - expected).length() < 1e-6, "isotropic wall {shift:?} vs {expected:?}");

    // 2. Coarse exterior rock (712 gu/UV, NVN_RockCanyon15) at 0.03: capped at PARALLAX_MAX_WORLD_DEPTH (8 gu).
    let (rock_shift, _) = Parallax::full_shift_jacobian(
        0.03,
        view,
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
        Vec2::new(10.0 / 712.0, 0.0),
        Vec2::new(0.0, -10.0 / 712.0),
    );
    let capped_uv = PARALLAX_MAX_WORLD_DEPTH / 712.0;
    let want_rock = Parallax::full_depth_shift(capped_uv, -Vec3::new(0.6, 0.0, 0.8));
    assert!((rock_shift - want_rock).length() < 1e-6, "coarse rock capped: {rock_shift:?} vs {want_rock:?}");

    // 3. Flipped stored tangent + mixed w = 0 + unnormalized N: Jacobian ignores bad vertex TBN.
    let (flipped_shift, _) = Parallax::full_shift_jacobian(
        0.03,
        view,
        n * 0.5,
        Vec4::new(-1.0, 0.0, 0.0, 0.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 256.0, 0.0),
        Vec2::new(0.0, -2.0 / 256.0),
    );
    assert!((flipped_shift - expected).length() < 1e-6, "Jacobian ignores bad stored T/w: {flipped_shift:?}");

    // 4. 10x anisotropic stretch (U = 40 gu/UV, V = 400 gu/UV): world displacement stays isotropic
    // and neither UV axis exceeds depth_scale.
    let view_y = Vec3::new(0.0, 0.6, 0.8).normalize();
    let (su, _) = Parallax::full_shift_jacobian(
        0.03,
        view,
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 40.0, 0.0),
        Vec2::new(0.0, -2.0 / 400.0),
    );
    let (sv, _) = Parallax::full_shift_jacobian(
        0.03,
        view_y,
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 40.0, 0.0),
        Vec2::new(0.0, -2.0 / 400.0),
    );
    assert!(((su.x * 40.0).abs() - (sv.y * 400.0).abs()).abs() < 1e-4, "isotropic world shift: du*40={} vs dv*400={}", su.x * 40.0, sv.y * 400.0);

    // 5. Degenerate triangle (dp_dx = 0): falls back to Gram-Schmidt orthonormalized vertex TBN
    // with safe w = 0 handling (no zero B or NaN).
    let (fb, _) = Parallax::full_shift_jacobian(
        0.03,
        view_y,
        Vec3::new(0.0, 0.0, 0.7),
        Vec4::new(0.6, 0.0, 0.4, 0.0),
        Vec3::ZERO,
        Vec3::ZERO,
        Vec2::ZERO,
        Vec2::ZERO,
    );
    let want_y = Parallax::full_depth_shift(0.03, -Vec3::new(0.0, 0.6, 0.8));
    assert!((fb - want_y).length() < 1e-6, "fallback orthonormalizes TBN and avoids w=0 collapse: {fb:?} vs {want_y:?}");

    // 6. Mirrored UV (duv_dx.x < 0): shift reverses along U to match texture orientation.
    let (mirrored, _) = Parallax::full_shift_jacobian(
        0.03,
        view,
        n,
        Vec4::new(-1.0, 0.0, 0.0, -1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(-2.0 / 256.0, 0.0),
        Vec2::new(0.0, -2.0 / 256.0),
    );
    assert!((mirrored.x + expected.x).abs() < 1e-6 && mirrored.y.abs() < 1e-6, "mirrored U flips shift.x: {mirrored:?} vs {expected:?}");

    // 7. Curved silhouette with dot(V, N) < 0 stays C1-continuous across N·V = 0 (no sign flip).
    let (just_front, _) = Parallax::full_shift_jacobian(
        0.03,
        Vec3::new(0.999, 0.0, 0.044_71).normalize(),
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 256.0, 0.0),
        Vec2::new(0.0, -2.0 / 256.0),
    );
    let (just_back, _) = Parallax::full_shift_jacobian(
        0.03,
        Vec3::new(0.999, 0.0, -0.044_71).normalize(),
        n,
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec2::new(2.0 / 256.0, 0.0),
        Vec2::new(0.0, -2.0 / 256.0),
    );
    assert!((just_front - just_back).length() < 1e-4, "no sign flip across dot(V, N) = 0: {just_front:?} vs {just_back:?}");

    // 8. Non-finite normals, tangents, or depth_scale return zero without propagating NaN.
    for (d, bad_n, bad_t) in [
        (f32::NAN, n, Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (f32::INFINITY, n, Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (0.03, Vec3::splat(f32::NAN), Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (0.03, Vec3::splat(f32::INFINITY), Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (0.03, n, Vec4::splat(f32::NAN)),
    ] {
        let (s, _) = Parallax::full_shift_jacobian(d, view, bad_n, bad_t, Vec3::ZERO, Vec3::ZERO, Vec2::ZERO, Vec2::ZERO);
        assert_eq!(s, Vec2::ZERO, "non-finite inputs must not propagate NaN: d={d}, n={bad_n:?}, t={bad_t:?}");
    }
}

/// #8261: the Jacobian's position derivatives are taken of a camera-relative rebuild (frag
/// coord and depth through `view_from_clip`, to world axes by the linear part of
/// `world_from_view`, no translation), not
/// of the absolute f32 `in.world_position`, whose steps (0.0078 units at x ~ 70,000) left
/// close-up relief edges serrated after #8233. Captured where they were: top level, before
/// the DEPTH_MAP_BIT branch.
#[test]
fn the_parallax_jacobian_takes_camera_relative_derivatives() {
    let frag = include_str!("../../../vendor/bevy_pbr/src/render/pbr_fragment.wesl");
    let why = "#8261: an absolute f32 world position steps 0.0078 units at x ~ 70,000, so its per-pixel differences close up can be off by tens of percent";
    assert!(!frag.contains("dpdx(in.world_position") && !frag.contains("dpdy(in.world_position"), "{why}");
    assert!(frag.contains("let parallax_dp_dx = dpdx(parallax_p);") && frag.contains("let parallax_dp_dy = dpdy(parallax_p);"), "{why}");
    let rebuild = frag.split_once("fn parallax_camera_relative_position(frag_coord: vec4<f32>) -> vec3<f32> {").expect("the rebuild").1;
    let rebuild = &rebuild[..rebuild.find("\n}").expect("the rebuild's end")];
    for needle in ["view.main_pass_viewport", "uv_to_ndc(", "frag_coord.z", "position_ndc_to_view(", "direction_view_to_world("] {
        assert!(rebuild.contains(needle), "{why}: the rebuild uses {needle}");
    }
    for needle in ["world_position", "position_ndc_to_world", "position_view_to_world", "frag_coord_to_ndc", "view.viewport"] {
        assert!(!rebuild.contains(needle), "{why}: the rebuild takes no absolute position and reads the render size ({needle})");
    }
    // Every pass takes the rebuild but a forward decal, a depth-clamping pass and (#8437: the
    // Radeon 780M's driver lost the device with the rebuild beside the ray-traced lighting's code) a shader with
    // the ray-traced lighting compiled in.
    let lines: Vec<&str> = frag.lines().map(str::trim).collect();
    let gate_of = |statement: &str| {
        let at = lines.iter().position(|l| *l == statement).unwrap_or_else(|| panic!("{statement}"));
        lines[at - 1]
    };
    assert_eq!(
        gate_of("let parallax_p = parallax_camera_relative_position(in.position);"),
        "@if(VERTEX_UVS && VERTEX_UVS_A && VERTEX_TANGENTS && !MESHLET_MESH_MATERIAL_PASS && !FORWARD_DECAL && !UNCLIPPED_DEPTH_ORTHO_EMULATION && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME)"
    );
    assert_eq!(
        gate_of("let parallax_p = in.world_position.xyz;"),
        "@if(VERTEX_UVS && VERTEX_UVS_A && VERTEX_TANGENTS && !MESHLET_MESH_MATERIAL_PASS && (FORWARD_DECAL || UNCLIPPED_DEPTH_ORTHO_EMULATION || NVF_RT_SHADOWS || NVF_RTGI_VOLUME))"
    );
    // Uniform control flow: the captures stay before the per-material branch.
    let capture = frag.find("let parallax_dp_dx = dpdx(parallax_p);").unwrap();
    let branch = frag.find("if ((flags & pbr_types::STANDARD_MATERIAL_FLAGS_DEPTH_MAP_BIT) != 0u) {").expect("the depth-map branch");
    assert!(frag.find("let parallax_p = parallax_camera_relative_position(in.position);").unwrap() < capture && capture < branch);
}

/// #8261, the reason in numbers (made-up positions): the difference of two f32 positions 0.03
/// units apart (a close-up pixel's footprint) near world x = 70,000, where one f32 step is
/// 1/128, is off by more than 10 % somewhere in a small sweep; the same difference near the
/// camera (100 to 250 units, one step 1/65,536 below 256) stays within 0.1 %.
#[test]
fn absolute_f32_positions_cannot_hold_a_close_up_pixel_step() {
    let spacing = 0.03f64;
    let worst = |from: f64| {
        (0..1000)
            .map(|i| {
                let a = from + f64::from(i) * 0.000_731;
                let d = f64::from((a + spacing) as f32) - f64::from(a as f32);
                ((d - spacing) / spacing).abs()
            })
            .fold(0.0f64, f64::max)
    };
    let absolute = worst(70_000.0);
    assert!(absolute > 0.10, "absolute world position: worst {:.1} %", absolute * 100.0);
    for from in [100.0, 249.0] {
        let relative = worst(from);
        assert!(relative < 0.001, "camera-relative position from {from}: worst {:.3} %", relative * 100.0);
    }
}

/// #5134: a texel at full height is hit at the first tap, so the vendored march returns the
/// unshifted coordinates before any step (and before the relief refinement's step back), as
/// the terrain march does.
#[test]
fn the_vendored_march_returns_at_once_at_full_height() {
    let shader = include_str!("../../../vendor/bevy_pbr/src/render/parallax_mapping.wesl");
    let first_tap = shader.find("var texture_depth = sample_depth_map(uv, material_bind_group_slot);").expect("the first tap");
    let guard = shader.find("if texture_depth <= 0.0 {").expect("the top guard");
    assert!(shader[guard..].trim_start_matches("if texture_depth <= 0.0 {").trim_start().starts_with("return original_uv;"));
    let steep = shader.find("for (var i: i32 = 0; texture_depth > current_layer_depth").expect("the steep march");
    assert!(first_tap < guard && guard < steep, "the guard sits between the first tap and the march");
}

/// #2979 review: a material made on a copy of a drawn mesh (an actor's texture set, here one
/// giving a normal map to a shape whose drawn mesh has no tangents) records the drawn mesh's
/// tangents, so a later swap to a diffuse with a height map puts none on; the same material
/// built for its own mesh takes it.
#[test]
fn a_swap_on_a_copy_of_a_drawn_mesh_uses_the_drawn_meshs_tangents() {
    use crate::nif_spawn::{shape_material, shape_material_reusing_tangents, Props};
    use crate::texture::bc5_tests::triangle;
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let mut props = Props::default();
    props.textures = vec![r"walls\plain.dds".into(), r"walls\brick.dds".into()];
    let mut copy = triangle();
    let (mut swapped, _) = shape_material_reusing_tangents(&props, &mut copy, &mut cache, &pack.data, &mut images, None);
    assert!(copy.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(), "the copy gained tangents for the normal map");
    assert!(!swapped.extension.legacy.as_ref().unwrap().tangents, "the drawn mesh has none");
    assert_eq!(retexture(&mut swapped, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert!(swapped.base.depth_map.is_none() && !height_on(&swapped), "no height map the GPU would skip");
    let (mut own, _) = shape_material(&props, &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert!(own.extension.legacy.as_ref().unwrap().tangents);
    assert_eq!(retexture(&mut own, r"walls\stone.dds", &mut cache, &pack.data, &mut images, None), Retextured::HeightOnly);
    assert!(own.base.depth_map.is_some() && height_on(&own), "its own mesh: the height map goes on");
}

/// The metal gain override's value: a gain from 1 to 40 (the scalar file's range), nothing for
/// no value, a reason for anything else (the caller warns once and the sets keep their own).
#[test]
fn the_metal_gain_override_takes_a_gain_from_one_to_forty() {
    assert_eq!(parse_metal_gain(None), Ok(None));
    assert_eq!(parse_metal_gain(Some("  ")), Ok(None));
    assert_eq!(parse_metal_gain(Some("1")), Ok(Some(1.0)));
    assert_eq!(parse_metal_gain(Some(" 2.5 ")), Ok(Some(2.5)));
    assert_eq!(parse_metal_gain(Some("40")), Ok(Some(40.0)));
    assert!(parse_metal_gain(Some("0.5")).is_err_and(|e| e.contains("outside 1 to 40")));
    assert!(parse_metal_gain(Some("41")).is_err());
    assert!(parse_metal_gain(Some("NaN")).is_err(), "not in the range");
    assert!(parse_metal_gain(Some("bright")).is_err_and(|e| e.contains("not a number")));
    // The tests run without the variable: no override.
    if std::env::var_os(METAL_GAIN_ENV).is_none() {
        assert_eq!(metal_gain_override(), None);
    }
}

/// A set's gain: the override over the file over the default (12).
#[test]
fn a_sets_metal_gain_is_the_override_the_file_or_the_default() {
    let none = Scalars::default();
    let six = Scalars { metal_gain: Some(6.0), ..Scalars::default() };
    assert_eq!(set_metal_gain(&none, None), 12.0, "the default");
    assert_eq!(set_metal_gain(&six, None), 6.0, "the file wins over the default");
    assert_eq!(set_metal_gain(&six, Some(20.0)), 20.0, "the run's override wins over everything");
    assert_eq!(set_metal_gain(&none, Some(1.0)), 1.0);
}

/// The CPU mirror of the shader's lift (nif_material.wesl `nvf_metal_base`): one gain on all
/// channels, limited so the brightest reaches 1 (hue kept), never below the base, by the
/// metallic; gain 1 and metallic 0 leave the base as it is.
#[test]
fn the_metal_lift_keeps_the_hue_and_stops_at_one() {
    let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-5;
    let minigun = Vec3::new(0.03, 0.02, 0.015);
    // Under the limit: the plain gain.
    assert!(near(lifted_base(minigun, 12.0, 1.0), minigun * 12.0));
    // Over it: the brightest channel reaches exactly 1 and the ratios stay.
    let bronze = Vec3::new(0.4, 0.3, 0.2);
    let l = lifted_base(bronze, 12.0, 1.0);
    assert!((l.max_element() - 1.0).abs() < 1e-6, "{l}");
    assert!(near(l / l.x, bronze / bronze.x), "hue kept: {l}");
    assert!(near(l, Vec3::new(1.0, 0.75, 0.5)));
    // The experiment's per-channel clip would have shifted it: min(base x 12, 1) is white.
    assert!(near((bronze * 12.0).min(Vec3::ONE), Vec3::ONE));
    // No lift: gain 1, metallic 0, or a base already at 1.
    assert!(near(lifted_base(bronze, 1.0, 1.0), bronze));
    assert!(near(lifted_base(bronze, 40.0, 0.0), bronze));
    assert!(near(lifted_base(Vec3::new(1.0, 0.5, 0.1), 12.0, 1.0), Vec3::new(1.0, 0.5, 0.1)));
    // Half metallic: half way.
    assert!(near(lifted_base(bronze, 12.0, 0.5), (bronze + Vec3::new(1.0, 0.75, 0.5)) * 0.5));
    // Never below the base (a base colour above 1, a gain lane of 0 on a material without a set).
    assert!(near(lifted_base(Vec3::new(2.0, 1.0, 0.5), 12.0, 1.0), Vec3::new(2.0, 1.0, 0.5)));
    assert!(near(lifted_base(bronze, 0.0, 1.0), bronze));
    // Black stays black (the 1e-4 floor keeps the division finite).
    assert!(lifted_base(Vec3::ZERO, 40.0, 1.0).is_finite() && near(lifted_base(Vec3::ZERO, 40.0, 1.0), Vec3::ZERO));
}

/// The metal gain lane (`NifSurface::metal_gain`, the uniform's `terrain.y`): a build with a
/// set carries its gain, a build without one 0; a swap carries the new set's gain and the
/// legacy look's 0; restore, make_legacy and an unlit copy clear it.
#[test]
fn the_metal_gain_lane_follows_the_set_on_the_material() {
    use crate::nif_material::NifSurfaceUniform;
    use crate::nif_spawn::{shape_material, Props};
    use crate::texture::bc5_tests::triangle;
    if std::env::var_os(METAL_GAIN_ENV).is_some() {
        return; // an override replaces every set's gain
    }
    let pack = Pack::new();
    let mut cache = TextureCache::default();
    let mut images = Assets::<Image>::default();
    let props = |t: &str| {
        let mut p = Props::default();
        p.textures = vec![t.into()];
        p
    };
    let lane = |m: &crate::NifMaterial| (m.extension.metal_gain, NifSurfaceUniform::from(&m.extension).terrain.y);
    let (brick, _) = shape_material(&props(r"walls\brick.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    let (steel, _) = shape_material(&props(r"walls\steel.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    let (plain, _) = shape_material(&props(r"walls\plain.dds"), &mut triangle(), &mut cache, &pack.data, &mut images, None);
    assert_eq!(lane(&brick), (12.0, 12.0), "no metal_gain in brick's file: the default");
    assert_eq!(lane(&steel), (3.0, 3.0), "the scalar file's");
    assert_eq!(lane(&plain), (0.0, 0.0), "no set");
    // Swaps: the new set's gain, the legacy look's 0, back again.
    let mut m = plain.clone();
    assert_eq!(retexture(&mut m, r"walls\steel.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert_eq!(lane(&m), (3.0, 3.0));
    assert_eq!(retexture(&mut m, r"walls\brick.dds", &mut cache, &pack.data, &mut images, None), Retextured::Authored);
    assert_eq!(lane(&m), (12.0, 12.0), "never the old set's");
    assert_eq!(retexture(&mut m, r"walls\plain.dds", &mut cache, &pack.data, &mut images, None), Retextured::Legacy);
    assert_eq!(lane(&m), (0.0, 0.0));
    // A copy carries the lane (it is a field of the material).
    let copy = steel.clone();
    assert_eq!(lane(&copy), (3.0, 3.0));
    // Restore, make_legacy, an unlit copy: cleared.
    let mut restored = steel.clone();
    restore(&mut restored, steel.extension.legacy.as_ref().unwrap());
    assert_eq!(lane(&restored), (0.0, 0.0));
    let mut legacy_for_good = steel.clone();
    assert!(make_legacy(&mut legacy_for_good));
    assert_eq!(lane(&legacy_for_good), (0.0, 0.0));
    let mut unlit = steel.clone();
    clear_for_unlit_copy(&mut unlit);
    assert_eq!(lane(&unlit), (0.0, 0.0));
}
