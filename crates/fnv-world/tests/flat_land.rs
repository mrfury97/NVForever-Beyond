//! A LAND without heights (no `VHGT`) is flat at its worldspace's default land height
//! (#5681; `fnv_world::land::load_land`), on a synthetic plugin built in memory (no game
//! data): the Sharecropper Farms greenhouses (GreenhouseWorld01) have such LANDs under
//! rooms whose references stand at the default height, and no ground was drawn there.

use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_world::land::{load_land, HeightCache, LandParts, SIDE};
use fnv_world::WorldIndex;

const GREENHOUSE: u32 = 0x100;
const NO_DEFAULT: u32 = 0x200;
/// A LAND with layers only (DATA, no VHGT), as GreenhouseWorld01's (-1, -2).
const FLAT_LAND: u32 = 0x111;
/// A LAND with heights.
const HILL_LAND: u32 = 0x112;
/// A LAND without heights in a worldspace that names no default height.
const BARE_LAND: u32 = 0x211;

fn sub(sig: &[u8; 4], data: &[u8]) -> Subrecord {
    Subrecord { sig: *sig, data: data.to_vec(), extended: false }
}

fn record(sig: &[u8; 4], fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    [sig.as_slice(), &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

fn group(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
    [b"GRUP".as_slice(), &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
}

/// A VHGT whose heights are all `offset` × 8 (every step 0).
fn vhgt(offset: f32) -> Subrecord {
    sub(b"VHGT", &[offset.to_le_bytes().as_slice(), &[0u8; SIDE * SIDE], &[0; 3]].concat())
}

/// A worldspace with exterior cells `(cell FormID, grid x, LAND FormID, LAND subrecords)`.
fn world(fid: u32, extra: &[Subrecord], cells: &[(u32, i32, u32, Vec<Subrecord>)]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", b"W\0")];
    subs.extend_from_slice(extra);
    let wrld = record(b"WRLD", fid, &subs);
    let mut body = Vec::new();
    for (cell, x, land, land_subs) in cells {
        let xclc = [x.to_le_bytes(), 0i32.to_le_bytes(), 0u32.to_le_bytes()].concat();
        body.extend(record(b"CELL", *cell, &[sub(b"DATA", &[0]), sub(b"XCLC", &xclc)]));
        let land = record(b"LAND", *land, land_subs);
        body.extend(group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &land)));
    }
    let children = group(fid.to_le_bytes(), 1, &group([0; 4], 4, &group([0; 4], 5, &body)));
    [wrld, children].concat()
}

fn plugin() -> Vec<u8> {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let tes4 = record(b"TES4", 0, &[sub(b"HEDR", &hedr)]);
    let data = sub(b"DATA", &30u32.to_le_bytes());
    let dnam = sub(b"DNAM", &[1000f32.to_le_bytes(), 0f32.to_le_bytes()].concat());
    let worlds = [
        world(GREENHOUSE, &[dnam], &[(0x101, -1, FLAT_LAND, vec![data.clone()]), (0x102, 0, HILL_LAND, vec![sub(b"DATA", &31u32.to_le_bytes()), vhgt(50.0)])]),
        world(NO_DEFAULT, &[], &[(0x201, 0, BARE_LAND, vec![data])]),
    ]
    .concat();
    [tes4, group(*b"WRLD", 0, &worlds)].concat()
}

#[test]
fn a_land_without_heights_is_flat_at_its_worldspaces_default_height() {
    let bytes = plugin();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let plugins = [Plugin::parse(&bytes, "Greenhouse.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let index = WorldIndex::build(&lo, &schema);
    assert_eq!(index.worldspaces[&GREENHOUSE].default_land_height, Some(1000.0));

    let flat = load_land(&lo, &schema, FLAT_LAND, LandParts::ALL).unwrap();
    let heights = flat.heights.expect("flat heights");
    assert_eq!(heights.len(), SIDE * SIDE);
    assert!(heights.iter().all(|h| *h == 1000.0), "{:?}", &heights[..4]);
    assert!(flat.normals.unwrap().iter().all(|n| *n == [0, 0, 127]));

    // A LAND with heights keeps its own.
    let hill = load_land(&lo, &schema, HILL_LAND, LandParts::HEIGHTS).unwrap();
    assert!(hill.heights.unwrap().iter().all(|h| *h == 400.0));
    // No default height named: no heights, as before.
    assert_eq!(load_land(&lo, &schema, BARE_LAND, LandParts::HEIGHTS).unwrap().heights, None);
}

/// The kept heights are the record's own, whether it has them, is flat or has none, and
/// asking again reads nothing (the same allocation comes back; #9598).
#[test]
fn kept_heights_are_the_lands_own_and_read_once() {
    let bytes = plugin();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let plugins = [Plugin::parse(&bytes, "Greenhouse.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let kept = HeightCache::default();
    for land in [FLAT_LAND, HILL_LAND, BARE_LAND, 0x999] {
        let own = load_land(&lo, &schema, land, LandParts::HEIGHTS).and_then(|l| l.heights);
        assert_eq!(kept.heights(&lo, &schema, land).as_deref(), own.as_ref(), "{land:08X}");
    }
    let (a, b) = (kept.heights(&lo, &schema, HILL_LAND).unwrap(), kept.heights(&lo, &schema, HILL_LAND).unwrap());
    assert!(std::sync::Arc::ptr_eq(&a, &b));
}

/// What the height under one actor costs, read from the record each time and kept
/// (#9598): `cargo test --release --locked -p fnv-world --test flat_land -- --ignored
/// --nocapture`. The synthetic LAND holds heights only, uncompressed: the game's own, with
/// normals, colours and layers to inflate, cost more to read.
#[test]
#[ignore = "a measurement, not a check"]
fn bench_the_height_under_an_actor() {
    let bytes = plugin();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let plugins = [Plugin::parse(&bytes, "Greenhouse.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let kept = HeightCache::default();
    const N: u32 = 2000;
    let time = |f: &dyn Fn() -> f32| {
        let t = std::time::Instant::now();
        for _ in 0..N {
            std::hint::black_box(f());
        }
        t.elapsed().as_secs_f64() * 1e6 / f64::from(N)
    };
    let read = time(&|| load_land(&lo, &schema, HILL_LAND, LandParts::HEIGHTS).unwrap().heights.unwrap()[0]);
    let again = time(&|| kept.heights(&lo, &schema, HILL_LAND).unwrap()[0]);
    println!("the height under one actor: {read:.2} us read from the record, {again:.3} us kept");
}
