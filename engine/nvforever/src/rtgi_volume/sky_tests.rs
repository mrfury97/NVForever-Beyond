//! The exterior window's volume (#3009 exterior S3, rtgi-volume.md "The exterior window") without a
//! GPU: the uniform's row, V's CPU twin, the light's twin, the made window and its check, the request,
//! the visit outdoors and the shader's text.

use super::made::{made_sky, sky_keeps, sky_low, sky_open, sky_texels, SKY_OPEN, SKY_POINTS};
use super::*;
use crate::lights::unix_lines;
use crate::sky::cartographer_live_tests::test_streamer;
use crate::sun_visibility::tests::{block_after, resolve_known};

const OUT: Place = Place { cell: 0x000D_A726, travels: 2, game: Some(7) };

// ---------------------------------------------------------------------------------------
// V.

/// The kernel's moments (S2, contract "As built"): N rays over the whole sphere, S0 the share that
/// met nothing, S_up = 2 sum(miss d.y) / N.
fn moments(s0: f32, s_up: f32) -> impl Fn(f32) -> f32 {
    move |n_up| sky_visibility(s0, s_up, n_up)
}

#[test]
fn open_ground_sees_all_and_a_roof_none() {
    let ups: Vec<f32> = (0..=20).map(|i| -1.0 + 0.1 * i as f32).collect();
    // Open flat ground: S0 1/2, S_up 1/2. Every normal that does not face down past -1/2 keeps the
    // stock light, exactly.
    let ground = moments(0.5, 0.5);
    for n_up in ups.iter().copied().filter(|n| *n >= -0.5) {
        assert_eq!(ground(n_up), 1.0, "open ground, n_up {n_up}");
    }
    assert_eq!(ground(-1.0), 0.0, "a face looking straight down at open ground sees no sky");
    // Open air, nothing met: 1 everywhere (2 clamped for a side-facing normal).
    let air = moments(1.0, 0.0);
    assert!(ups.iter().all(|n| air(*n) == 1.0));
    // Under an infinite roof, nothing open: 0 everywhere.
    let roof = moments(0.0, 0.0);
    assert!(ups.iter().all(|n| roof(*n) == 0.0));
    // Beside an infinite wall, about a quarter and a quarter: half the sky of open ground.
    let wall = moments(0.25, 0.25);
    assert!((wall(0.0) - 0.5).abs() < 1e-6 && (wall(1.0) - 0.5).abs() < 1e-6);
    // Within 0..1 always, monotone in what is open.
    for n_up in ups.iter().copied() {
        let v: Vec<f32> = (0..=10).map(|i| sky_visibility(0.05 * i as f32, 0.05 * i as f32, n_up)).collect();
        assert!(v.iter().all(|v| (0.0..=1.0).contains(v)) && v.windows(2).all(|w| w[0] <= w[1]), "{n_up}: {v:?}");
    }
}

/// The shader's V is the twin's, word for word, and the window's light reads nothing of a room's fit.
#[test]
fn the_shader_has_the_twin_and_its_own_block() {
    let source = unix_lines(include_str!("../rtgi_volume.wesl"));
    let wesl = resolve_known(&source, &[("NVF_RT_BOUNCE_CONTACT", false)]);
    let v = block_after(&wesl, "fn nvf_rtgi_sky_visibility(");
    assert!(v.contains("return clamp((s0 + s_up * n_up) / max(0.5 + 0.5 * n_up, 0.25), 0.0, 1.0);"), "{v}");
    let light = block_after(&wesl, "fn nvf_rtgi_sky_light(");
    for room in ["nvf_rtgi.fit", "nvf_rtgi.light.x", "nvf_rtgi.direction", "textureSample"] {
        assert!(!light.contains(room), "the window's light reads {room}");
    }
    assert!(light.contains("nvf_rtgi_sky_visibility(nvf_rtgi_sky_moments.y * per, nvf_rtgi_sky_moments.z * per, n.y)"));
    // Faded by the support (all there is from the thin support up, as a room's read), the share and
    // the window's edge.
    assert!(light.contains("let here = min(support / NVF_RTGI_SKY_THIN, 1.0) * clamp(nvf_rtgi.light.z, 0.0, 1.0) * nvf_rtgi_sky_edge(p);"), "{light}");
    assert!(light.contains("if here == 1.0 {\n        return lit;"), "{light}");
    assert!(light.contains("return stock + here * (lit - stock);"), "{light}");
    assert!(wesl.contains("const NVF_RTGI_SKY_THIN: f32 = 0.25;") && nvf_rtgi::THIN == 0.25, "the window's thin support is a room's");
    assert!(wesl.contains("const NVF_RTGI_SKY_EDGE: f32 = 6.0;"));
    let edge = block_after(&wesl, "fn nvf_rtgi_sky_edge(");
    for line in [
        "let q = (p - nvf_rtgi.origin.xyz) * nvf_rtgi.origin.w;",
        "let inside = min(q, nvf_rtgi.dimensions.xyz - 1.0 - q);",
        "return clamp(min(min(inside.x, inside.y), inside.z) / NVF_RTGI_SKY_EDGE, 0.0, 1.0);",
    ] {
        assert!(edge.contains(line), "{edge}");
    }
    // The bounce takes the window's gain (`sky.z`, the sun's aid) and the look's openness (`sky.w`)
    // over what the sky's shadowing took; a room's light never reads either.
    assert!(light.contains("let sky_bounce = nvf_rtgi.light.y * nvf_rtgi.sky.z * mix(1.0 - visible, 1.0, nvf_rtgi.sky.w) * read.e * occlusion;"), "{light}");
    assert!(!block_after(&wesl, "fn nvf_rtgi_light(").contains("sky.z") && !block_after(&wesl, "fn nvf_rtgi_light(").contains("sky.w"));
    // The moments are of the same four reads, set before anything is returned; outside, zero.
    let read = block_after(&wesl, "fn nvf_rtgi_read(");
    let at = |s: &str| read.find(s).unwrap_or_else(|| panic!("{s}"));
    assert!(at("nvf_rtgi_sky_moments = vec3(0.0);") < at("return NvfRtgiRead(vec3(0.0), 0.0);"));
    assert!(at("let cz = textureSampleLevel(") < at("nvf_rtgi_sky_moments = vec3(c0.a, cy.a, cz.a);"));
    assert!(at("nvf_rtgi_sky_moments = vec3(c0.a, cy.a, cz.a);") < at("let w = 1.0 / max(c0.a, nvf_rtgi.fit.z);"));
    // The room's light is left for the window's only where `sky.x` says so, after the read and before k.
    let room = block_after(&wesl, "fn nvf_rtgi_light(");
    let at = |s: &str| room.find(s).unwrap_or_else(|| panic!("{s}"));
    assert!(at("let read = nvf_rtgi_read(p, g, n);") < at("if nvf_rtgi.sky.x > 0.5 {") && at("if nvf_rtgi.sky.x > 0.5 {") < at("let k = "));
    assert!(room.contains("return nvf_rtgi_sky_light(ambient, sum, occlusion, read, n, p);"));
    // The uniform's last two fields: the sky's row, then the physical row.
    let uniform = block_after(&wesl, "struct NvfRtgiVolume {");
    let fields = uniform.trim_end().trim_end_matches('}').trim_end();
    assert!(fields.ends_with("physical: vec4<f32>,"), "{uniform}");
    let (sky, physical) = (fields.find("sky: vec4<f32>,").expect("the sky's row"), fields.find("physical: vec4<f32>,").expect("the physical row"));
    assert!(sky < physical && !fields[sky + "sky: vec4<f32>,".len()..physical].contains(": vec4<f32>,"), "{uniform}");
}

// ---------------------------------------------------------------------------------------
// The light's twin.

fn linear(x: Vec3) -> Vec3 {
    x.max(Vec3::ZERO).powf(2.2)
}

/// What the uniform gives the window's light: the strength of the sky's removal, the share, the
/// look's openness of the bounce (`sky.w`), and the fragment's `nvf_rtgi_sky_edge`.
#[derive(Clone, Copy, Debug)]
struct Window {
    strength: f32,
    share: f32,
    open: f32,
    edge: f32,
}

/// Strength and share, the Pronounced openness (the bounce added wherever it is) and no edge.
fn window(strength: f32, share: f32) -> Window {
    Window { strength, share, open: 1.0, edge: 1.0 }
}

/// rtgi_volume.wesl `nvf_rtgi_sky_light` on the CPU, statement by statement (`bounce` the gains
/// times E times the occlusion).
fn sky_light(ambient: Vec3, sum: Vec3, (support, s0m, supm): (f32, f32, f32), n_up: f32, w: Window, bounce: Vec3) -> Vec3 {
    let per = 1.0 / support.max(1e-4);
    let visible = sky_visibility(s0m * per, supm * per, n_up);
    let removed = (1.0 - visible) * w.strength;
    // mix(1 - V, 1, open), as WGSL defines it.
    let sky_bounce = bounce * ((1.0 - visible) + (1.0 - (1.0 - visible)) * w.open);
    let stock = linear(sum);
    let q = 1.0 - removed;
    let mut base = stock;
    if q < 1.0 {
        let direct = stock - linear(ambient);
        base = (direct + linear(q * ambient)).clamp(Vec3::ZERO, stock);
    }
    let lit = base + sky_bounce;
    let here = (support / nvf_rtgi::THIN).min(1.0) * w.share.clamp(0.0, 1.0) * w.edge;
    if here == 1.0 {
        return lit;
    }
    stock + here * (lit - stock)
}

/// rtgi_volume.wesl `nvf_rtgi_sky_edge` on the CPU: of the point `q` in spacings from the window's
/// first point, in a window of `dims` points.
fn sky_edge(q: Vec3, dims: Vec3) -> f32 {
    let inside = q.min(dims - 1.0 - q);
    (inside.min_element() / 6.0).clamp(0.0, 1.0)
}

#[test]
fn with_all_the_sky_or_no_support_the_light_is_the_stock_one_exactly() {
    let cases = [(Vec3::new(0.3, 0.25, 0.2), Vec3::new(0.7, 0.62, 0.5)), (Vec3::splat(0.1), Vec3::splat(0.12)), (Vec3::ZERO, Vec3::new(1.4, 0.0, 0.3))];
    for (ambient, sum) in cases {
        for n_up in [-0.5, 0.0, 0.3, 1.0] {
            // Supports whose inverse is exact, so V comes to 1 exactly (at others it is 1 within rounding).
            for support in [0.25, 0.5, 1.0] {
                for share in [0.0, 0.5, 1.0] {
                    for strength in [0.0, 0.6, 1.0] {
                        // Open ground at any support (m S0 and m S_up both m / 2).
                        for o in [0.0, 0.5, 1.0] {
                            let w = Window { open: o, ..window(strength, share) };
                            let open = sky_light(ambient, sum, (support, 0.5 * support, 0.5 * support), n_up, w, Vec3::ZERO);
                            assert_eq!(open, linear(sum), "{ambient} {sum} {n_up} {support} {share} {strength} {o}");
                            // Under the Faithful look (open 0) a bounce adds nothing where V is 1.
                            let faithful = Window { open: 0.0, ..w };
                            let bounced = sky_light(ambient, sum, (support, 0.5 * support, 0.5 * support), n_up, faithful, Vec3::new(0.05, 0.2, 0.01));
                            assert_eq!(bounced, linear(sum), "Faithful, open ground: {ambient} {sum} {n_up} {support} {share} {strength}");
                        }
                    }
                }
            }
            // No point counts: whatever the moments say.
            assert_eq!(sky_light(ambient, sum, (0.0, 0.0, 0.0), n_up, window(1.0, 1.0), Vec3::splat(0.1)), linear(sum));
            // On the window's faces: whatever the moments and the bounce say.
            let face = Window { edge: 0.0, ..window(1.0, 1.0) };
            assert_eq!(sky_light(ambient, sum, (1.0, 0.0, 0.0), n_up, face, Vec3::splat(0.1)), linear(sum));
        }
    }
}

#[test]
fn a_hidden_point_loses_the_strength_of_its_ambient() {
    let (ambient, sum) = (Vec3::new(0.3, 0.3, 0.3), Vec3::new(0.7, 0.7, 0.7));
    let hidden = sky_light(ambient, sum, (1.0, 0.0, 0.0), 1.0, window(0.6, 1.0), Vec3::ZERO);
    assert!((hidden - (linear(sum) - linear(ambient) + linear(0.4 * ambient))).abs().max_element() < 1e-6);
    // From the thin support up, the whole change (the ground's points under cover partly below
    // ground: no banding with the height); half the thin support, half the change; the share and
    // the edge likewise.
    let thin = sky_light(ambient, sum, (nvf_rtgi::THIN, 0.0, 0.0), 1.0, window(0.6, 1.0), Vec3::ZERO);
    assert!((thin - hidden).abs().max_element() < 1e-6);
    let half = sky_light(ambient, sum, (0.5 * nvf_rtgi::THIN, 0.0, 0.0), 1.0, window(0.6, 1.0), Vec3::ZERO);
    assert!((half - (linear(sum) + 0.5 * (hidden - linear(sum)))).abs().max_element() < 1e-6);
    let shared = sky_light(ambient, sum, (1.0, 0.0, 0.0), 1.0, window(0.6, 0.5), Vec3::ZERO);
    assert!((shared - half).abs().max_element() < 1e-6);
    let edged = sky_light(ambient, sum, (1.0, 0.0, 0.0), 1.0, Window { edge: 0.5, ..window(0.6, 1.0) }, Vec3::ZERO);
    assert!((edged - half).abs().max_element() < 1e-6);
    // A bounce is added, in linear light: in the open as the look's openness says (Pronounced all
    // of it, Softer half, Faithful none), where the sky is hidden all of it whatever the look.
    let open_with = |o: f32| sky_light(ambient, sum, (1.0, 0.5, 0.5), 1.0, Window { open: o, ..window(0.6, 1.0) }, Vec3::splat(0.05));
    assert!((open_with(1.0) - (linear(sum) + Vec3::splat(0.05))).abs().max_element() < 1e-6);
    assert!((open_with(0.5) - (linear(sum) + Vec3::splat(0.025))).abs().max_element() < 1e-6);
    assert_eq!(open_with(0.0), linear(sum), "Faithful: the stock light in the open, exactly");
    for o in [0.0, 0.5, 1.0] {
        let under = sky_light(ambient, sum, (1.0, 0.0, 0.0), 1.0, Window { open: o, ..window(0.6, 1.0) }, Vec3::splat(0.05));
        assert!((under - (hidden + Vec3::splat(0.05))).abs().max_element() < 1e-6, "{o}");
    }
}

#[test]
fn the_goodsprings_porch_keeps_the_stock_lamp_increment() {
    // [observed] Goodsprings at 22:00, 2026-11-28 (reported ambient, rounded to three decimals).
    let ambient = Vec3::new(0.427, 0.452, 0.752);
    let sum = ambient + Vec3::splat(0.5);
    let wall = |s| sky_light(ambient, s, (1.0, 0.05, 0.05), 1.0, window(0.6, 1.0), Vec3::ZERO);
    assert!((wall(sum) - Vec3::new(0.721, 0.755, 1.202)).abs().max_element() < 0.001);
    assert!(((wall(sum) - wall(ambient)) - (linear(sum) - linear(ambient))).abs().max_element() < 1e-6);
}

#[test]
fn a_wall_with_only_ambient_gets_the_shaded_ambient_exactly() {
    let ambient = Vec3::new(0.0, 0.452, 0.752);
    for visible in [0.0, 0.1, 0.5, 1.0] {
        for strength in [0.0, 0.6, 0.999, 1.0] {
            let q = 1.0 - (1.0 - visible) * strength;
            let wall = sky_light(ambient, ambient, (1.0, 0.5 * visible, 0.0), 0.0, window(strength, 1.0), Vec3::ZERO);
            assert_eq!(wall, linear(q * ambient), "V {visible}, strength {strength}");
        }
    }
}

#[test]
fn without_bounce_each_channel_is_between_black_and_stock() {
    let ambient = Vec3::new(0.427, 0.452, 0.752);
    for sum in [Vec3::ZERO, ambient, ambient + Vec3::splat(0.5), Vec3::new(1.3, 0.2, 0.0)] {
        for support in [0.0, 0.125, 1.0] {
            for visible in [0.0, 0.1, 0.9999999, 1.0] {
                for strength in [0.0, 0.6, 1.0] {
                    let moments = (support, 0.5 * visible * support, 0.0);
                    let light = sky_light(ambient, sum, moments, 0.0, window(strength, 1.0), Vec3::ZERO);
                    assert!(light.is_finite() && light.cmpge(Vec3::ZERO).all() && light.cmple(linear(sum)).all(), "{light}");
                }
            }
        }
    }
}

/// The window's light fades out over the last six spacings to its faces: 0 on and beyond them, 1
/// from six in, so its edge does not jump with a recentre.
#[test]
fn the_window_fades_out_to_its_faces() {
    let dims = Vec3::new(64.0, 24.0, 64.0);
    assert_eq!(sky_edge(Vec3::new(32.0, 8.0, 32.0), dims), 1.0, "the camera's anchor");
    assert_eq!(sky_edge(Vec3::new(0.0, 8.0, 32.0), dims), 0.0, "a face");
    assert_eq!(sky_edge(Vec3::new(63.0, 8.0, 32.0), dims), 0.0, "the far face");
    assert_eq!(sky_edge(Vec3::new(-3.0, 8.0, 32.0), dims), 0.0, "beyond it");
    assert_eq!(sky_edge(Vec3::new(32.0, 3.0, 32.0), dims), 0.5, "half way up the bottom's fade");
    assert_eq!(sky_edge(Vec3::new(32.0, 17.0, 6.0), dims), 1.0, "six in from the top and a side");
    assert_eq!(sky_edge(Vec3::new(1.5, 20.0, 32.0), dims), 0.25, "the nearest face decides");
}

// ---------------------------------------------------------------------------------------
// The uniform and the request.

#[test]
fn the_uniform_has_the_sky_row() {
    assert_eq!(RtgiVolumeUniform::min_size().get(), 128, "96 bytes, the sky's row and the physical row");
    assert_eq!(RtgiVolumeUniform::empty().sky, Vec4::ZERO, "the stock light's: a room's read");
    let low = sky_low(Vec3::new(-68_000.0, 4_800.0, 8_700.0));
    let window = RtgiRequest::window(OUT, 1, Arc::new(made_sky(low)), 0.6, 1.0).expect("the made window");
    let u = window.uniform();
    assert_eq!(u.sky, Vec4::new(1.0, 0.6, 1.0, 0.0), "the gain on the bounce 1 unless asked");
    // The sun's gain: as asked within 0..4, 1 for what is no number; a room's request has none.
    let gained = |g: f32| RtgiRequest::window(OUT, 1, Arc::new(made_sky(low)), 0.6, 1.0).unwrap().with_sun_gain(g).uniform().sky;
    assert_eq!([gained(2.5), gained(9.0), gained(-1.0), gained(f32::NAN)].map(|s| s.z), [2.5, 4.0, 0.0, 1.0]);
    assert_eq!(gained(2.5), Vec4::new(1.0, 0.6, 2.5, 0.0));
    assert_eq!((u.fit, u.light, u.direction), (Vec4::new(0.0, 0.0, nvf_rtgi::THIN, 0.0), Vec4::new(1.0, 1.0, 1.0, 0.0), 0.0), "the window's neutral constants");
    assert_eq!(window.clone().viewed(3.0).uniform().light.w, 3.0);
    assert!(window.exterior && window.key().solved && window.place() == OUT && window.revision() == 1);
    assert_eq!(RtgiRequest::window(OUT, 1, Arc::new(made_sky(low)), 7.0, -1.0).unwrap().uniform().sky.y, 1.0, "the strength within 0..1");
    // The look's openness of the bounce (`sky.w`): 0 unless asked, as asked within 0..1, 0 for what
    // is no number.
    let opened = |o: f32| RtgiRequest::window(OUT, 1, Arc::new(made_sky(low)), 0.6, 1.0).unwrap().with_sun_open(o).uniform().sky;
    assert_eq!([opened(0.5), opened(3.0), opened(-1.0), opened(f32::NAN)].map(|s| s.w), [0.5, 1.0, 0.0, 0.0]);
    assert_eq!(opened(0.5), Vec4::new(1.0, 0.6, 1.0, 0.5));
    let empty = RtgiRequest::window_empty(OUT, 1);
    assert!(empty.exterior && !empty.key().solved && empty.uniform() == RtgiVolumeUniform::empty());
    // A room's request keeps its uniform as it was, the sky off.
    let room = RtgiRequest::solved(OUT, 1, Arc::new(made::made([0; 3])), made::FIT, 1.0).unwrap();
    assert!(!room.exterior && room.uniform().sky == Vec4::ZERO);
    assert_eq!(room.with_sun_open(1.0).uniform().sky, Vec4::ZERO, "a room's has no openness");
}

#[test]
fn the_strength_aid_clamps() {
    assert_eq!(strength_of("0.3"), Some(0.3));
    assert_eq!(strength_of(" 2 "), Some(1.0));
    assert_eq!(strength_of("-1"), Some(0.0));
    assert_eq!(strength_of("NaN"), None);
    assert_eq!(strength_of("strong"), None);
    assert_eq!(SKY_STRENGTH, 0.6);
}

/// Outdoors the visit is the worldspace's, with the travels and the game; indoors none of it.
#[test]
fn the_visit_outdoors() {
    let outside = test_streamer(None);
    let inside = test_streamer(Some(5));
    // Without the world's data there is no worldspace to name.
    assert_eq!(exterior_place(Some(&outside), None, None), None);
    assert_eq!(exterior_place(Some(&inside), None, None), None);
    assert_eq!(here(Some(&inside), None, None), Some(Place { cell: 5, travels: inside.travels, game: None }));
    assert_eq!(here(Some(&outside), None, None), None);
    assert_eq!(place(Some(&outside), None), None, "the interiors' own visit is as it was");
}

// ---------------------------------------------------------------------------------------
// The made window and its check.

#[test]
fn the_made_window_is_what_it_says() {
    let low = sky_low(Vec3::new(-68_000.0, 4_800.0, 8_700.0));
    let v = made_sky(low);
    assert_eq!(v.atlas, [50, 26, 200]);
    assert_eq!(v.origin, low.map(|c| c as f32 * 64.0));
    window_check(&v).expect("the made window passes");
    assert!(nvf_rtgi::Reader::new(&v).is_err(), "a room's reader refuses the sky's alphas");
    // The bands: open, then less and less, along x; strips without support along z.
    assert_eq!(SKY_OPEN[0], 1.0);
    assert_eq!(sky_open([0, 0, 4]), Some(1.0));
    assert_eq!(sky_open([4, 0, 4]), Some(0.75));
    assert_eq!(sky_open([16, 0, 4]), Some(0.0));
    assert_eq!(sky_open([-1, 0, 4]), Some(0.75), "the bands go on below zero");
    assert_eq!(sky_open([0, 0, 0]), None);
    assert_eq!(sky_open([0, 0, -29]), None);
    // An open band is open ground (S0 = S_up = 1/2): V 1; a closed one V 0.
    let open = sky_texels([0, 0, 4]);
    assert_eq!(sky_visibility(open[2][3] / open[0][3], open[3][3] / open[0][3], 1.0), 1.0);
    let closed = sky_texels([16, 0, 4]);
    assert_eq!(sky_visibility(closed[2][3] / closed[0][3], closed[3][3] / closed[0][3], 0.0), 0.0);
    assert_eq!(sky_texels([0, 0, 0]), [[0.0; 4]; nvf_rtgi::SLABS], "a point that does not count is all zeros");
    let reached = v.counts.reached;
    assert!(reached > 0 && reached < v.counts.points && v.counts.points == SKY_POINTS.iter().product::<u32>() as usize);
    // Another window is made when the camera leaves the middle half.
    let centre = [-1062, 75, 136];
    assert!(sky_keeps(centre, Vec3::new(-1062.0 * 64.0, 75.0 * 64.0, 136.0 * 64.0)));
    assert!(sky_keeps(centre, Vec3::new((-1062.0 + 12.0) * 64.0, 0.0, 136.0 * 64.0)));
    assert!(!sky_keeps(centre, Vec3::new((-1062.0 + 13.0) * 64.0, 0.0, 136.0 * 64.0)));
}

#[test]
fn the_check_refuses_what_is_not_a_window() {
    let v = made_sky([0, 0, 0]);
    let set = |v: &SolvedVolume, texel: usize, k: usize, value: f32| {
        let mut w = v.clone();
        w.rgba16f_le[8 * texel + 2 * k..8 * texel + 2 * k + 2].copy_from_slice(&half::f16::from_f32(value).to_le_bytes());
        w
    };
    let [aw, ah, _] = v.atlas.map(|s| s as usize);
    let deep = SKY_POINTS[2] as usize + 2;
    // A point that counts, [1, 1, 5] padded (z 4 of the grid, past the strip).
    let point = |slab: usize| ((5 + slab * deep) * ah + 1) * aw + 1;
    assert!(window_check(&v).is_ok());
    assert!(window_check(&set(&v, 0, 3, 1.0)).is_err(), "the shell");
    assert!(window_check(&set(&v, point(2), 3, 1.5)).is_err(), "m S0 above m");
    assert!(window_check(&set(&v, point(2), 3, -0.5)).is_err(), "m S0 below 0");
    assert!(window_check(&set(&v, point(3), 3, -1.0)).is_ok(), "m S_up down to -m");
    assert!(window_check(&set(&v, point(3), 3, 1.5)).is_err(), "m S_up above m");
    assert!(window_check(&set(&v, point(0), 3, 1.5)).is_err(), "m above 1");
    assert!(window_check(&set(&v, point(0), 0, f32::INFINITY)).is_err(), "not finite");
    assert!(window_check(&SolvedVolume { origin: [1.0, 0.0, 0.0], ..v.clone() }).is_err(), "the origin off the spacing's multiples");
    assert!(window_check(&SolvedVolume { atlas: [50, 26, 199], ..v.clone() }).is_err(), "the atlas");
    let mut short = v.clone();
    short.rgba16f_le.pop();
    assert!(window_check(&short).is_err(), "the bytes");
}
