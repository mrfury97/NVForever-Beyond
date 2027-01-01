//! [documented] GPU upload and shader consistency checks for the lookup tables in nvf-atmosphere.

pub(crate) use nvf_atmosphere::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect,
    TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};

/// GPU resource holding the packed `256 × 96` `Rgba16Float` Hillaire 2020 atmosphere LUT
/// handle shared by `SkyDisplay` (`sky.wesl`) and `PhysicalAerialPlugin`.
#[derive(Resource, Default)]
pub struct AtmoLutState {
    pub handle: Option<Handle<Image>>,
    last_clearness: Option<f32>,
    bytes: Vec<u8>,
    sent: u64,
}

#[derive(Resource, Default)]
struct AtmoLutUpload {
    pending: Option<(Handle<Image>, Vec<u8>)>,
    last_sent: u64,
}

pub struct AtmoLutsPlugin;

impl Plugin for AtmoLutsPlugin {
    fn build(&self, app: &mut App) {
        if !nvf_assets::authored::physical_pbr() {
            return;
        }
        app.init_resource::<AtmoLutState>()
            .add_systems(Startup, init_atmo_lut_image)
            .add_systems(Update, update_atmo_lut.after(crate::sky::update_sky));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .init_resource::<AtmoLutUpload>()
                .add_systems(ExtractSchedule, extract_atmo_lut)
                .add_systems(Render, write_atmo_lut.in_set(RenderSystems::PrepareResources));
        }
    }
}

fn init_atmo_lut_image(mut state: ResMut<AtmoLutState>, mut images: ResMut<Assets<Image>>) {
    let luts = cached_luts(1.0);
    luts.pack_rgba16f(&mut state.bytes);
    let mut img = Image::new(
        Extent3d { width: LUT_WIDTH, height: LUT_HEIGHT, depth_or_array_layers: 1 },
        TextureDimension::D2,
        state.bytes.clone(),
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Nearest,
        ..Default::default()
    });
    state.handle = Some(images.add(img));
    state.last_clearness = Some(1.0);
}

fn update_atmo_lut(
    sky: Option<Res<crate::sky::SkyState>>,
    mut state: ResMut<AtmoLutState>,
    mut mats: ResMut<Assets<crate::sky::SkyMaterial>>,
    sky_parts: Query<&MeshMaterial3d<crate::sky::SkyMaterial>>,
) {
    let Some(sky) = sky else { return };
    let Some(handle) = state.handle.clone() else { return };
    // Ensure every SkyMaterial binds the shared packed atmosphere LUT.
    for mat_h in &sky_parts {
        if let Some(mat) = mats.get(&mat_h.0) {
            if mat.extension.atmo_lut.as_ref() != Some(&handle) {
                if let Some(mut m) = mats.get_mut(&mat_h.0) {
                    m.extension.atmo_lut = Some(handle.clone());
                }
            }
        }
    }
    let clearness = sky.physical_sky_clearness();
    if state.last_clearness.is_some_and(|prev| (prev - clearness).abs() < CLEARNESS_STEP) {
        return;
    }
    let luts = cached_luts(clearness);
    luts.pack_rgba16f(&mut state.bytes);
    state.last_clearness = Some(clearness);
    state.sent += 1;
}

fn extract_atmo_lut(state: Extract<Option<Res<AtmoLutState>>>, mut upload: ResMut<AtmoLutUpload>) {
    let Some(state) = state.as_deref() else { return };
    if state.sent == upload.last_sent {
        return;
    }
    if let Some(handle) = state.handle.clone() {
        upload.pending = Some((handle, state.bytes.clone()));
        upload.last_sent = state.sent;
    }
}

fn write_atmo_lut(
    mut upload: ResMut<AtmoLutUpload>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
) {
    let Some((handle, bytes)) = upload.pending.take() else { return };
    let Some(gpu) = gpu_images.get(handle.id()) else {
        upload.pending = Some((handle, bytes));
        return;
    };
    queue.write_texture(
        TexelCopyTextureInfo {
            texture: &gpu.texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        &bytes,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(LUT_WIDTH * BYTES_PER_TEXEL),
            rows_per_image: Some(LUT_HEIGHT),
        },
        Extent3d { width: LUT_WIDTH, height: LUT_HEIGHT, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` with all whitespace removed: the shader comparisons below ignore layout.
    fn squash(src: &str) -> String {
        src.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// The body of function `name` in squashed `src`, from its opening brace to the matching one.
    fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
        let at = src.find(&format!("fn{name}(")).unwrap_or_else(|| panic!("fn {name} not found"));
        let open = at + src[at..].find('{').expect("a body");
        let mut depth = 0usize;
        for (i, ch) in src[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &src[open..=open + i];
                    }
                }
                _ => {}
            }
        }
        panic!("fn {name}: no end");
    }

    /// The part of `text` from `start` to the first `end` after it (both included).
    fn span<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        let a = text.find(start).unwrap_or_else(|| panic!("{start} not found"));
        let b = a + text[a..].find(end).unwrap_or_else(|| panic!("{end} not found after {start}"));
        &text[a..b + end.len()]
    }

    /// The numeric literals of squashed text, in order, with their sign when a minus starts
    /// an argument (`(-0.11`, `,-0.01`); digits inside identifiers (`vec3`, `f32`) skipped.
    fn numbers(text: &str) -> Vec<f32> {
        let b = text.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < b.len() {
            if b[i].is_ascii_alphabetic() || b[i] == b'_' {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
            } else if b[i].is_ascii_digit() {
                let start = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                    i += 1;
                    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                        i += 1;
                    }
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let v: f32 = text[start..i].parse().unwrap_or_else(|e| panic!("{}: {e}", &text[start..i]));
                let negative = start >= 2 && b[start - 1] == b'-' && matches!(b[start - 2], b'(' | b',');
                out.push(if negative { -v } else { v });
            } else {
                i += 1;
            }
        }
        out
    }

    /// The numbers hand-copied between this file and the shaders (Mie ends, the Earth's
    /// shadow band, the sky march's step count, the twilight glow's gate, shape and gains)
    /// are the same in every copy, so a tweak to one side alone fails here.
    #[test]
    fn shared_literals_match_the_shaders() {
        let sky = squash(include_str!("sky.wesl"));
        let aerial = squash(include_str!("physical_aerial_lut.wesl"));
        let rust = squash(include_str!("../../nvf-atmosphere/src/lib.rs"));
        let sky_fn = fn_body(&sky, "eval_physical_sky");
        let aerial_fn = fn_body(&aerial, "aerial_lut_compute");
        let rust_fn = fn_body(&rust, "eval_physical_sky");

        // Mie scattering: hazy at clearness 0, clear at 1.
        assert_eq!(mie_scattering(0.0), MIE_HAZY);
        assert!((mie_scattering(1.0) - MIE_CLEAR).abs() < 1e-9);
        assert_eq!(numbers(span(sky_fn, "letbeta_m_s=mix(", ";")), [MIE_HAZY, MIE_CLEAR], "sky.wesl: Mie ends");
        // The aerial table takes its Mie scattering from the air's description, written on the
        // CPU (physical_aerial/medium.rs, #6469) with the same ends.
        assert!(aerial_fn.contains("letbeta_m_s=aerial.air_mie.x;"), "physical_aerial_lut.wesl reads the CPU's Mie scattering");
        assert!(!aerial_fn.contains("letbeta_m_s=mix("), "no copy of the ends left in physical_aerial_lut.wesl");
        assert_eq!(crate::physical_aerial::medium::mie_scattering_km(0.0), MIE_HAZY);
        assert_eq!(crate::physical_aerial::medium::mie_scattering_km(1.0), MIE_CLEAR);

        // The Earth's shadow band, once in each shader's transmittance lookup.
        for (name, text) in [("sky.wesl", &sky), ("physical_aerial_lut.wesl", &aerial)] {
            assert_eq!(text.matches("earth_vis=smoothstep(").count(), 1, "{name}");
            assert_eq!(numbers(span(text, "earth_vis=smoothstep(", ";")), [LIMB_SHADOW_BELOW_KM, LIMB_SHADOW_ABOVE_KM], "{name}: shadow band");
        }

        // The physical sky march's step count.
        assert!(sky_fn.contains(&format!("i<{SKY_MARCH_STEPS}u;")) && sky_fn.contains(&format!("/{SKY_MARCH_STEPS}.0;")), "sky.wesl: {SKY_MARCH_STEPS} steps");
        assert!(rust_fn.contains("foriin0..SKY_MARCH_STEPS{"));

        // The twilight glow: nothing painted is left in the scattering integral; the glow's
        // sun elevation gate (also the aerial LUT's), its shape and its gains match.
        for (name, body) in [("sky.wesl", sky_fn), ("atmo_luts.rs", rust_fn)] {
            assert!(!body.contains("twilight"), "{name}: eval_physical_sky holds no glow");
        }
        // The gate's lower edge reaches both shaders as a value (#8403: the half of the day's,
        // and the developer aid sky.rs `SKY_STEPS_AID` puts the old one back), the rest are literals.
        let [_, g1, g2, g3] = TWILIGHT_GATE;
        let gate = [g1, 1.0, g2, g3];
        let sky_glow = fn_body(&sky, "twilight_glow");
        let rust_glow = fn_body(&rust, "twilight_glow");
        let sky_gate = span(sky_glow, "lettwilight=", ";");
        let aerial_gate = span(aerial_fn, "lettwilight=", ";");
        assert!(sky_gate.starts_with("lettwilight=smoothstep(gate_low,"), "sky.wesl gate: {sky_gate}");
        assert!(aerial_gate.starts_with("lettwilight=smoothstep(aerial.preset.z,"), "physical_aerial_lut.wesl gate: {aerial_gate}");
        assert_eq!(&numbers(sky_gate)[..4], gate, "sky.wesl gate");
        assert_eq!(&numbers(aerial_gate)[..4], gate, "physical_aerial_lut.wesl gate");
        assert!(sky.contains("twilight_glow(dir,sd,clearness,sky.twilight.rgb,sky.twilight_upper.rgb,sky.twilight_upper.w)"), "sky.wesl: the edge from SkyLight");
        let sky_rs = squash(include_str!("sky.rs"));
        assert!(sky_rs.contains("twilight_upper:ifclearness>0.0{twilight.upper.extend(twilight.gate_low)}"), "sky.rs writes the edge");
        // The aerial uniform is packed from the air's description (#6469): it reads the edge and
        // packs it into `preset.z`.
        let air_rs = squash(include_str!("physical_aerial/medium.rs"));
        assert!(air_rs.contains("letgate_low=sky.twilight_gate_low();"), "physical_aerial/medium.rs reads the edge");
        assert!(air_rs.contains("preset:Vec4::new(self.preset.x,self.preset.y,self.twilight_gate_low,0.0),"), "physical_aerial/medium.rs writes the edge");
        let rust_gate = fn_body(&rust, "twilight_gate");
        assert!(rust_gate.contains("smoothstep(low,b,sun_y)"), "the CPU gate: {rust_gate}");
        assert!(rust_glow.contains("twilight_gate(colours.gate_low,s.y,clearness)"), "the CPU glow takes the colours' edge");
        assert_eq!(TWILIGHT_GATE[0], -0.15);
        assert_eq!(TWILIGHT_GATE_LOW_DAWN, -0.11);
        assert_eq!(TWILIGHT_GATE_LOW_BEFORE_8403, -0.11);
        let shape = |body: &str| numbers(span(body, "lethorizon_band=", "*cos_t);"));
        assert!(shape(rust_glow).len() > 10, "the whole shape: {:?}", shape(rust_glow));
        assert_eq!(shape(sky_glow), shape(rust_glow), "sky.wesl glow shape");
        assert_eq!(numbers(span(&sky, "constTWILIGHT_HORIZON_GAIN:f32=", ";")), [TWILIGHT_HORIZON_GAIN], "sky.wesl horizon gain");
        assert_eq!(numbers(span(&sky, "constTWILIGHT_ARCH_GAIN:f32=", ";")), [TWILIGHT_ARCH_GAIN], "sky.wesl arch gain");
    }

}
