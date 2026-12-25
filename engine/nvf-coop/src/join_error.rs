//! Structured co-op join diagnostics, load-order diffing, and actionable failure payloads
//! [design].
//!
//! Preserves a single-line `summary` for status lines and corner notifications while
//! carrying structured details (`LoadOrderDiff`, exact host/guest versions, protocol/feature
//! mismatches, auth/code/NAT hints) for the in-game modal popup dialog.

use std::collections::HashMap;

use crate::net::Mismatch;

/// Maximum entries shown per load-order diff section before truncating with `... and N more`.
pub const DIFF_CAP: usize = 8;

/// One plugin present on both host and guest at different 1-based load-order slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderMismatch {
    pub plugin: String,
    pub guest_slot: usize,
    pub host_slot: usize,
}

/// Plugin-by-plugin comparison between the host's load order and the guest's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadOrderDiff {
    /// Plugins loaded by the host that the guest does not have (in host order).
    pub missing: Vec<String>,
    /// Plugins loaded by the guest that the host does not have (in guest order).
    pub extra: Vec<String>,
    /// Plugins present on both sides at different 1-based load-order slots (in host order).
    pub wrong_order: Vec<OrderMismatch>,
}

impl LoadOrderDiff {
    pub fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.wrong_order.is_empty()
    }
}

/// FNV-1a (64-bit) of `plugins` names, ASCII-lowercased and newline-terminated, matching
/// matchmaking `load_order_hash` semantics without wire length truncation.
pub fn load_order_hash_u64(plugins: &[String]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in plugins.iter().flat_map(|p| p.to_ascii_lowercase().into_bytes().into_iter().chain(std::iter::once(b'\n'))) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Compares `host` and `guest` plugin lists case-insensitively (matching Fallout / NVForever
/// load-order semantics) and keys duplicate plugin occurrences individually so identical
/// duplicates match and extra/missing/swapped duplicates are reported accurately.
pub fn diff_load_order(host: &[String], guest: &[String]) -> LoadOrderDiff {
    let mut guest_counts: HashMap<String, usize> = HashMap::with_capacity(guest.len());
    let mut guest_slots: HashMap<(String, usize), usize> = HashMap::with_capacity(guest.len());
    for (idx, name) in guest.iter().enumerate() {
        let key = name.to_ascii_lowercase();
        let occ = guest_counts.entry(key.clone()).or_insert(0);
        guest_slots.insert((key, *occ), idx + 1);
        *occ += 1;
    }

    let mut host_counts: HashMap<String, usize> = HashMap::with_capacity(host.len());
    let mut host_slots: HashMap<(String, usize), usize> = HashMap::with_capacity(host.len());
    let mut missing = Vec::new();
    let mut wrong_order = Vec::new();
    for (idx, name) in host.iter().enumerate() {
        let key = name.to_ascii_lowercase();
        let occ = host_counts.entry(key.clone()).or_insert(0);
        let pair = (key, *occ);
        *occ += 1;
        let host_slot = idx + 1;
        host_slots.insert(pair.clone(), host_slot);
        match guest_slots.get(&pair).copied() {
            None => missing.push(name.clone()),
            Some(guest_slot) if guest_slot != host_slot => {
                wrong_order.push(OrderMismatch { plugin: name.clone(), guest_slot, host_slot });
            }
            Some(_) => {}
        }
    }

    let mut guest_seen: HashMap<String, usize> = HashMap::with_capacity(guest.len());
    let mut extra = Vec::new();
    for name in guest {
        let key = name.to_ascii_lowercase();
        let occ = guest_seen.entry(key.clone()).or_insert(0);
        let pair = (key, *occ);
        *occ += 1;
        if !host_slots.contains_key(&pair) {
            extra.push(name.clone());
        }
    }

    LoadOrderDiff { missing, extra, wrong_order }
}

/// Build identity and active plugin list exchanged during join diagnostics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JoinProfile {
    pub build: String,
    pub plugins: Vec<String>,
    /// Lossless FNV-1a 64-bit hash over the full untruncated `plugins` list (`0` when empty).
    pub load_order_hash: u64,
}

impl JoinProfile {
    pub fn new(build: impl Into<String>, plugins: Vec<String>) -> Self {
        let load_order_hash = if plugins.is_empty() { 0 } else { load_order_hash_u64(&plugins) };
        Self { build: build.into(), plugins, load_order_hash }
    }
}

/// Specific authentication or lobby-code failure kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthOrCodeKind {
    MissingPassword,
    WrongPassword,
    PasswordRateLimited,
    InvalidCode,
    CodeNotFound,
    LanOnlyOnlineCode,
}

/// Specific host-rejection / kick / lobby-closed failure kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RejectKind {
    Declined,
    NoAnswer,
    Banned,
    Kicked { banned: bool },
    Closed(String),
}

/// Structured details for a failed co-op join attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinErrorDetail {
    LoadOrderMismatch {
        diff: Option<LoadOrderDiff>,
        host_count: Option<usize>,
        guest_count: Option<usize>,
    },
    BuildMismatch {
        host_build: String,
        guest_build: String,
    },
    ProtocolMismatch {
        host_build: Option<String>,
        guest_build: String,
        host_protocol: Option<u32>,
        guest_protocol: u32,
    },
    RequiredFeatureMismatch {
        feature_id: u32,
        feature_name: Option<String>,
        host_build: Option<String>,
        guest_build: String,
    },
    LobbyFull,
    AuthOrCode {
        kind: AuthOrCodeKind,
    },
    Unreachable {
        reason: String,
        lan_port: Option<u16>,
    },
    Rejected {
        kind: RejectKind,
    },
    ServiceRefusal {
        reason: String,
    },
    Other(String),
}

/// Complete join failure payload: a single-line `summary` (for inline/corner status) plus
/// structured `detail` (for the dismissible diagnostic modal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinError {
    pub summary: String,
    pub detail: JoinErrorDetail,
}

impl JoinError {
    pub fn load_order_mismatch(
        diff: Option<LoadOrderDiff>,
        host_count: Option<usize>,
        guest_count: Option<usize>,
    ) -> Self {
        Self {
            summary: "The host runs a different load order: both games need the same plugins in the same order.".into(),
            detail: JoinErrorDetail::LoadOrderMismatch { diff, host_count, guest_count },
        }
    }

    pub fn build_mismatch(host_build: &str, guest_build: &str) -> Self {
        let host = nvf_build::Build::parse(host_build);
        let guest = nvf_build::Build::parse(guest_build);
        let summary = format!(
            "The host runs NVForever {}, this game NVForever {}: both need the same build.",
            host.display(),
            guest.display()
        );
        Self {
            summary,
            detail: JoinErrorDetail::BuildMismatch {
                host_build: host_build.to_string(),
                guest_build: guest_build.to_string(),
            },
        }
    }

    pub fn protocol_mismatch(
        host_build: Option<&str>,
        guest_build: &str,
        host_protocol: Option<u32>,
        guest_protocol: u32,
    ) -> Self {
        let summary = match host_build {
            Some(b) if !b.is_empty() => format!("The host's build ({b}) uses an incompatible co-op protocol."),
            _ => "These games have no common co-op protocol.".into(),
        };
        Self {
            summary,
            detail: JoinErrorDetail::ProtocolMismatch {
                host_build: host_build.filter(|b| !b.is_empty()).map(str::to_string),
                guest_build: guest_build.to_string(),
                host_protocol,
                guest_protocol,
            },
        }
    }

    pub fn required_feature_mismatch(
        feature_id: u32,
        host_build: Option<&str>,
        guest_build: &str,
    ) -> Self {
        let feature_name = crate::net::feature_name(feature_id).map(str::to_string);
        let summary = match &feature_name {
            Some(name) => format!("These games disagree on required co-op feature {name} (#{feature_id})."),
            None => format!("These games disagree on required co-op feature {feature_id}."),
        };
        Self {
            summary,
            detail: JoinErrorDetail::RequiredFeatureMismatch {
                feature_id,
                feature_name,
                host_build: host_build.filter(|b| !b.is_empty()).map(str::to_string),
                guest_build: guest_build.to_string(),
            },
        }
    }

    pub fn incompatible(mismatch: Mismatch, host_build: Option<&str>, guest_build: &str) -> Self {
        match mismatch {
            Mismatch::Core => Self::protocol_mismatch(host_build, guest_build, None, crate::net::FAMILY),
            Mismatch::Required(id) => Self::required_feature_mismatch(id, host_build, guest_build),
        }
    }

    pub fn lobby_full() -> Self {
        Self {
            summary: "The host's lobby is full.".into(),
            detail: JoinErrorDetail::LobbyFull,
        }
    }

    pub fn auth_or_code(kind: AuthOrCodeKind, summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            detail: JoinErrorDetail::AuthOrCode { kind },
        }
    }

    pub fn unreachable(reason: impl Into<String>, lan_port: Option<u16>) -> Self {
        let reason = reason.into();
        Self {
            summary: reason.clone(),
            detail: JoinErrorDetail::Unreachable { reason, lan_port },
        }
    }

    pub fn rejected(kind: RejectKind, summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            detail: JoinErrorDetail::Rejected { kind },
        }
    }

    pub fn service_refusal(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            summary: reason.clone(),
            detail: JoinErrorDetail::ServiceRefusal { reason },
        }
    }

    pub fn other(summary: impl Into<String>) -> Self {
        let summary = summary.into();
        Self {
            summary: summary.clone(),
            detail: JoinErrorDetail::Other(summary),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn identical_and_case_insensitive_load_orders_have_no_diff() {
        let host = list(&["FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm"]);
        let guest = list(&["falloutnv.esm", "DEADMONEY.ESM", "honesthearts.esm"]);
        let diff = diff_load_order(&host, &guest);
        assert!(diff.is_empty(), "{diff:?}");
    }

    #[test]
    fn load_order_diff_reports_missing_extra_and_wrong_order() {
        let host = list(&["FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm"]);
        let guest = list(&["FalloutNV.esm", "OldWorldBlues.esm", "DeadMoney.esm", "ExtraMod.esp"]);
        let diff = diff_load_order(&host, &guest);
        assert_eq!(diff.missing, vec!["HonestHearts.esm"]);
        assert_eq!(diff.extra, vec!["ExtraMod.esp"]);
        assert_eq!(
            diff.wrong_order,
            vec![
                OrderMismatch { plugin: "DeadMoney.esm".into(), guest_slot: 3, host_slot: 2 },
                OrderMismatch { plugin: "OldWorldBlues.esm".into(), guest_slot: 2, host_slot: 4 },
            ]
        );
    }

    #[test]
    fn load_order_diff_handles_large_lists_without_losing_counts() {
        let host: Vec<String> = (0..255).map(|i| format!("Plugin_{i:03}.esp")).collect();
        let mut guest: Vec<String> = (0..255).map(|i| format!("Plugin_{i:03}.esp")).collect();
        // Remove 15 from guest, add 12 extras, swap 2 slots.
        for _ in 0..15 {
            guest.pop();
        }
        for i in 0..12 {
            guest.push(format!("GuestOnly_{i:02}.esp"));
        }
        guest.swap(2, 5);
        let diff = diff_load_order(&host, &guest);
        assert_eq!(diff.missing.len(), 15);
        assert_eq!(diff.extra.len(), 12);
        assert_eq!(diff.wrong_order.len(), 2);
        assert!(diff.missing.len() > DIFF_CAP);
        assert!(diff.extra.len() > DIFF_CAP);
    }

    #[test]
    fn version_protocol_and_feature_mismatch_formatting() {
        let build_err = JoinError::build_mismatch("0.9.2", "0.9.2+nightly.20261210.1");
        assert!(build_err.summary.contains("0.9.2") && build_err.summary.contains("Nightly 10 Dec 2026"));
        assert!(matches!(
            build_err.detail,
            JoinErrorDetail::BuildMismatch { ref host_build, ref guest_build }
            if host_build == "0.9.2" && guest_build == "0.9.2+nightly.20261210.1"
        ));

        let core_err = JoinError::incompatible(Mismatch::Core, Some("0.9.1"), "0.9.2");
        assert!(core_err.summary.contains("0.9.1") && core_err.summary.contains("incompatible co-op protocol"));
        assert!(matches!(
            core_err.detail,
            JoinErrorDetail::ProtocolMismatch { host_build: Some(ref hb), ref guest_build, .. }
            if hb == "0.9.1" && guest_build == "0.9.2"
        ));

        let voice_err = JoinError::incompatible(Mismatch::Required(32), None, "0.9.2");
        assert!(voice_err.summary.contains("Proximity Voice") && voice_err.summary.contains("#32"));

        let custom_err = JoinError::incompatible(Mismatch::Required(99999), Some("0.9.3"), "0.9.2");
        assert!(custom_err.summary.contains("99999"));
        assert!(matches!(
            custom_err.detail,
            JoinErrorDetail::RequiredFeatureMismatch { feature_id: 99999, feature_name: None, host_build: Some(ref hb), .. }
            if hb == "0.9.3"
        ));
    }

    #[test]
    fn duplicate_plugin_occurrences_report_exact_missing_extra_and_swaps() {
        let same_host = list(&["A.esm", "B.esp", "A.esm"]);
        let same_guest = list(&["a.esm", "b.esp", "A.ESM"]);
        assert!(diff_load_order(&same_host, &same_guest).is_empty());

        let extra_guest = list(&["A.esm", "A.esm"]);
        let one_host = list(&["A.esm"]);
        let d_extra = diff_load_order(&one_host, &extra_guest);
        assert!(d_extra.missing.is_empty());
        assert!(d_extra.wrong_order.is_empty());
        assert_eq!(d_extra.extra, vec!["A.esm"]);

        let d_missing = diff_load_order(&extra_guest, &one_host);
        assert!(d_missing.extra.is_empty());
        assert!(d_missing.wrong_order.is_empty());
        assert_eq!(d_missing.missing, vec!["A.esm"]);

        let swap_guest = list(&["A.esm", "A.esm", "B.esp"]);
        let d_swap = diff_load_order(&same_host, &swap_guest);
        assert!(d_swap.missing.is_empty());
        assert!(d_swap.extra.is_empty());
        assert_eq!(
            d_swap.wrong_order,
            vec![
                OrderMismatch { plugin: "B.esp".into(), guest_slot: 3, host_slot: 2 },
                OrderMismatch { plugin: "A.esm".into(), guest_slot: 2, host_slot: 3 },
            ]
        );
    }
}
