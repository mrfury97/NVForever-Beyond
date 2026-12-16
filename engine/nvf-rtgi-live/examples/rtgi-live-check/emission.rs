//! A dark wall facing a screen. Two rays per wall probe, one normal to each quad.
//! For screen radiance L the moments are C0 = L/2 and Cz = L, so E on the +z wall is 1.5 L.

use super::fixtures::{any, rectangle, v, Fixture};
use super::gpu::Gpu;
use nvf_rtgi::{gathered, prepare, GatherConfig, Level, LightState, Material, SceneLimits, Source, Texture, Wrap, V3};
use nvf_rtgi_live::{probes_of, Config, Points, Tables, Target};

pub fn run(gpu: &Gpu) -> Result<bool, String> {
    let along = [v(0.0, 0.0, 1.0), v(0.0, 0.0, -1.0)];
    // One probe opposite each of the four glow texel centres.
    let at = [v(-8.0, 8.0, 1.0), v(8.0, 8.0, 1.0), v(-8.0, -8.0, 1.0), v(8.0, -8.0, 1.0)];
    let screen = Material { base: [0.0, 0.0, 0.0, 1.0], emission: [6.0, 0.5, 0.25], ..Material::default() };
    let legacy = Material { unlit: true, base: [0.5, 0.25, 2.0, 1.0], ..Material::default() };
    let corner = Material { glow: Some(0), ..screen };
    let mut passed = true;
    for (name, material, gain) in [("uniform", screen, 0.25), ("bright corner", corner, 0.25), ("gain zero", corner, 0.0), ("legacy unlit at gain zero", legacy, 0.0)] {
        let wall = rectangle(V3::ZERO, v(16.0, 0.0, 0.0), v(0.0, 16.0, 0.0), Material::default());
        let mut face = rectangle(v(0.0, 0.0, 8.0), v(16.0, 0.0, 0.0), v(0.0, -16.0, 0.0), material);
        face.0.uv0 = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut f = Fixture::new(name, vec![wall, face], LightState::default(), at.to_vec(), along.to_vec(), any);
        if material.glow.is_some() {
            let level = Level { width: 2, height: 2, texels: vec![[255; 4], [0; 4], [0; 4], [0; 4]] };
            f.textures.push(Some(Texture { levels: vec![level], srgb: true, wrap: [Wrap::Clamp; 2] }));
        }
        let scene = prepare(f.scene(&f.parts), &SceneLimits::default(), 1, &|| false).map_err(|e| e.to_string())?;
        let room = gpu.room(&Tables::new(&scene, &along)?)?;
        let points = Points::bare(at.to_vec());
        for source in [Source::Display, Source::Physical] {
            let light = LightState { source, ..LightState::default() };
            let cfg = GatherConfig { rays: 2, emission_gain: gain, ..GatherConfig::default() };
            let cpu = gathered(&scene, &light, &at, &along, &cfg, &|| false).map_err(|e| e.to_string())?;
            for window in [false, true] {
                let config = Config { emission_gain: gain, window, ..Config::default() };
                let bytes = gpu.run(Target::Moments, &room, &points, &light, &config)?;
                if material.unlit {
                    let high = Config { emission_gain: 4.0, ..config };
                    if gpu.run(Target::Moments, &room, &points, &light, &high)? != bytes {
                        return Err(format!("zero explicit emission changed probe bits in {source:?}, window {window}"));
                    }
                }
                let probes = probes_of(&bytes);
                let mut ok = probes.len() == at.len();
                for (i, (reference, probe)) in cpu.iter().zip(&probes).enumerate() {
                    let l = if material.unlit {
                        v(0.125, 0.0625, 0.25)
                    } else if material.glow.is_some() && i != 0 {
                        V3::ZERO
                    } else {
                        let emitted = V3(material.emission) * gain;
                        if source == Source::Display { emitted.min(V3([1.0; 3])) } else { emitted }
                    };
                    let e = probe.moments.c[0] + probe.moments.c[3];
                    let cpu_e = reference.c[0] + reference.c[3];
                    let close = |a: V3, b: V3| (0..3).all(|k| (a[k] - b[k]).abs() < 5e-5);
                    let agrees = close(e, cpu_e) && close(e, l * 1.5) && (probe.hits, probe.backs, probe.lamps, probe.shadow_rays) == (2, 0, 0, 0);
                    ok &= agrees;
                    if !agrees {
                        println!("    probe {i}: E {e:?}, CPU {cpu_e:?}, closed form {:?}", l * 1.5);
                    }
                }
                println!("{} emission, {name}, {source:?}, window {window}", if ok { "PASS" } else { "FAIL" });
                passed &= ok;
            }
        }
    }
    Ok(passed)
}
