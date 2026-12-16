//! Code-mod API 0.3 Pillar 4 (Phase 3D) domain types, validation, rate limiting,
//! and interop registry: Mod-to-Mod Public Interop (`mod-interop` / `interop.export`
//! & `interop.call`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

/// Maximum length of an interop function name, topic name, or mod ID key in ASCII bytes.
pub const MAX_INTEROP_KEY_BYTES: usize = 64;
/// Maximum length of a schema hint string in UTF-8 bytes.
pub const MAX_SCHEMA_HINT_BYTES: usize = 256;
/// Maximum payload size in bytes for `publish-topic` and `call-mod` (both request and response).
pub const MAX_INTEROP_PAYLOAD_BYTES: usize = 8192;
/// Maximum exported functions per mod.
pub const MAX_EXPORTS_PER_MOD: usize = 32;
/// Maximum topic subscriptions per mod.
pub const MAX_SUBSCRIPTIONS_PER_MOD: usize = 64;
/// Maximum nested acyclic cross-mod `call-mod` depth.
pub const MAX_INTEROP_CALL_DEPTH: usize = 8;
/// Minimum remaining caller fuel required before initiating a cross-mod `call-mod`,
/// preventing a nearly-exhausted caller from starving and permanently retiring an innocent callee.
pub const MIN_INTEROP_CALL_FUEL: u64 = 250_000;
/// Per-mod `publish-topic` message rate limit (messages per second).
pub const MAX_TOPIC_MSGS_PER_SEC: u32 = 64;
/// Per-mod `publish-topic` bandwidth rate limit (bytes per second).
pub const MAX_TOPIC_BYTES_PER_SEC: u32 = 65_536;
/// Per-caller `call-mod` call rate limit (calls per second).
pub const MAX_CALLS_PER_SEC: u32 = 128;
/// Per-caller `call-mod` bandwidth rate limit (bytes per second).
pub const MAX_CALL_BYTES_PER_SEC: u32 = 262_144;
/// Maximum queued interop topic deliveries waiting for tick drain.
pub const MAX_PENDING_TOPIC_EVENTS: usize = 1024;

/// Metadata for a public function exported by a code mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportedFnInfo {
    pub mod_id: String,
    pub fn_name: String,
    pub schema_hint: String,
}

/// Metadata for a currently loaded code mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedModInfo {
    pub mod_id: String,
    pub version: String,
    pub api: String,
}

/// One queued interop topic delivery routed to a specific subscribed mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InteropTopicDelivery {
    pub subscriber_mod_id: String,
    pub publisher_mod_id: String,
    pub topic: String,
    pub payload: Vec<u8>,
}

/// Validate a non-empty ASCII printable non-whitespace interop key (`fn-name`, `topic`).
pub fn validate_interop_key(field: &str, key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if key.len() > MAX_INTEROP_KEY_BYTES {
        return Err(format!(
            "{field} exceeds maximum length of {MAX_INTEROP_KEY_BYTES} bytes"
        ));
    }
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "{field} must contain only printable non-whitespace ASCII characters"
        ));
    }
    Ok(())
}

/// Validate an optional/empty-allowed schema hint (`<= 256` UTF-8 bytes, no control chars).
pub fn validate_schema_hint(hint: &str) -> Result<(), String> {
    if hint.len() > MAX_SCHEMA_HINT_BYTES {
        return Err(format!(
            "schema-hint exceeds maximum length of {MAX_SCHEMA_HINT_BYTES} bytes"
        ));
    }
    if hint.chars().any(|c| c.is_control() && c != '\t') {
        return Err("schema-hint must not contain control characters".to_owned());
    }
    Ok(())
}

/// Validate a `publish-topic` or `call-mod` payload (`<= 8192` bytes).
pub fn validate_interop_payload(field: &str, payload: &[u8]) -> Result<(), String> {
    if payload.len() > MAX_INTEROP_PAYLOAD_BYTES {
        return Err(format!(
            "{field} payload ({} bytes) exceeds limit of {MAX_INTEROP_PAYLOAD_BYTES} bytes",
            payload.len()
        ));
    }
    Ok(())
}

/// Per-mod token-bucket rate limiter for interop publish/call quotas.
#[derive(Debug)]
struct TokenBucket {
    msgs: f64,
    bytes: f64,
    last: Instant,
}

#[derive(Debug)]
pub struct InteropRateLimiter {
    max_msgs: u32,
    max_bytes: u32,
    buckets: BTreeMap<String, TokenBucket>,
}

impl InteropRateLimiter {
    pub fn new(max_msgs: u32, max_bytes: u32) -> Self {
        Self {
            max_msgs,
            max_bytes,
            buckets: BTreeMap::new(),
        }
    }

    pub fn allow(&mut self, mod_id: &str, byte_cost: usize) -> bool {
        self.allow_at(mod_id, byte_cost, Instant::now())
    }

    pub fn allow_at(&mut self, mod_id: &str, byte_cost: usize, now: Instant) -> bool {
        let cap_msgs = f64::from(self.max_msgs);
        let cap_bytes = f64::from(self.max_bytes);
        let bucket = self
            .buckets
            .entry(mod_id.to_owned())
            .or_insert_with(|| TokenBucket {
                msgs: cap_msgs,
                bytes: cap_bytes,
                last: now,
            });
        let elapsed = now
            .saturating_duration_since(bucket.last)
            .min(Duration::from_secs(5))
            .as_secs_f64();
        bucket.last = now;
        bucket.msgs = (bucket.msgs + elapsed * cap_msgs).min(cap_msgs);
        bucket.bytes = (bucket.bytes + elapsed * cap_bytes).min(cap_bytes);
        let cost = byte_cost.max(1) as f64;
        if bucket.msgs < 1.0 || bucket.bytes < cost {
            return false;
        }
        bucket.msgs -= 1.0;
        bucket.bytes -= cost;
        true
    }

    pub fn remove_mod(&mut self, mod_id: &str) {
        self.buckets.remove(mod_id);
    }
}

/// Host-owned registry of exported functions, topic subscriptions, pending
/// topic deliveries, and per-mod rate limiters.
#[derive(Debug)]
pub struct InteropRegistry {
    /// `(mod_id, fn_name) -> schema_hint`
    exports: BTreeMap<(String, String), String>,
    /// `(publisher_mod_id, topic) -> set of subscriber_mod_id`
    subscriptions: BTreeMap<(String, String), BTreeSet<String>>,
    /// Queued deliveries committed by publishers, drained every tick.
    pending_topics: VecDeque<InteropTopicDelivery>,
    /// Per-publisher rate limiter (`<= 64` msgs/s, `<= 65_536` B/s).
    topic_rate: InteropRateLimiter,
    /// Per-caller rate limiter (`<= 128` calls/s, `<= 262_144` B/s).
    call_rate: InteropRateLimiter,
}

impl Default for InteropRegistry {
    fn default() -> Self {
        Self {
            exports: BTreeMap::new(),
            subscriptions: BTreeMap::new(),
            pending_topics: VecDeque::new(),
            topic_rate: InteropRateLimiter::new(MAX_TOPIC_MSGS_PER_SEC, MAX_TOPIC_BYTES_PER_SEC),
            call_rate: InteropRateLimiter::new(MAX_CALLS_PER_SEC, MAX_CALL_BYTES_PER_SEC),
        }
    }
}

/// Undo record for transactional rollback of an `InteropRegistry` mutation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InteropUndo {
    ExportRestore {
        mod_id: String,
        fn_name: String,
        prev_hint: Option<String>,
    },
    SubscriptionRestore {
        subscriber_mod_id: String,
        publisher_mod_id: String,
        topic: String,
        was_present: bool,
    },
}

impl InteropRegistry {
    /// Export (or idempotently update) a function for `mod_id`.
    /// Returns an undo record on success.
    pub fn export_function(
        &mut self,
        mod_id: &str,
        fn_name: String,
        schema_hint: String,
    ) -> Result<InteropUndo, String> {
        let key = (mod_id.to_owned(), fn_name.clone());
        let exists = self.exports.contains_key(&key);
        if !exists {
            let count = self.exports.keys().filter(|(m, _)| m == mod_id).count();
            if count >= MAX_EXPORTS_PER_MOD {
                return Err(format!(
                    "export limit of {MAX_EXPORTS_PER_MOD} functions per mod exceeded"
                ));
            }
        }
        let prev_hint = self.exports.insert(key, schema_hint);
        Ok(InteropUndo::ExportRestore {
            mod_id: mod_id.to_owned(),
            fn_name,
            prev_hint,
        })
    }

    /// Remove an exported function for `mod_id`. Returns `Some(undo)` if removed.
    pub fn unexport_function(
        &mut self,
        mod_id: &str,
        fn_name: &str,
    ) -> Result<InteropUndo, String> {
        let key = (mod_id.to_owned(), fn_name.to_owned());
        let prev = self
            .exports
            .remove(&key)
            .ok_or_else(|| format!("exported function {fn_name:?} not found"))?;
        Ok(InteropUndo::ExportRestore {
            mod_id: mod_id.to_owned(),
            fn_name: fn_name.to_owned(),
            prev_hint: Some(prev),
        })
    }

    /// Check whether `target_mod_id` currently exports `fn_name`.
    pub fn has_export(&self, target_mod_id: &str, fn_name: &str) -> bool {
        self.exports
            .contains_key(&(target_mod_id.to_owned(), fn_name.to_owned()))
    }

    /// List exported functions in deterministic sorted `(mod_id, fn_name)` order.
    pub fn list_exports(&self, target_mod_id: Option<&str>) -> Vec<ExportedFnInfo> {
        self.exports
            .iter()
            .filter(|((m, _), _)| target_mod_id.is_none_or(|filter| m == filter))
            .map(|((mod_id, fn_name), schema_hint)| ExportedFnInfo {
                mod_id: mod_id.clone(),
                fn_name: fn_name.clone(),
                schema_hint: schema_hint.clone(),
            })
            .collect()
    }

    /// Subscribe `subscriber_mod_id` to `(publisher_mod_id, topic)`.
    /// Idempotent re-subscribes do not double-count quota.
    pub fn subscribe_topic(
        &mut self,
        subscriber_mod_id: &str,
        publisher_mod_id: String,
        topic: String,
    ) -> Result<InteropUndo, String> {
        let key = (publisher_mod_id.clone(), topic.clone());
        let already = self
            .subscriptions
            .get(&key)
            .is_some_and(|subs| subs.contains(subscriber_mod_id));
        if !already {
            let count = self
                .subscriptions
                .values()
                .filter(|subs| subs.contains(subscriber_mod_id))
                .count();
            if count >= MAX_SUBSCRIPTIONS_PER_MOD {
                return Err(format!(
                    "topic subscription limit of {MAX_SUBSCRIPTIONS_PER_MOD} per mod exceeded"
                ));
            }
            self.subscriptions
                .entry(key)
                .or_default()
                .insert(subscriber_mod_id.to_owned());
        }
        Ok(InteropUndo::SubscriptionRestore {
            subscriber_mod_id: subscriber_mod_id.to_owned(),
            publisher_mod_id,
            topic,
            was_present: already,
        })
    }

    /// Unsubscribe `subscriber_mod_id` from `(publisher_mod_id, topic)`.
    pub fn unsubscribe_topic(
        &mut self,
        subscriber_mod_id: &str,
        publisher_mod_id: &str,
        topic: &str,
    ) -> Result<InteropUndo, String> {
        let key = (publisher_mod_id.to_owned(), topic.to_owned());
        let removed = if let Some(subs) = self.subscriptions.get_mut(&key) {
            let r = subs.remove(subscriber_mod_id);
            if subs.is_empty() {
                self.subscriptions.remove(&key);
            }
            r
        } else {
            false
        };
        if !removed {
            return Err(format!(
                "not subscribed to topic {topic:?} from {publisher_mod_id:?}"
            ));
        }
        Ok(InteropUndo::SubscriptionRestore {
            subscriber_mod_id: subscriber_mod_id.to_owned(),
            publisher_mod_id: publisher_mod_id.to_owned(),
            topic: topic.to_owned(),
            was_present: true,
        })
    }

    /// Whether `subscriber_mod_id` is currently subscribed to `(publisher_mod_id, topic)`.
    pub fn is_subscribed(
        &self,
        subscriber_mod_id: &str,
        publisher_mod_id: &str,
        topic: &str,
    ) -> bool {
        self.subscriptions
            .get(&(publisher_mod_id.to_owned(), topic.to_owned()))
            .is_some_and(|subs| subs.contains(subscriber_mod_id))
    }

    /// Current sorted list of subscribers for `(publisher_mod_id, topic)`.
    pub fn subscribers_for(&self, publisher_mod_id: &str, topic: &str) -> Vec<String> {
        self.subscriptions
            .get(&(publisher_mod_id.to_owned(), topic.to_owned()))
            .map(|subs| subs.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// List all active subscriptions as `(subscriber_mod_id, publisher_mod_id, topic)`.
    pub fn list_subscriptions(&self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for ((publisher, topic), subs) in &self.subscriptions {
            for sub in subs {
                out.push((sub.clone(), publisher.clone(), topic.clone()));
            }
        }
        out.sort();
        out
    }

    /// Check & consume topic publish rate limit for `publisher_mod_id`.
    pub fn check_topic_rate(&mut self, publisher_mod_id: &str, byte_cost: usize) -> bool {
        self.topic_rate.allow(publisher_mod_id, byte_cost)
    }

    /// Check & consume `call-mod` rate limit for `caller_mod_id`.
    pub fn check_call_rate(&mut self, caller_mod_id: &str, byte_cost: usize) -> bool {
        self.call_rate.allow(caller_mod_id, byte_cost)
    }

    /// Enqueue committed topic deliveries for all current subscribers of `(publisher_mod_id, topic)`.
    /// Enforces `MAX_PENDING_TOPIC_EVENTS` bound.
    pub fn enqueue_topic_deliveries(
        &mut self,
        publisher_mod_id: &str,
        topic: &str,
        payload: &[u8],
    ) -> usize {
        let subscribers = self.subscribers_for(publisher_mod_id, topic);
        let mut delivered = 0;
        for subscriber_mod_id in subscribers {
            if self.pending_topics.len() >= MAX_PENDING_TOPIC_EVENTS {
                break;
            }
            self.pending_topics.push_back(InteropTopicDelivery {
                subscriber_mod_id,
                publisher_mod_id: publisher_mod_id.to_owned(),
                topic: topic.to_owned(),
                payload: payload.to_vec(),
            });
            delivered += 1;
        }
        delivered
    }

    /// Drain all queued topic deliveries in FIFO order.
    pub fn drain_pending_topics(&mut self) -> Vec<InteropTopicDelivery> {
        self.pending_topics.drain(..).collect()
    }

    /// Number of currently queued topic deliveries.
    pub fn pending_topic_len(&self) -> usize {
        self.pending_topics.len()
    }

    /// Apply an undo record during transaction rollback.
    pub fn apply_undo(&mut self, undo: InteropUndo) {
        match undo {
            InteropUndo::ExportRestore {
                mod_id,
                fn_name,
                prev_hint,
            } => {
                let key = (mod_id, fn_name);
                match prev_hint {
                    Some(hint) => {
                        self.exports.insert(key, hint);
                    }
                    None => {
                        self.exports.remove(&key);
                    }
                }
            }
            InteropUndo::SubscriptionRestore {
                subscriber_mod_id,
                publisher_mod_id,
                topic,
                was_present,
            } => {
                let key = (publisher_mod_id, topic);
                if was_present {
                    self.subscriptions
                        .entry(key)
                        .or_default()
                        .insert(subscriber_mod_id);
                } else if let Some(subs) = self.subscriptions.get_mut(&key) {
                    subs.remove(&subscriber_mod_id);
                    if subs.is_empty() {
                        self.subscriptions.remove(&key);
                    }
                }
            }
        }
    }

    /// Purge only queued pending topic deliveries involving `mod_id` (used on
    /// `RetireReason::Restore` so live `on-init` exports & subscriptions survive
    /// save-session restores while stale queued topics from the previous session are dropped).
    pub fn clear_pending_topics_for_mod(&mut self, mod_id: &str) {
        self.pending_topics
            .retain(|d| d.subscriber_mod_id != mod_id && d.publisher_mod_id != mod_id);
    }

    /// Remove all exports, subscriptions, queued deliveries, and rate-limiter state
    /// owned by `mod_id` on `OwnerRetired`.
    pub fn retire_mod(&mut self, mod_id: &str) {
        self.exports.retain(|(m, _), _| m != mod_id);
        self.subscriptions.retain(|(pub_id, _), subs| {
            subs.remove(mod_id);
            pub_id != mod_id && !subs.is_empty()
        });
        self.pending_topics
            .retain(|d| d.subscriber_mod_id != mod_id && d.publisher_mod_id != mod_id);
        self.topic_rate.remove_mod(mod_id);
        self.call_rate.remove_mod(mod_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_keys_hints_and_payloads() {
        assert!(validate_interop_key("fn-name", "quote_price").is_ok());
        assert!(validate_interop_key("topic", "economy.market_tick").is_ok());
        assert!(validate_interop_key("fn-name", "").is_err());
        assert!(validate_interop_key("fn-name", "bad key").is_err());
        assert!(validate_interop_key("fn-name", &"a".repeat(MAX_INTEROP_KEY_BYTES + 1)).is_err());

        assert!(validate_schema_hint("").is_ok());
        assert!(validate_schema_hint("json:{item:string,qty:u32}->u32").is_ok());
        assert!(validate_schema_hint(&"x".repeat(MAX_SCHEMA_HINT_BYTES + 1)).is_err());
        assert!(validate_schema_hint("line1\nline2").is_err());

        assert!(validate_interop_payload("call-mod", &vec![0u8; MAX_INTEROP_PAYLOAD_BYTES]).is_ok());
        assert!(
            validate_interop_payload("call-mod", &vec![0u8; MAX_INTEROP_PAYLOAD_BYTES + 1])
                .is_err()
        );
    }

    #[test]
    fn exports_idempotent_update_quota_and_undo() {
        let mut reg = InteropRegistry::default();
        for i in 0..MAX_EXPORTS_PER_MOD {
            reg.export_function("mod-a", format!("fn_{i}"), "v1".into())
                .unwrap();
        }
        // 33rd distinct export fails
        assert!(reg
            .export_function("mod-a", "fn_extra".into(), "v1".into())
            .is_err());
        // Idempotent update of existing export succeeds without tripping quota
        let undo = reg
            .export_function("mod-a", "fn_0".into(), "v2".into())
            .unwrap();
        assert_eq!(
            reg.list_exports(Some("mod-a"))
                .into_iter()
                .find(|e| e.fn_name == "fn_0")
                .unwrap()
                .schema_hint,
            "v2"
        );
        reg.apply_undo(undo);
        assert_eq!(
            reg.list_exports(Some("mod-a"))
                .into_iter()
                .find(|e| e.fn_name == "fn_0")
                .unwrap()
                .schema_hint,
            "v1"
        );
    }

    #[test]
    fn subscriptions_idempotent_quota_retire_and_pending_bound() {
        let mut reg = InteropRegistry::default();
        for i in 0..MAX_SUBSCRIPTIONS_PER_MOD {
            reg.subscribe_topic("sub-a", "pub-x".into(), format!("t_{i}"))
                .unwrap();
        }
        assert!(reg
            .subscribe_topic("sub-a", "pub-x".into(), "t_extra".into())
            .is_err());
        // Re-subscribing existing topic does not double count
        reg.subscribe_topic("sub-a", "pub-x".into(), "t_0".into())
            .unwrap();
        assert!(reg.is_subscribed("sub-a", "pub-x", "t_0"));

        assert_eq!(reg.enqueue_topic_deliveries("pub-x", "t_0", b"hi"), 1);
        assert_eq!(reg.pending_topic_len(), 1);

        reg.retire_mod("sub-a");
        assert!(!reg.is_subscribed("sub-a", "pub-x", "t_0"));
        assert_eq!(reg.pending_topic_len(), 0);
    }

    #[test]
    fn rate_limiter_enforces_msg_and_byte_caps() {
        let mut lim = InteropRateLimiter::new(2, 100);
        let t0 = Instant::now();
        assert!(lim.allow_at("m", 40, t0));
        assert!(lim.allow_at("m", 40, t0));
        assert!(!lim.allow_at("m", 10, t0)); // msg cap
        assert!(lim.allow_at("m", 10, t0 + Duration::from_secs(1)));
    }
}
