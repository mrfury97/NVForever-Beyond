// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rust SDK v0.3 Pillar 4 (`mod-interop`) parity fixture.

use nvforever_codemod::types::{Error, ErrorCode};
use nvforever_codemod::v03::{events_v03, mod_interop, CodeModV03, EventKindV03, EventV03};
use nvforever_codemod::{export_codemod_v03, storage};

struct P4Fixture;

impl CodeModV03 for P4Fixture {
    fn init() -> Result<(), String> {
        events_v03::subscribe_v03(EventKindV03::InteropTopic);
        let _ = mod_interop::export_function("rust_transform", "utf8->rust(caller):utf8");
        let _ = mod_interop::export_function("rust_error", "always returns InvalidArg");
        let _ = mod_interop::export_function("rust_oversized", "returns >8192 bytes");
        let _ = mod_interop::export_function("rust_trap", "traps intentionally");
        let _ = mod_interop::export_function("rust_publish", "publishes rust.ping topic");
        let _ = mod_interop::export_function("rust_chain", "target:fn:payload");
        let _ = mod_interop::subscribe_topic("luau-pub", "broadcast.tick");
        let _ = mod_interop::subscribe_topic("js-pub", "broadcast.tick");
        Ok(())
    }

    fn on_event_v03(event: EventV03) {
        if let EventV03::InteropTopic(ev) = event {
            let entry = format!(
                "{}|{}|{}",
                ev.publisher_mod_id,
                ev.topic,
                String::from_utf8_lossy(&ev.payload)
            );
            let _ = storage::set("last_topic", entry.as_bytes());
        }
    }

    fn on_interop_call(
        caller_mod_id: &str,
        fn_name: &str,
        payload: &[u8],
    ) -> Result<Vec<u8>, Error> {
        match fn_name {
            "rust_transform" => {
                let _ = storage::set("last_caller", caller_mod_id.as_bytes());
                let text = String::from_utf8_lossy(payload);
                Ok(format!("rust({caller_mod_id}):{text}").into_bytes())
            }
            "rust_error" => {
                let _ = mod_interop::export_function("temp_err_rollback", "should rollback");
                Err(Error {
                    code: ErrorCode::InvalidArg,
                    message: "rust_error intentional".into(),
                })
            }
            "rust_oversized" => {
                let _ = mod_interop::export_function("temp_big_rollback", "should rollback");
                Ok(vec![b'X'; 8193])
            }
            "rust_trap" => {
                let _ = mod_interop::export_function("temp_trap_rollback", "should rollback");
                panic!("rust_trap intentional trap");
            }
            "rust_publish" => {
                let count = mod_interop::publish_topic("rust.ping", payload)?;
                Ok(count.to_string().into_bytes())
            }
            "rust_chain" => {
                let spec = String::from_utf8_lossy(payload);
                let mut parts = spec.splitn(3, ':');
                let target = parts.next().unwrap_or("");
                let next_fn = parts.next().unwrap_or("");
                let rest = parts.next().unwrap_or("");
                mod_interop::call_mod(target, next_fn, rest.as_bytes())
            }
            _ => Err(Error {
                code: ErrorCode::NotFound,
                message: format!("unknown rust export {fn_name}"),
            }),
        }
    }
}

export_codemod_v03!(P4Fixture);
