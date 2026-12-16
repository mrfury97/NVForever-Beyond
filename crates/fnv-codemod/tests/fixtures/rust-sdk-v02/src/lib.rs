// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.2 Rust guest for the `mod-scope` parity tests. `scope.lua` beside
//! this crate is its Lua twin; both format every result identically.
use nvforever_codemod::v02::{self, CodeModV02, HandleKind, OwnedHandle};
use nvforever_codemod::{codemod, export_codemod_v02, script, types, CallCtx, Value};
use std::cell::Cell;

struct ScopeFixture;

thread_local! {
    static IDS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
}

fn code(code: types::ErrorCode) -> &'static str {
    use types::ErrorCode::*;
    match code {
        NotFound => "not-found",
        WrongType => "wrong-type",
        NotLoaded => "not-loaded",
        InvalidArg => "invalid-arg",
        Denied => "denied",
        WrongStage => "wrong-stage",
        Failed => "failed",
    }
}

fn outcome<T>(result: Result<T, types::Error>, ok: impl FnOnce(T) -> String) -> Value {
    Value::Text(match result {
        Ok(value) => ok(value),
        Err(error) => format!("err:{}:{}", code(error.code), error.message),
    })
}

fn param(name: &str, kind: script::ParamType) -> script::Param {
    script::Param {
        name: name.into(),
        kind,
        optional: false,
    }
}

impl CodeModV02 for ScopeFixture {
    fn init() -> Result<(), String> {
        let api = codemod::api_version();
        if api != v02::API_VERSION {
            return Err(format!("expected api 0.2, host reports {api}"));
        }
        let text = script::ParamType::Text;
        let clear = script::register("Scope_Clear", &[param("name", text)], text)
            .map_err(|e| e.message)?;
        let release = script::register(
            "Scope_Release",
            &[param("token", script::ParamType::Int), param("kind", text)],
            text,
        )
        .map_err(|e| e.message)?;
        let trap = script::register("Scope_Trap", &[], script::ParamType::Int)
            .map_err(|e| e.message)?;
        IDS.set([clear, release, trap]);
        Ok(())
    }

    fn call_function(id: u32, args: &[Value], _: &CallCtx) -> Result<Value, String> {
        let [clear, release, trap] = IDS.get();
        match args {
            [Value::Text(name)] if id == clear => {
                Ok(outcome(v02::clear_layer(name), |changed| format!("ok:{changed}")))
            }
            [Value::Int(token), Value::Text(kind)] if id == release => {
                let token = u64::try_from(*token).map_err(|_| "negative token")?;
                let kind = HandleKind::from_name(kind).ok_or("unknown handle kind")?;
                let handle = OwnedHandle { token, kind };
                Ok(outcome(handle.release(), |()| "ok".into()))
            }
            [] if id == trap => std::process::abort(),
            _ => Err("unknown function or arguments".into()),
        }
    }
}

export_codemod_v02!(ScopeFixture);
