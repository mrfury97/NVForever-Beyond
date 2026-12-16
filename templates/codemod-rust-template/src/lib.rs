// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::{
    events, export_codemod, log, script, storage, CallCtx, CodeMod, Event, Value,
};
use std::cell::Cell;

struct MyMod;

thread_local! {
    static ADD_ID: Cell<Option<u32>> = const { Cell::new(None) };
}

impl CodeMod for MyMod {
    fn init() -> Result<(), String> {
        events::subscribe(events::Filter {
            kind: events::Kind::GameLoaded,
            subject: None,
            form: None,
        })
        .map_err(|error| error.message)?;

        let params = ["a", "b"].map(|name| script::Param {
            name: name.into(),
            kind: script::ParamType::Int,
            optional: false,
        });
        let id = script::register("MyMod_Add", &params, script::ParamType::Int)
            .map_err(|error| error.message)?;
        ADD_ID.set(Some(id));
        Ok(())
    }

    fn on_event(event: Event) {
        if let Event::GameLoaded = event {
            log::write(log::Level::Info, "Hello from the Rust SDK");
        }
    }

    fn call_function(id: u32, args: &[Value], _: &CallCtx) -> Result<Value, String> {
        if ADD_ID.get() != Some(id) {
            return Err("unknown function ID".into());
        }
        let [Value::Int(a), Value::Int(b)] = args else {
            return Err("expected two integers".into());
        };
        let total = a.checked_add(*b).ok_or("integer overflow")?;
        let count = match storage::get("calls") {
            Some(bytes) => {
                u64::from_le_bytes(bytes.try_into().map_err(|_| "invalid call counter")?)
            }
            None => 0,
        };
        let next = count.checked_add(1).ok_or("call counter overflow")?;
        storage::set("calls", &next.to_le_bytes()).map_err(|error| error.message)?;
        Ok(total.into())
    }
}

export_codemod!(MyMod);
