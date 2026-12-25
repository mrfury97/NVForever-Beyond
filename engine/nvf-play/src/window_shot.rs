//! A captured window image as 8-bit sRGB RGB rows, whatever the window's surface format
//! (#8616): the report form's screenshot, photo mode's photo and the Screenshot key.
//!
//! - 8-bit surfaces (`Rgba8Unorm(Srgb)`, `Bgra8Unorm(Srgb)`): the bytes as they are, the
//!   channels put in RGB order.
//! - The HDR surface, `Rgba16Float` in scRGB (nvforever `hdr.rs`; vendored bevy_render
//!   `view/window/mod.rs` `nvf_color_space`): the window blit (vendored bevy_core_pipeline
//!   `blit/blit.wesl`) multiplied the picture by the HUD's white in nits over scRGB's 80 and,
//!   with gamma 2.2 on, decoded the 0..1 range with gamma 2.2 from sRGB's curve. This undoes
//!   both: divided by the same scale, the picture's white is 1.0 again, and 0..1 is encoded
//!   back (gamma 1/2.2, or sRGB's curve with gamma 2.2 off), so the shot looks as the game
//!   does on an SDR screen. Light above the picture's white (the HDR highlights) is clipped
//!   to white, as an SDR screen shows it; negative scRGB values to black.
//! - `Rgb10a2Unorm` (10-bit output): every window surface but fp16 is configured in sRGB
//!   (`nvf_color_space` gives `Auto`), so the 10-bit values are taken as sRGB-encoded and
//!   rounded to 8 bits [hypothesis: the engine asks for no HDR10 surface today; a PQ one
//!   would need its own curve].

use bevy::render::render_resource::TextureFormat;
use std::sync::atomic::Ordering::Relaxed;

/// How the window blit scaled the picture for an HDR window: read on the main thread when
/// the shot comes in (the rows may be converted on another).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HdrScale {
    /// The blit's factor: the HUD's white in nits over scRGB's 80 (1.0 for SDR).
    pub scale: f32,
    /// The blit decoded 0..1 with gamma 2.2 (else the values are linear sRGB).
    pub gamma22: bool,
}

impl HdrScale {
    /// The blit's scale now (`nvf_hdr_paper_white` is 0 while the window is not fp16 scRGB).
    pub fn now() -> Self {
        let nits = bevy::core_pipeline::upscaling::nvf_hdr_paper_white().max(80);
        Self { scale: nits as f32 / 80.0, gamma22: bevy::core_pipeline::upscaling::NVF_HDR_GAMMA22.load(Relaxed) }
    }
}

impl Default for HdrScale {
    fn default() -> Self {
        Self { scale: 1.0, gamma22: true }
    }
}

/// `data` (`w`×`h` pixels of `format`, tightly packed) as tight 8-bit sRGB RGB rows.
pub fn rgb8(data: &[u8], w: u32, h: u32, format: TextureFormat, hdr: HdrScale) -> Result<Vec<u8>, String> {
    let n = w as usize * h as usize;
    let bytes = match format {
        TextureFormat::Rgba16Float => 8,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb | TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb | TextureFormat::Rgb10a2Unorm => 4,
        other => return Err(format!("the window's format {other:?} cannot be read")),
    };
    if n == 0 || data.len() < n * bytes {
        return Err("the capture is not whole pixels".into());
    }
    let data = &data[..n * bytes];
    let mut out = Vec::with_capacity(n * 3);
    match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => out.extend(data.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b])),
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => out.extend(data.as_chunks::<4>().0.iter().flat_map(|&[b, g, r, _]| [r, g, b])),
        // [documented: the WebGPU spec's rgb10a2unorm, wgpu's TextureFormat::Rgb10a2Unorm]
        // one little-endian 32-bit word a pixel: red in bits 0-9, green 10-19, blue 20-29,
        // alpha 30-31.
        TextureFormat::Rgb10a2Unorm => out.extend(data.as_chunks::<4>().0.iter().flat_map(|p| {
            let v = u32::from_le_bytes(*p);
            [0, 10, 20].map(|s| ten_to_eight((v >> s) & 0x3FF))
        })),
        TextureFormat::Rgba16Float => {
            let inv = 1.0 / hdr.scale.max(f32::MIN_POSITIVE);
            out.extend(data.as_chunks::<8>().0.iter().flat_map(|p| {
                [0, 2, 4].map(|i| encode(f16_to_f32(u16::from_le_bytes([p[i], p[i + 1]])) * inv, hdr.gamma22))
            }));
        }
        _ => unreachable!(),
    }
    Ok(out)
}

/// A 10-bit unorm value rounded to 8 bits.
fn ten_to_eight(v: u32) -> u8 {
    ((v * 255 + 511) / 1023) as u8
}

/// A display-referred linear value (1.0 the picture's white) as an 8-bit encoded one.
fn encode(v: f32, gamma22: bool) -> u8 {
    // NaN and negatives to black, above white to white.
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let e = if gamma22 {
        v.powf(1.0 / 2.2)
    } else if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0 + 0.5) as u8
}

/// An IEEE 754 binary16 value (1 sign, 5 exponent, 10 fraction bits) as f32
/// [documented: IEEE 754-2008 §3.6, the binary16 format].
fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1F);
    let frac = f32::from(h & 0x3FF);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

/// In place of Bevy's `save_to_disk` for the window: the shot as an 8-bit sRGB PNG at
/// `path`, written on a thread of its own; HDR output's fp16 window too (Bevy's clips its
/// linear values at scRGB's 80 nits, a washed-out picture with the HUD's white above it).
pub fn save_to_disk(path: impl Into<std::path::PathBuf>) -> impl FnMut(bevy::prelude::On<bevy::render::view::screenshot::ScreenshotCaptured>) {
    let path = path.into();
    move |ev| {
        let img = &ev.image;
        let (w, h, format, hdr) = (img.width(), img.height(), img.texture_descriptor.format, HdrScale::now());
        let data = img.data.clone().unwrap_or_default();
        let path = path.clone();
        std::thread::spawn(move || match rgb8(&data, w, h, format, hdr).and_then(|rgb| crate::photo_mode::write_png(&path, w, h, &rgb)) {
            Ok(()) => bevy::log::info!("screenshot saved to {}", path.display()),
            Err(e) => bevy::log::warn!("screenshot not saved to {}: {e}", path.display()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// f32 → binary16 for the made-up test pixels (round toward zero; normal values only).
    fn h(v: f32) -> [u8; 2] {
        if v == 0.0 {
            return [0, 0];
        }
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
        assert!((1..31).contains(&exp), "{v} is not a normal f16");
        (sign | ((exp as u16) << 10) | ((b >> 13) & 0x3FF) as u16).to_le_bytes()
    }

    fn fp16(px: &[[f32; 4]]) -> Vec<u8> {
        px.iter().flat_map(|p| p.iter().flat_map(|&c| h(c))).collect()
    }

    #[test]
    fn f16_decodes() {
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xC000), -2.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f16_to_f32(0x7BFF), 65504.0);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x7C00), f32::INFINITY);
        assert!(f16_to_f32(0x7E00).is_nan());
        assert_eq!(f16_to_f32(u16::from_le_bytes(h(2.5))), 2.5);
    }

    #[test]
    fn eight_bit_formats_keep_their_bytes() {
        let px = [10, 20, 30, 255, 40, 50, 60, 255];
        let s = HdrScale::default();
        assert_eq!(rgb8(&px, 2, 1, TextureFormat::Rgba8UnormSrgb, s).unwrap(), vec![10, 20, 30, 40, 50, 60]);
        assert_eq!(rgb8(&px, 2, 1, TextureFormat::Bgra8Unorm, s).unwrap(), vec![30, 20, 10, 60, 50, 40]);
        assert!(rgb8(&px, 3, 1, TextureFormat::Rgba8Unorm, s).is_err(), "short data");
        assert!(rgb8(&px, 0, 1, TextureFormat::Rgba8Unorm, s).is_err(), "no pixels");
        assert!(rgb8(&px, 1, 1, TextureFormat::R8Unorm, s).is_err());
    }

    /// The HDR window's pixels: the HUD's white at 200 nits (scale 2.5) and gamma 2.2, as the
    /// blit writes them; the shot is the SDR picture again.
    #[test]
    fn scrgb_undoes_the_blit() {
        let s = HdrScale { scale: 2.5, gamma22: true };
        // What the blit makes of an sRGB-encoded value `e` (0..1): e^2.2 x scale.
        let blit = |e: f32| e.powf(2.2) * 2.5;
        let px = fp16(&[[blit(1.0), blit(0.5), 0.0, 1.0], [6.0, -0.3, blit(0.2), 1.0]]);
        let rgb = rgb8(&px, 2, 1, TextureFormat::Rgba16Float, s).unwrap();
        let want = [255, 128, 0, 255, 0, 51];
        for (got, want) in rgb.iter().zip(want) {
            assert!(got.abs_diff(want) <= 1, "{rgb:?} vs {want:?}");
        }
    }

    /// Paper white at 80 nits with gamma 2.2 off: linear sRGB at 1.0 per white, sRGB's curve.
    #[test]
    fn scrgb_with_srgb_curve() {
        let s = HdrScale { scale: 1.0, gamma22: false };
        let px = fp16(&[[1.0, 0.214, 0.002, 1.0]]);
        let rgb = rgb8(&px, 1, 1, TextureFormat::Rgba16Float, s).unwrap();
        // sRGB's curve: 0.214 → about 0.5; 0.002 is on the linear part, x 12.92.
        assert_eq!(rgb[0], 255);
        assert!(rgb[1].abs_diff(128) <= 1, "{rgb:?}");
        assert!(rgb[2].abs_diff(7) <= 1, "{rgb:?}");
    }

    #[test]
    fn ten_bit_rounds_to_eight() {
        let word = |r: u32, g: u32, b: u32| (r | (g << 10) | (b << 20) | (3 << 30)).to_le_bytes();
        let px: Vec<u8> = [word(1023, 512, 0), word(4, 2, 1)].concat();
        let rgb = rgb8(&px, 2, 1, TextureFormat::Rgb10a2Unorm, HdrScale::default()).unwrap();
        assert_eq!(rgb, vec![255, 128, 0, 1, 0, 0]);
    }
}
