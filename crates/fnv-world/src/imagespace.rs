//! Image spaces (IMGS) and image space adapters (IMAD): the cinematic colour grade over the
//! final picture. A worldspace names its base image space (WRLD INAM); each weather names
//! one adapter per time of day (WTHR `\x00IAD`..`\x05IAD`). Layouts: `schemas/fnv/sky.json`
//! and docs/spec-notes/world.md §6 [documented: xEdit wbDefinitionsFNV.pas IMGS, IMAD, WTHR].

use crate::fields::{formid_of, global, winner, Fields};
use crate::sky::{time_keys, Climate, Weather};
use fnv_esm::{LoadOrder, Schema};
use serde_json::Value;

/// The HDR and bloom values of an image space, in the order of the IMAD tracks
/// `\x00IAD`..`\x10IAD` [documented: xEdit wbDefinitionsFNV.pas IMGS DNAM "HDR" and
/// "Bloom", IMAD]: index [`Hdr::v`] with the `HDR_*` constants. IMGS DNAM stores them in
/// another order (blur passes between blur radius and emissive mult, the skin dimmer after
/// the tree dimmer); [`image_space`] puts them in this one. What the game does with them
/// is not documented; docs/spec-notes/world.md §6 "HDR and bloom" has the renderers'
/// reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hdr {
    pub v: [f32; HDR_VALUES],
    /// IMGS "Blur Passes" (no IMAD track).
    pub blur_passes: f32,
}

pub const HDR_VALUES: usize = 17;
pub const HDR_EYE_ADAPT_SPEED: usize = 0;
pub const HDR_BLUR_RADIUS: usize = 1;
pub const HDR_SKIN_DIMMER: usize = 2;
pub const HDR_EMISSIVE_MULT: usize = 3;
pub const HDR_TARGET_LUM: usize = 4;
pub const HDR_UPPER_LUM_CLAMP: usize = 5;
pub const HDR_BRIGHT_SCALE: usize = 6;
pub const HDR_BRIGHT_CLAMP: usize = 7;
pub const HDR_LUM_RAMP_NO_TEX: usize = 8;
pub const HDR_LUM_RAMP_MIN: usize = 9;
pub const HDR_LUM_RAMP_MAX: usize = 10;
pub const HDR_SUNLIGHT_DIMMER: usize = 11;
pub const HDR_GRASS_DIMMER: usize = 12;
pub const HDR_TREE_DIMMER: usize = 13;
pub const HDR_BLOOM_BLUR_RADIUS: usize = 14;
pub const HDR_BLOOM_ALPHA_INTERIOR: usize = 15;
pub const HDR_BLOOM_ALPHA_EXTERIOR: usize = 16;

impl Default for Hdr {
    /// No bloom, emissive light as stored.
    fn default() -> Self {
        let mut v = [0.0; HDR_VALUES];
        for i in [
            HDR_EMISSIVE_MULT,
            HDR_BRIGHT_SCALE,
            HDR_BRIGHT_CLAMP,
            HDR_TARGET_LUM,
            HDR_UPPER_LUM_CLAMP,
            HDR_SKIN_DIMMER,
            HDR_SUNLIGHT_DIMMER,
            HDR_GRASS_DIMMER,
            HDR_TREE_DIMMER,
        ] {
            v[i] = 1.0;
        }
        Hdr { v, blur_passes: 0.0 }
    }
}

/// Cinematic grade parameters: saturation, contrast around an average luminance,
/// brightness, and a tint colour with its amount [documented: names from xEdit IMGS
/// "Cinematic"]; and the image space's HDR and bloom values ([`Hdr`]), adapted and
/// blended the same way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cinematic {
    pub saturation: f32,
    pub contrast: f32,
    pub contrast_avg_lum: f32,
    pub brightness: f32,
    pub tint: [f32; 3],
    pub tint_amount: f32,
    pub hdr: Hdr,
}

impl Default for Cinematic {
    /// No change to the picture.
    fn default() -> Self {
        Cinematic {
            saturation: 1.0,
            contrast: 1.0,
            contrast_avg_lum: 0.5,
            brightness: 1.0,
            tint: [1.0; 3],
            tint_amount: 0.0,
            hdr: Hdr::default(),
        }
    }
}

impl Cinematic {
    pub fn lerp(&self, o: &Cinematic, t: f32) -> Cinematic {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Cinematic {
            saturation: l(self.saturation, o.saturation),
            contrast: l(self.contrast, o.contrast),
            contrast_avg_lum: l(self.contrast_avg_lum, o.contrast_avg_lum),
            brightness: l(self.brightness, o.brightness),
            tint: std::array::from_fn(|i| l(self.tint[i], o.tint[i])),
            tint_amount: l(self.tint_amount, o.tint_amount),
            hdr: Hdr {
                v: std::array::from_fn(|i| l(self.hdr.v[i], o.hdr.v[i])),
                blur_passes: l(self.hdr.blur_passes, o.hdr.blur_passes),
            },
        }
    }

    /// This grade with an adapter applied: each value × mult + add. An adapter's tint is one
    /// more tint beside the image space's own: the colours averaged by their amounts, the
    /// larger amount kept, the rule for several modifiers' tints [documented: GECK wiki
    /// "ImageSpace Modifiers"; hypothesis that a weather's adapter counts as one;
    /// observed 2026-11-16, world.md §6 "Adapter tint": the tint amount that fits the
    /// original's ground is 0.31 in the Capital Wasteland (base amount 0, adapter 0.314)
    /// and 0.36 in the Mojave at noon (base 0.33, adapter 0.392), where scaling the base
    /// amount by the adapter's alpha gave 0 and 0.13].
    pub fn adapt(&self, a: &Adapter) -> Cinematic {
        let (tint, tint_amount) = match a.tint {
            None => (self.tint, self.tint_amount),
            Some((c, alpha)) => {
                let (wb, wa) = (self.tint_amount.max(0.0), alpha.max(0.0));
                if wb + wa > 0.0 {
                    (std::array::from_fn(|i| (self.tint[i] * wb + c[i] * wa) / (wb + wa)), wb.max(wa))
                } else {
                    (self.tint, 0.0)
                }
            }
        };
        Cinematic {
            saturation: a.saturation.apply(self.saturation),
            contrast: a.contrast.apply(self.contrast),
            contrast_avg_lum: a.contrast_avg_lum.apply(self.contrast_avg_lum),
            brightness: a.brightness.apply(self.brightness),
            tint,
            tint_amount,
            hdr: Hdr { v: std::array::from_fn(|i| a.hdr[i].apply(self.hdr.v[i])), blur_passes: self.hdr.blur_passes },
        }
    }
}

/// An IMGS record's cinematic grade. The cinematic block follows 14 HDR floats, the skin
/// dimmer, bloom (3), get hit (3) and night eye (4): byte 100 in a 152-byte DNAM, byte 96
/// in the 148- and 132-byte ones [observed: docs/spec-notes/world.md §6; xEdit ties the
/// skin dimmer to form version 10, but form versions 11-13 still read correctly at 96].
pub fn image_space(lo: &LoadOrder, schema: &Schema, fid: u32) -> Option<Cinematic> {
    let (pi, r) = winner(lo, fid)?;
    let f = Fields::new(r, pi, schema).ok()?;
    let raw = &f.raw(b"DNAM")?.data;
    let base = if raw.len() >= 152 { 100 } else { 96 };
    let at = |i: usize| raw.get(base + 4 * i..base + 4 * i + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    Some(Cinematic {
        hdr: hdr_values(raw, base == 100),
        saturation: at(0)?,
        contrast_avg_lum: at(1)?,
        contrast: at(2)?,
        brightness: at(3)?,
        tint: [at(4)?, at(5)?, at(6)?],
        tint_amount: at(7)?,
    })
}

/// Apply JIP `SetImageSpaceTrait` session overrides (traits `0..=32`) onto an image
/// space's [`Cinematic`] grade [documented: GECK wiki GetImageSpaceTrait /
/// SetImageSpaceTrait; design: traits 18..=24 (GetHit / NightEye) have no rendered
/// `Cinematic` consumer and are ignored here, while traits 29..=31 (Cinematic tint RGB)
/// convert from 0–255 to 0–1]. Non-finite values are ignored.
pub fn apply_image_space_traits(
    mut base: Cinematic,
    overrides: impl IntoIterator<Item = (i64, f64)>,
) -> Cinematic {
    for (trait_id, raw) in overrides {
        let v = raw as f32;
        if !v.is_finite() {
            continue;
        }
        match trait_id {
            0 => base.hdr.v[HDR_EYE_ADAPT_SPEED] = v,
            1 => base.hdr.v[HDR_BLUR_RADIUS] = v,
            2 => base.hdr.blur_passes = v,
            3 => base.hdr.v[HDR_EMISSIVE_MULT] = v,
            4 => base.hdr.v[HDR_TARGET_LUM] = v,
            5 => base.hdr.v[HDR_UPPER_LUM_CLAMP] = v,
            6 => base.hdr.v[HDR_BRIGHT_SCALE] = v,
            7 => base.hdr.v[HDR_BRIGHT_CLAMP] = v,
            8 => base.hdr.v[HDR_LUM_RAMP_NO_TEX] = v,
            9 => base.hdr.v[HDR_LUM_RAMP_MIN] = v,
            10 => base.hdr.v[HDR_LUM_RAMP_MAX] = v,
            11 => base.hdr.v[HDR_SUNLIGHT_DIMMER] = v,
            12 => base.hdr.v[HDR_GRASS_DIMMER] = v,
            13 => base.hdr.v[HDR_TREE_DIMMER] = v,
            14 => base.hdr.v[HDR_SKIN_DIMMER] = v,
            15 => base.hdr.v[HDR_BLOOM_BLUR_RADIUS] = v,
            16 => base.hdr.v[HDR_BLOOM_ALPHA_INTERIOR] = v,
            17 => base.hdr.v[HDR_BLOOM_ALPHA_EXTERIOR] = v,
            // 18..=20: GetHit; 21..=24: NightEye (no Cinematic consumer).
            25 => base.saturation = v,
            26 => base.contrast_avg_lum = v,
            27 => base.contrast = v,
            28 => base.brightness = v,
            29 => base.tint[0] = v / 255.0,
            30 => base.tint[1] = v / 255.0,
            31 => base.tint[2] = v / 255.0,
            32 => base.tint_amount = v,
            _ => {}
        }
    }
    base
}

/// Read an IMGS record's [`Cinematic`] grade with session `SetImageSpaceTrait` overrides
/// applied on top of its authored DNAM values.
pub fn image_space_with_traits(
    lo: &LoadOrder,
    schema: &Schema,
    fid: u32,
    overrides: impl IntoIterator<Item = (i64, f64)>,
) -> Option<Cinematic> {
    Some(apply_image_space_traits(image_space(lo, schema, fid)?, overrides))
}

/// The HDR and bloom values of an IMGS DNAM (`skin`: the 152-byte layout with the skin
/// dimmer at byte 56). HDR at bytes 0-55: eye adapt speed, blur radius, blur passes,
/// emissive mult, target lum, upper lum clamp, bright scale, bright clamp, lum ramp no
/// tex, min and max, sunlight, grass and tree dimmer; then the skin dimmer; then bloom:
/// blur radius, alpha mult interior and exterior [documented: xEdit IMGS DNAM; the skin
/// dimmer's presence follows the cinematic offset, see [`image_space`]]. Missing or
/// non-finite values keep [`Hdr::default`]'s.
fn hdr_values(raw: &[u8], skin: bool) -> Hdr {
    let float = |o: usize| raw.get(o..o + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|x| x.is_finite());
    let bloom = if skin { 60 } else { 56 };
    let mut hdr = Hdr::default();
    let mut order = vec![
        (HDR_EYE_ADAPT_SPEED, 0),
        (HDR_BLUR_RADIUS, 4),
        (HDR_EMISSIVE_MULT, 12),
        (HDR_TARGET_LUM, 16),
        (HDR_UPPER_LUM_CLAMP, 20),
        (HDR_BRIGHT_SCALE, 24),
        (HDR_BRIGHT_CLAMP, 28),
        (HDR_LUM_RAMP_NO_TEX, 32),
        (HDR_LUM_RAMP_MIN, 36),
        (HDR_LUM_RAMP_MAX, 40),
        (HDR_SUNLIGHT_DIMMER, 44),
        (HDR_GRASS_DIMMER, 48),
        (HDR_TREE_DIMMER, 52),
        (HDR_BLOOM_BLUR_RADIUS, bloom),
        (HDR_BLOOM_ALPHA_INTERIOR, bloom + 4),
        (HDR_BLOOM_ALPHA_EXTERIOR, bloom + 8),
    ];
    if skin {
        order.push((HDR_SKIN_DIMMER, 56));
    }
    for (i, o) in order {
        if let Some(x) = float(o) {
            hdr.v[i] = x;
        }
    }
    if let Some(x) = float(8) {
        hdr.blur_passes = x;
    }
    hdr
}

/// A multiply/add pair from an adapter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultAdd {
    pub mult: f32,
    pub add: f32,
}

impl Default for MultAdd {
    fn default() -> Self {
        MultAdd { mult: 1.0, add: 0.0 }
    }
}

impl MultAdd {
    pub fn apply(&self, v: f32) -> f32 {
        v * self.mult + self.add
    }
}

/// The cinematic part of an IMAD record, read at its first key (time 0) [hypothesis: in
/// the Mojave's weather adapters the time-0 keys hold the artists' values, while later
/// keys look like defaults, e.g. NVWastelandNightIS's tint goes from (0.22, 0.47, 0.93)
/// at 0.63 to pure blue at 1.0].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Adapter {
    pub saturation: MultAdd,
    pub contrast: MultAdd,
    pub contrast_avg_lum: MultAdd,
    pub brightness: MultAdd,
    pub tint: Option<([f32; 3], f32)>,
    /// The HDR and bloom tracks `\x00IAD`..`\x10IAD` (adds at +0x40), indexed as [`Hdr::v`].
    pub hdr: [MultAdd; HDR_VALUES],
}

/// Value of the earliest key of a time/value key list.
fn first_key(v: Option<Value>, field: &str) -> Option<Value> {
    let keys = v?.as_array()?.clone();
    keys.into_iter()
        .min_by(|a, b| {
            let t = |k: &Value| k.get("time").and_then(Value::as_f64).unwrap_or(f64::MAX);
            t(a).total_cmp(&t(b))
        })
        .and_then(|k| if field.is_empty() { Some(k) } else { k.get(field).cloned() })
}

pub fn adapter(lo: &LoadOrder, schema: &Schema, fid: u32) -> Option<Adapter> {
    let (pi, r) = winner(lo, fid)?;
    let f = Fields::new(r, pi, schema).ok()?;
    let key = |sig: &[u8; 4], default: f32| first_key(f.get(sig), "value").and_then(|v| v.as_f64()).map_or(default, |v| v as f32);
    // Cinematic tracks 0x11-0x14, adds at +0x40 [documented: xEdit IMAD]. xEdit names
    // them saturation, contrast, contrast avg lum, brightness; read here in the IMGS order
    // instead, 0x12 = contrast avg lum and 0x13 = contrast [hypothesis: the 59 adapters
    // that set 0x13 outright (multiply 0) all land in the IMGS contrast range 0.8-1.9,
    // while 10 set 0x12 to 0 (e.g. NVWastelandHazyNoonIS, WastelandDayISFX), which as a
    // contrast would flatten the picture to one grey; world.md §6].
    let pair = |i: u8| MultAdd { mult: key(&[i, b'I', b'A', b'D'], 1.0), add: key(&[i + 0x40, b'I', b'A', b'D'], 0.0) };
    let tint = first_key(f.get(b"TNAM"), "").and_then(|k| {
        let c = |n: &str| k.get(n).and_then(Value::as_f64).map(|v| v as f32);
        Some(([c("red")?, c("green")?, c("blue")?], c("alpha")?))
    });
    let hdr = std::array::from_fn(|i| pair(i as u8));
    Some(Adapter { saturation: pair(0x11), contrast_avg_lum: pair(0x12), contrast: pair(0x13), brightness: pair(0x14), tint, hdr })
}

/// The adapters a weather links, per time of day (sunrise, day, sunset, night, high noon,
/// midnight) as global form IDs.
pub fn weather_adapters(lo: &LoadOrder, schema: &Schema, w: &Weather) -> [Option<u32>; 6] {
    let Some((pi, r)) = winner(lo, w.form_id) else { return [None; 6] };
    let Ok(f) = Fields::new(r, pi, schema) else { return [None; 6] };
    std::array::from_fn(|i| f.get(&[i as u8, b'I', b'A', b'D']).as_ref().and_then(formid_of).and_then(|l| global(lo, pi, l)))
}

/// The grade at `hour`: the base image space with the weather's adapter for each time of
/// day applied, blended like the weather colours (world.md §6): the high-noon adapter at
/// 12:00 when the weather has one, never the midnight one ([`crate::sky::keys_at`]).
pub fn cinematic_at(base: &Cinematic, adapters: &[Option<Adapter>; 6], c: &Climate, hour: f32) -> Cinematic {
    let [(k0, w0), (k1, w1)] = crate::sky::keys_at(c, hour, adapters[4].is_some());
    let at = |k: usize| adapters.get(k).copied().flatten().map_or(*base, |a| base.adapt(&a));
    let (a, b) = (at(k0 as usize), at(k1 as usize));
    a.lerp(&b, if w0 + w1 > 0.0 { w1 / (w0 + w1) } else { 0.0 })
}

/// The sunlight dimmer ([`HDR_SUNLIGHT_DIMMER`]) the Mojave's outdoor light was fitted
/// under, per time of day (sunrise, day, sunset, night): NVDefaultExterior's 1.1 with
/// NVWastelandClear's adapters, ×1.5, ×1.1, +0.2 and ×1.0 [observed: fnvtool esm decode;
/// world.md §6 "Sunlight Dimmer"].
pub const REFERENCE_DIMMER: [f32; 4] = [1.65, 1.21, 1.3, 1.1];

/// The plugins that carry form `fid`, in load order: the first adds it, the last one's
/// record is the one read.
pub fn plugins_of<'a>(lo: &LoadOrder<'a>, fid: u32) -> Vec<&'a str> {
    lo.index.get(&fid).map_or_else(Vec::new, |defs| defs.iter().filter_map(|d| lo.plugins.get(d.plugin as usize)).map(|p| p.name.as_str()).collect())
}

/// One form for the log: its editor ID, form ID and the plugins that carry it
/// (`NVDefaultExterior 0008809D from FalloutNV.esm`, `... from A.esm, B.esp` when B.esp
/// overrides it).
fn form_source(lo: &LoadOrder, fid: u32) -> String {
    let edid = winner(lo, fid).and_then(|(_, r)| fnv_esm::inventory::names(r).ok()?.0);
    let plugins = plugins_of(lo, fid);
    let from = if plugins.is_empty() { "no plugin".to_string() } else { plugins.join(", ") };
    format!("{} {fid:08X} from {from}", edid.as_deref().unwrap_or("?"))
}

/// The times of day a weather names an adapter for, in its `\x00IAD`..`\x05IAD` order.
const ADAPTER_TIMES: [&str; 6] = ["sunrise", "day", "sunset", "night", "high noon", "midnight"];

/// Where the outdoor light and grade come from, for the log: the climate, the weather, the
/// adapter the weather names for each time of day and the worldspace's image space, each
/// with the plugins that carry it, the last one's record being read. A player's report
/// (#6054) showed a mod's climate and a weather whose fog and grade were not the record's
/// own, but not which plugin had changed them.
pub fn grade_sources(lo: &LoadOrder, schema: &Schema, climate: Option<u32>, weather: u32, image_space: Option<u32>) -> String {
    let ids = weather_adapters(lo, schema, &Weather { form_id: weather, ..Default::default() });
    let mut groups: Vec<(Option<u32>, Vec<&str>)> = Vec::new();
    for (id, time) in ids.into_iter().zip(ADAPTER_TIMES) {
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(g) => g.1.push(time),
            None => groups.push((id, vec![time])),
        }
    }
    let adapters: Vec<String> = groups
        .iter()
        .map(|(id, times)| {
            let when = if times.len() == ADAPTER_TIMES.len() { "every time".to_string() } else { times.join(", ") };
            format!("{when}: {}", id.map_or_else(|| "none".to_string(), |id| form_source(lo, id)))
        })
        .collect();
    let named = |id: Option<u32>| id.map_or_else(|| "none".to_string(), |id| form_source(lo, id));
    format!(
        "climate {}  weather {}  adapters ({})  image space {}",
        named(climate),
        form_source(lo, weather),
        adapters.join("; "),
        named(image_space)
    )
}

/// How much stronger the sun or moon is than the Mojave's at `hour`: `dimmer` (this
/// world's blended sunlight dimmer) over [`REFERENCE_DIMMER`] blended the same way, so
/// the Mojave's clear weather gives 1 [hypothesis: the dimmer scales the directional light
/// directly; world.md §6 "Sunlight Dimmer"]. The reference has no high-noon entry of its
/// own: NVWastelandClear's high-noon adapter is its day adapter (`NVWastelandIS`, both
/// ×1.1) [observed: fnvtool esm decode], so the four times blended give the same value at
/// every hour as [`cinematic_at`]'s keys do for that weather.
pub fn sun_scale(dimmer: f32, c: &Climate, hour: f32) -> f32 {
    let [(k0, w0), (k1, w1)] = time_keys(c, hour, false);
    let r = |k: usize| REFERENCE_DIMMER.get(k).copied().unwrap_or(REFERENCE_DIMMER[3]);
    let t = if w0 + w1 > 0.0 { w1 / (w0 + w1) } else { 0.0 };
    let reference = r(k0 as usize) + (r(k1 as usize) - r(k0 as usize)) * t;
    if reference > 0.0 && dimmer.is_finite() {
        (dimmer / reference).max(0.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An IMGS DNAM of `len` bytes whose floats count 0, 1, 2, ... (float i at byte 4i).
    fn counting(len: usize) -> Vec<u8> {
        (0..len / 4).flat_map(|i| (i as f32).to_le_bytes()).collect()
    }

    fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [&sig[..], &(data.len() as u16).to_le_bytes(), data].concat()
    }

    fn edid(s: &str) -> Vec<u8> {
        sub(b"EDID", &[s.as_bytes(), &[0]].concat())
    }

    fn rec(sig: &[u8; 4], fid: u32, subs: &[Vec<u8>]) -> Vec<u8> {
        let body = subs.concat();
        [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &fid.to_le_bytes(), &[0; 8], &body].concat()
    }

    fn grup(label: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), label, &[0; 12], body].concat()
    }

    fn tes4(masters: &[&str]) -> Vec<u8> {
        let mut subs = vec![sub(b"HEDR", &[0, 0, 0x80, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0])];
        for m in masters {
            subs.push(sub(b"MAST", &[m.as_bytes(), &[0]].concat()));
            subs.push(sub(b"DATA", &[0; 8]));
        }
        rec(b"TES4", 0, &subs)
    }

    /// A weather naming `adapters` for its six times of day (`\x00IAD`..`\x05IAD`).
    fn wthr(fid: u32, name: &str, adapters: [u32; 6]) -> Vec<u8> {
        let mut subs = vec![edid(name)];
        subs.extend(adapters.iter().enumerate().map(|(i, a)| sub(&[i as u8, b'I', b'A', b'D'], &a.to_le_bytes())));
        rec(b"WTHR", fid, &subs)
    }

    /// The log line naming where a weather's grade comes from (#6054): a mod that overrides
    /// a master's weather and links its own night adapter shows as the weather's last plugin
    /// and as the night's adapter; the image space and the climate name their plugins.
    #[test]
    fn grade_sources_name_the_plugins() {
        let base = [
            tes4(&[]),
            grup(b"IMGS", &rec(b"IMGS", 0x0000_0900, &[edid("BaseIS")])),
            grup(b"IMAD", &[rec(b"IMAD", 0x0000_0A01, &[edid("TownIS")]), rec(b"IMAD", 0x0000_0A02, &[edid("TownNoonIS")])].concat()),
            grup(b"WTHR", &[wthr(0x0000_0B01, "TownWeather", [0xA01, 0xA01, 0xA01, 0xA01, 0xA02, 0xA01]), wthr(0x0000_0B02, "PlainWeather", [0xA01; 6])].concat()),
        ]
        .concat();
        let modded = [
            tes4(&["Base.esm"]),
            grup(b"CLMT", &rec(b"CLMT", 0x0100_0C01, &[edid("ModClimate")])),
            grup(b"IMAD", &rec(b"IMAD", 0x0100_0A03, &[edid("ModNightIS")])),
            grup(b"WTHR", &wthr(0x0000_0B01, "TownWeather", [0xA01, 0xA01, 0xA01, 0x0100_0A03, 0xA02, 0x0100_0A03])),
        ]
        .concat();
        let plugins = vec![
            fnv_esm::Plugin::parse(&base, "Base.esm".into()).unwrap(),
            fnv_esm::Plugin::parse(&modded, "Mod.esp".into()).unwrap(),
        ];
        let lo = LoadOrder::new(&plugins).unwrap();
        let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
        assert_eq!(plugins_of(&lo, 0x0000_0B01), ["Base.esm", "Mod.esp"]);
        assert_eq!(plugins_of(&lo, 0x0100_0C01), ["Mod.esp"]);
        assert!(plugins_of(&lo, 0x0000_0FFF).is_empty());
        assert_eq!(
            grade_sources(&lo, &schema, Some(0x0100_0C01), 0x0000_0B01, Some(0x0000_0900)),
            "climate ModClimate 01000C01 from Mod.esp  weather TownWeather 00000B01 from Base.esm, Mod.esp  \
             adapters (sunrise, day, sunset: TownIS 00000A01 from Base.esm; night, midnight: ModNightIS 01000A03 from Mod.esp; \
             high noon: TownNoonIS 00000A02 from Base.esm)  image space BaseIS 00000900 from Base.esm"
        );
        // Without the mod: one adapter at every time but high noon; no climate, no image space.
        let lo = LoadOrder::new(&plugins[..1]).unwrap();
        assert_eq!(
            grade_sources(&lo, &schema, None, 0x0000_0B01, None),
            "climate none  weather TownWeather 00000B01 from Base.esm  adapters (sunrise, day, sunset, night, midnight: TownIS 00000A01 from Base.esm; \
             high noon: TownNoonIS 00000A02 from Base.esm)  image space none"
        );
        assert_eq!(
            grade_sources(&lo, &schema, None, 0x0000_0B02, None),
            "climate none  weather PlainWeather 00000B02 from Base.esm  adapters (every time: TownIS 00000A01 from Base.esm)  image space none"
        );
    }

    #[test]
    fn hdr_values_in_both_layouts() {
        // 152 bytes: the skin dimmer at 56, bloom from 60.
        let h = hdr_values(&counting(152), true);
        assert_eq!(h.v[HDR_EYE_ADAPT_SPEED], 0.0);
        assert_eq!(h.v[HDR_BLUR_RADIUS], 1.0);
        assert_eq!(h.blur_passes, 2.0);
        assert_eq!(h.v[HDR_EMISSIVE_MULT], 3.0);
        assert_eq!(h.v[HDR_BRIGHT_SCALE], 6.0);
        assert_eq!(h.v[HDR_BRIGHT_CLAMP], 7.0);
        assert_eq!(h.v[HDR_TREE_DIMMER], 13.0);
        assert_eq!(h.v[HDR_SKIN_DIMMER], 14.0);
        assert_eq!([h.v[HDR_BLOOM_BLUR_RADIUS], h.v[HDR_BLOOM_ALPHA_INTERIOR], h.v[HDR_BLOOM_ALPHA_EXTERIOR]], [15.0, 16.0, 17.0]);
        // 148 bytes: no skin dimmer, bloom from 56.
        let h = hdr_values(&counting(148), false);
        assert_eq!(h.v[HDR_SKIN_DIMMER], Hdr::default().v[HDR_SKIN_DIMMER]);
        assert_eq!([h.v[HDR_BLOOM_BLUR_RADIUS], h.v[HDR_BLOOM_ALPHA_INTERIOR], h.v[HDR_BLOOM_ALPHA_EXTERIOR]], [14.0, 15.0, 16.0]);
        // Too short: defaults.
        assert_eq!(hdr_values(&[0; 8], true).v[HDR_BRIGHT_SCALE], Hdr::default().v[HDR_BRIGHT_SCALE]);
    }

    #[test]
    fn adapters_scale_hdr_values() {
        let mut base = Cinematic::default();
        base.hdr.v[HDR_BRIGHT_SCALE] = 2.0;
        let mut a = Adapter::default();
        a.hdr[HDR_BRIGHT_SCALE] = MultAdd { mult: 1.5, add: 0.25 };
        assert_eq!(base.adapt(&a).hdr.v[HDR_BRIGHT_SCALE], 3.25);
        let mut other = base;
        other.hdr.v[HDR_BRIGHT_SCALE] = 4.0;
        assert_eq!(base.lerp(&other, 0.5).hdr.v[HDR_BRIGHT_SCALE], 3.0);
    }

    #[test]
    fn adapt_and_blend() {
        let base = Cinematic { saturation: 1.1, contrast: 1.1, contrast_avg_lum: 0.2, brightness: 1.0, tint: [1.0, 0.5, 0.0], tint_amount: 0.33, ..Default::default() };
        let night = Adapter {
            contrast: MultAdd { mult: 1.2, add: 0.0 },
            tint: Some(([0.2, 0.5, 0.9], 0.6)),
            ..Default::default()
        };
        let n = base.adapt(&night);
        // The adapter's tint beside the base's: the larger amount, the colours by amount.
        assert!((n.contrast - 1.32).abs() < 1e-6 && n.saturation == 1.1 && (n.tint_amount - 0.6).abs() < 1e-6);
        let mixed = |b: f32, a: f32| (b * 0.33 + a * 0.6) / 0.93;
        assert!((n.tint[0] - mixed(1.0, 0.2)).abs() < 1e-6 && (n.tint[2] - mixed(0.0, 0.9)).abs() < 1e-6);
        // A base without a tint (the Capital Wasteland's) takes the adapter's as it is.
        let plain = Cinematic { tint: [0.0; 3], tint_amount: 0.0, ..base };
        let p = plain.adapt(&night);
        assert!((p.tint_amount - 0.6).abs() < 1e-6 && p.tint.iter().zip([0.2, 0.5, 0.9]).all(|(a, b)| (a - b).abs() < 1e-6));
        let sunset = Adapter { contrast: MultAdd { mult: 1.0, add: 0.3 }, ..Default::default() };
        assert!((base.adapt(&sunset).contrast - 1.4).abs() < 1e-6);
        // No tint in the adapter keeps the base tint.
        assert_eq!(base.adapt(&Adapter::default()).tint_amount, 0.33);
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let mut adapters = [None; 6];
        adapters[3] = Some(night);
        // 02:00 is full night; 12:00 has no day adapter, so the base grade.
        assert!((cinematic_at(&base, &adapters, &c, 2.0).contrast - 1.32).abs() < 1e-6);
        assert_eq!(cinematic_at(&base, &adapters, &c, 12.0), base);
    }

    #[test]
    fn sun_scale_against_the_mojave() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let mut base = Cinematic::default();
        base.hdr.v[HDR_SUNLIGHT_DIMMER] = 1.1;
        let m = |mult: f32, add: f32| {
            let mut a = Adapter::default();
            a.hdr[HDR_SUNLIGHT_DIMMER] = MultAdd { mult, add };
            Some(a)
        };
        let dimmer = |adapters: &[Option<Adapter>; 6], h: f32| cinematic_at(&base, adapters, &c, h).hdr.v[HDR_SUNLIGHT_DIMMER];
        // The Mojave's clear weather gives 1 at every hour.
        let mojave = [m(1.5, 0.0), m(1.1, 0.0), m(1.0, 0.2), m(1.0, 0.0), m(1.1, 0.0), m(1.0, 0.0)];
        for h in [0.0, 6.5, 7.0, 7.5, 12.0, 18.5, 19.0, 19.5, 22.0] {
            let s = sun_scale(dimmer(&mojave, h), &c, h);
            assert!((s - 1.0).abs() < 1e-5, "{h}: {s}");
        }
        // The Big MT's day adapter ×2.25: 2.475 / 1.21.
        let big_mt = [m(3.0, 0.0), m(2.25, 0.0), m(2.0, 0.0), m(2.0, 0.0), None, None];
        assert!((sun_scale(dimmer(&big_mt, 12.0), &c, 12.0) - 2.475 / 1.21).abs() < 1e-5);
    }

    #[test]
    fn apply_image_space_traits_overlays_hdr_bloom_and_cinematic_values() {
        let base = Cinematic::default();
        let out = apply_image_space_traits(
            base,
            [
                (0, 0.45),
                (1, 5.0),
                (2, 3.0),
                (3, 2.2),
                (4, 1.8),
                (6, 2.5),
                (11, 1.35),
                (14, 0.75),
                (15, 0.04),
                (16, 0.85),
                (17, 0.25),
                // GetHit & NightEye (18..=24) have no Cinematic fields and must not alter anything.
                (18, 9.0),
                (21, 128.0),
                (24, 3.0),
                // Cinematic (25..=32); tint RGB converts 0..=255 -> 0..=1.
                (25, 0.75),
                (26, 0.42),
                (27, 1.25),
                (28, 1.15),
                (29, 255.0),
                (30, 127.5),
                (31, 0.0),
                (32, 0.35),
                // Non-finite, out-of-f32-range, and out-of-range slots are ignored.
                (25, f64::NAN),
                (28, f64::INFINITY),
                (25, 1e300),
                (28, -1e300),
                (99, 42.0),
            ],
        );
        assert_eq!(out.hdr.v[HDR_EYE_ADAPT_SPEED], 0.45);
        assert_eq!(out.hdr.v[HDR_BLUR_RADIUS], 5.0);
        assert_eq!(out.hdr.blur_passes, 3.0);
        assert_eq!(out.hdr.v[HDR_EMISSIVE_MULT], 2.2);
        assert_eq!(out.hdr.v[HDR_TARGET_LUM], 1.8);
        assert_eq!(out.hdr.v[HDR_BRIGHT_SCALE], 2.5);
        assert_eq!(out.hdr.v[HDR_SUNLIGHT_DIMMER], 1.35);
        assert_eq!(out.hdr.v[HDR_SKIN_DIMMER], 0.75);
        assert_eq!(out.hdr.v[HDR_BLOOM_BLUR_RADIUS], 0.04);
        assert_eq!(out.hdr.v[HDR_BLOOM_ALPHA_INTERIOR], 0.85);
        assert_eq!(out.hdr.v[HDR_BLOOM_ALPHA_EXTERIOR], 0.25);
        assert_eq!(out.saturation, 0.75);
        assert_eq!(out.contrast_avg_lum, 0.42);
        assert_eq!(out.contrast, 1.25);
        assert_eq!(out.brightness, 1.15);
        assert!((out.tint[0] - 1.0).abs() < 1e-6);
        assert!((out.tint[1] - 0.5).abs() < 1e-6);
        assert!((out.tint[2] - 0.0).abs() < 1e-6);
        assert_eq!(out.tint_amount, 0.35);
    }
}
