use super::{
    nvforever::api::{events, hooks, script::CallCtx},
    types, Game, Host, Tier, XVal,
};
use fnv_game::functions::codemod::ParamKind;
use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

/// Upper bound on consecutive cooperative self-yields (e.g. Wasmtime's internal
/// async GC `yield_now()` while collecting `exnref` handles) before treating a
/// future as stuck. Reset whenever a real gameplay import runs [design, #6712].
const MAX_COOPERATIVE_YIELDS: usize = 65_536;

/// Tracks synchronous self-wakes (`cx.waker().wake_by_ref()`) so `Bridge` can
/// distinguish Wasmtime's cooperative `yield_now()` from a genuinely blocking
/// async import that left no pending gameplay task [design, #6712].
#[derive(Default)]
struct SelfWake(AtomicBool);

impl Wake for SelfWake {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

type Task = Box<dyn FnOnce(&mut Host, Option<&mut Game<'_>>) + Send>;

/// A pending import yields its operation to the caller holding the game borrow.
/// This keeps borrowed game state out of Wasmtime stores and permits calls into
/// a different store while the caller's Wasm stack is suspended.
#[derive(Clone, Default)]
pub(super) struct Bridge(Arc<Mutex<Option<Task>>>);

// A cancelled or unwound guest future must not retain an import or its reply.
struct PendingImport<'a>(&'a Bridge);

impl Drop for PendingImport<'_> {
    fn drop(&mut self) {
        self.0.take();
    }
}

impl Bridge {
    fn take(&self) -> Option<Task> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    pub(super) async fn request<R: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Host, Option<&mut Game<'_>>) -> R + Send + 'static,
    ) -> R {
        let response = Arc::new(Mutex::new(None));
        let output = Arc::clone(&response);
        let previous = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Box::new(move |host, game| {
                let result = task(host, game);
                *output.lock().unwrap() = Some(result);
            }));
        assert!(
            previous.is_none(),
            "only one gameplay import can run per store"
        );
        poll_fn(|_| match response.lock().unwrap().take() {
            Some(result) => Poll::Ready(result),
            None => Poll::Pending,
        })
        .await
    }

    pub(super) fn drive<T>(
        &self,
        host: &mut Host,
        mut game: Option<&mut Game<'_>>,
        future: impl Future<Output = wasmtime::Result<T>>,
    ) -> wasmtime::Result<T> {
        let _pending = PendingImport(self);
        let mut future = std::pin::pin!(future);
        let wake = Arc::new(SelfWake::default());
        let waker = Waker::from(Arc::clone(&wake));
        let mut cx = Context::from_waker(&waker);
        let mut coop_yields = 0usize;
        loop {
            wake.0.store(false, Ordering::Relaxed);
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(result) => return result,
                Poll::Pending => {
                    if let Some(task) = self.take() {
                        coop_yields = 0;
                        task(host, game.as_deref_mut());
                    } else if wake.0.swap(false, Ordering::Acquire) {
                        coop_yields += 1;
                        if coop_yields > MAX_COOPERATIVE_YIELDS {
                            return Err(wasmtime::Error::msg(
                                "guest exceeded cooperative yield limit",
                            ));
                        }
                    } else {
                        return Err(wasmtime::Error::msg(
                            "guest yielded without a pending gameplay import",
                        ));
                    }
                }
            }
        }
    }

    pub(super) fn without_game<T>(
        future: impl Future<Output = wasmtime::Result<T>>,
    ) -> wasmtime::Result<T> {
        let mut future = std::pin::pin!(future);
        let wake = Arc::new(SelfWake::default());
        let waker = Waker::from(Arc::clone(&wake));
        let mut cx = Context::from_waker(&waker);
        let mut coop_yields = 0usize;
        loop {
            wake.0.store(false, Ordering::Relaxed);
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(result) => return result,
                Poll::Pending => {
                    if wake.0.swap(false, Ordering::Acquire) {
                        coop_yields += 1;
                        if coop_yields > MAX_COOPERATIVE_YIELDS {
                            return Err(wasmtime::Error::msg(
                                "visual guest exceeded cooperative yield limit",
                            ));
                        }
                    } else {
                        return Err(wasmtime::Error::msg("visual guest yielded unexpectedly"));
                    }
                }
            }
        }
    }
}

pub type ErrorCode = types::ErrorCode;

#[derive(Debug)]
pub struct GuestError {
    pub code: ErrorCode,
    pub message: String,
}

impl GuestError {
    pub(super) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for GuestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for GuestError {}

impl From<String> for GuestError {
    fn from(message: String) -> Self {
        Self::new(ErrorCode::Failed, message)
    }
}

impl From<GuestError> for types::Error {
    fn from(error: GuestError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

pub(super) fn from_wit(value: types::Value) -> XVal {
    match value {
        types::Value::None => XVal::Ref(0),
        types::Value::Int(n) => XVal::Num(f64::from(n)),
        types::Value::Number(n) => XVal::Num(n),
        types::Value::Form(r) => XVal::Ref(r),
        types::Value::Text(s) => XVal::Str(s),
    }
}

pub(super) fn to_wit(value: XVal, kind: ParamKind) -> Result<types::Value, GuestError> {
    Ok(match value {
        XVal::Num(n) if kind == ParamKind::Int => types::Value::Int(n as i32),
        XVal::Num(n) => types::Value::Number(n),
        XVal::Ref(0) => types::Value::None,
        XVal::Ref(r) => types::Value::Form(r),
        XVal::Str(s) => types::Value::Text(s),
        XVal::Array(_) => {
            return Err(GuestError::new(
                ErrorCode::WrongType,
                "array values are not supported by the code-mod API",
            ));
        }
    })
}

pub(super) type FunctionArgs = (u32, Vec<types::Value>, CallCtx);
pub(super) enum GuestOutput {
    Unit,
    Function(Result<types::Value, String>),
    Hook(Vec<u8>),
    PreDamage(super::v02::combat_pipeline::DamageDecision),
    DialogueChoice(super::v02::dialogue_audio::DialogueResponse),
    InteropCall(Result<Vec<u8>, types::Error>),
}

pub(super) enum GuestCall<'a> {
    GameLoaded,
    Tick,
    Config(&'a str),
    Event(events::Event),
    EventV02(super::v02::events_v02::EventV02),
    EventV03(super::v03::events_v03::EventV03),
    PipboyInput(String),
    EventV031(super::v031::events_v031::ExtensionEvent),
    EventV04(super::v04::events_v04::EventV04),
    PreDamage(super::v02::combat_pipeline::PreDamageEvent),
    DialogueChoice(super::v02::dialogue_audio::DialogueChoiceEvent),
    Hook(hooks::Hook, Vec<u8>),
    Shutdown,
    Function {
        id: u32,
        args: &'a [types::Value],
        context: &'a CallCtx,
    },
    InteropCall {
        caller_mod_id: String,
        fn_name: String,
        payload: Vec<u8>,
    },
}

impl GuestCall<'_> {
    pub(super) fn is_exported(&self, tier: &Tier) -> bool {
        match self {
            Self::GameLoaded => tier.game_loaded.is_some(),
            Self::Tick => tier.tick.is_some(),
            _ => true,
        }
    }

    pub(super) async fn run(self, tier: &mut Tier) -> wasmtime::Result<GuestOutput> {
        match self {
            Self::GameLoaded => {
                tier.game_loaded
                    .expect("checked export")
                    .call_async(&mut tier.store, ())
                    .await?
            }
            Self::Tick => {
                tier.tick
                    .expect("checked export")
                    .call_async(&mut tier.store, ())
                    .await?
            }
            Self::Config(key) => {
                if let Some(f) = tier.on_config {
                    f.call_async(&mut tier.store, (key.to_owned(),)).await?;
                }
            }
            Self::Event(event) => {
                if let Some(f) = tier.on_event {
                    f.call_async(&mut tier.store, (event,)).await?;
                }
            }
            Self::EventV02(event) => {
                if let Some(f) = tier.on_event_v02 {
                    f.call_async(&mut tier.store, (event,)).await?;
                }
            }
            Self::EventV03(event) => {
                if let Some(f) = tier.on_event_v03 {
                    f.call_async(&mut tier.store, (event,)).await?;
                }
            }
            Self::PipboyInput(action) => {
                if let Some(f) = tier.on_pipboy_input {
                    f.call_async(&mut tier.store, (action,)).await?;
                }
            }
            Self::EventV031(event) => {
                if let Some(f) = tier.on_event_v031 {
                    f.call_async(&mut tier.store, (event,)).await?;
                }
            }
            Self::EventV04(event) => {
                if let Some(f) = tier.on_event_v04 {
                    f.call_async(&mut tier.store, (event,)).await?;
                }
            }
            Self::PreDamage(event) => {
                if let Some(f) = tier.on_pre_damage {
                    let (decision,) = f.call_async(&mut tier.store, (event,)).await?;
                    return Ok(GuestOutput::PreDamage(decision));
                }
            }
            Self::DialogueChoice(event) => {
                if let Some(f) = tier.on_dialogue_choice {
                    let (response,) = f.call_async(&mut tier.store, (event,)).await?;
                    return Ok(GuestOutput::DialogueChoice(response));
                }
            }
            Self::Hook(hook, input) => {
                let f = tier.on_hook.expect("registered hook has an export");
                let (value,) = f.call_async(&mut tier.store, (hook, input)).await?;
                return Ok(GuestOutput::Hook(value));
            }
            Self::Shutdown => tier.bindings.call_on_shutdown(&mut tier.store).await?,
            Self::Function { id, args, context } => {
                let f = tier
                    .call_function
                    .ok_or_else(|| wasmtime::Error::msg("guest call-function export is missing"))?;
                let (value,) = f
                    .call_async(&mut tier.store, (id, args.to_vec(), context.clone()))
                    .await?;
                return Ok(GuestOutput::Function(value));
            }
            Self::InteropCall {
                caller_mod_id,
                fn_name,
                payload,
            } => {
                let f = tier.on_interop_call.ok_or_else(|| {
                    wasmtime::Error::msg("guest on-interop-call export is missing")
                })?;
                let (value,) = f
                    .call_async(&mut tier.store, (caller_mod_id, fn_name, payload))
                    .await?;
                return Ok(GuestOutput::InteropCall(value));
            }
        }
        Ok(GuestOutput::Unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn cooperative_yield_once() {
        let mut yielded = false;
        poll_fn(|cx| {
            if yielded {
                Poll::Ready(())
            } else {
                yielded = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await;
    }

    #[test]
    fn bridge_drive_and_without_game_tolerate_cooperative_self_yields() {
        let mut host = super::super::tests::host();
        let bridge = Bridge::default();

        let drive_val = bridge
            .drive(&mut host, None, async {
                for _ in 0..8 {
                    cooperative_yield_once().await;
                }
                Ok(42u32)
            })
            .expect("cooperative self-yields must succeed in Bridge::drive");
        assert_eq!(drive_val, 42);

        let visual_val = Bridge::without_game(async {
            for _ in 0..8 {
                cooperative_yield_once().await;
            }
            Ok(99u32)
        })
        .expect("cooperative self-yields must succeed in Bridge::without_game");
        assert_eq!(visual_val, 99);
    }

    #[test]
    fn bridge_rejects_unwoken_yield_and_unbounded_spin() {
        let mut host = super::super::tests::host();
        let bridge = Bridge::default();

        let err = bridge
            .drive(&mut host, None, async {
                std::future::pending::<()>().await;
                Ok(())
            })
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("guest yielded without a pending gameplay import"),
            "unexpected error: {err}"
        );

        let spin_err = Bridge::without_game(async {
            poll_fn(|cx| {
                cx.waker().wake_by_ref();
                Poll::<()>::Pending
            })
            .await;
            Ok(())
        })
        .unwrap_err();
        assert!(
            spin_err
                .to_string()
                .contains("visual guest exceeded cooperative yield limit"),
            "unexpected spin error: {spin_err}"
        );
    }
}
