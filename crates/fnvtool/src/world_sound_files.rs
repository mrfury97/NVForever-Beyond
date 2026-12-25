//! `fnvtool world sound-files` (fnv.world.sound_files/1): the SOUN records by their 2D
//! flags and the channels of their files, and what names each: which records' fields, and
//! how many placed references play it (#9507, docs/spec-notes/audio.md §15.6). A sound's
//! file decides whether the original fades and pans it, and no record says it.

use crate::esm_cmd::open_load_order;
use crate::WorldArgs;
use anyhow::Context;
use fnv_combat::fx::{FxForms, Sound};
use fnv_esm::decode::{decode_sub, formid_str, DecodeCtx};
use fnv_esm::{LoadOrder, Schema};
use fnv_sim::FormId;
use fnv_world::fields::{global, winner};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The channels a sound file's header states: a RIFF file's `fmt ` chunk, or an Ogg
/// stream's Vorbis identification header.
fn channels(b: &[u8]) -> Option<u16> {
    if b.starts_with(b"RIFF") {
        let mut at = 12;
        while let Some(h) = b.get(at..at + 8) {
            let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
            if &h[..4] == b"fmt " {
                return b.get(at + 10..at + 12).map(|c| u16::from_le_bytes([c[0], c[1]]));
            }
            at = at.checked_add(8 + len + (len & 1))?;
        }
        return None;
    }
    let at = b.windows(7).position(|w| w == b"\x01vorbis")?;
    b.get(at + 11).map(|&c| u16::from(c))
}

/// The word for a sound's files: `mono`, `stereo`, `mixed` (a folder of both), `missing`.
fn width(of: &BTreeSet<u16>) -> &'static str {
    match (of.contains(&1), of.iter().any(|&c| c > 1)) {
        (true, true) => "mixed",
        (true, false) => "mono",
        (false, true) => "stereo",
        (false, false) => "missing",
    }
}

fn flags(s: &Sound) -> &'static str {
    match (s.has("2D"), s.has("2D Radius")) {
        (false, false) => "neither",
        (true, false) => "2d",
        (false, true) => "2d_radius",
        (true, true) => "both",
    }
}

fn plays(s: &Sound) -> &'static str {
    if s.has("Loop") {
        "loop"
    } else if s.has("Play At Random") {
        "random"
    } else {
        "once"
    }
}

/// The archive paths a SOUN's `FNAM` stands for: its file (or the Ogg of that name), or the
/// sound files directly in its folder (`folders`, keyed with the closing `\`).
fn files_of(file: &str, folders: &BTreeMap<String, Vec<String>>, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let p = fnv_vfs::normalize(file);
    let p = if p.starts_with("sound\\") { p } else { format!("sound\\{p}") };
    if let Some(stem) = p.strip_suffix(".wav") {
        let ogg = format!("{stem}.ogg");
        return [p.clone(), ogg].into_iter().find(|p| exists(p)).into_iter().collect();
    }
    if p.ends_with(".ogg") {
        return Some(p).filter(|p| exists(p)).into_iter().collect();
    }
    let dir = if p.ends_with('\\') { p } else { format!("{p}\\") };
    folders.get(&dir).cloned().unwrap_or_default()
}

/// `only`: list the sounds of these flags (`neither`, `2d`, `2d_radius`, `both`) and widths
/// only; both `None`: the stereo and mixed ones with neither flag.
pub fn survey(w: &WorldArgs, only_flags: Option<&str>, only_width: Option<&str>) -> anyhow::Result<Value> {
    let schema = Schema::load_dir(&w.schema).with_context(|| w.schema.display().to_string())?;
    let plugins = open_load_order(&w.lo)?;
    let lo = LoadOrder::new(&plugins)?;
    let names: Vec<String> = plugins.iter().map(|p| p.name.clone()).collect();
    let vfs = fnv_vfs::Vfs::open_for_plugins(&w.lo.data_dir, &names).with_context(|| w.lo.data_dir.display().to_string())?;
    let sounds = FxForms::build(&lo, &schema).sounds;

    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in vfs.paths(|p| p.starts_with("sound\\") && (p.ends_with(".wav") || p.ends_with(".ogg"))) {
        if let Some(i) = p.rfind('\\') {
            folders.entry(p[..=i].to_string()).or_default().push(p);
        }
    }
    let widths: BTreeMap<u32, &'static str> = sounds
        .par_iter()
        .map(|(id, s)| {
            let files = s.file.as_deref().map(|f| files_of(f, &folders, |p| vfs.exists(p))).unwrap_or_default();
            // The header stands at the start; a file with much before its `fmt ` is read whole.
            let of = files.iter().filter_map(|p| channels(&vfs.read_prefix(p, 4096).ok()?).or_else(|| channels(&vfs.read(p)?.ok()?))).collect();
            (id.0, width(&of))
        })
        .collect();

    // Who names each sound ("DOOR SNAM"), and the bases that sound by themselves; the
    // placed references of each base.
    let ids: Vec<u32> = lo.index.keys().copied().collect();
    let placed_sig = |s: &[u8; 4]| matches!(s, b"REFR" | b"ACHR" | b"ACRE" | b"PGRE" | b"PMIS");
    let (users, placed) = ids
        .par_iter()
        .fold(
            || (BTreeMap::<u32, BTreeMap<String, BTreeSet<u32>>>::new(), BTreeMap::<u32, u32>::new()),
            |(mut users, mut placed), &id| {
                let Some((pi, r)) = winner(&lo, id) else { return (users, placed) };
                let sig = r.header.sig;
                if matches!(&sig, b"SOUN" | b"LAND" | b"NAVM" | b"NAVI") {
                    return (users, placed);
                }
                let Ok(subs) = r.subrecords() else { return (users, placed) };
                if placed_sig(&sig) {
                    let base = subs.iter().find(|s| &s.sig == b"NAME").and_then(|s| Some(u32::from_le_bytes(s.data.get(..4)?.try_into().ok()?)));
                    if let Some(b) = base.and_then(|b| global(&lo, pi, b)) {
                        *placed.entry(b).or_default() += 1;
                    }
                    return (users, placed);
                }
                for s in &subs {
                    let mut named = Vec::new();
                    let mut note = |v: u32| named.push(v);
                    decode_sub(&sig, s, &mut DecodeCtx { schema: &schema, on_formid: Some(&mut note) });
                    for g in named.into_iter().filter_map(|v| global(&lo, pi, v)).filter(|g| sounds.contains_key(&FormId(*g))) {
                        let field = format!("{} {}", String::from_utf8_lossy(&sig), String::from_utf8_lossy(&s.sig));
                        users.entry(g).or_default().entry(field).or_default().insert(id);
                    }
                }
                (users, placed)
            },
        )
        .reduce(
            || (BTreeMap::new(), BTreeMap::new()),
            |(mut a, mut p), (b, q)| {
                for (s, by) in b {
                    let to = a.entry(s).or_default();
                    for (field, ids) in by {
                        to.entry(field).or_default().extend(ids);
                    }
                }
                for (base, n) in q {
                    *p.entry(base).or_default() += n;
                }
                (a, p)
            },
        );

    let mut table: BTreeMap<String, u32> = BTreeMap::new();
    let mut kinds: BTreeMap<String, (BTreeSet<u32>, u32)> = BTreeMap::new();
    let mut listed = Vec::new();
    let mut by_id: Vec<(u32, &Sound)> = sounds.iter().map(|(id, s)| (id.0, s)).collect();
    by_id.sort_by_key(|x| x.0);
    let none = BTreeMap::new();
    for (id, s) in by_id {
        let (f, wd) = (flags(s), widths[&id]);
        *table.entry(format!("{f} {wd} {}", plays(s))).or_default() += 1;
        let wanted = match (only_flags, only_width) {
            (None, None) => f == "neither" && matches!(wd, "stereo" | "mixed"),
            (a, b) => a.is_none_or(|a| a == f) && b.is_none_or(|b| b == wd),
        };
        if !wanted {
            continue;
        }
        let by = users.get(&id).unwrap_or(&none);
        let mut out = BTreeMap::new();
        // The sound's own markers are references of the SOUN itself.
        let own = placed.get(&id).copied().unwrap_or(0);
        if own > 0 {
            out.insert("SOUN placed".to_string(), json!({"records": 1, "placed": own}));
            let k = kinds.entry(format!("{} SOUN placed", plays(s))).or_default();
            k.0.insert(id);
            k.1 += own;
        }
        for (field, who) in by {
            let n: u32 = who.iter().filter_map(|b| placed.get(b)).sum();
            out.insert(field.clone(), json!({"records": who.len(), "placed": n}));
            let k = kinds.entry(format!("{} {field}", plays(s))).or_default();
            k.0.insert(id);
            k.1 += n;
        }
        listed.push(json!({"form_id": formid_str(id), "edid": s.edid, "flags": f, "channels": wd, "plays": plays(s),
            "min_distance": s.min_distance, "max_distance": s.max_distance, "used_by": out}));
    }
    Ok(json!({
        "schema": "fnv.world.sound_files/1",
        "load_order": names,
        "sounds": table,
        "listed_by_use": kinds.iter().map(|(k, (s, n))| (k.clone(), json!({"sounds": s.len(), "placed": n}))).collect::<BTreeMap<_, _>>(),
        "listed": listed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, before: usize) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WAVE".to_vec();
        if before > 0 {
            b.extend(b"JUNK");
            b.extend((before as u32).to_le_bytes());
            b.extend(vec![0; before + (before & 1)]);
        }
        b.extend(b"fmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend([0; 12]);
        b
    }

    #[test]
    fn channels_from_the_headers() {
        assert_eq!(channels(&wav(1, 0)), Some(1));
        assert_eq!(channels(&wav(2, 7)), Some(2), "a chunk of odd length before it");
        let mut ogg = b"OggS".to_vec();
        ogg.extend([0; 24]);
        ogg.extend(b"\x01vorbis");
        ogg.extend([0, 0, 0, 0, 2]);
        assert_eq!(channels(&ogg), Some(2));
        assert_eq!(channels(b"RIFF"), None);
        assert_eq!(channels(&wav(2, 0)[..20]), None, "cut short");
    }

    #[test]
    fn a_folders_files_and_a_files_ogg() {
        let folders = BTreeMap::from([("sound\\fx\\a\\".to_string(), vec!["sound\\fx\\a\\1.wav".to_string(), "sound\\fx\\a\\2.ogg".to_string()])]);
        let there = |p: &str| p == "sound\\fx\\b.ogg";
        assert_eq!(files_of("fx\\A", &folders, there).len(), 2);
        assert_eq!(files_of("fx\\B.wav", &folders, there), ["sound\\fx\\b.ogg"]);
        assert!(files_of("fx\\c.wav", &folders, there).is_empty());
        assert_eq!(width(&BTreeSet::from([1, 2])), "mixed");
        assert_eq!(width(&BTreeSet::new()), "missing");
    }
}
