// SPDX-License-Identifier: MIT OR Apache-2.0
//! Guest-side API for NVForever code mods targeting `wasm32-wasip2`.
//! Pure data types and hook codecs are also usable in native unit tests.

mod hook;
pub use hook::*;

#[cfg(feature = "v02")]
pub mod v02;
#[cfg(feature = "v03")]
pub mod v03;
#[cfg(feature = "v031")]
pub mod v031;
#[cfg(feature = "v04")]
pub mod v04;

#[doc(hidden)]
#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit",
        world: "rust-sdk",
        pub_export_macro: true,
    });
}

pub use bindings::nvforever::api::*;
pub use events::Event;
pub use hooks::Hook;
pub use script::CallCtx;
pub use types::Value;

/// The minor API version expected in `codemod.toml`.
pub const API_VERSION: &str = "0.1";

/// A load-order-resolved form ID. Resolve plugin-relative IDs each session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FormId(u32);

impl FormId {
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub fn resolve(plugin: &str, local_id: u32) -> Result<Self, types::Error> {
        forms::resolve(plugin, local_id).map(Self)
    }

    pub fn by_editor_id(editor_id: &str) -> Option<Self> {
        forms::by_editor_id(editor_id).map(Self)
    }
}

macro_rules! value_conversions {
    ($($ty:ty => $variant:ident),+ $(,)?) => {
        $(impl From<$ty> for Value {
            fn from(value: $ty) -> Self {
                Self::$variant(value)
            }
        })+
    };
}

value_conversions!(i32 => Int, f64 => Number, String => Text);

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<FormId> for Value {
    fn from(value: FormId) -> Self {
        Self::Form(value.raw())
    }
}

impl Value {
    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(f64::from(*value)),
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_form(&self) -> Option<FormId> {
        match self {
            Self::Form(value) => Some(FormId::from_raw(*value)),
            _ => None,
        }
    }
}

pub trait CodeMod {
    fn init() -> Result<(), String> {
        Ok(())
    }

    fn on_event(_event: Event) {}

    fn call_function(_id: u32, _args: &[Value], _ctx: &CallCtx) -> Result<Value, String> {
        Ok(Value::None)
    }

    /// Return `None` to keep the incoming value. Match the output to the input hook.
    fn on_hook(_input: HookInput) -> Option<HookOutput> {
        None
    }

    fn on_visual_tick(_dt: f32) {}

    fn on_config_changed(_key: &str) {}

    fn on_shutdown() {}
}

/// Export one guest entry point from a `cdylib`. Keep the invocation at module scope.
#[macro_export]
macro_rules! export_codemod {
    ($guest:ty) => {
        struct NvForeverCodeModGuest;

        impl $crate::bindings::Guest for NvForeverCodeModGuest {
            fn init() -> Result<(), String> {
                <$guest as $crate::CodeMod>::init()
            }
            fn on_event(event: $crate::Event) {
                <$guest as $crate::CodeMod>::on_event(event);
            }
            fn call_function(
                id: u32,
                args: Vec<$crate::Value>,
                ctx: $crate::CallCtx,
            ) -> Result<$crate::Value, String> {
                <$guest as $crate::CodeMod>::call_function(id, &args, &ctx)
            }
            fn on_hook(hook: $crate::Hook, bytes: Vec<u8>) -> Vec<u8> {
                $crate::HookInput::decode(hook, &bytes)
                    .and_then(<$guest as $crate::CodeMod>::on_hook)
                    .and_then(|output| output.encode_for(hook))
                    .map_or_else(Vec::new, |bytes| bytes.to_vec())
            }
            fn on_visual_tick(dt: f32) {
                <$guest as $crate::CodeMod>::on_visual_tick(dt);
            }
            fn on_config_changed(key: String) {
                <$guest as $crate::CodeMod>::on_config_changed(&key);
            }
            fn on_shutdown() {
                <$guest as $crate::CodeMod>::on_shutdown();
            }
        }

        $crate::bindings::export!(NvForeverCodeModGuest with_types_in $crate::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_conversions_preserve_type() {
        assert_eq!(Value::from(3).as_int(), Some(3));
        assert_eq!(Value::from(3).as_number(), Some(3.0));
        assert_eq!(Value::from(3.0).as_int(), None);
        assert_eq!(Value::from("hello").as_text(), Some("hello"));
        assert_eq!(
            Value::from(FormId::from_raw(42)).as_form().unwrap().raw(),
            42
        );
    }
}
