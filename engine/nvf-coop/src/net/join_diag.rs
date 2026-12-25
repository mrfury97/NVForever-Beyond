//! [design] Bounded binary codec for optional join-diagnostic packets (`features::JOIN_DIAG`,
//! kind 32 extension envelope <= 1024 bytes).

use super::Reader;
use crate::join_error::JoinProfile;

const MAX_BUILD_BYTES: usize = 64;
const MAX_PLUGIN_BYTES: usize = 128;
const MAX_PLUGINS: usize = 512;
const MAX_PAGES: usize = 64;
/// Stay comfortably under `extension`'s 1024-byte limit so noise overhead fits an MTU.
const TARGET_PAYLOAD_BYTES: usize = 900;
const FLAG_TRUNCATED: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagPacket {
    /// Sent alongside `Msg::Incompatible` when the peer advertised `JOIN_DIAG`, so both
    /// protocol/feature mismatches can display the host's build string.
    HostBuild { proof: u64, build: String },
    /// One page of the host's build + lossless hash + active load order sent after `Welcome`.
    ProfilePage {
        serial: u32,
        page: u16,
        pages: u16,
        total_plugins: u16,
        load_order_hash: u64,
        truncated: bool,
        build: String,
        plugins: Vec<String>,
    },
    /// Guest request to resend a missing `ProfilePage` (or `serial == 0` for all pages).
    ProfileReq { serial: u32, page: u16 },
}

pub(super) struct AssembledProfile {
    pub(super) profile: JoinProfile,
    pub(super) truncated: bool,
}

pub(super) fn encode(pkt: &DiagPacket) -> Option<Vec<u8>> {
    let mut b = Vec::with_capacity(96);
    match pkt {
        DiagPacket::HostBuild { proof, build } => {
            if build.len() > MAX_BUILD_BYTES {
                return None;
            }
            b.push(0);
            b.extend_from_slice(&proof.to_le_bytes());
            b.push(build.len() as u8);
            b.extend_from_slice(build.as_bytes());
        }
        DiagPacket::ProfilePage {
            serial,
            page,
            pages,
            total_plugins,
            load_order_hash,
            truncated,
            build,
            plugins,
        } => {
            if *pages == 0 || *pages as usize > MAX_PAGES || *page >= *pages {
                return None;
            }
            if usize::from(*total_plugins) > MAX_PLUGINS
                || plugins.len() > usize::from(*total_plugins)
                || build.len() > MAX_BUILD_BYTES
                || plugins.len() > u8::MAX as usize
            {
                return None;
            }
            b.push(1);
            b.extend_from_slice(&serial.to_le_bytes());
            b.extend_from_slice(&page.to_le_bytes());
            b.extend_from_slice(&pages.to_le_bytes());
            b.extend_from_slice(&total_plugins.to_le_bytes());
            b.extend_from_slice(&load_order_hash.to_le_bytes());
            b.push(if *truncated { FLAG_TRUNCATED } else { 0 });
            b.push(build.len() as u8);
            b.extend_from_slice(build.as_bytes());
            b.push(plugins.len() as u8);
            for name in plugins {
                if name.is_empty() || name.len() > MAX_PLUGIN_BYTES {
                    return None;
                }
                b.push(name.len() as u8);
                b.extend_from_slice(name.as_bytes());
            }
        }
        DiagPacket::ProfileReq { serial, page } => {
            b.push(2);
            b.extend_from_slice(&serial.to_le_bytes());
            b.extend_from_slice(&page.to_le_bytes());
        }
    }
    (b.len() <= 1024).then_some(b)
}

pub(super) fn decode(bytes: &[u8]) -> Option<DiagPacket> {
    if bytes.len() > 1024 {
        return None;
    }
    let mut r = Reader(bytes);
    let pkt = match r.u8()? {
        0 => {
            let proof = r.u64()?;
            let build = r.utf8(MAX_BUILD_BYTES)?;
            DiagPacket::HostBuild { proof, build }
        }
        1 => {
            let serial = r.u32()?;
            let page = r.u16()?;
            let pages = r.u16()?;
            let total_plugins = r.u16()?;
            let load_order_hash = r.u64()?;
            let flags = r.u8()?;
            if flags > FLAG_TRUNCATED {
                return None;
            }
            let truncated = flags == FLAG_TRUNCATED;
            if pages == 0
                || usize::from(pages) > MAX_PAGES
                || page >= pages
                || usize::from(total_plugins) > MAX_PLUGINS
            {
                return None;
            }
            let build = r.utf8(MAX_BUILD_BYTES)?;
            let count = usize::from(r.u8()?);
            if count > usize::from(total_plugins) {
                return None;
            }
            let mut plugins = Vec::with_capacity(count);
            for _ in 0..count {
                let name = r.utf8(MAX_PLUGIN_BYTES)?;
                if name.is_empty() {
                    return None;
                }
                plugins.push(name);
            }
            DiagPacket::ProfilePage {
                serial,
                page,
                pages,
                total_plugins,
                load_order_hash,
                truncated,
                build,
                plugins,
            }
        }
        2 => DiagPacket::ProfileReq { serial: r.u32()?, page: r.u16()? },
        _ => return None,
    };
    r.0.is_empty().then_some(pkt)
}

/// Splits `profile` into bounded [`DiagPacket::ProfilePage`] packets (each <= 1024 bytes).
pub(super) fn pack_profile(serial: u32, profile: &JoinProfile) -> Vec<DiagPacket> {
    let build: String = truncate_utf8(&profile.build, MAX_BUILD_BYTES);
    let non_empty: Vec<&String> = profile.plugins.iter().filter(|p| !p.is_empty()).collect();
    let any_long_name = non_empty.iter().any(|p| p.len() > MAX_PLUGIN_BYTES);
    let plugins: Vec<String> = non_empty
        .iter()
        .take(MAX_PLUGINS)
        .map(|p| truncate_utf8(p, MAX_PLUGIN_BYTES))
        .collect();
    let load_order_hash = profile.load_order_hash;
    if plugins.is_empty() {
        return vec![DiagPacket::ProfilePage {
            serial,
            page: 0,
            pages: 1,
            total_plugins: 0,
            load_order_hash,
            truncated: false,
            build,
            plugins: Vec::new(),
        }];
    }

    let page_header_bytes = 22 + build.len();
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cur_bytes = page_header_bytes;
    for name in plugins {
        let entry_bytes = 1 + name.len();
        if !cur.is_empty() && (cur_bytes + entry_bytes > TARGET_PAYLOAD_BYTES || cur.len() >= u8::MAX as usize) {
            chunks.push(std::mem::take(&mut cur));
            cur_bytes = page_header_bytes;
        }
        cur_bytes += entry_bytes;
        cur.push(name);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks.truncate(MAX_PAGES);
    let sent_plugins: usize = chunks.iter().map(Vec::len).sum();
    let total_plugins = sent_plugins as u16;
    let truncated = any_long_name || non_empty.len() > sent_plugins;
    let pages = chunks.len() as u16;
    chunks
        .into_iter()
        .enumerate()
        .map(|(idx, list)| DiagPacket::ProfilePage {
            serial,
            page: idx as u16,
            pages,
            total_plugins,
            load_order_hash,
            truncated,
            build: build.clone(),
            plugins: list,
        })
        .collect()
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Collects [`DiagPacket::ProfilePage`] packets from the host into a complete [`AssembledProfile`],
/// rejecting inconsistent per-page metadata, duplicate/out-of-range pages, aggregate > 512
/// overflows, and count mismatches against `total_plugins`.
pub(super) struct ProfileAssembler {
    pub(super) serial: u32,
    pages: u16,
    total_plugins: u16,
    load_order_hash: u64,
    truncated: bool,
    build: String,
    collected_plugins: usize,
    slots: Vec<Option<Vec<String>>>,
}

impl ProfileAssembler {
    pub(super) fn take(&mut self, pkt: &DiagPacket) -> Option<AssembledProfile> {
        let DiagPacket::ProfilePage {
            serial,
            page,
            pages,
            total_plugins,
            load_order_hash,
            truncated,
            build,
            plugins,
        } = pkt
        else {
            return None;
        };
        if *serial != self.serial
            || *pages == 0
            || *pages != self.pages
            || *page >= *pages
            || usize::from(*total_plugins) > MAX_PLUGINS
            || *total_plugins != self.total_plugins
            || *load_order_hash != self.load_order_hash
            || *truncated != self.truncated
            || *build != self.build
        {
            return None;
        }
        let slot = self.slots.get_mut(usize::from(*page))?;
        if slot.is_some() {
            return None;
        }
        let next_total = self.collected_plugins.checked_add(plugins.len())?;
        if next_total > MAX_PLUGINS || next_total > usize::from(self.total_plugins) {
            return None;
        }
        *slot = Some(plugins.clone());
        self.collected_plugins = next_total;

        if self.slots.iter().all(Option::is_some) {
            if self.collected_plugins != usize::from(self.total_plugins) {
                return None;
            }
            let mut all = Vec::with_capacity(self.collected_plugins);
            for chunk in self.slots.iter().flatten() {
                all.extend(chunk.iter().cloned());
            }
            return Some(AssembledProfile {
                profile: JoinProfile {
                    build: self.build.clone(),
                    plugins: all,
                    load_order_hash: self.load_order_hash,
                },
                truncated: self.truncated,
            });
        }
        None
    }

    pub(super) fn from_first(pkt: &DiagPacket) -> Option<(Self, Option<AssembledProfile>)> {
        let DiagPacket::ProfilePage {
            serial,
            page,
            pages,
            total_plugins,
            load_order_hash,
            truncated,
            build,
            ..
        } = pkt
        else {
            return None;
        };
        if *pages == 0
            || usize::from(*pages) > MAX_PAGES
            || *page >= *pages
            || usize::from(*total_plugins) > MAX_PLUGINS
        {
            return None;
        }
        let mut asm = Self {
            serial: *serial,
            pages: *pages,
            total_plugins: *total_plugins,
            load_order_hash: *load_order_hash,
            truncated: *truncated,
            build: build.clone(),
            collected_plugins: 0,
            slots: vec![None; usize::from(*pages)],
        };
        let done = asm.take(pkt);
        Some((asm, done))
    }

    pub(super) fn first_missing(&self) -> Option<u16> {
        self.slots.iter().position(Option::is_none).map(|i| i as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(
        page: u16,
        pages: u16,
        total_plugins: u16,
        load_order_hash: u64,
        truncated: bool,
        build: &str,
        plugins: Vec<String>,
    ) -> DiagPacket {
        DiagPacket::ProfilePage {
            serial: 1,
            page,
            pages,
            total_plugins,
            load_order_hash,
            truncated,
            build: build.into(),
            plugins,
        }
    }

    #[test]
    fn assembler_rejects_inconsistent_metadata_across_pages() {
        let p0 = page(0, 2, 2, 0x1234, false, "0.9.2", vec!["A.esm".into()]);
        let (mut asm, done) = ProfileAssembler::from_first(&p0).unwrap();
        assert!(done.is_none());

        assert!(asm.take(&page(1, 2, 3, 0x1234, false, "0.9.2", vec!["B.esp".into()])).is_none());
        assert!(asm.take(&page(1, 2, 2, 0x9999, false, "0.9.2", vec!["B.esp".into()])).is_none());
        assert!(asm.take(&page(1, 2, 2, 0x1234, true, "0.9.2", vec!["B.esp".into()])).is_none());
        assert!(asm.take(&page(1, 2, 2, 0x1234, false, "0.9.3", vec!["B.esp".into()])).is_none());
        assert!(asm.take(&page(1, 3, 2, 0x1234, false, "0.9.2", vec!["B.esp".into()])).is_none());

        // Duplicate page 0 is ignored and does not complete or corrupt the assembly.
        assert!(asm.take(&p0).is_none());

        let ok = asm.take(&page(1, 2, 2, 0x1234, false, "0.9.2", vec!["B.esp".into()])).unwrap();
        assert_eq!(ok.profile.plugins, vec!["A.esm", "B.esp"]);
        assert_eq!(ok.profile.load_order_hash, 0x1234);
    }

    #[test]
    fn assembler_rejects_aggregate_plugin_overflow_past_512() {
        let chunk_200: Vec<String> = (0..200).map(|i| format!("Mod_{i:03}.esp")).collect();
        let p0 = page(0, 3, 512, 0xABCD, false, "0.9.2", chunk_200.clone());
        let p1 = page(1, 3, 512, 0xABCD, false, "0.9.2", chunk_200.clone());
        let p2 = page(2, 3, 512, 0xABCD, false, "0.9.2", chunk_200);

        let (mut asm, done) = ProfileAssembler::from_first(&p0).unwrap();
        assert!(done.is_none());
        assert!(asm.take(&p1).is_none());
        // 200 + 200 + 200 = 600 > MAX_PLUGINS (512): rejected cleanly!
        assert!(asm.take(&p2).is_none());
        assert_eq!(asm.first_missing(), Some(2));
    }

    #[test]
    fn assembler_requires_exact_declared_total_plugins() {
        let p0 = page(0, 2, 5, 0x55, false, "0.9.2", vec!["A.esm".into(), "B.esp".into()]);
        let (mut asm, _) = ProfileAssembler::from_first(&p0).unwrap();
        // Declares 5 total plugins, but page 1 + page 0 only sums to 3 -> rejected cleanly!
        let p1_short = page(1, 2, 5, 0x55, false, "0.9.2", vec!["C.esp".into()]);
        assert!(asm.take(&p1_short).is_none());

        // Single-page profile declaring 3 plugins with only 2 provided -> must not emit!
        let single_short = page(0, 1, 3, 0x55, false, "0.9.2", vec!["A.esm".into(), "B.esp".into()]);
        let (_, done) = ProfileAssembler::from_first(&single_short).unwrap();
        assert!(done.is_none());
    }

    #[test]
    fn pack_profile_flags_truncated_on_long_plugin_name_while_preserving_hash() {
        let long_name = format!("{}.esp", "VeryLongPluginName".repeat(8));
        assert!(long_name.len() > MAX_PLUGIN_BYTES);
        let prof = JoinProfile::new("0.9.2", vec!["FalloutNV.esm".into(), long_name]);
        let pages = pack_profile(9, &prof);
        assert_eq!(pages.len(), 1);
        match &pages[0] {
            DiagPacket::ProfilePage { truncated, load_order_hash, total_plugins, plugins, .. } => {
                assert!(*truncated);
                assert_eq!(*load_order_hash, prof.load_order_hash);
                assert_eq!(*total_plugins, 2);
                assert_eq!(plugins[1].len(), MAX_PLUGIN_BYTES);
            }
            other => panic!("unexpected packet: {other:?}"),
        }
    }
}
