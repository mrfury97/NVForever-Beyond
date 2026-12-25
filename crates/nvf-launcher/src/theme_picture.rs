//! A player-made theme's background picture: the file rules, reading the file, and decoding
//! it within size and memory caps (docs/design/launcher-custom-themes.md, "Pictures (phases 2
//! and 3)" and "Background"). All of it [design]; the facts about the `image` crate cite its
//! 0.25.10 source.

use crate::custom_theme::Fit;
use eframe::egui::{pos2, vec2, Color32, Rect, Vec2};
use image::{ColorType, DynamicImage, ImageBuffer, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::{Cursor, Read};
use std::path::Path;

// A decode that panics is caught (`catch_unwind`), which only works when panics unwind.
#[cfg(not(panic = "unwind"))]
compile_error!("theme pictures need panic = \"unwind\": a picture that panics its decoder must not end the launcher");

const MIB: u64 = 1024 * 1024;
/// The largest picture file read.
pub const MAX_FILE: u64 = 20 * MIB;
/// The longest side a picture may have before it is refused (it is not decoded).
pub const MAX_SIDE: u32 = 16384;
/// The most pixels a picture may have.
pub const MAX_PIXELS: u64 = 64 * MIB;
/// The most memory a decode is estimated to need.
pub const BUDGET: u64 = 512 * MIB;
/// The longest side a background is drawn from; bigger ones are shrunk to it (or to the
/// graphics card's largest texture, when that is smaller).
pub const TARGET: u32 = 3840;
/// The longest file name kept in theme.json.
pub const MAX_NAME: usize = 255;
/// The picture kinds read, by their usual extensions.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Why a picture is not shown. Each has one sentence of our own words (`text`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    TooBig,
    NotPicture,
    TooLarge,
    Memory,
    Damaged,
    NoAnswer,
    LinkOrNotFile,
    Gone,
    Name,
    Extension,
    Relative,
    Crashed,
    TooSlow,
    NotTried,
    NoPath,
    StillReading,
    PlainPath,
    Hidden,
    Solid,
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Reason::TooBig => "The file is over 20 MB.",
            Reason::NotPicture => "It is not a PNG, JPEG or WebP picture.",
            Reason::TooLarge => "It is larger than 16384 pixels a side or 64 megapixels.",
            Reason::Memory => "This picture needs too much memory to load; save it as a smaller PNG or a baseline JPEG.",
            Reason::Damaged => "The picture is damaged.",
            Reason::NoAnswer => "The file did not answer within 10 seconds.",
            Reason::LinkOrNotFile => "It is a link or not a file.",
            Reason::Gone => "The file is gone.",
            Reason::Name => "The file name is not allowed.",
            Reason::Extension => "Pictures must be PNG, JPEG or WebP.",
            Reason::Relative => "Type the full path to the picture.",
            Reason::Crashed => "The picture could not be loaded.",
            Reason::TooSlow => "The picture took too long to load.",
            Reason::NotTried => "The last picture did not load, so it was not tried again.",
            Reason::NoPath => "Drop the file from a folder, or type its path.",
            Reason::StillReading => "A picture in this theme is still being read; try again in a moment or restart the launcher.",
            Reason::PlainPath => "Paste a plain path.",
            Reason::Hidden => "Picture hidden: text is hard to read.",
            Reason::Solid => "Picture hidden: these colours need solid panels to keep text readable.",
        }
    }
}

/// Whether `name` has one of the picture extensions (case ignored).
pub fn has_picture_extension(name: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Checks theme.json's `file`: a plain file name in the theme's folder, nothing a Windows file
/// name cannot hold, not a device name, a picture extension.
pub fn check_file(name: &str) -> Result<(), Reason> {
    let bad_char = name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c));
    if name.is_empty()
        || name.len() > MAX_NAME
        || bad_char
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || crate::custom_theme::reserved(name)
    {
        return Err(Reason::Name);
    }
    if !has_picture_extension(name) {
        return Err(Reason::Extension);
    }
    Ok(())
}

/// A file's size and change time, so a replaced picture is loaded again. A FAT32 drive keeps
/// times in 2 s steps and some copies keep the old time: Use or Refresh reloads then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stamp {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

impl Stamp {
    pub fn of(meta: &std::fs::Metadata) -> Stamp {
        Stamp { len: meta.len(), modified: meta.modified().ok() }
    }
}

/// A picture file's stamp without opening it (a link counts as itself in a theme's folder).
pub fn stamp(path: &Path, in_place: bool) -> Option<Stamp> {
    let meta = if in_place { std::fs::symlink_metadata(path) } else { std::fs::metadata(path) }.ok()?;
    meta.is_file().then(|| Stamp::of(&meta))
}

/// The bytes read between two progress calls of [`read_file_with`].
const CHUNK: usize = 256 * 1024;

/// Reads a picture file whole, at most [`MAX_FILE`] bytes. A file in a theme's folder (`in_place`)
/// must not be a link; a file the launcher copies may be one (a linked wallpaper is common on
/// Linux). Only regular files are opened (a FIFO would block the open), and on Unix the file
/// opened must be the one looked at.
#[cfg(test)]
pub fn read_file(path: &Path, in_place: bool) -> Result<Vec<u8>, Reason> {
    read_file_with(path, in_place, &mut || {}).map(|(b, _)| b)
}

/// [`read_file`], calling `progress` each time bytes arrive (the loader's stall clock), and the
/// file's stamp as it was opened.
pub fn read_file_with(path: &Path, in_place: bool, progress: &mut dyn FnMut()) -> Result<(Vec<u8>, Stamp), Reason> {
    let gone = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Reason::Gone } else { Reason::LinkOrNotFile };
    let meta = if in_place { std::fs::symlink_metadata(path) } else { std::fs::metadata(path) }.map_err(gone)?;
    if !meta.is_file() {
        return Err(Reason::LinkOrNotFile);
    }
    if meta.len() > MAX_FILE {
        return Err(Reason::TooBig);
    }
    let file = std::fs::File::open(path).map_err(gone)?;
    let opened = file.metadata().map_err(gone)?;
    if !opened.is_file() {
        return Err(Reason::LinkOrNotFile);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
            return Err(Reason::LinkOrNotFile);
        }
    }
    let mut bytes = Vec::new();
    let mut src = file.take(MAX_FILE + 1);
    let mut chunk = vec![0u8; CHUNK];
    loop {
        match src.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                progress();
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Reason::Damaged),
        }
    }
    if bytes.len() as u64 > MAX_FILE {
        return Err(Reason::TooBig);
    }
    Ok((bytes, Stamp::of(&opened)))
}

/// The picture kind from its first bytes, not its name.
pub fn sniff(bytes: &[u8]) -> Result<ImageFormat, Reason> {
    match image::guess_format(bytes) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)) => Ok(f),
        _ => Err(Reason::NotPicture),
    }
}

/// A progressive JPEG's component count, from its start-of-frame marker (SOF2, `FF C2`); `None`
/// for a baseline JPEG or bytes that are not one.
fn progressive_components(bytes: &[u8]) -> Option<u8> {
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        match marker {
            // SOF2 (progressive, Huffman) and SOF6/SOF10/SOF14: the component count is byte 7
            // of the segment after the marker.
            0xC2 | 0xC6 | 0xCA | 0xCE => return bytes.get(i + 9).copied(),
            0xC0 | 0xC1 | 0xC3 | 0xC5 | 0xC7 | 0xC9 | 0xCB | 0xCD | 0xCF | 0xDA | 0xD9 => return None,
            _ => i += 2 + len,
        }
    }
    None
}

/// The memory a decode is estimated to need: its output buffer, the file's bytes (the JPEG
/// decoder keeps a copy, `codecs/jpeg/decoder.rs`), and for a progressive JPEG the decoder's
/// 16-bit coefficients for every sample of every component (zune-jpeg `mcu_prog.rs`), with a
/// tenth more for block padding. Other kinds count their output twice. Every kind adds the
/// shrunk picture twice over as RGBA (the resize's output and the RGBA copy), at the largest
/// size a picture is shrunk to: measured on 8000 px pictures, the decode's peak was up to 1.22x
/// the estimate without them (`decode_peaks_against_the_estimate`, the design doc).
pub fn estimate(bytes: &[u8], format: ImageFormat, width: u32, height: u32, output: u64) -> u64 {
    let pixels = width as u64 * height as u64;
    let file = bytes.len() as u64;
    let (sw, sh) = shrunk(width, height, TARGET);
    let shrink = 2 * 4 * sw as u64 * sh as u64;
    shrink
        + match (format, progressive_components(bytes)) {
            (ImageFormat::Jpeg, Some(c)) => output + file + pixels * 2 * c as u64 * 11 / 10,
            (ImageFormat::Jpeg, None) => output + file,
            _ => output * 2 + file,
        }
}

/// The size a picture of `w` by `h` is shrunk to so its long side is at most `cap`
/// (unchanged when it already fits; never a side of 0).
pub fn shrunk(w: u32, h: u32, cap: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= cap || long == 0 {
        return (w, h);
    }
    let scale = cap as f64 / long as f64;
    let side = |s: u32| ((s as f64 * scale).round() as u32).max(1);
    (side(w), side(h))
}

/// A decoded picture, ready to become a texture: RGBA with premultiplied alpha (egui's
/// `Color32` form, so it is uploaded with `ColorImage::from_rgba_premultiplied`), already shrunk
/// and turned upright.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The colours the picture holds, for the readability floor.
    pub range: Range,
}

/// The least and greatest of each premultiplied colour channel over every pixel, and of alpha.
/// Linear sampling and mipmaps only average pixels, so whatever the window draws of the picture
/// stays inside these bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Range {
    pub lo: [u8; 3],
    pub hi: [u8; 3],
    pub alpha_lo: u8,
    pub alpha_hi: u8,
}

impl Default for Range {
    fn default() -> Range {
        Range::ALL
    }
}

impl Range {
    /// Every colour: what a picture could hold (the floor of the palette alone).
    pub const ALL: Range = Range { lo: [0; 3], hi: [255; 3], alpha_lo: 255, alpha_hi: 255 };

    /// The range of premultiplied RGBA bytes.
    pub fn of(rgba: &[u8]) -> Range {
        let mut r = Range { lo: [255; 3], hi: [0; 3], alpha_lo: 255, alpha_hi: 0 };
        for p in rgba.as_chunks::<4>().0 {
            for (c, &v) in p[..3].iter().enumerate() {
                r.lo[c] = r.lo[c].min(v);
                r.hi[c] = r.hi[c].max(v);
            }
            r.alpha_lo = r.alpha_lo.min(p[3]);
            r.alpha_hi = r.alpha_hi.max(p[3]);
        }
        if r.alpha_lo > r.alpha_hi {
            return Range::ALL;
        }
        r
    }

    /// The darkest and the brightest colour the picture can show drawn over the opaque `back`
    /// (its see-through parts let `back` through): each channel's least premultiplied value plus
    /// `back` behind the most opaque pixel, and its greatest plus `back` behind the least opaque
    /// one. Luminance rises with each channel, so every drawn colour lies between the two.
    pub fn over(&self, back: Color32) -> (Color32, Color32) {
        let b = [back.r(), back.g(), back.b()];
        let with = |v: u8, b: u8, a: u8| (v as u32 + (b as u32 * (255 - a as u32)).div_ceil(255)).min(255) as u8;
        let without = |v: u8, b: u8, a: u8| (v as u32 + b as u32 * (255 - a as u32) / 255).min(255) as u8;
        let dark = Color32::from_rgb(without(self.lo[0], b[0], self.alpha_hi), without(self.lo[1], b[1], self.alpha_hi), without(self.lo[2], b[2], self.alpha_hi));
        let light = Color32::from_rgb(with(self.hi[0], b[0], self.alpha_lo), with(self.hi[1], b[1], self.alpha_lo), with(self.hi[2], b[2], self.alpha_lo));
        (dark, light)
    }
}

/// A buffer of `n` elements allocated without aborting when memory is short.
fn buffer<T: Default + Clone>(n: u64) -> Result<Vec<T>, Reason> {
    let n = usize::try_from(n).map_err(|_| Reason::Memory)?;
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| Reason::Memory)?;
    v.resize(n, T::default());
    Ok(v)
}

/// Reads the decoder's pixels into a buffer the launcher allocated itself (so a refused
/// allocation is a message, not an abort): `decoder_to_vec` in image 0.25.10 allocates the
/// whole output with no check (`io/free_functions.rs`).
fn read_pixels(decoder: impl ImageDecoder) -> Result<DynamicImage, Reason> {
    let (w, h) = decoder.dimensions();
    let total = decoder.total_bytes();
    macro_rules! read {
        ($t:ty, $variant:ident, $pixel:ty) => {{
            let mut v: Vec<$t> = buffer(total / std::mem::size_of::<$t>() as u64)?;
            decoder.read_image(bytemuck::cast_slice_mut(v.as_mut_slice())).map_err(|_| Reason::Damaged)?;
            DynamicImage::$variant(ImageBuffer::<$pixel, Vec<$t>>::from_raw(w, h, v).ok_or(Reason::Damaged)?)
        }};
    }
    Ok(match decoder.color_type() {
        ColorType::L8 => read!(u8, ImageLuma8, image::Luma<u8>),
        ColorType::La8 => read!(u8, ImageLumaA8, image::LumaA<u8>),
        ColorType::Rgb8 => read!(u8, ImageRgb8, image::Rgb<u8>),
        ColorType::Rgba8 => read!(u8, ImageRgba8, image::Rgba<u8>),
        ColorType::L16 => read!(u16, ImageLuma16, image::Luma<u16>),
        ColorType::La16 => read!(u16, ImageLumaA16, image::LumaA<u16>),
        ColorType::Rgb16 => read!(u16, ImageRgb16, image::Rgb<u16>),
        ColorType::Rgba16 => read!(u16, ImageRgba16, image::Rgba<u16>),
        ColorType::Rgb32F => read!(f32, ImageRgb32F, image::Rgb<f32>),
        ColorType::Rgba32F => read!(f32, ImageRgba32F, image::Rgba<f32>),
        _ => return Err(Reason::NotPicture),
    })
}

/// Premultiplies RGBA bytes in place the way egui's `Color32::from_rgba_unmultiplied` does
/// (each colour channel times alpha / 255, rounded, in gamma space; ecolor 0.37 `color32.rs`).
/// A shrink then averages premultiplied colour, so a hidden or half-hidden pixel adds only as
/// much colour as it shows (the image crate's resizers expect premultiplied input,
/// `imageops/sample.rs`).
fn premultiply(rgba: &mut [u8]) {
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for p in pixels {
        if p[3] != 255 {
            *p = Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]).to_array();
        }
    }
}

/// The extra memory the decode needs to turn a picture with alpha into 8-bit RGBA before it is
/// premultiplied (the native buffer is alive during the copy); none for 8-bit RGBA (converted in
/// place) or a picture without alpha (nothing to premultiply).
fn alpha_copy(color: ColorType, pixels: u64) -> u64 {
    if color.has_alpha() && color != ColorType::Rgba8 {
        pixels * 4
    } else {
        0
    }
}

/// Opens a picture's decoder and checks its header against the caps: its size and the memory
/// its decode is estimated to need.
fn open(bytes: &[u8]) -> Result<(impl ImageDecoder + '_, (u32, u32), Limits), Reason> {
    let format = sniff(bytes)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(BUDGET);
    reader.limits(limits.clone());
    let decoder = reader.into_decoder().map_err(|e| match e {
        image::ImageError::Limits(_) => Reason::TooLarge,
        _ => Reason::Damaged,
    })?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(Reason::Damaged);
    }
    if w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS {
        return Err(Reason::TooLarge);
    }
    if estimate(bytes, format, w, h, decoder.total_bytes() + alpha_copy(decoder.color_type(), w as u64 * h as u64)) > BUDGET {
        return Err(Reason::Memory);
    }
    Ok((decoder, (w, h), limits))
}

/// Decodes a picture's bytes: PNG, JPEG or WebP by their first bytes, the first frame (an
/// animated WebP) or the default image (an APNG), EXIF orientation applied, shrunk so its long
/// side is at most `max_side` (the smaller of [`TARGET`] and the graphics card's largest
/// texture), RGBA. Refused before any big allocation when too large for the caps.
pub fn decode(bytes: &[u8], max_side: u32) -> Result<Decoded, Reason> {
    let (mut decoder, (w, h), limits) = open(bytes)?;
    let _ = decoder.set_limits(limits);
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = read_pixels(decoder)?;
    // Alpha first: 8-bit RGBA, premultiplied, before any shrink averages pixels.
    if img.color().has_alpha() {
        let mut rgba = img.into_rgba8();
        premultiply(&mut rgba);
        img = DynamicImage::ImageRgba8(rgba);
    }
    let (tw, th) = shrunk(w, h, max_side.clamp(1, TARGET));
    if (tw, th) != (w, h) {
        img = img.thumbnail_exact(tw, th);
    }
    // Turned upright after the shrink: a quarter turn swaps both sizes alike, so the result is
    // the same as turning first, without a second full-size copy of the picture.
    img.apply_orientation(orientation);
    let rgba = img.into_rgba8();
    let range = Range::of(rgba.as_raw());
    Ok(Decoded { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw(), range })
}

/// Where a picture of `size` (pixels) is drawn in a window of `screen` (points), and the part
/// of the picture drawn there (texture coordinates, 0 to 1).
pub fn place(screen: Rect, size: Vec2, fit: Fit) -> (Rect, Rect) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if screen.width() <= 0.0 || screen.height() <= 0.0 || size.x <= 0.0 || size.y <= 0.0 {
        return (Rect::from_min_size(screen.min, Vec2::ZERO), whole);
    }
    let (sa, pa) = (screen.width() / screen.height(), size.x / size.y);
    match fit {
        Fit::Stretch => (screen, whole),
        Fit::Contain => {
            let s = if pa > sa { vec2(screen.width(), screen.width() / pa) } else { vec2(screen.height() * pa, screen.height()) };
            (Rect::from_center_size(screen.center(), s), whole)
        }
        Fit::Cover => {
            // The picture's part that has the window's proportions, around its centre.
            let part = if pa > sa { vec2(sa / pa, 1.0) } else { vec2(1.0, pa / sa) };
            (screen, Rect::from_center_size(pos2(0.5, 0.5), part))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 0x80, 0xFF]));
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).unwrap();
        out
    }

    fn encode(img: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    /// A PNG whose header claims `w` by `h` but holds almost no pixel data (IHDR, an IDAT of
    /// an empty zlib stream, IEND).
    fn header_only_png(w: u32, h: u32, depth: u8) -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut chunk = |kind: &[u8], data: &[u8]| {
            v.extend((data.len() as u32).to_be_bytes());
            let mut c = kind.to_vec();
            c.extend(data);
            v.extend(&c);
            v.extend(crc32(&c).to_be_bytes());
        };
        let mut ihdr = Vec::new();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([depth, 6, 0, 0, 0]);
        chunk(b"IHDR", &ihdr);
        chunk(b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        chunk(b"IEND", &[]);
        v
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    #[test]
    fn sniffs_by_bytes_not_name() {
        assert_eq!(sniff(&png(2, 2)), Ok(ImageFormat::Png));
        let rgb = DynamicImage::new_rgb8(4, 4);
        assert_eq!(sniff(&encode(&rgb, ImageFormat::Jpeg)), Ok(ImageFormat::Jpeg));
        assert_eq!(sniff(&encode(&DynamicImage::new_rgba8(4, 4), ImageFormat::WebP)), Ok(ImageFormat::WebP));
        assert_eq!(sniff(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;"), Err(Reason::NotPicture));
        assert_eq!(sniff(b"BM\x3a\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00"), Err(Reason::NotPicture));
        assert_eq!(sniff(b"just some text, named .png"), Err(Reason::NotPicture));
    }

    #[test]
    fn huge_headers_are_refused_before_any_big_allocation() {
        // 16384 x 16384 RGBA (1 GiB of output, 2 GiB at 16 bits) from a file of a few bytes.
        for depth in [8, 16] {
            assert_eq!(decode(&header_only_png(16384, 16384, depth), TARGET), Err(Reason::TooLarge), "{depth}");
        }
        assert_eq!(decode(&header_only_png(20000, 10, 8), TARGET), Err(Reason::TooLarge));
        // Within the pixel cap but 16-bit RGBA: ~490 MiB of output, refused by the estimate.
        assert_eq!(decode(&header_only_png(8000, 8000, 16), TARGET), Err(Reason::Memory));
        // In the caps but no pixels: damaged, not a crash.
        assert_eq!(decode(&header_only_png(64, 64, 8), TARGET), Err(Reason::Damaged));
    }

    #[test]
    fn truncated_files_are_damaged() {
        let p = png(64, 64);
        let r = decode(&p[..p.len() / 2], TARGET);
        assert!(matches!(r, Err(Reason::Damaged)), "{r:?}");
    }

    #[test]
    fn shrinks_to_the_cap() {
        assert_eq!(shrunk(8000, 4000, 3840), (3840, 1920));
        assert_eq!(shrunk(100, 50, 3840), (100, 50));
        assert_eq!(shrunk(3840, 1, 2048), (2048, 1));
        assert_eq!(shrunk(1, 9000, 2048), (1, 2048));
        let d = decode(&png(300, 100), 120).unwrap();
        assert_eq!((d.width, d.height), (120, 40));
        assert_eq!(d.rgba.len(), 120 * 40 * 4);
        // The cap is never above TARGET, whatever the card allows.
        let d = decode(&png(5000, 10), 16384).unwrap();
        assert_eq!(d.width, TARGET);
    }

    #[test]
    fn odd_sizes_decode() {
        for (w, h) in [(1, 1), (3840, 1), (1, 3840)] {
            let d = decode(&png(w, h), TARGET).unwrap();
            assert_eq!((d.width, d.height), (w, h));
        }
    }

    #[test]
    fn other_colour_types_decode() {
        let grey_alpha = DynamicImage::ImageLumaA8(ImageBuffer::from_fn(5, 3, |x, _| image::LumaA([x as u8 * 40, 255])));
        let rgb16 = DynamicImage::ImageRgb16(ImageBuffer::from_fn(5, 3, |x, _| image::Rgb([x as u16 * 9000, 0, 65535])));
        let rgba16 = DynamicImage::ImageRgba16(ImageBuffer::from_fn(5, 3, |_, _| image::Rgba([65535, 0, 0, 65535])));
        for img in [grey_alpha, rgb16, rgba16] {
            let d = decode(&encode(&img, ImageFormat::Png), TARGET).unwrap();
            assert_eq!((d.width, d.height), (5, 3));
        }
        let d = decode(&encode(&DynamicImage::ImageRgba16(ImageBuffer::from_fn(1, 1, |_, _| image::Rgba([65535, 0, 0, 65535]))), ImageFormat::Png), TARGET).unwrap();
        assert_eq!(d.rgba, vec![255, 0, 0, 255]);
        let jpeg = encode(&DynamicImage::new_rgb8(16, 8), ImageFormat::Jpeg);
        assert_eq!((decode(&jpeg, TARGET).unwrap().width, decode(&jpeg, TARGET).unwrap().height), (16, 8));
    }

    #[test]
    fn the_colours_a_picture_holds() {
        let img = DynamicImage::ImageRgb8(ImageBuffer::from_vec(2, 1, vec![100, 120, 140, 110, 90, 160]).unwrap());
        let d = decode(&encode(&img, ImageFormat::Png), TARGET).unwrap();
        assert_eq!(d.range, Range { lo: [100, 90, 140], hi: [110, 120, 160], alpha_lo: 255, alpha_hi: 255 });
        // Opaque: the back colour never shows.
        assert_eq!(d.range.over(Color32::WHITE), (Color32::from_rgb(100, 90, 140), Color32::from_rgb(110, 120, 160)));
        // Half see-through black: drawn over white it spans from half grey to white's share.
        let half = DynamicImage::ImageRgba8(ImageBuffer::from_vec(1, 1, vec![0, 0, 0, 128]).unwrap());
        let d = decode(&encode(&half, ImageFormat::Png), TARGET).unwrap();
        let (dark, light) = d.range.over(Color32::WHITE);
        assert!(dark.r() >= 126 && dark.r() <= 127 && light.r() >= dark.r(), "{dark:?} {light:?}");
        // Every colour composited is inside: checked against egui's own blend.
        let px = Color32::from_rgba_premultiplied(d.rgba[0], d.rgba[1], d.rgba[2], d.rgba[3]);
        let drawn = Color32::WHITE.blend(px);
        assert!(drawn.r() >= dark.r() && drawn.r() <= light.r(), "{drawn:?}");
        assert_eq!(Range::of(&[]), Range::ALL);
    }

    #[test]
    fn transparent_pixels_lose_their_hidden_colour() {
        // A 2x1 picture, one pixel transparent red: after a shrink to 1x1 no red bleeds in.
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_vec(2, 1, vec![255, 0, 0, 0, 0, 0, 255, 255]).unwrap());
        let d = decode(&encode(&img, ImageFormat::Png), 1).unwrap();
        assert_eq!(d.rgba[0], 0, "{:?}", d.rgba);
        // Alpha is kept and the colour premultiplied as egui's Color32 does it.
        let half = DynamicImage::ImageRgba8(ImageBuffer::from_vec(1, 1, vec![10, 20, 30, 128]).unwrap());
        let want = Color32::from_rgba_unmultiplied(10, 20, 30, 128).to_array().to_vec();
        assert_eq!(decode(&encode(&half, ImageFormat::Png), TARGET).unwrap().rgba, want);
    }

    #[test]
    fn a_half_transparent_dark_edge_stays_dark_when_shrunk() {
        // Half-transparent black beside fully transparent white: averaged without premultiplying,
        // the white would turn the edge grey; premultiplied it stays black, only fainter.
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_vec(2, 1, vec![0, 0, 0, 128, 255, 255, 255, 0]).unwrap());
        let d = decode(&encode(&img, ImageFormat::Png), 1).unwrap();
        assert_eq!(&d.rgba[..3], &[0, 0, 0], "{:?}", d.rgba);
        assert!((60..=68).contains(&d.rgba[3]), "{:?}", d.rgba);
        // A grey-and-alpha picture goes the same way.
        let la = DynamicImage::ImageLumaA16(ImageBuffer::from_vec(2, 1, vec![0, 32896, 65535, 0]).unwrap());
        let d = decode(&encode(&la, ImageFormat::Png), 1).unwrap();
        assert_eq!(&d.rgba[..3], &[0, 0, 0], "{:?}", d.rgba);
    }

    /// A JPEG of `w` by `h` with EXIF orientation 6 (turn 90 degrees clockwise).
    fn turned_jpeg(w: u32, h: u32) -> Vec<u8> {
        let jpeg = encode(&DynamicImage::new_rgb8(w, h), ImageFormat::Jpeg);
        // An APP1 Exif segment, big-endian TIFF, one IFD entry: Orientation (0x0112) = 6.
        let tiff: Vec<u8> = [b"MM\0\x2a".as_slice(), &8u32.to_be_bytes(), &1u16.to_be_bytes(), &[0x01, 0x12, 0, 3], &1u32.to_be_bytes(), &[0, 6, 0, 0], &0u32.to_be_bytes()].concat();
        let body: Vec<u8> = [b"Exif\0\0".as_slice(), &tiff].concat();
        let mut with = jpeg[..2].to_vec();
        with.extend([0xFF, 0xE1]);
        with.extend(((body.len() + 2) as u16).to_be_bytes());
        with.extend(&body);
        with.extend(&jpeg[2..]);
        with
    }

    #[test]
    fn orientation_turns_the_picture() {
        // A 4x2 JPEG with EXIF orientation 6 is drawn 2x4.
        let d = decode(&turned_jpeg(4, 2), TARGET).unwrap();
        assert_eq!((d.width, d.height), (2, 4));
    }

    #[test]
    fn orientation_and_a_shrink_together() {
        // 400x200 turned upright is 200x400; shrunk to a long side of 100 it is 50x100.
        let d = decode(&turned_jpeg(400, 200), 100).unwrap();
        assert_eq!((d.width, d.height), (50, 100));
    }

    #[test]
    fn progressive_jpeg_estimate_counts_coefficients() {
        // A made-up SOF2 header: 1000 x 1000, 4 components.
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xC2, 0, 17, 8];
        b.extend(1000u16.to_be_bytes());
        b.extend(1000u16.to_be_bytes());
        b.push(4);
        assert_eq!(progressive_components(&b), Some(4));
        let out = 1000 * 1000 * 3;
        // The shrunk picture twice over as RGBA (1000 px is not shrunk).
        let shrink = 2 * 4 * 1000 * 1000;
        let e = estimate(&b, ImageFormat::Jpeg, 1000, 1000, out);
        assert!(e >= out + shrink + 8_000_000, "{e}");
        // Baseline (SOF0): no coefficients counted.
        b[3] = 0xC0;
        assert_eq!(progressive_components(&b), None);
        assert_eq!(estimate(&b, ImageFormat::Jpeg, 1000, 1000, out), out + b.len() as u64 + shrink);
        // A big picture counts the size it is shrunk to, not its own.
        assert_eq!(estimate(&b, ImageFormat::Jpeg, 8000, 8000, 0), b.len() as u64 + 2 * 4 * 3840 * 3840);
        // Pictures with alpha count the 8-bit RGBA copy made before premultiplying.
        assert_eq!(alpha_copy(ColorType::La16, 10), 40);
        assert_eq!(alpha_copy(ColorType::Rgba8, 10), 0);
        assert_eq!(alpha_copy(ColorType::Rgb16, 10), 0);
        let rgb = encode(&DynamicImage::new_rgb8(8, 8), ImageFormat::Jpeg);
        assert_eq!(progressive_components(&rgb), None);
    }

    #[test]
    fn file_rules() {
        for ok in ["background.png", "background-2.JPG", "my cat.jpeg", "a.webp", "ünïcode.png"] {
            assert_eq!(check_file(ok), Ok(()), "{ok}");
        }
        for bad in ["", "../x.png", "a/b.png", "a\\b.png", "C:x.png", "a.png:Zone.Identifier", ".hidden.png", "x.png.", "x.png ", "CON.png", "com\u{b9}.png", "a\u{1}.png", "a?.png", "a*.png", "a|.png", "a\".png"] {
            assert_eq!(check_file(bad), Err(Reason::Name), "{bad:?}");
        }
        assert_eq!(check_file(&format!("{}.png", "x".repeat(252))), Err(Reason::Name));
        assert_eq!(check_file(&format!("{}.png", "x".repeat(251))), Ok(()));
        for bad in ["a.gif", "a", "a.png.txt", "a.jfif"] {
            assert_eq!(check_file(bad), Err(Reason::Extension), "{bad}");
        }
    }

    #[test]
    fn reading_files() {
        let dir = std::env::temp_dir().join(format!("nvf-theme-picture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, png(4, 4)).unwrap();
        assert_eq!(read_file(&file, true).unwrap(), png(4, 4));
        let mut calls = 0;
        let (_, st) = read_file_with(&file, true, &mut || calls += 1).unwrap();
        assert!(calls >= 1);
        assert_eq!(Some(st), stamp(&file, true));
        assert_eq!(st.len, png(4, 4).len() as u64);
        assert_eq!(read_file(&dir.join("none.png"), true), Err(Reason::Gone));
        assert_eq!(read_file(&dir, true), Err(Reason::LinkOrNotFile));
        let big = dir.join("big.png");
        std::fs::File::create(&big).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert_eq!(read_file(&big, false), Err(Reason::TooBig));
        #[cfg(unix)]
        {
            let link = dir.join("link.png");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            // In a theme's folder a link is refused; a picture the launcher copies may be one.
            assert_eq!(read_file(&link, true), Err(Reason::LinkOrNotFile));
            assert!(read_file(&link, false).is_ok());
            // A FIFO is never opened (the open would wait for a writer).
            let fifo = dir.join("fifo.png");
            if std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success()) {
                assert_eq!(read_file(&fifo, false), Err(Reason::LinkOrNotFile));
            }
        }
        #[cfg(windows)]
        {
            // A junction (a folder link anyone can make) named like a picture is refused either
            // way; a file link, when this account may make one, is refused in a theme's folder.
            let target = dir.join("target");
            std::fs::create_dir_all(&target).unwrap();
            let junction = dir.join("junction.png");
            let made = std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(&junction).arg(&target).output().is_ok_and(|o| o.status.success());
            if made && junction.exists() {
                assert_eq!(read_file(&junction, true), Err(Reason::LinkOrNotFile));
                assert_eq!(read_file(&junction, false), Err(Reason::LinkOrNotFile));
                assert_eq!(stamp(&junction, true), None);
            } else {
                eprintln!("no junction could be made here; the junction check was skipped");
            }
            let link = dir.join("link.png");
            if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
                assert_eq!(read_file(&link, true), Err(Reason::LinkOrNotFile));
            } else {
                eprintln!("no file link could be made here; the link check was skipped");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn placement() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 500.0));
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // A square picture in a 2:1 window.
        let sq = vec2(800.0, 800.0);
        assert_eq!(place(screen, sq, Fit::Stretch), (screen, whole));
        let (r, uv) = place(screen, sq, Fit::Contain);
        assert_eq!((r, uv), (Rect::from_center_size(pos2(500.0, 250.0), vec2(500.0, 500.0)), whole));
        let (r, uv) = place(screen, sq, Fit::Cover);
        assert_eq!(r, screen);
        assert_eq!(uv, Rect::from_min_max(pos2(0.0, 0.25), pos2(1.0, 0.75)));
        // A wide picture in a tall window, and odd sizes.
        let tall = Rect::from_min_size(pos2(3.0, 7.0), vec2(333.0, 777.0));
        let (r, _) = place(tall, vec2(1920.0, 1080.0), Fit::Contain);
        assert!((r.width() - 333.0).abs() < 0.01 && r.height() < 777.0 && (r.center() - tall.center()).length() < 0.01);
        let (_, uv) = place(tall, vec2(1920.0, 1080.0), Fit::Cover);
        assert!((uv.height() - 1.0).abs() < 1e-6 && uv.width() < 1.0 && (uv.center().x - 0.5).abs() < 1e-6);
        // A minimised (zero-size) window draws nothing.
        let none = Rect::from_min_size(pos2(0.0, 0.0), Vec2::ZERO);
        for f in Fit::ALL {
            assert_eq!(place(none, sq, f).0.area(), 0.0);
        }
    }

    #[test]
    fn every_reason_is_one_sentence() {
        use Reason::*;
        for r in [TooBig, NotPicture, TooLarge, Memory, Damaged, NoAnswer, LinkOrNotFile, Gone, Name, Extension, Relative, Crashed, TooSlow, NotTried, NoPath, StillReading, PlainPath, Hidden, Solid] {
            let t = r.text();
            assert!(t.ends_with('.') && !t.ends_with("..") && t.chars().next().unwrap().is_uppercase(), "{t}");
        }
    }

    /// The floors the built-ins get over real pictures (`NVF_PICTURE_SAMPLES=<folder>`), for the
    /// design doc; never run in CI (no pictures are committed).
    #[test]
    #[ignore = "needs sample pictures in NVF_PICTURE_SAMPLES (none are committed)"]
    fn floors_over_sample_pictures() {
        let Some(dir) = std::env::var_os("NVF_PICTURE_SAMPLES") else { return };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for f in files {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            let Ok(d) = decode(&bytes, TARGET) else { continue };
            for t in crate::theme::THEMES {
                let (dark, light) = d.range.over(t.palette.bg);
                let floor = crate::readable::min_panel_alpha_over(&t.palette, dark, light);
                eprintln!("{} {}: range {:?}-{:?}, floor {} %", f.file_name().unwrap().to_string_lossy(), t.id, d.range.lo, d.range.hi, crate::readable::least_percent(floor.alpha));
            }
        }
    }


    /// Counts the bytes the measuring thread holds, for [`decode_peaks_against_the_estimate`].
    /// A global allocator is `unsafe` by its trait; this one only passes calls to `System`.
    #[allow(unsafe_code)]
    mod counting {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;

        thread_local! {
            static ON: Cell<bool> = const { Cell::new(false) };
            static NOW: Cell<u64> = const { Cell::new(0) };
            static PEAK: Cell<u64> = const { Cell::new(0) };
        }

        pub struct Counter;

        fn add(n: u64) {
            let _ = ON.try_with(|on| {
                if on.get() {
                    let now = NOW.with(|c| {
                        c.set(c.get() + n);
                        c.get()
                    });
                    PEAK.with(|p| p.set(p.get().max(now)));
                }
            });
        }

        fn sub(n: u64) {
            let _ = ON.try_with(|on| {
                if on.get() {
                    NOW.with(|c| c.set(c.get().saturating_sub(n)));
                }
            });
        }

        // SAFETY: every call goes straight to `System`; the counters are const-initialised
        // thread-locals without destructors, so counting never allocates.
        unsafe impl GlobalAlloc for Counter {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                add(layout.size() as u64);
                // SAFETY: the caller's contract, passed on.
                unsafe { System.alloc(layout) }
            }
            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                sub(layout.size() as u64);
                // SAFETY: the caller's contract, passed on.
                unsafe { System.dealloc(ptr, layout) }
            }
            unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
                add(layout.size() as u64);
                // SAFETY: the caller's contract, passed on.
                unsafe { System.alloc_zeroed(layout) }
            }
            unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
                add(new as u64);
                sub(layout.size() as u64);
                // SAFETY: the caller's contract, passed on.
                unsafe { System.realloc(ptr, layout, new) }
            }
        }

        /// The most bytes `f` held at once on this thread, beyond what it started with.
        pub fn peak<R>(f: impl FnOnce() -> R) -> (R, u64) {
            NOW.with(|c| c.set(0));
            PEAK.with(|p| p.set(0));
            ON.with(|on| on.set(true));
            let r = f();
            ON.with(|on| on.set(false));
            (r, PEAK.with(Cell::get))
        }
    }

    #[global_allocator]
    static COUNTER: counting::Counter = counting::Counter;

    /// The memory a decode really takes against [`estimate`], on big pictures
    /// (`NVF_PICTURE_SAMPLES=<folder> cargo test -p nvf-launcher --lib
    /// decode_peaks_against_the_estimate -- --ignored --nocapture`; none are committed). Every
    /// peak stays within the budget; the line says how close the estimate came.
    #[test]
    #[ignore = "needs sample pictures in NVF_PICTURE_SAMPLES (none are committed)"]
    fn decode_peaks_against_the_estimate() {
        let Some(dir) = std::env::var_os("NVF_PICTURE_SAMPLES") else { return };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for f in files {
            let bytes = std::fs::read(&f).unwrap();
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let guess = open(&bytes).map(|(d, (w, h), _)| estimate(&bytes, sniff(&bytes).unwrap(), w, h, d.total_bytes() + alpha_copy(d.color_type(), w as u64 * h as u64)));
            let (r, peak) = counting::peak(|| decode(&bytes, TARGET).map(|d| (d.width, d.height)));
            let mib = |n: u64| n as f64 / MIB as f64;
            match guess {
                Ok(g) => eprintln!("{name}: {:?}, peak {:.0} MiB, estimate {:.0} MiB ({:.2}x)", r, mib(peak), mib(g), peak as f64 / g as f64),
                Err(e) => eprintln!("{name}: refused before decoding ({e:?}), peak {:.0} MiB", mib(peak)),
            }
            assert!(peak <= BUDGET, "{name}: {peak}");
        }
    }

}
