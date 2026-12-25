use crate::cache::Cache;
use crate::capabilities::{self, ImportRule};
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::{
    ApiVersion, CacheTrust, Discovery, Manifest, Package, Plan, Runtime, MAX_COMPONENT_BYTES,
};
use anyhow::{bail, ensure, Context, Result};
use fnv_game::{
    functions::{
        codemod::{capability, Capability, Registry, SignatureId},
        Ctx,
    },
    game::Game,
};
use fnv_save::CodeModSaveState;
use fnv_script::vm::XVal;
use fnv_vfs::Vfs;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};
use wasmtime::component::types::{ComponentItem, Type};
use wasmtime::component::{Component, HasSelf, Linker, TypedFunc};
use wasmtime::{Config, Engine, ResourceLimiter, Store, Strategy};

mod bridge;
mod epoch;
mod extensions;
mod gameplay;
mod ownership;
mod persistence;
mod script_host;
mod v02;
mod v03;
mod v031;
mod v04;
mod motion;
pub(crate) mod motion_workers;
pub use motion::{MotionCallError, MotionPrepared, PoseFinalized};
pub use motion_workers::MAX_MOTION_WORKERS;
use bridge::{Bridge, GuestCall};
pub use ownership::{
    NullScopeAdapter, RecordingScopeAdapter, RetireReason, ScopeAdapter, ScopeError, ScopeEvent,
    ScopeState, ScopeTarget,
};
pub use bridge::{ErrorCode, GuestError};
pub use persistence::MAX_STORAGE_BYTES;
mod visual;
pub use visual::{
    BoneRotation, BoneTransform, NifDataHost, RaycastHit, VisualBonesHost, VisualHost,
    VisualSkeletonView, VisualVec3, WorldQueryHost,
};
mod visual_log;
mod wasi;

use epoch::{TickerLease, TICKERS};
use visual_log::{SharedLog, VisualLog};

wasmtime::component::bindgen!({
    path: "../../schemas/codemod/wit",
    world: "code-mod-host",
    imports: {
        "nvforever:api/forms": async | trappable,
        "nvforever:api/refs": async | trappable,
        "nvforever:api/actors": async | trappable,
        "nvforever:api/inventory": async | trappable,
        "nvforever:api/quests": async | trappable,
        "nvforever:api/globals": async | trappable,
        "nvforever:api/script": async | trappable,
        "nvforever:api/random": trappable,
        "nvforever:api/storage": trappable,
        "nvforever:api/ui": async | trappable,
        "nvforever:api/config": trappable,
        "nvforever:api/visual-bones": trappable,
        "nvforever:api/nif-data": trappable,
        "nvforever:api/world-query": trappable,
    },
    exports: { default: async },
});

use nvforever::api::{codemod, game_time, log, random, storage, types};

pub const INIT_FUEL: u64 = 200_000_000;
pub const CALL_FUEL: u64 = 10_000_000;
pub const FRAME_FUEL: u64 = 20_000_000;
/// Canonical-lift fuel per visual host call. Wasmtime 51 charges the encoded
/// byte length before validating or copying a guest string.
pub const VISUAL_HOSTCALL_FUEL: usize = 16 * 1024;
/// Per canonical transfer, with room for the full code-mod storage budget.
const GAMEPLAY_HOSTCALL_FUEL: usize = 2 * 1024 * 1024;
/// Per canonical transfer on the 0.4 motion tier: batches of actor poses and
/// uploaded feature matrices (docs/design/code-mods-0.4-animation.md §5.2).
pub const MOTION_HOSTCALL_FUEL: usize = 4 * 1024 * 1024;
pub const EPOCH_PERIOD: Duration = Duration::from_micros(500);
/// A visual tick's target (about 1 ms): the frame's visual budget starts a mod's
/// tick only with this much left.
const VISUAL_TARGET_EPOCHS: u64 = 2;
/// Where a visual tick is stopped (about 8 ms of wall time). Wall time includes time
/// the OS runs other work, so a tick past the target on a busy machine is not stopped:
/// only a runaway one (#8093).
const VISUAL_EPOCHS: u64 = 16;
/// Cooperative epoch budget (`4 * 500 us`, guaranteed `>= 1.5 ms`, max `2 ms`) in `AudioDecideSet`
/// so a 50-sound batch completes even at phase boundary while infinite loops trap promptly.
const AUDIO_EPOCHS: u64 = 4;

#[derive(Clone, Copy, Debug, Default)]
pub struct GameTime {
    pub frame: u64,
    pub game_days_passed: f64,
    pub game_hour: f32,
    pub time_scale: f32,
    pub in_menu_mode: bool,
}

pub type RandomState = ChaCha8Rng;
type SharedRng = Arc<Mutex<RandomState>>;
type Loaded = Arc<RwLock<BTreeMap<String, String>>>;
type LoadedApi = Arc<RwLock<BTreeMap<String, ApiVersion>>>;
static NEXT_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

fn next_instance_id() -> Result<u64> {
    NEXT_INSTANCE_ID
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .ok()
        .context("code-mod instance IDs exhausted")
}

fn rng(seed: u64, id: &str, tier: &[u8]) -> RandomState {
    let mut hash = Sha256::new();
    hash.update(tier);
    hash.update(seed.to_le_bytes());
    hash.update(id.as_bytes());
    ChaCha8Rng::from_seed(hash.finalize().into())
}

struct InitialRngs {
    guest: RandomState,
    wasi: Option<RandomState>,
    wasi_seed: u128,
}

fn initial_rngs(seed: u64, id: &str, runtime: Runtime, visual: bool) -> InitialRngs {
    let mut guest = rng(seed, id, if visual { b"visual" } else { b"gameplay" });
    // Script hosts' internal table hashing uses WASI randomness independently of the
    // saved gameplay stream. Regular Wasm guests share the two streams.
    let mut wasi = runtime
        .is_script()
        .then(|| rng(seed, id, b"script-host-wasi"));
    let wasi_seed = wasi::insecure_seed(wasi.as_mut().unwrap_or(&mut guest));
    InitialRngs {
        guest,
        wasi,
        wasi_seed,
    }
}

type VisualSlot = Mutex<Option<Tier>>;

struct MemoryBudget {
    used: AtomicUsize,
    cap: usize,
}

impl MemoryBudget {
    fn reserve(&self, bytes: usize) -> bool {
        self.used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes).filter(|&total| total <= self.cap)
            })
            .is_ok()
    }
}

struct InstanceIdentity {
    index: usize,
    id: u64,
}

struct Limits {
    used: usize,
    total: Arc<MemoryBudget>,
    // Gameplay can reclaim the visual store. The visual limiter never evicts.
    reclaim: Option<Weak<VisualSlot>>,
}

impl Drop for Limits {
    fn drop(&mut self) {
        self.total.used.fetch_sub(self.used, Ordering::Relaxed);
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        max: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let growth = desired.saturating_sub(current);
        let exhausted = || {
            wasmtime::Error::msg(format!(
                "linear memory limit exceeded ({} bytes)",
                self.total.cap
            ))
        };
        if self.used.saturating_add(growth) > self.total.cap || max.is_some_and(|max| desired > max)
        {
            return Err(exhausted());
        }
        if !self.total.reserve(growth) {
            if let Some(visual) = self.reclaim.as_ref().and_then(Weak::upgrade) {
                let displaced = visual.lock().unwrap().take();
                if let Some(tier) = &displaced {
                    tier.store.data().scope.retire(RetireReason::VisualEviction);
                }
                drop(displaced);
            }
            if !self.total.reserve(growth) {
                return Err(exhausted());
            }
        }
        self.used += growth;
        Ok(true)
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        Err(error.context("linear memory growth failed"))
    }

    fn table_growing(
        &mut self,
        _: usize,
        desired: usize,
        _: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > 100_000 {
            return Err(wasmtime::Error::msg("table element limit exceeded"));
        }
        Ok(true)
    }

    fn instances(&self) -> usize {
        64
    }
    fn memories(&self) -> usize {
        64
    }
    fn tables(&self) -> usize {
        64
    }
}

/// The bytes a mod's gameplay tier hands its visual tier (`visual-share`).
type VisualShare = Arc<Mutex<Option<Vec<u8>>>>;

struct Data {
    id: String,
    time: GameTime,
    rng: SharedRng,
    loaded: Loaded,
    loaded_api: LoadedApi,
    limits: Limits,
    wasi: wasi::State,
    visual_log: Option<SharedLog>,
    visual_state: Option<visual::State>,
    /// What the gameplay tier last handed the visual tier (`visual-share`), shared
    /// by both instances of one mod.
    visual_share: VisualShare,
    /// The 0.4 motion instance: no game access, epoch-budgeted.
    motion: bool,
    bridge: Bridge,
    permissions: std::collections::BTreeSet<String>,
    prefix: String,
    mod_index: usize,
    instance_id: u64,
    init: bool,
    storage: BTreeMap<String, Vec<u8>>,
    extensions: extensions::State,
    in_hook: bool,
    in_shutdown: bool,
    in_audio_decide: bool,
    audio_hook_registered: bool,
    audio_hook_categories: std::collections::BTreeSet<String>,
    audio_clamp_warned: bool,
    api: ApiVersion,
    scope: ownership::TierScope,
    /// `motion-kernels` matrices this instance uploaded.
    kernels: crate::motion_kernels::Matrices,
    /// `anim-events` keys of the motion call running now; `None` outside one.
    keys: Option<crate::phase4a::CallBuffer>,
}

impl types::Host for Data {}
impl log::Host for Data {
    fn write(&mut self, level: log::Level, msg: String) {
        if let Some(budget) = &self.visual_log {
            if !budget.lock().unwrap().allow(msg.len()) {
                return;
            }
        }
        let id = &self.id;
        match level {
            log::Level::Trace => tracing::trace!("codemod[{id}]: {msg}"),
            log::Level::Debug => tracing::debug!("codemod[{id}]: {msg}"),
            log::Level::Info => tracing::info!("codemod[{id}]: {msg}"),
            log::Level::Warn => tracing::warn!("codemod[{id}]: {msg}"),
            log::Level::Error => tracing::error!("codemod[{id}]: {msg}"),
        }
    }
}

impl game_time::Host for Data {
    fn frame(&mut self) -> u64 {
        self.time.frame
    }
    fn game_days_passed(&mut self) -> f64 {
        self.time.game_days_passed
    }
    fn game_hour(&mut self) -> f32 {
        self.time.game_hour
    }
    fn time_scale(&mut self) -> f32 {
        self.time.time_scale
    }
    fn in_menu_mode(&mut self) -> bool {
        self.time.in_menu_mode
    }
}

impl random::Host for Data {
    fn next_u32(&mut self) -> wasmtime::Result<u32> {
        self.check_random_stage()?;
        Ok(self.rng.lock().unwrap().next_u32())
    }
    fn next_f32(&mut self) -> wasmtime::Result<f32> {
        Ok((random::Host::next_u32(self)? >> 8) as f32 / 16_777_216.0)
    }
}

impl Data {
    fn check_random_stage(&self) -> wasmtime::Result<()> {
        if self.in_hook {
            return Err(gameplay::trap(gameplay::error(
                ErrorCode::WrongStage,
                "random imports cannot run in a hook",
            )));
        }
        Ok(())
    }
}

impl codemod::Host for Data {
    fn self_id(&mut self) -> String {
        self.id.clone()
    }
    fn is_loaded(&mut self, id: String) -> Option<String> {
        self.loaded.read().unwrap().get(&id).cloned()
    }
    fn api_version(&mut self) -> String {
        self.api.as_str().into()
    }
}

fn engine_config(fuel: bool, exceptions: bool) -> Config {
    let mut config = Config::new();
    config
        .strategy(Strategy::Cranelift)
        .wasm_component_model(true)
        .wasm_exceptions(exceptions)
        .wasm_gc(false)
        .cranelift_nan_canonicalization(true)
        .wasm_simd(true)
        .wasm_relaxed_simd(false)
        // The Cargo features for either threads proposal are disabled, so neither
        // shared linear memories nor shared-everything threads can be validated.
        .consume_fuel(fuel)
        .epoch_interruption(true);
    config
}

fn engine() -> Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, wasmtime::Error>> = OnceLock::new();
    ENGINE
        .get_or_init(|| Engine::new(&engine_config(true, false)))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn script_host_engine() -> Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, wasmtime::Error>> = OnceLock::new();
    ENGINE
        .get_or_init(|| Engine::new(&engine_config(true, true)))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn v02_linker(engine: &Engine) -> Result<Linker<Data>> {
    let mut linker = Linker::new(engine);
    v02::CodeModHostV02::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
    wasi::link(&mut linker)?;
    Ok(linker)
}

fn v03_linker(engine: &Engine) -> Result<Linker<Data>> {
    let mut linker = Linker::new(engine);
    v03::CodeModHostV03::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
    finish_interop_linker(linker)
}

fn v031_linker(engine: &Engine) -> Result<Linker<Data>> {
    let mut linker = Linker::new(engine);
    v031::CodeModHostV031::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
    finish_interop_linker(linker)
}

fn finish_interop_linker(mut linker: Linker<Data>) -> Result<Linker<Data>> {
    linker.allow_shadowing(true);
    linker
        .instance("nvforever:api/mod-interop@0.3.0")?
        .func_wrap_async(
            "call-mod",
            |mut store: wasmtime::StoreContextMut<'_, Data>,
             (target_mod_id, fn_name, payload): (String, String, Vec<u8>)| {
                Box::new(async move {
                    let result =
                        v03::call_mod_with_fuel(&mut store, target_mod_id, fn_name, payload).await;
                    Ok((result,))
                })
            },
        )?;
    linker.allow_shadowing(false);
    wasi::link(&mut linker)?;
    Ok(linker)
}

/// The 0.4 motion tier's linker: the 0.3 world (with its fuel-accounted `call-mod`)
/// and the motion interfaces (docs/design/code-mods-0.4-animation.md).
fn v04_linker(engine: &Engine) -> Result<Linker<Data>> {
    let mut linker = Linker::new(engine);
    v04::CodeModHostV04::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
    finish_interop_linker(linker)
}

/// A linked, export-checked component for one manifest API version.
/// Each variant comes from its own linker; the 0.1 legacy void
/// `storage.remove` shim exists only on the `V01` path.
#[derive(Clone)]
enum Prepared {
    V01(CodeModHostPre<Data>),
    V02(v02::CodeModHostV02Pre<Data>),
    V03(v03::CodeModHostV03Pre<Data>),
    V031(v031::CodeModHostV031Pre<Data>),
    V04(v04::CodeModHostV04Pre<Data>),
}

impl Prepared {
    fn instance_pre(&self) -> &wasmtime::component::InstancePre<Data> {
        match self {
            Self::V01(pre) => pre.instance_pre(),
            Self::V02(pre) => pre.instance_pre(),
            Self::V03(pre) => pre.instance_pre(),
            Self::V031(pre) => pre.instance_pre(),
            Self::V04(pre) => pre.instance_pre(),
        }
    }
}

#[derive(Debug)]
pub struct ComponentInfo {
    pub imports: Vec<String>,
    pub exports: Vec<String>,
    pub cache_hit: bool,
}

pub struct Host {
    config_home: Option<PathBuf>,
    engine: &'static Engine,
    script_engine: &'static Engine,
    linker: Linker<Data>,
    linker_v02: Linker<Data>,
    linker_v03: Linker<Data>,
    script_linker_v04: Linker<Data>,
    linker_v031: Linker<Data>,
    linker_v04: Linker<Data>,
    cache: Option<Cache>,
    loaded: Loaded,
    loaded_api: LoadedApi,
    save_seed: u64,
    start_time: Duration,
    time: GameTime,
    engine_frame: Option<u32>,
    mods: Vec<RunningMod>,
    pending_box_purges: Vec<InstanceIdentity>,
    registry: Registry,
    call_stack: Vec<usize>,
    interop_call_stack: Vec<String>,
    interop_root_caller: Option<String>,
    saved: BTreeMap<String, CodeModSaveState>,
    visual_start: usize,
    /// Epochs a visual tick may run ([`VISUAL_EPOCHS`]); a test that checks something
    /// other than time raises it, as the tests share one engine whose epoch every
    /// parallel test's frame advances (#7120).
    visual_epochs: u64,
    /// Epochs an audio-decide pass may run ([`AUDIO_EPOCHS`]); raised the same way, by a
    /// test that checks something other than time (#8394).
    audio_epochs: u64,
    #[cfg(test)]
    audio_epoch_gate: Option<Arc<AtomicBool>>,
    ticker: Option<TickerLease<'static>>,
    visual_host: Option<Arc<dyn VisualHost>>,
    /// Each mod's `visual-share` bytes, by id.
    visual_shares: BTreeMap<String, VisualShare>,
    scope: ownership::SharedScope,
    session: SessionEpoch,
    generations: BTreeMap<String, InstanceGeneration>,
    dev_mode: bool,
    /// The motion host's tape (`set_phase4a_host`), and the capture it is
    /// filling (`start_motion_capture`).
    tape: Option<Arc<crate::motion_capture::TapeHost>>,
    capture: Option<crate::motion_capture::Capture>,
    /// The most motion instances a mod runs (the player's Code Mods › Motion budget › Motion instances).
    motion_workers: usize,
}

/// Owns the host borrow while a store runs. The active frame always ends
/// before the caller handles a guest error or disposes of the store.
struct CallFrame<'a> {
    host: &'a mut Host,
}

impl<'a> CallFrame<'a> {
    fn new(host: &'a mut Host, index: usize) -> Self {
        host.call_stack.push(index);
        Self { host }
    }
}

impl Drop for CallFrame<'_> {
    fn drop(&mut self) {
        self.host.call_stack.pop();
    }
}

/// Owns the detached tier while its guest is running. A failed or unwound call
/// preserves persistent data and retires this store before its frame ends.
struct GameplayStore<'a> {
    frame: CallFrame<'a>,
    index: usize,
    tier: Option<Tier>,
}

impl Drop for GameplayStore<'_> {
    fn drop(&mut self) {
        if let Some(tier) = self.tier.take() {
            // Gameplay retirement retires both of the generation's scopes.
            tier.store.data().scope.retire(RetireReason::GameplayTrap);
            let host = &mut self.frame.host;
            if let Some(visual) = host.mods[self.index]
                .visual
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                visual.store.data().scope.retire(RetireReason::GameplayTrap);
            }
            host.pending_box_purges.push(InstanceIdentity {
                index: self.index,
                id: tier.store.data().instance_id,
            });
            let module = &mut host.mods[self.index];
            host.saved.insert(
                module.id.clone(),
                persistence::snapshot_tier(&module.version, &tier),
            );
            *module.visual.lock().unwrap_or_else(|e| e.into_inner()) = None;
            module.motion = None;
            host.loaded
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&module.id);
            host.loaded_api
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&module.id);
            host.registry.remove_mod(self.index);
        }
    }
}

fn contain_host_panic<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| anyhow::anyhow!("code-mod host operation panicked"))?
}

struct VmDispatch(Arc<Mutex<Host>>);

impl fnv_game::functions::codemod::Runtime for VmDispatch {
    fn knows(&self, game: &Game<'_>, name: &str) -> bool {
        // Busy: a code mod is running, and which names it has cannot be read now.
        self.0.try_lock().map_or(true, |host| {
            matches!(host.registry.by_name(&game.data.table, name), Some(fnv_game::functions::Kind::CodeMod { .. }))
        })
    }

    fn gameplay_stage(&self, game: &mut Game<'_>, dt: Option<f32>) {
        if let Ok(mut host) = self.0.try_lock() {
            host.gameplay_stage(game, dt);
        }
    }

    fn hook(&self, game: &mut Game<'_>, hook: fnv_game::code_mod::Hook, value: f64) -> f64 {
        self.0
            .try_lock()
            .map_or(value, |mut host| host.apply_hook(game, hook, value))
    }

    fn call(
        &self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, String> {
        let mut host = match self.0.try_lock() {
            Ok(host) => host,
            Err(std::sync::TryLockError::Poisoned(error)) => {
                self.0.clear_poison();
                error.into_inner()
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err("code-mod VM re-entry denied".into());
            }
        };
        host.purge_faulted_boxes(Some(game));
        if !matches!(
            host.registry.by_name(&game.data.table, name),
            Some(fnv_game::functions::Kind::CodeMod { .. })
        ) {
            return Err(format!("{}{name}", fnv_game::functions::codemod::UNKNOWN_FUNCTION));
        }
        host.call_function(game, name, ctx, args)
            .map_err(|e| e.to_string())
    }
}

impl Host {
    /// Connect name-only script VM calls to this host for the life of the game.
    pub fn attach_to_game(host: Arc<Mutex<Self>>, game: &mut Game<'_>) {
        game.set_code_mod_runtime(Some(Arc::new(VmDispatch(host))));
    }

    pub fn new(
        cache_trust: Option<CacheTrust<'_>>,
        save_seed: u64,
        start_time: Duration,
    ) -> Result<Self> {
        let engine = engine()?;
        let mut linker = Linker::new(engine);
        CodeModHost::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
        wasi::link(&mut linker)?;
        let linker_v02 = v02_linker(engine)?;
        let linker_v03 = v03_linker(engine)?;
        let script_engine = script_host_engine()?;
        let script_linker_v04 = v04_linker(script_engine)?;
        let linker_v031 = v031_linker(engine)?;
        let linker_v04 = v04_linker(engine)?;
        let cache = cache_trust.and_then(|trust| match Cache::open(trust) {
            Ok(cache) => Some(cache),
            Err(e) => {
                tracing::warn!("codemod[host]: cache unavailable: {e:#}");
                None
            }
        });
        Ok(Self {
            config_home: None,
            engine,
            script_engine,
            linker,
            linker_v02,
            linker_v03,
            script_linker_v04,
            linker_v031,
            linker_v04,
            cache,
            save_seed,
            start_time,
            loaded: Loaded::default(),
            loaded_api: LoadedApi::default(),
            time: GameTime::default(),
            engine_frame: None,
            mods: Vec::new(),
            pending_box_purges: Vec::new(),
            registry: Registry::default(),
            call_stack: Vec::new(),
            interop_call_stack: Vec::new(),
            interop_root_caller: None,
            saved: BTreeMap::new(),
            visual_start: 0,
            visual_epochs: VISUAL_EPOCHS,
            audio_epochs: AUDIO_EPOCHS,
            #[cfg(test)]
            audio_epoch_gate: None,
            ticker: None,
            visual_host: None,
            visual_shares: BTreeMap::new(),
            scope: Arc::default(),
            session: SessionEpoch::FIRST,
            generations: BTreeMap::new(),
            dev_mode: false,
            tape: None,
            capture: None,
            motion_workers: 1,
        })
    }

    /// Enable or disable Code Mods 0.3 Pillar 7 (`--codemod-dev`) mode.
    /// Gates the interactive sandboxed REPL and live hot-reload tooling.
    pub fn set_dev_mode(&mut self, enabled: bool) {
        self.dev_mode = enabled;
    }

    pub fn dev_mode(&self) -> bool {
        self.dev_mode
    }

    /// Tests only: the visual tick's interrupt deadline, in epochs of
    /// [`EPOCH_PERIOD`] (2 in play, about 1 ms of wall clock). A test that checks
    /// scheduling rather than the deadline lifts it, so a loaded CI runner that
    /// pauses the thread for a millisecond does not stop the tier mid-test (#7461).
    #[doc(hidden)]
    pub fn set_visual_epochs(&mut self, epochs: u64) {
        self.visual_epochs = epochs;
    }

    /// Install the API 0.2 scope adapter before loading any guest instances.
    /// The default keeps layers and handles in the host's in-memory registries.
    pub fn set_scope_adapter(&mut self, adapter: Box<dyn ScopeAdapter>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the scope adapter before loading code mods"
        );
        ownership::lock(&self.scope).set_adapter(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2A (`weather-sky`, `vfx-render`, `audio-3d`)
    /// engine bridge before loading any guest instances.
    pub fn set_phase2a_host(&mut self, adapter: Arc<dyn crate::phase2a::Phase2aHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2A host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2a(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2B (`physics-movement`, `input-camera`,
    /// `animations`, `spatial-query`, `events-v02`) engine bridge before loading
    /// any guest instances.
    pub fn set_phase2b_host(&mut self, adapter: Arc<dyn crate::phase2b::Phase2bHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2B host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2b(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2B.1 (`hud-overlay`, `combat-pipeline`) engine
    /// bridge before loading any guest instances.
    pub fn set_phase2b1_host(
        &mut self,
        adapter: Arc<dyn crate::phase2b1::Phase2b1Host>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2B.1 host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2b1(adapter);
        Ok(())
    }

    /// Install the Phase 2C engine bridge (`content`, `ai-patrols`, `dialogue-audio`).
    pub fn set_phase2c_host(
        &mut self,
        adapter: Arc<dyn crate::phase2c::Phase2cHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2C host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2c(adapter);
        Ok(())
    }

    /// Install the Phase 2C.1 engine bridge (`quests-world`, `rpg-economy`, `status-effects`).
    pub fn set_phase2c1_host(
        &mut self,
        adapter: Arc<dyn crate::phase2c1::Phase2c1Host>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2C.1 host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2c1(adapter);
        Ok(())
    }

    /// Install the Phase 2D engine bridge (`vehicles`).
    pub fn set_phase2d_host(
        &mut self,
        adapter: Arc<dyn crate::phase2d::Phase2dHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2D host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2d(adapter);
        Ok(())
    }

    /// Install the API 0.3 Pillar 1 (Phase 3A) engine bridge (`coop-net`).
    pub fn set_phase3a_host(
        &mut self,
        adapter: Arc<dyn crate::phase3a::Phase3aHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3A host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3a(adapter);
        Ok(())
    }

    /// Install the API 0.3 Pillar 2 (Phase 3B) engine bridge (`world-builder`).
    pub fn set_phase3b_host(
        &mut self,
        adapter: Arc<dyn crate::phase3b::Phase3bHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3B host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3b(adapter);
        Ok(())
    }

    /// Install the API 0.3 Pillar 3 (Phase 3C) engine bridge (`render-fx`).
    pub fn set_phase3c_host(
        &mut self,
        adapter: Arc<dyn crate::phase3c::Phase3cHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3C host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3c(adapter);
        Ok(())
    }

    /// Install the API 0.3 Pillar 5 (Phase 3E) engine bridge (`anim-ik`).
    pub fn set_phase3e_host(
        &mut self,
        adapter: Arc<dyn crate::phase3e::Phase3eHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3E host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3e(adapter);
        Ok(())
    }

    /// Install the API 0.3 Pillar 6 (Phase 3F) engine bridge (`ui-menus`).
    pub fn set_phase3f_host(
        &mut self,
        adapter: Arc<dyn crate::phase3f::Phase3fHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3F host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3f(adapter);
        Ok(())
    }

    /// Drain queued Phase 3F `ui-menu` events and deliver each to its owning API 0.3 mod.
    pub fn drain_phase3f_events(&mut self, mut game: Option<&mut Game<'_>>) {
        let events = ownership::lock(&self.scope).drain_phase3f_events();
        for ev in events {
            self.dispatch_event_v03(game.as_deref_mut(), crate::phase3a::EventV03::UiMenu(ev));
        }
    }

    /// Install the API 0.3 Pillar 8 (Phase 3H) engine bridge (`world-sim`).
    /// Attach the engine's 0.4 motion bridge (claims, spatial batches, package reads).
    pub fn set_phase4a_host(
        &mut self,
        adapter: Arc<dyn crate::phase4a::Phase4aHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 4A host must be configured before loading mods"
        );
        // Every motion host has a tape, for record and replay (`motion_capture`).
        let tape = Arc::new(crate::motion_capture::TapeHost::new(adapter));
        self.tape = Some(Arc::clone(&tape));
        ownership::lock(&self.scope).set_phase4a(tape);
        Ok(())
    }

    pub fn set_surface_weather(&mut self, weather: crate::surface_weather::SurfaceWeather) -> Result<()> {
        ensure!(self.mods.is_empty(), "configure surface weather before loading mods");
        ownership::lock(&self.scope).weather = Some(weather);
        Ok(())
    }

    /// Attach the engine's 0.4 Cut 4A bridge (radio/stems, VATS/cinematics, destructibles).
    pub fn set_phase4b_host(
        &mut self,
        adapter: Arc<dyn crate::phase4b::Phase4bHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 4B host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase4b(adapter);
        Ok(())
    }

    /// Attach the engine's 0.4 Cut 4B Pillar 4 (`procedural-gfx`) bridge.
    pub fn set_phase4c_procedural_host(
        &mut self,
        adapter: Arc<dyn crate::phase4c_procedural::Phase4cProceduralHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 4C procedural host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase4c_procedural(adapter);
        Ok(())
    }

    /// Attach the engine's 0.4 Cut 4B Pillar 5 (`external-bridge`) bridge.
    pub fn set_phase4c_bridge_host(
        &mut self,
        adapter: Arc<dyn crate::phase4c_bridge::Phase4cBridgeHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 4C external-bridge host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase4c_bridge(adapter);
        Ok(())
    }

    /// Attach the engine's 0.4 Cut 4C (`world-builder-v04`, `vfx-render-v04`,
    /// `anim-ik-v04`, `dialogue-v04`) bridge.
    pub fn set_phase4c_world_host(
        &mut self,
        adapter: Arc<dyn crate::phase4c_world::Phase4cWorldHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 4C world host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase4c_world(adapter);
        Ok(())
    }

    pub fn set_phase3h_host(
        &mut self,
        adapter: Arc<dyn crate::phase3h::Phase3hHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3H host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3h(adapter);
        Ok(())
    }

    /// Install the API 0.3.1 background asset preparation host (`assets@0.3.1`).
    pub fn set_phase3_1_assets_host(
        &mut self,
        adapter: Arc<dyn crate::phase3_1_world::Phase3_1AssetsHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 3.1 assets host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase3_1_assets(adapter);
        Ok(())
    }

    /// Install the Code Mods 0.3.1 live audio control engine bridge (`audio-live`).
    pub fn set_audio_live_host(
        &mut self,
        adapter: Arc<dyn crate::phase3_1_audio::AudioLiveHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "audio-live host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_audio_live(adapter);
        Ok(())
    }

    /// Drain queued API 0.3.1 extension events (`travel-finished`, `asset-finished`)
    /// and deliver each to its owning subscribed API 0.3.1 mod.
    pub fn drain_phase3_1_events(&mut self, mut game: Option<&mut Game<'_>>) {
        let events = ownership::lock(&self.scope).drain_phase3_1_events();
        for ev in events {
            self.dispatch_event_v031(game.as_deref_mut(), ev);
        }
    }

    /// Drain queued Phase 3H `sim-agent-*` events and deliver each to its owning API 0.3 mod.
    pub fn drain_phase3h_events(&mut self, mut game: Option<&mut Game<'_>>) {
        let events = ownership::lock(&self.scope).drain_phase3h_events();
        for ev in events {
            let wrapped = match ev.event_kind {
                crate::phase3h::SimAgentEventKind::Tick => {
                    crate::phase3a::EventV03::SimAgentTick(ev)
                }
                crate::phase3h::SimAgentEventKind::Materialized => {
                    crate::phase3a::EventV03::SimAgentMaterialized(ev)
                }
                crate::phase3h::SimAgentEventKind::Dematerialized => {
                    crate::phase3a::EventV03::SimAgentDematerialized(ev)
                }
            };
            self.dispatch_event_v03(game.as_deref_mut(), wrapped);
        }
    }

    /// Install the render adapter before loading any guest instances.
    pub fn set_visual_host(&mut self, adapter: Arc<dyn VisualHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the visual host before loading code mods"
        );
        self.visual_host = Some(adapter);
        Ok(())
    }

    fn prepare(
        &self,
        manifest: &Manifest,
        source: script_host::Source<'_>,
    ) -> Result<(Prepared, ComponentInfo)> {
        let api = manifest.api_version()?;
        let bytes = source.component();
        ensure!(
            bytes.len() <= MAX_COMPONENT_BYTES,
            "component exceeds {MAX_COMPONENT_BYTES} bytes"
        );
        let is_script_host = source.scripts().is_some();
        if is_script_host {
            ensure!(
                manifest.runtime.is_script(),
                "script source requires runtime = \"script-host\" or \"luau\""
            );
            for permission in &manifest.script_permissions {
                capabilities::validate_permission(api, permission)?;
                ensure!(
                    manifest.permissions.contains(permission),
                    "script declaration requires permission {permission}"
                );
            }
        } else {
            ensure!(
                manifest.script_permissions.is_empty(),
                "script-permissions require runtime = \"script-host\" or \"luau\""
            );
        }
        let engine = if is_script_host {
            self.script_engine
        } else {
            self.engine
        };
        let (component, cache_hit) = match &self.cache {
            Some(cache) => cache.compile(engine, bytes)?,
            None if is_script_host => (script_host::component(engine)?, false),
            None => (Component::new(engine, bytes)?, false),
        };
        // Trusted bundled script hosts import the unified 0.3 world and gate 0.2/0.3
        // APIs at runtime on `codemod.api-version()` (with host defense-in-depth).
        // Untrusted Wasm components are strictly checked against their manifest API.
        let import_api = if is_script_host { ApiVersion::V04 } else { api };
        let ty = component.component_type();
        let mut imports = Vec::new();
        let mut legacy_remove = false;
        for (name, item) in ty.imports(engine) {
            imports.push(name.to_owned());
            let Some(name) = name.strip_prefix("nvforever:api/") else {
                continue;
            };
            let (interface, version) = name
                .split_once('@')
                .context("NVForever import has no API version")?;
            let version = Version::parse(version)?;
            ensure!(
                version.pre.is_empty(),
                "{name} is incompatible with code-mod API {api}"
            );
            if capabilities::import_rule(
                import_api,
                (version.major, version.minor, version.patch),
                interface,
            )? == ImportRule::Ungated
            {
                continue;
            }
            let (functions, type_only): (Vec<_>, _) = match item.ty {
                ComponentItem::ComponentInstance(instance) => {
                    if interface == "storage" {
                        legacy_remove |=
                            instance
                                .get_export(engine, "remove")
                                .is_some_and(|export| {
                                    matches!(export.ty, ComponentItem::ComponentFunc(func)
                                if func.results().next().is_none())
                                });
                    }
                    let members: Vec<_> = instance.exports(engine).collect();
                    // A guest may need a WIT type in an export signature
                    // without importing a callable capability from that interface.
                    let type_only = !members.is_empty()
                        && members
                            .iter()
                            .all(|(_, item)| matches!(item.ty, ComponentItem::Type(_)));
                    let functions = members
                        .into_iter()
                        .filter_map(|(name, item)| {
                            matches!(item.ty, ComponentItem::ComponentFunc(_))
                                .then(|| Some(name.to_owned()))
                        })
                        .collect();
                    (functions, type_only)
                }
                _ => (Vec::new(), false),
            };
            // The bundled interpreter imports APIs for every script mod, so its
            // shared superset is not per-package declarations. Script packages check
            // declared `script-permissions` against `manifest.permissions` above, and
            // every exposed operation enforces this store's permissions per call.
            if !is_script_host {
                for function in functions
                    .iter()
                    .map(|f| f.as_deref())
                    .chain((functions.is_empty() && !type_only).then_some(None))
                {
                    let perms = capabilities::import_any_permissions(interface, function);
                    if !perms.is_empty() {
                        for &permission in perms {
                            capabilities::validate_permission(api, permission)?;
                        }
                        ensure!(
                            perms.iter().any(|p| manifest.permissions.contains(*p)),
                            "interface {interface} requires permission {}",
                            perms.join(" or ")
                        );
                    }
                }
            }
        }
        let mut exports = Vec::new();
        for (name, item) in ty.exports(engine) {
            if name == "on-visual-tick" {
                ensure!(
                    matches!(item.ty, ComponentItem::ComponentFunc(func)
                        if func.params().len() == 1
                            && matches!(func.params().next(), Some((_, Type::Float32)))
                            && func.results().len() == 0),
                    "invalid on-visual-tick export signature"
                );
            }
            exports.push(name.to_owned());
        }
        let motion_exports = ["on-motion-prepare", "on-pose-finalize"]
            .map(|name| exports.iter().any(|e| e == name));
        if motion_exports.contains(&true) && !is_script_host {
            ensure!(
                api >= ApiVersion::V04,
                "on-motion-prepare and on-pose-finalize need api = \"0.4\""
            );
            ensure!(
                motion_exports == [true, true],
                "a motion mod exports both on-motion-prepare and on-pose-finalize"
            );
        }
        // Check required lifecycle signatures without executing the component
        // or its core start functions during `fnvtool codemod check`.
        let pre = match (api, is_script_host) {
            (ApiVersion::V01, false) => {
                let pre = if legacy_remove {
                    // M2a guests imported remove without a result. Keep that ABI for
                    // those 0.1 guests and enforce the same permission and stage checks.
                    let mut linker = self.linker.clone();
                    linker.allow_shadowing(true);
                    linker.instance("nvforever:api/storage@0.1.0")?.func_wrap(
                        "remove",
                        |mut store: wasmtime::StoreContextMut<'_, Data>, (key,): (String,)| {
                            storage::Host::remove(store.data_mut(), key)?
                                .map_err(gameplay::trap)
                        },
                    )?;
                    linker.instantiate_pre(&component)
                } else {
                    self.linker.instantiate_pre(&component)
                }
                .map_err(|e| e.context("link component imports"))?;
                Prepared::V01(
                    CodeModHostPre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
            (ApiVersion::V02, false) => {
                let pre = self
                    .linker_v02
                    .instantiate_pre(&component)
                    .map_err(|e| e.context("link component imports"))?;
                Prepared::V02(
                    v02::CodeModHostV02Pre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
            (ApiVersion::V03, false) => {
                let pre = self
                    .linker_v03
                    .instantiate_pre(&component)
                    .map_err(|e| e.context("link component imports"))?;
                Prepared::V03(
                    v03::CodeModHostV03Pre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
            (ApiVersion::V031, false) => {
                let pre = self
                    .linker_v031
                    .instantiate_pre(&component)
                    .map_err(|e| e.context("link component imports"))?;
                Prepared::V031(
                    v031::CodeModHostV031Pre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
            (ApiVersion::V04, false) | (_, true) => {
                let linker = if is_script_host {
                    &self.script_linker_v04
                } else {
                    &self.linker_v04
                };
                let pre = linker
                    .instantiate_pre(&component)
                    .map_err(|e| e.context("link component imports"))?;
                Prepared::V04(
                    v04::CodeModHostV04Pre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
        };
        Ok((
            pre,
            ComponentInfo {
                imports,
                exports,
                cache_hit,
            },
        ))
    }

    pub fn check(&self, package: &Package) -> Result<ComponentInfo> {
        let source = script_host::PackageSource::read(package, None)?;
        let (pre, info) = self.prepare(&package.manifest, source.borrow())?;
        if let Some(scripts) = source.borrow().scripts() {
            let mut checker = Self::new(None, self.save_seed, self.start_time)?;
            checker.instantiate(
                &pre,
                &package.manifest,
                Limits {
                    used: 0,
                    total: Arc::new(MemoryBudget {
                        used: AtomicUsize::new(0),
                        cap: package.manifest.limits.memory_bytes(),
                    }),
                    reclaim: Some(Weak::new()),
                },
                None,
                Default::default(),
                script_host::GuestStart {
                    identity: InstanceIdentity {
                        index: 0,
                        id: next_instance_id()?,
                    },
                    scripts: Some(scripts),
                    check_only: true,
                    generation: InstanceGeneration(1),
                    tier: TierKind::Gameplay,
                    worker: 0,
                },
            )?;
        }
        Ok(info)
    }

    pub fn load_plan(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
    ) -> BTreeMap<String, String> {
        self.load_plan_with_game(discovery, plan, vfs, None)
    }

    pub fn load_plan_in_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        game: &mut Game<'_>,
    ) -> BTreeMap<String, String> {
        self.load_plan_with_game(discovery, plan, vfs, Some(game))
    }

    fn load_plan_with_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        mut game: Option<&mut Game<'_>>,
    ) -> BTreeMap<String, String> {
        self.purge_faulted_boxes(game.as_deref_mut());
        let mut failed = BTreeMap::new();
        self.config_home.clone_from(&discovery.home);
        let ini = self.config_home.as_deref()
            .map(crate::config::overrides)
            .unwrap_or_default();
        for (id, reason) in &plan.disabled {
            tracing::info!("codemod[{id}]: {reason}");
        }
        for warning in &plan.warnings {
            tracing::warn!("{warning}");
        }
        for id in &plan.order {
            let result = (|| {
                let package = discovery
                    .packages
                    .get(id)
                    .context("package missing from discovery")?;
                for (dep_id, dep_req) in package.manifest.required_dependencies() {
                    let loaded = self.loaded.read().unwrap();
                    let valid = loaded
                        .get(dep_id)
                        .and_then(|s| Version::parse(s).ok())
                        .is_some_and(|v| dep_req.matches(&v));
                    ensure!(valid, "requirement {dep_id} {dep_req} did not load");
                }
                let source = script_host::PackageSource::read(package, vfs)?;
                let reactivate = self.mods.iter().any(|module| module.id == *id && module.gameplay.is_none());
                self.load_impl(
                    &package.manifest,
                    source.borrow(),
                    game.as_deref_mut(),
                    extensions::State::from_package(package, &ini)?,
                    reactivate,
                    |engine| TICKERS.acquire(engine),
                )
            })();
            if let Err(e) = result {
                tracing::warn!("codemod[{id}]: {e:?}");
                failed.insert(id.clone(), format!("{e:?}"));
            }
        }
        failed
    }

    pub fn load(&mut self, manifest: &Manifest, bytes: &[u8]) -> Result<()> {
        self.load_with_ticker(manifest, bytes, |engine| TICKERS.acquire(engine))
    }

    pub fn load_in_game(
        &mut self,
        manifest: &Manifest,
        bytes: &[u8],
        game: &mut Game<'_>,
    ) -> Result<()> {
        self.purge_faulted_boxes(Some(game));
        self.load_impl(
            manifest,
            script_host::Source::wasm(manifest, bytes)?,
            Some(game),
            Default::default(),
            false,
            |engine| TICKERS.acquire(engine),
        )
    }

    fn load_with_ticker(
        &mut self,
        manifest: &Manifest,
        bytes: &[u8],
        acquire: impl FnOnce(&Engine) -> Result<TickerLease<'static>>,
    ) -> Result<()> {
        self.load_impl(
            manifest,
            script_host::Source::wasm(manifest, bytes)?,
            None,
            Default::default(),
            false,
            acquire,
        )
    }

    fn load_impl(
        &mut self,
        manifest: &Manifest,
        source: script_host::Source<'_>,
        mut game: Option<&mut Game<'_>>,
        extensions: extensions::State,
        replace: bool,
        acquire: impl FnOnce(&Engine) -> Result<TickerLease<'static>>,
    ) -> Result<()> {
        let id = &manifest.id;
        let existing = self.mods.iter().position(|module| module.id == *id);
        ensure!(
            replace || existing.is_none(),
            "code mod {id} already loaded this session"
        );
        let index = existing.unwrap_or(self.mods.len());
        ensure!(
            self.saved.len()
                + self
                    .mods
                    .iter()
                    .filter(|m| m.id != *id
                        && m.gameplay.is_some()
                        && !self.saved.contains_key(&m.id))
                    .count()
                < fnv_save::MAX_CODE_MODS
                || self.saved.contains_key(id),
            "too many code-mod save records"
        );
        ensure!(
            manifest.version.to_string().len() <= fnv_save::MAX_CODE_MOD_VERSION_BYTES,
            "code-mod version exceeds the save length limit"
        );
        let (pre, info) = self.prepare(manifest, source)?;
        let instance_id = next_instance_id()?;
        let generation = self.generations.get(id).map_or(InstanceGeneration(1), |g| {
            InstanceGeneration(g.0.saturating_add(1))
        });
        self.generations.insert(id.clone(), generation);
        if let Some(index) = existing {
            let module = &mut self.mods[index];
            if let Some(tier) = module.gameplay.take() {
                tier.store.data().scope.retire(RetireReason::Reload);
                self.saved.insert(
                    id.clone(),
                    persistence::snapshot_tier(&module.version, &tier),
                );
                if let Some(game) = game.as_deref_mut() {
                    game.code_mod_purge_boxes(tier.store.data().instance_id);
                }
            }
            let old_visual = module.visual.lock().unwrap().take();
            if let Some(tier) = &old_visual {
                tier.store.data().scope.retire(RetireReason::Reload);
            }
            drop(old_visual);
            if let Some(tier) = module.motion.take() {
                tier.store.data().scope.retire(RetireReason::Reload);
            }
            self.loaded.write().unwrap().remove(id);
            self.loaded_api.write().unwrap().remove(id);
            self.registry.remove_mod(index);
        }
        let total = Arc::new(MemoryBudget {
            used: AtomicUsize::new(0),
            cap: manifest.limits.memory_bytes(),
        });
        let visual = Arc::new(VisualSlot::default());
        let api_version = manifest.api_version()?;
        self.loaded
            .write()
            .unwrap()
            .insert(id.clone(), manifest.version.to_string());
        self.loaded_api
            .write()
            .unwrap()
            .insert(id.clone(), api_version);
        let gameplay = contain_host_panic(|| {
            self.instantiate(
                &pre,
                manifest,
                Limits {
                    used: 0,
                    total: Arc::clone(&total),
                    reclaim: Some(Arc::downgrade(&visual)),
                },
                game.as_deref_mut(),
                extensions,
                script_host::GuestStart {
                    identity: InstanceIdentity {
                        index,
                        id: instance_id,
                    },
                    scripts: source.scripts(),
                    check_only: false,
                    generation,
                    tier: TierKind::Gameplay,
                    worker: 0,
                },
            )
        });
        let gameplay = match gameplay {
            Ok(gameplay) => gameplay,
            Err(e) => {
                self.loaded.write().unwrap().remove(id);
                self.loaded_api.write().unwrap().remove(id);
                self.registry.remove_mod(index);
                if let Some(game) = game {
                    game.code_mod_purge_boxes(instance_id);
                }
                return Err(e).with_context(|| format!("codemod[{id}]: init failed"));
            }
        };
        let wants_audio = manifest.permissions.contains("audio.control");
        let wants_visual = source.scripts().is_none()
            && manifest.permissions.contains("visual.bones")
            && info.exports.iter().any(|name| name == "on-visual-tick");
        let wants_motion = source.scripts().is_none()
            && api_version >= ApiVersion::V04
            && manifest.permissions.contains("anim.pose")
            && info.exports.iter().any(|name| name == "on-motion-prepare");
        // Audio, visual, and motion stores are budgeted by epoch interruption.
        let ticker_ready = if (wants_audio || wants_visual || wants_motion) && self.ticker.is_none() {
            match contain_host_panic(|| acquire(self.engine)) {
                Ok(ticker) => {
                    self.ticker = Some(ticker);
                    true
                }
                Err(e) => {
                    tracing::warn!("codemod[{id}]: epoch ticker unavailable: {e:?}");
                    false
                }
            }
        } else {
            true
        };
        if wants_visual && ticker_ready {
            let start = || -> Result<Tier> {
                self.instantiate(
                    &pre,
                    manifest,
                    Limits {
                        used: 0,
                        total: Arc::clone(&total),
                        reclaim: None,
                    },
                    None,
                    gameplay.store.data().extensions.visual_config(),
                    script_host::GuestStart {
                        identity: InstanceIdentity {
                            index,
                            id: next_instance_id()?,
                        },
                        scripts: None,
                        check_only: false,
                        generation,
                        tier: TierKind::Visual,
                        worker: 0,
                    },
                )
            };
            match contain_host_panic(start) {
                Ok(tier) => *visual.lock().unwrap() = Some(tier),
                Err(e) => tracing::warn!("codemod[{id}]: visual init failed: {e:?}"),
            }
        } else if source.scripts().is_some() && manifest.permissions.contains("visual.bones") {
            // Once per successful load/reload admission (this branch runs
            // only after the gameplay tier instantiated; it is not a frame
            // path). Script guests keep their permission and gameplay tier
            // (the raw Wasm path above is unchanged); no visual tier.
            tracing::warn!(
                "codemod[{id}]: visual.bones requested by a script mod; script mods \
                 run without a visual tier, so bone animation is not applied"
            );
        }
        let mut motion = None;
        let mut motion_start = None;
        if wants_motion && ticker_ready {
            motion_start = Some(MotionStart {
                pre: pre.clone(),
                manifest: Arc::new(manifest.clone()),
                total: Arc::clone(&total),
                index,
                generation,
            });
            let start = || -> Result<Tier> {
                self.instantiate(
                    &pre,
                    manifest,
                    Limits {
                        used: 0,
                        total,
                        reclaim: None,
                    },
                    None,
                    gameplay.store.data().extensions.visual_config(),
                    script_host::GuestStart {
                        identity: InstanceIdentity {
                            index,
                            id: next_instance_id()?,
                        },
                        scripts: None,
                        check_only: false,
                        generation,
                        tier: TierKind::Motion,
                        worker: 0,
                    },
                )
            };
            match contain_host_panic(start) {
                Ok(tier) => motion = Some(tier),
                Err(e) => tracing::warn!("codemod[{id}]: motion init failed: {e:?}"),
            }
        }
        let mut telemetry = existing
            .map(|i| self.mods[i].telemetry.clone())
            .unwrap_or_default();
        telemetry.fault_reason = None;
        let module = RunningMod {
            id: id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.to_string(),
            api: api_version,
            runtime: manifest.runtime,
            gameplay: Some(gameplay),
            visual,
            audio_faulted: false,
            motion,
            motion_start,
            motion_restarts: 0,
            motion_overruns: 0,
            motion_workers: Vec::new(),
            frame_fuel: existing.map_or(FRAME_FUEL, |i| self.mods[i].frame_fuel),
            frame_time: existing.map_or(Duration::ZERO, |i| self.mods[i].frame_time),
            last_frame_time: existing.map_or(Duration::ZERO, |i| self.mods[i].last_frame_time),
            telemetry,
        };
        let at = match existing {
            Some(index) => {
                self.mods[index] = module;
                index
            }
            None => {
                self.mods.push(module);
                self.mods.len() - 1
            }
        };
        self.start_motion_workers(at);
        Ok(())
    }

    fn instantiate(
        &mut self,
        pre: &Prepared,
        manifest: &Manifest,
        limits: Limits,
        mut game: Option<&mut Game<'_>>,
        extensions: extensions::State,
        start: script_host::GuestStart<'_>,
    ) -> Result<Tier> {
        let id = &manifest.id;
        let tier = start.tier;
        debug_assert_eq!(tier == TierKind::Gameplay, limits.reclaim.is_some());
        // Visual and motion stores: no game, no saved state, log budget.
        let side = tier != TierKind::Gameplay;
        let visual = tier == TierKind::Visual;
        let visual_log = side.then(SharedLog::default);
        let initial = initial_rngs(self.save_seed, id, manifest.runtime, side);
        let rng = Arc::new(Mutex::new(initial.guest));
        let wasi_rng = initial
            .wasi
            .map_or_else(|| Arc::clone(&rng), |rng| Arc::new(Mutex::new(rng)));
        let wasi = wasi::State::new(
            id,
            self.start_time,
            wasi_rng,
            initial.wasi_seed,
            visual_log.clone(),
        );
        let bridge = Bridge::default();
        let saved = if side { None } else { self.saved.get(id) };
        let visual_share = Arc::clone(self.visual_shares.entry(id.clone()).or_default());
        if !side {
            // A new gameplay instance starts with nothing handed over.
            *visual_share.lock().unwrap() = None;
        }
        let storage = match saved {
            Some(saved) => {
                *rng.lock().unwrap() = persistence::restore_rng(&saved.rng)?;
                saved.storage.clone()
            }
            None => BTreeMap::new(),
        };
        let mut store = Store::new(
            pre.instance_pre().engine(),
            Data {
                id: id.clone(),
                api: manifest.api_version()?,
                scope: ownership::TierScope::new(
                    Arc::clone(&self.scope),
                    OwnerScope::new(self.session, id.as_str(), start.generation, tier)
                        .with_worker(start.worker),
                ),
                time: self.time,
                wasi,
                visual_log,
                visual_state: visual
                    .then(|| visual::State::new(self.visual_host.clone(), id.clone())),
                visual_share,
                motion: tier == TierKind::Motion,
                kernels: Default::default(),
                keys: None,
                rng,
                loaded: Arc::clone(&self.loaded),
                loaded_api: Arc::clone(&self.loaded_api),
                bridge: bridge.clone(),
                permissions: manifest.permissions.clone(),
                prefix: manifest.function_prefix.clone(),
                mod_index: start.identity.index,
                instance_id: start.identity.id,
                init: false,
                storage,
                extensions,
                in_hook: false,
                in_shutdown: false,
                in_audio_decide: false,
                audio_hook_registered: false,
                audio_hook_categories: std::collections::BTreeSet::new(),
                audio_clamp_warned: false,
                limits,
            },
        );
        store.limiter(|data| &mut data.limits);
        store.set_epoch_deadline(u64::MAX / 2);
        store.set_hostcall_fuel(match tier {
            TierKind::Gameplay => GAMEPLAY_HOSTCALL_FUEL,
            TierKind::Motion => MOTION_HOSTCALL_FUEL,
            TierKind::Visual => VISUAL_HOSTCALL_FUEL,
        });
        store.set_fuel(INIT_FUEL)?;
        let instance = bridge.drive(
            self,
            game.as_deref_mut(),
            pre.instance_pre().instantiate_async(&mut store),
        )?;
        let bindings = CodeModHost::new(&mut store, &instance)?;
        let call_function = instance
            .get_func(&mut store, "call-function")
            .map(|f| f.typed::<_, _>(&store))
            .transpose()?;
        let on_visual_tick = instance
            .get_func(&mut store, "on-visual-tick")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event = instance
            .get_func(&mut store, "on-event")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event_v02 = instance
            .get_func(&mut store, "on-event-v02")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event_v03 = instance
            .get_func(&mut store, "on-event-v03")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_pipboy_input = instance
            .get_func(&mut store, "on-pipboy-input")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event_v031 = instance
            .get_func(&mut store, "on-event-v031")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event_v04 = instance
            .get_func(&mut store, "on-event-v04")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_interop_call = instance
            .get_func(&mut store, "on-interop-call")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_pre_damage = instance
            .get_func(&mut store, "on-pre-damage")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_dialogue_choice = instance
            .get_func(&mut store, "on-dialogue-choice")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_hook = instance
            .get_func(&mut store, "on-hook")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_config = instance
            .get_func(&mut store, "on-config-changed")
            .map(|f| f.typed(&store))
            .transpose()?;
        let mod_index = start.identity.index;
        let game_loaded = instance
            .get_func(&mut store, "on-game-loaded")
            .map(|f| f.typed::<(), ()>(&store))
            .transpose()?;
        let tick = instance
            .get_func(&mut store, "on-tick")
            .map(|f| f.typed::<(), ()>(&store))
            .transpose()?;
        let eval_repl = instance
            .get_func(&mut store, "eval-repl")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_sounds_start = instance
            .get_func(&mut store, "on-sounds-start")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_audio_tick = instance
            .get_func(&mut store, "on-audio-tick")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_sounds_stop = instance
            .get_func(&mut store, "on-sounds-stop")
            .map(|f| f.typed(&store))
            .transpose()?;
        let (on_motion_prepare, on_pose_finalize) = if store.data().api >= ApiVersion::V04 {
            (
                instance
                    .get_func(&mut store, "on-motion-prepare")
                    .map(|f| f.typed(&store))
                    .transpose()
                    .map_err(|e| e.context("on-motion-prepare export signature"))?,
                instance
                    .get_func(&mut store, "on-pose-finalize")
                    .map(|f| f.typed(&store))
                    .transpose()
                    .map_err(|e| e.context("on-pose-finalize export signature"))?,
            )
        } else {
            (None, None)
        };
        store.data_mut().init = true;
        store.data().scope.begin();
        let outcome = {
            let frame = CallFrame::new(self, mod_index);
            bridge.drive(frame.host, game, async {
                if let Some(files) = start.scripts {
                    if let Err(message) = script_host::prepare(&instance, &mut store, files).await?
                    {
                        return Ok(Err(message));
                    }
                }
                if start.check_only {
                    return Ok(Ok(()));
                }
                bindings.call_init(&mut store).await
            })
        };
        store.data_mut().init = false;
        if let Some(state) = &mut store.data_mut().visual_state {
            state.end_call();
        }
        if let Err(message) = outcome? {
            bail!("guest init: {message}");
        }
        ensure!(
            call_function.is_some() || !self.registry.has_mod(mod_index),
            "guest registered functions without a call-function export"
        );
        ensure!(
            on_hook.is_some() || store.data().extensions.hooks == 0,
            "guest registered hooks without an on-hook export"
        );
        // Init succeeded: publish its staged scope changes. A store dropped
        // from here on without an explicit reason is a host-drop backstop.
        store.data().scope.commit();
        store.data_mut().scope.reason = ownership::RetireReason::Dropped;
        Ok(Tier {
            store,
            bindings,
            on_visual_tick,
            call_function,
            on_event,
            on_event_v02,
            on_event_v03,
            on_pipboy_input,
            on_event_v031,
            on_event_v04,
            on_interop_call,
            on_pre_damage,
            on_dialogue_choice,
            on_hook,
            on_config,
            game_loaded,
            tick,
            eval_repl,
            on_sounds_start,
            on_audio_tick,
            on_sounds_stop,
            on_motion_prepare,
            on_pose_finalize,
            motion_calls: 0,
        })
    }

    /// Replace a dev instance in its original load position, measuring exact
    /// wall-clock reload latency in milliseconds and updating DevTools telemetry.
    pub fn reload_in_game_timed(
        &mut self,
        package: &Package,
        game: &mut Game<'_>,
    ) -> Result<f64> {
        let start = Instant::now();
        match self.reload_in_game(package, game) {
            Ok(()) => {
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                if let Some(module) = self.mods.iter_mut().find(|m| m.id == package.manifest.id) {
                    module.telemetry.record_reload(elapsed_ms);
                }
                Ok(elapsed_ms)
            }
            Err(err) => {
                if let Some(module) = self.mods.iter_mut().find(|m| m.id == package.manifest.id) {
                    module.telemetry.record_fault(format!("{err:#}"));
                }
                Err(err)
            }
        }
    }

    /// Build a complete read-only Pillar 7 (`3G`) DevTools inspector snapshot:
    /// per-mod CPU µs & fuel telemetry, `LayeredModifierRegistry` layers,
    /// `OwnedHandleRegistry` counts, and `3D` `ModInterop` exports/subscriptions.
    pub fn devtools_snapshot(&self) -> crate::phase3g::DevToolsSnapshot {
        let mods = self
            .mods
            .iter()
            .map(|module| {
                let status = if let Some(reason) = &module.telemetry.fault_reason {
                    crate::phase3g::ModRuntimeStatus::Faulted(reason.clone())
                } else if module.gameplay.is_some() {
                    crate::phase3g::ModRuntimeStatus::Active
                } else {
                    crate::phase3g::ModRuntimeStatus::Faulted("stopped".into())
                };
                let storage_keys = module
                    .gameplay
                    .as_ref()
                    .map(|tier| tier.store.data().storage.len())
                    .or_else(|| self.saved.get(&module.id).map(|s| s.storage.len()))
                    .unwrap_or(0);
                crate::phase3g::PerModTelemetry {
                    mod_id: module.id.clone(),
                    name: module.name.clone(),
                    version: module.version.clone(),
                    api: module.api,
                    runtime: module.runtime,
                    status,
                    last_us: module.telemetry.last_us,
                    avg_us: module.telemetry.avg_us(),
                    peak_us: module.telemetry.peak_us,
                    last_fuel_used: module.telemetry.last_fuel_used,
                    frame_fuel_used: module.telemetry.display_frame_fuel(),
                    fuel_budget: FRAME_FUEL,
                    total_ticks: module.telemetry.total_ticks,
                    total_events: module.telemetry.total_events,
                    total_faults: module.telemetry.total_faults,
                    reloads: module.telemetry.reloads,
                    last_reload_ms: module.telemetry.last_reload_ms,
                    storage_keys,
                }
            })
            .collect();
        let scope = ownership::lock(&self.scope);
        let modifier_layers = scope.inspect_modifiers();
        let (handle_counts, total_handles) = scope.inspect_handles();
        let interop = scope.inspect_interop();
        crate::phase3g::DevToolsSnapshot {
            dev_mode: self.dev_mode,
            mods,
            modifier_layers,
            handle_counts,
            total_handles,
            interop,
        }
    }

    /// Evaluate a sandboxed Luau snippet in the DevTools REPL.
    ///
    /// Strictly gated to `self.dev_mode` (`--codemod-dev`), bounded by
    /// `REPL_FUEL_BUDGET` (`500_000` fuel) and `REPL_MAX_OUTPUT_BYTES` (`4096` B).
    pub fn eval_repl(
        &mut self,
        runtime: crate::phase3g::ReplRuntime,
        target_mod: Option<&str>,
        source: &str,
        mut game: Option<&mut Game<'_>>,
    ) -> std::result::Result<crate::phase3g::ReplResult, String> {
        use crate::phase3g::{
            truncate_repl_output, ReplResult, REPL_FUEL_BUDGET, REPL_MAX_SOURCE_BYTES,
        };
        if !self.dev_mode {
            return Err("REPL is disabled (launch with --codemod-dev to enable)".into());
        }
        if source.trim().is_empty() {
            return Err("REPL input is empty".into());
        }
        if source.len() > REPL_MAX_SOURCE_BYTES {
            return Err(format!(
                "REPL input exceeds {} byte limit",
                REPL_MAX_SOURCE_BYTES
            ));
        }

        // Targeted mod context: execute inside an active Luau mod's store.
        if let Some(target_id) = target_mod {
            let index = self
                .mods
                .iter()
                .position(|m| m.id == target_id)
                .ok_or_else(|| format!("mod '{target_id}' is not loaded"))?;
            if !matches!(
                self.mods[index].runtime,
                Runtime::Luau | Runtime::ScriptHost
            ) {
                return Err(format!(
                    "mod '{target_id}' uses {:?}, not {}",
                    self.mods[index].runtime,
                    runtime.label()
                ));
            }
            let Some(mut tier) = self.mods[index].gameplay.take() else {
                return Err(format!("mod '{target_id}' gameplay instance is not active"));
            };
            if tier.eval_repl.is_none() {
                self.mods[index].gameplay = Some(tier);
                return Err("bundled script host does not export eval-repl".into());
            }
            tier.set_time(self.time);
            let mut running = GameplayStore {
                frame: CallFrame::new(self, index),
                index,
                tier: Some(tier),
            };
            let tier = running.tier.as_mut().expect("running tier");
            let fuel_budget = REPL_FUEL_BUDGET;
            let start = Instant::now();
            let result = contain_host_panic(|| {
                tier.store.set_fuel(fuel_budget)?;
                let bridge = tier.store.data().bridge.clone();
                let func = tier
                    .eval_repl
                    .as_ref()
                    .context("eval-repl export missing")?;
                tier.store.data_mut().in_hook = false;
                tier.store.data_mut().in_shutdown = false;
                tier.store.data().scope.begin();
                let res = bridge.drive(
                    running.frame.host,
                    game.as_deref_mut(),
                    func.call_async(&mut tier.store, (source.to_owned(),)),
                )?;
                if res.0.is_ok() {
                    tier.store.data().scope.commit();
                } else {
                    tier.store.data().scope.rollback();
                }
                Ok(res.0)
            });
            let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0;
            let fuel_used = fuel_budget.saturating_sub(tier.store.get_fuel().unwrap_or(0));
            return match result {
                Ok(Ok(output)) => {
                    running.frame.host.mods[index].gameplay = running.tier.take();
                    Ok(ReplResult {
                        ok: true,
                        output: truncate_repl_output(output),
                        elapsed_us,
                        fuel_used,
                    })
                }
                Ok(Err(err_text)) => {
                    running.frame.host.mods[index].gameplay = running.tier.take();
                    Ok(ReplResult {
                        ok: false,
                        output: truncate_repl_output(err_text),
                        elapsed_us,
                        fuel_used,
                    })
                }
                Err(trap) => {
                    let msg = format!(
                        "REPL trapped (fuel budget {REPL_FUEL_BUDGET} / fault): {trap}"
                    );
                    running.frame.host.mods[index]
                        .telemetry
                        .record_fault(msg.clone());
                    drop(running);
                    self.purge_faulted_boxes(game);
                    Ok(ReplResult {
                        ok: false,
                        output: truncate_repl_output(msg),
                        elapsed_us,
                        fuel_used,
                    })
                }
            };
        }

        // Standalone isolated scratch sandbox (zero impact on loaded mods even on OOF trap).
        let _ = runtime;
        let component = script_host::component(self.script_engine)
            .map_err(|e| format!("failed to load {} REPL host: {e:#}", runtime.label()))?;
        let pre = self
            .script_linker_v04
            .instantiate_pre(&component)
            .map_err(|e| format!("failed to link {} REPL host: {e:#}", runtime.label()))?;
        let scratch_id = format!("__devtools_repl_{}", runtime.label().to_ascii_lowercase());
        let initial = initial_rngs(self.save_seed, &scratch_id, Runtime::ScriptHost, false);
        let rng = Arc::new(Mutex::new(initial.guest));
        let wasi_rng = initial
            .wasi
            .map_or_else(|| Arc::clone(&rng), |r| Arc::new(Mutex::new(r)));
        let wasi = wasi::State::new(
            &scratch_id,
            self.start_time,
            wasi_rng,
            initial.wasi_seed,
            None,
        );
        let total = Arc::new(MemoryBudget {
            used: AtomicUsize::new(0),
            cap: 32 * 1024 * 1024,
        });
        let bridge = Bridge::default();
        let mut store = Store::new(
            self.script_engine,
            Data {
                id: scratch_id.clone(),
                api: ApiVersion::V04,
                scope: ownership::TierScope::new(
                    Arc::new(Mutex::new(ScopeState::default())),
                    OwnerScope::new(
                        self.session,
                        scratch_id.as_str(),
                        InstanceGeneration(1),
                        TierKind::Gameplay,
                    ),
                ),
                time: self.time,
                wasi,
                visual_log: None,
                visual_state: None,
                visual_share: VisualShare::default(),
                motion: false,
                kernels: Default::default(),
                keys: None,
                rng,
                loaded: Arc::clone(&self.loaded),
                loaded_api: Arc::clone(&self.loaded_api),
                bridge: bridge.clone(),
                permissions: Default::default(),
                prefix: String::new(),
                mod_index: usize::MAX,
                instance_id: 0,
                init: true,
                storage: BTreeMap::new(),
                extensions: extensions::State::default(),
                in_hook: false,
                in_shutdown: false,
                in_audio_decide: false,
                audio_hook_registered: false,
                audio_hook_categories: std::collections::BTreeSet::new(),
                audio_clamp_warned: false,
                limits: Limits {
                    used: 0,
                    total,
                    reclaim: None,
                },
            },
        );
        store.limiter(|data| &mut data.limits);
        store.set_epoch_deadline(u64::MAX / 2);
        store.set_hostcall_fuel(GAMEPLAY_HOSTCALL_FUEL);
        store.set_fuel(INIT_FUEL).map_err(|e| e.to_string())?;
        let instance = bridge
            .drive(self, None, pre.instantiate_async(&mut store))
            .map_err(|e| format!("failed to instantiate {} REPL host: {e:#}", runtime.label()))?;
        let prep = bridge
            .drive(self, None, script_host::prepare(&instance, &mut store, &[]))
            .map_err(|e| format!("failed to prepare {} REPL host: {e:#}", runtime.label()))?;
        if let Err(err_text) = prep {
            return Err(format!("failed to prepare {} REPL host: {err_text}", runtime.label()));
        }

        let start = Instant::now();
        store
            .set_fuel(REPL_FUEL_BUDGET)
            .map_err(|e| e.to_string())?;
        let eval_res = contain_host_panic(|| {
            Ok(bridge.drive(
                self,
                None,
                script_host::eval_repl(&instance, &mut store, source),
            )?)
        });
        let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0;
        let fuel_used = REPL_FUEL_BUDGET.saturating_sub(store.get_fuel().unwrap_or(0));
        match eval_res {
            Ok(Ok(output)) => Ok(ReplResult {
                ok: true,
                output: truncate_repl_output(output),
                elapsed_us,
                fuel_used,
            }),
            Ok(Err(err_text)) => Ok(ReplResult {
                ok: false,
                output: truncate_repl_output(err_text),
                elapsed_us,
                fuel_used,
            }),
            Err(trap) => Ok(ReplResult {
                ok: false,
                output: truncate_repl_output(format!(
                    "REPL trapped (fuel limit {REPL_FUEL_BUDGET} exceeded): {trap}"
                )),
                elapsed_us,
                fuel_used,
            }),
        }
    }

    /// Replace a dev instance in its original load position. Preparation errors
    /// leave the previous instance running. A failed init leaves the saved data
    /// available for a retry, with no live registrations from either instance.
    pub fn reload_in_game(&mut self, package: &Package, game: &mut Game<'_>) -> Result<()> {
        self.purge_faulted_boxes(Some(game));
        let manifest = &package.manifest;
        for (dep_id, dep_req) in manifest.required_dependencies() {
            let loaded = self.loaded.read().unwrap();
            let valid = loaded
                .get(dep_id)
                .and_then(|version| Version::parse(version).ok())
                .is_some_and(|version| dep_req.matches(&version));
            ensure!(valid, "requirement {dep_id} {dep_req} did not load");
        }
        let ini = self.config_home.as_deref().map(crate::config::overrides).unwrap_or_default();
        let source = script_host::PackageSource::read(package, None)?;
        self.load_impl(
            manifest,
            source.borrow(),
            Some(game),
            extensions::State::from_package(package, &ini)?,
            true,
            |engine| TICKERS.acquire(engine),
        )
    }

    /// Reconcile a live plan without restarting guests that remain enabled.
    /// Returns `None` if preserving existing store indices would change the plan order;
    /// the caller must defer that selection until a normal game load.
    pub fn sync_plan_in_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        game: &mut Game<'_>,
    ) -> Option<BTreeMap<String, String>> {
        let desired: std::collections::BTreeSet<_> = plan.order.iter().cloned().collect();
        let mut projected: Vec<_> = self.mods.iter().filter(|m| desired.contains(&m.id)).map(|m| m.id.clone()).collect();
        for id in &plan.order {
            if !projected.contains(id) {
                projected.push(id.clone());
            }
        }
        if projected != plan.order {
            return None;
        }
        let removed: Vec<_> = self.mods.iter().rev().filter(|m| m.gameplay.is_some() && !desired.contains(&m.id)).map(|m| m.id.clone()).collect();
        for id in removed {
            let _ = self.unload_in_game(&id, game);
        }
        let added: Vec<_> = plan.order.iter().filter(|id| !self.gameplay_active(id)).cloned().collect();
        let selected = Plan { order: added.clone(), disabled: BTreeMap::new(), warnings: Vec::new() };
        let failed = self.load_plan_in_game(discovery, &selected, vfs, game);
        self.deliver_late_game_loaded(&added, &failed, game);
        Some(failed)
    }

    /// Stop every guest and load `plan` from `discovery` again, in the plan's own order
    /// (developer mode's refresh, #8186): changes of order, replaced packages and new ones
    /// apply. Saved storage and each mod's instance generation carry on. Returns the mods
    /// that failed to load; the others run.
    pub fn restart_plan_in_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        game: &mut Game<'_>,
    ) -> BTreeMap<String, String> {
        self.saved = self.retire_all_in_game(game);
        self.mods.clear();
        self.registry = Registry::default();
        let failed = self.load_plan_in_game(discovery, plan, vfs, game);
        self.deliver_late_game_loaded(&plan.order, &failed, game);
        failed
    }

    /// The game-loaded notification for mods that started during a running game.
    fn deliver_late_game_loaded(
        &mut self,
        ids: &[String],
        failed: &BTreeMap<String, String>,
        game: &mut Game<'_>,
    ) {
        for id in ids.iter().filter(|id| !failed.contains_key(*id)) {
            if self.mods.iter().find(|m| m.id == *id).and_then(|m| m.gameplay.as_ref())
                .is_some_and(|tier| GuestCall::GameLoaded.is_exported(tier))
            {
                let _ = self.lifecycle_call(id, Some(game), GuestCall::GameLoaded);
            }
            self.deliver_game_loaded_to(game, id);
        }
    }

    /// Deliver the restored game's lifecycle notification in load order.
    pub fn game_loaded(&mut self, game: &mut Game<'_>) {
        self.run_stage(game, || GuestCall::GameLoaded);
    }

    /// Deliver the gameplay tick after the VM has finished its frame.
    /// Deliver one Phase 2B (`events-v02`) event to subscribed API 0.2 mods.
    pub fn dispatch_event_v02(
        &mut self,
        game: Option<&mut Game<'_>>,
        event: crate::phase2b::EventV02,
    ) {
        if !self.call_stack.is_empty() {
            return;
        }
        let kind_bit = event.kind().bit();
        let target_mod_id = match &event {
            crate::phase2b::EventV02::InputAction { owner_mod_id, .. }
            | crate::phase2b::EventV02::RadialSelect { owner_mod_id, .. }
            | crate::phase2b::EventV02::CustomActivate { owner_mod_id, .. }
            | crate::phase2b::EventV02::TerminalChoice { owner_mod_id, .. }
            | crate::phase2b::EventV02::EffectTick { owner_mod_id, .. }
            | crate::phase2b::EventV02::EffectEnd { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleImpact { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleAiArrived { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleJointBroken { owner_mod_id, .. } => owner_mod_id.clone(),
            _ => None,
        };
        let wit_event = v02::to_wit_event_v02(&event);
        let mut game = game;
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event_v02.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V02 || !data.permissions.contains("events") {
                continue;
            }
            if let Some(ref owner_mod) = target_mod_id {
                if &data.id != owner_mod {
                    continue;
                }
            }
            if (data.extensions.events_v02_mask & kind_bit) == 0 {
                continue;
            }
            let _ = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::EventV02(wit_event.clone()),
            );
        }
    }

    /// Deliver one API 0.3 (`events-v03`) event to subscribed API 0.3 mods.
    pub fn dispatch_event_v03(
        &mut self,
        game: Option<&mut Game<'_>>,
        event: crate::phase3a::EventV03,
    ) {
        if !self.call_stack.is_empty() {
            return;
        }
        let kind = event.kind();
        if kind.is_network() && ownership::lock(&self.scope).phase3a().is_none() {
            return;
        }
        let kind_bit = kind.bit();
        let is_interop_topic = matches!(event, crate::phase3a::EventV03::InteropTopic { .. });
        let target_mod_id = event.target_mod_id().map(str::to_owned);
        let wit_event = v03::to_wit_event_v03(&event);
        let mut game = game;
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event_v03.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V03 || !data.permissions.contains("events") {
                continue;
            }
            let is_ui_menu = matches!(event, crate::phase3a::EventV03::UiMenu(_));
            let is_world_sim = matches!(
                event,
                crate::phase3a::EventV03::SimAgentTick(_)
                    | crate::phase3a::EventV03::SimAgentMaterialized(_)
                    | crate::phase3a::EventV03::SimAgentDematerialized(_)
            );
            if kind.is_network() && !data.permissions.contains("net.sync") {
                continue;
            }
            if is_interop_topic && !data.permissions.contains("interop.call") {
                continue;
            }
            if is_ui_menu && !data.permissions.contains("ui.menus") {
                continue;
            }
            if is_world_sim && !data.permissions.contains("world.sim") {
                continue;
            }
            if let Some(ref owner_mod) = target_mod_id {
                if &data.id != owner_mod {
                    continue;
                }
            }
            if (data.extensions.events_v03_mask & kind_bit) == 0 {
                continue;
            }
            let _ = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::EventV03(wit_event.clone()),
            );
        }
    }

    /// Deliver one API 0.3.1 (`events-v031`) event to its owning subscribed API 0.3.1 mod.
    pub fn dispatch_event_v031(
        &mut self,
        game: Option<&mut Game<'_>>,
        event: crate::phase3_1_world::ExtensionEvent,
    ) {
        if !self.call_stack.is_empty() {
            return;
        }
        let kind_bit = event.kind().bit();
        let owner_mod = event.owner_mod_id();
        let mut game = game;
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event_v031.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V031 || !data.permissions.contains("events") {
                continue;
            }
            if data.id != owner_mod {
                continue;
            }
            if (data.extensions.events_v031_mask & kind_bit) == 0 {
                continue;
            }
            let _ = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::EventV031(v031::to_wit_event_v031(&event)),
            );
        }
    }

    /// Capture is the subscription. Never deliver an edge to a replacement generation.
    pub fn pipboy_input(&mut self, game: &mut Game<'_>, owner: &crate::modifiers::OwnerScope, action: &str) {
        if !self.call_stack.is_empty() { return; }
        if let Some(index) = self.mods.iter().position(|m| m.gameplay.as_ref().is_some_and(|tier| {
            let data = tier.store.data();
            tier.on_pipboy_input.is_some() && data.api >= ApiVersion::V031
                && data.permissions.contains("events") && data.scope.owner == *owner
        })) {
            let _ = self.run_gameplay(index, Some(game), GuestCall::PipboyInput(action.to_owned()));
        }
    }

    /// Deliver an API 0.4 extension event (`events-v04`) to its subscribed owning mod.
    pub fn dispatch_event_v04(
        &mut self,
        event: crate::phase4b::EventV04,
        game: Option<&mut Game<'_>>,
    ) {
        if !self.call_stack.is_empty() {
            return;
        }
        let kind_bit = event.kind().bit();
        let owner_mod = event.owner_mod_id();
        let mut game = game;
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event_v04.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V04 || !data.permissions.contains("events") {
                continue;
            }
            if data.id != owner_mod {
                continue;
            }
            if (data.extensions.events_v04_mask & kind_bit) == 0 {
                continue;
            }
            let _ = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::EventV04(v04::to_wit_event_v04(&event)),
            );
        }
    }

    /// Drain committed interop pub-sub topic deliveries and deliver each to its
    /// subscribed API 0.3 mod (`events` + `interop.call`).
    pub fn drain_interop_topic_events(&mut self, mut game: Option<&mut Game<'_>>) {
        if !self.call_stack.is_empty() {
            return;
        }
        let deliveries = ownership::lock(&self.scope).drain_interop_topics();
        for delivery in deliveries {
            let still_subscribed = ownership::lock(&self.scope).interop().is_subscribed(
                &delivery.subscriber_mod_id,
                &delivery.publisher_mod_id,
                &delivery.topic,
            );
            if !still_subscribed {
                continue;
            }
            self.dispatch_event_v03(
                game.as_deref_mut(),
                crate::phase3a::EventV03::InteropTopic {
                    subscriber_mod_id: delivery.subscriber_mod_id,
                    publisher_mod_id: delivery.publisher_mod_id,
                    topic: delivery.topic,
                    payload: delivery.payload,
                },
            );
        }
    }

    /// Drain queued Phase 2B events from the attached [`crate::phase2b::Phase2bHost`]
    /// and radial-select events from [`crate::phase2b1::Phase2b1Host`] and deliver
    /// each to subscribed API 0.2 mods.
    pub fn drain_phase2b_events(&mut self, mut game: Option<&mut Game<'_>>) {
        let events = ownership::lock(&self.scope)
            .phase2b()
            .map(|host| host.drain_events())
            .unwrap_or_default();
        for event in events {
            self.dispatch_event_v02(game.as_deref_mut(), event);
        }
        let radial_events = ownership::lock(&self.scope)
            .phase2b1()
            .map(|host| host.drain_radial_events())
            .unwrap_or_default();
        for (owner_mod_id, handle, entry_id) in radial_events {
            self.dispatch_event_v02(
                game.as_deref_mut(),
                crate::phase2b::EventV02::RadialSelect {
                    owner_mod_id: Some(owner_mod_id),
                    handle,
                    entry_id,
                },
            );
        }
    }

    /// Whether any loaded API 0.2 mod is currently subscribed to `on-pre-damage`.
    pub fn has_pre_damage_subscribers(&self) -> bool {
        self.mods.iter().any(|m| {
            m.gameplay.as_ref().is_some_and(|tier| {
                tier.on_pre_damage.is_some()
                    && tier.store.data().api >= ApiVersion::V02
                    && tier.store.data().permissions.contains("combat.write")
                    && tier.store.data().extensions.pre_damage_subscribed
            })
        })
    }

    /// Run `on-pre-damage` across all subscribed API 0.2 mods in deterministic
    /// ascending mod load order and fold their decisions.
    ///
    /// Returns `None` when zero mods subscribe or when called re-entrantly (e.g.
    /// from reflected damage or nested combat calls), leaving vanilla damage
    /// completely untouched.
    pub fn run_pre_damage(
        &mut self,
        mut game: Option<&mut Game<'_>>,
        event: &crate::phase2b1::PreDamageEvent,
    ) -> Option<crate::phase2b1::FoldedDamageDecision> {
        if !self.call_stack.is_empty() || !self.has_pre_damage_subscribers() {
            return None;
        }
        let wit_event = v02::to_wit_pre_damage_event(event);
        let mut decisions = Vec::new();
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_pre_damage.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V02
                || !data.permissions.contains("combat.write")
                || !data.extensions.pre_damage_subscribed
            {
                continue;
            }
            if let Ok((bridge::GuestOutput::PreDamage(decision), _)) = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::PreDamage(wit_event),
            ) {
                decisions.push(v02::from_wit_damage_decision(decision));
            }
        }
        if decisions.is_empty() {
            return None;
        }
        Some(crate::phase2b1::fold_damage_decisions(
            event.base_damage,
            decisions,
        ))
    }

    /// Invoke `on-dialogue-choice` on the owning API 0.2 mod for a programmatic
    /// dialogue tree. Returns `None` if the mod is absent, lacks `dialogue.write`,
    /// does not export `on-dialogue-choice`, or traps.
    pub fn run_dialogue_choice(
        &mut self,
        owner_mod_id: &str,
        game: Option<&mut Game<'_>>,
        event: &crate::phase2c::DialogueChoiceEvent,
    ) -> Option<crate::phase2c::DialogueResponse> {
        if !self.call_stack.is_empty() {
            return None;
        }
        let index = self.mods.iter().position(|m| m.id == owner_mod_id)?;
        let tier = self.mods[index].gameplay.as_ref()?;
        tier.on_dialogue_choice?;
        let data = tier.store.data();
        if data.api < ApiVersion::V02 || !data.permissions.contains("dialogue.write") {
            return None;
        }
        let wit_event = v02::to_wit_dialogue_choice_event(event);
        match self.run_gameplay(
            index,
            game,
            GuestCall::DialogueChoice(wit_event),
        ) {
            Ok((bridge::GuestOutput::DialogueChoice(resp), _)) => {
                let domain = v02::from_wit_dialogue_response(resp);
                if crate::phase2c::validate_dialogue_response(&domain).is_ok() {
                    Some(domain)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn gameplay_frame(&mut self, game: &mut Game<'_>) {
        self.run_stage(game, || GuestCall::Tick);
        self.drain_interop_topic_events(Some(game));
    }

    fn run_stage(&mut self, game: &mut Game<'_>, call: impl Fn() -> GuestCall<'static>) {
        self.purge_faulted_boxes(Some(game));
        for index in 0..self.mods.len() {
            let Some(tier) = &self.mods[index].gameplay else {
                continue;
            };
            let call = call();
            if call.is_exported(tier) {
                let _ = self.run_gameplay(index, Some(game), call);
            }
        }
    }

    pub fn frame_times(&self) -> impl Iterator<Item = (&str, Duration)> {
        self.mods
            .iter()
            .map(|module| (module.id.as_str(), module.frame_time))
    }

    pub fn last_frame_times(&self) -> impl Iterator<Item = (&str, Duration)> {
        self.mods
            .iter()
            .map(|module| (module.id.as_str(), module.last_frame_time))
    }

    /// Drain finished transient Phase 2A handles (one-shot sounds, expired decals)
    /// reported by the engine adapter so per-mod handle quotas stay recycled.
    pub fn drain_finished_phase2a_handles(&self) -> usize {
        ownership::lock(&self.scope).drain_finished_phase2a_handles()
    }

    pub fn begin_frame(&mut self, time: GameTime) {
        self.drain_finished_phase2a_handles();
        ownership::lock(&self.scope).reset_frame_sound_rate();
        if time.frame != self.time.frame {
            for module in &mut self.mods {
                module.frame_fuel = FRAME_FUEL;
                module.telemetry.begin_frame();
                if self.engine_frame.is_none() {
                    module.last_frame_time = std::mem::take(&mut module.frame_time);
                }
            }
        }
        self.time = time;
    }

    /// The engine samples host time once per render frame. The game's inline
    /// stages still update simulation time and reset their own fuel budget.
    pub fn begin_engine_frame(&mut self, time: GameTime, frame: u32) {
        self.drain_finished_phase2a_handles();
        if self.engine_frame != Some(frame) {
            for module in &mut self.mods {
                module.last_frame_time = std::mem::take(&mut module.frame_time);
            }
            self.engine_frame = Some(frame);
        }
        self.begin_frame(time);
    }

    pub fn gameplay_active(&self, id: &str) -> bool {
        self.loaded.read().unwrap().contains_key(id)
    }

    /// Lets every visual tick run without its wall-clock limit ([`VISUAL_EPOCHS`]), for a
    /// test in another crate that checks something other than time: the epoch is the one
    /// engine's every parallel test advances, so a busy machine stops the tick (#7120, #7906).
    #[cfg(any(test, feature = "test-support"))]
    pub fn lift_visual_time_limit(&mut self) {
        self.visual_epochs = u64::MAX / 2;
    }

    /// Lets every audio-decide pass run without its wall-clock limit ([`AUDIO_EPOCHS`]),
    /// for a test in another crate that checks something other than time: as with
    /// [`Host::lift_visual_time_limit`], every parallel test advances the one engine's
    /// epoch, so a busy runner stopped a test mod's `on-sounds-start` and the test read
    /// its sound unchanged (`voice::tests` in nvf-play, #8394).
    #[cfg(any(test, feature = "test-support"))]
    pub fn lift_audio_time_limit(&mut self) {
        self.audio_epochs = u64::MAX / 2;
    }

    #[cfg(test)]
    pub(crate) fn disable_audio_epoch_limit(&mut self) {
        self.audio_epochs = u64::MAX / 2;
    }

    #[cfg(test)]
    pub(crate) fn set_audio_epoch_gate(&mut self, gate: Option<Arc<AtomicBool>>) {
        self.audio_epoch_gate = gate;
    }

    pub fn visual_active(&self, id: &str) -> bool {
        self.mods
            .iter()
            .any(|m| m.id == id && m.visual.lock().unwrap().is_some())
    }

    pub fn random_state(&self, id: &str) -> Option<RandomState> {
        let store = &self
            .mods
            .iter()
            .find(|m| m.id == id)?
            .gameplay
            .as_ref()?
            .store;
        Some(store.data().rng.lock().unwrap().clone())
    }

    pub fn restore_random(&mut self, id: &str, state: RandomState) -> bool {
        let Some(store) = self
            .mods
            .iter_mut()
            .find(|m| m.id == id)
            .and_then(|m| m.gameplay.as_mut())
            .map(|tier| &mut tier.store)
        else {
            return false;
        };
        *store.data().rng.lock().unwrap() = state;
        true
    }

    pub fn config_changed(&mut self, id: &str, key: &str) -> Result<Option<u64>> {
        self.lifecycle_call(id, None, GuestCall::Config(key))
    }

    pub fn config_changed_in_game(
        &mut self,
        id: &str,
        key: &str,
        game: &mut Game<'_>,
    ) -> Result<Option<u64>> {
        self.lifecycle_call(id, Some(game), GuestCall::Config(key))
    }

    pub fn shutdown(&mut self) {
        self.shutdown_impl(None);
    }

    pub fn shutdown_in_game(&mut self, game: &mut Game<'_>) {
        self.shutdown_impl(Some(game));
    }

    fn shutdown_impl(&mut self, mut game: Option<&mut Game<'_>>) {
        self.purge_faulted_boxes(game.as_deref_mut());
        for i in 0..self.mods.len() {
            let id = self.mods[i].id.clone();
            let _ = self.lifecycle_call(&id, game.as_deref_mut(), GuestCall::Shutdown);
        }
        self.saved = self.snapshot();
        for module in &self.mods {
            module.retire(RetireReason::Shutdown);
        }
        self.mods.clear();
        self.registry = Registry::default();
        self.ticker = None;
        self.loaded.write().unwrap().clear();
        self.loaded_api.write().unwrap().clear();
    }

    fn lifecycle_call(
        &mut self,
        id: &str,
        mut game: Option<&mut Game<'_>>,
        call: GuestCall<'_>,
    ) -> Result<Option<u64>> {
        self.purge_faulted_boxes(game.as_deref_mut());
        let Some(index) = self
            .mods
            .iter()
            .position(|m| m.id == id && m.gameplay.is_some())
        else {
            return Ok(None);
        };
        let (_, used) = self.run_gameplay(index, game, call)?;
        Ok(Some(used))
    }

    pub fn function_signature<'a>(
        &'a self,
        game: &Game<'_>,
        name: &str,
    ) -> Option<(&'a str, &'a fnv_game::functions::codemod::Signature)> {
        let fnv_game::functions::Kind::CodeMod { mod_index, sig, .. } =
            self.registry.by_name(&game.data.table, name)?
        else {
            return None;
        };
        Some((&self.mods.get(mod_index)?.id, self.registry.signature(sig)?))
    }

    /// Invoke the game's named function registry using VM values.
    pub fn call_function(
        &mut self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, GuestError> {
        self.purge_faulted_boxes(Some(game));
        let kind = self.registry.by_name(&game.data.table, name);
        if !matches!(kind, Some(fnv_game::functions::Kind::CodeMod { .. }))
            && capability(&game.data.table, name) != Capability::Gameplay
        {
            return Err(GuestError::new(
                types::ErrorCode::Denied,
                format!("{name} is outside the gameplay capability"),
            ));
        }
        let Some(kind) = kind else {
            return match game.invoke_gameplay_extender(name, ctx, &args) {
                Some(result) => result.map_err(GuestError::from),
                None => Err(GuestError::new(
                    types::ErrorCode::NotFound,
                    format!("unknown gameplay function {name}"),
                )),
            };
        };
        game.invoke_named(name, kind, ctx, args, |game, index, id, sig, ctx, args| {
            self.call_mod_function(game, index, id, sig, ctx, args)
        })
    }

    fn call_mod_function(
        &mut self,
        game: &mut Game<'_>,
        index: usize,
        id: u32,
        sig: SignatureId,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, GuestError> {
        if self.call_stack.len() >= 8 || self.call_stack.contains(&index) {
            return Err(GuestError::new(
                types::ErrorCode::Denied,
                "code-mod function re-entry denied",
            ));
        }
        let signature = self
            .registry
            .signature(sig)
            .cloned()
            .ok_or_else(|| GuestError::from("function signature missing".to_string()))?;
        signature
            .check_args(&args)
            .map_err(|message| GuestError::new(types::ErrorCode::InvalidArg, message))?;
        let args = args
            .into_iter()
            .zip(&signature.params)
            .map(|(value, param)| bridge::to_wit(value, param.kind))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let context = nvforever::api::script::CallCtx {
            calling_ref: ctx.on.map(|r| r.0),
            self_ref: ctx.self_ref.map(|r| r.0),
            unit: ctx.unit.to_string(),
        };
        let (returned, _) = self
            .run_gameplay(
                index,
                Some(game),
                GuestCall::Function {
                    id,
                    args: &args,
                    context: &context,
                },
            )
            .map_err(|err| GuestError::from(err.to_string()))?;
        let bridge::GuestOutput::Function(value) = returned else {
            unreachable!("function result");
        };
        let value = bridge::from_wit(value.map_err(GuestError::from)?);
        if !signature.returns.accepts(&value) {
            return Err(GuestError::new(
                types::ErrorCode::WrongType,
                "code-mod return value does not match its signature",
            ));
        }
        Ok(value)
    }

    fn purge_faulted_boxes(&mut self, game: Option<&mut Game<'_>>) {
        if let Some(game) = game {
            for identity in self.pending_box_purges.drain(..) {
                game.code_mod_purge_boxes(identity.id);
            }
        }
    }

    /// Synchronous re-entrant cross-mod RPC (`mod-interop.call-mod`).
    /// Enforces call-stack cycle rejection, max depth (`<= 8`), fuel carving,
    /// and transactional rollback / trap containment on the callee.
    pub(super) fn invoke_interop_call(
        &mut self,
        caller_mod_id: String,
        target_mod_id: String,
        fn_name: String,
        payload: Vec<u8>,
        callee_fuel_budget: u64,
        game: Option<&mut Game<'_>>,
    ) -> (std::result::Result<Vec<u8>, types::Error>, u64) {
        if caller_mod_id == target_mod_id {
            return (
                Err(gameplay::error(
                    ErrorCode::Denied,
                    "interop call-mod cannot call itself",
                )),
                0,
            );
        }
        if self.interop_call_stack.len() >= crate::phase3d::MAX_INTEROP_CALL_DEPTH {
            return (
                Err(gameplay::error(
                    ErrorCode::Denied,
                    format!(
                        "interop call depth limit ({}) exceeded",
                        crate::phase3d::MAX_INTEROP_CALL_DEPTH
                    ),
                )),
                0,
            );
        }
        if self.interop_root_caller.as_deref() == Some(target_mod_id.as_str())
            || self.interop_call_stack.iter().any(|id| id == &target_mod_id)
        {
            return (
                Err(gameplay::error(
                    ErrorCode::Denied,
                    format!("interop call cycle detected involving {target_mod_id:?}"),
                )),
                0,
            );
        }
        let Some(target_index) = self.mods.iter().position(|m| m.id == target_mod_id) else {
            return (
                Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("target mod {target_mod_id:?} is not loaded"),
                )),
                0,
            );
        };
        if self.call_stack.contains(&target_index) {
            return (
                Err(gameplay::error(
                    ErrorCode::Denied,
                    format!("interop call cycle detected involving {target_mod_id:?}"),
                )),
                0,
            );
        }
        let has_export = ownership::lock(&self.scope)
            .interop()
            .has_export(&target_mod_id, &fn_name);
        if !has_export {
            return (
                Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("mod {target_mod_id:?} does not export {fn_name:?}"),
                )),
                0,
            );
        }
        let Some(tier_ref) = self.mods[target_index].gameplay.as_ref() else {
            return (
                Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("target mod {target_mod_id:?} gameplay store is unavailable"),
                )),
                0,
            );
        };
        if tier_ref.store.data().api < ApiVersion::V03 || tier_ref.on_interop_call.is_none() {
            return (
                Err(gameplay::error(
                    ErrorCode::NotFound,
                    format!("target mod {target_mod_id:?} does not export on-interop-call"),
                )),
                0,
            );
        }
        if !tier_ref.store.data().permissions.contains("interop.export") {
            return (
                Err(gameplay::error(
                    ErrorCode::Denied,
                    format!("target mod {target_mod_id:?} lacks interop.export permission"),
                )),
                0,
            );
        }
        let set_root = if self.interop_call_stack.is_empty() {
            self.interop_root_caller = Some(caller_mod_id.clone());
            true
        } else {
            false
        };
        self.interop_call_stack.push(target_mod_id.clone());
        let outcome = self.run_interop_callee(
            target_index,
            game,
            GuestCall::InteropCall {
                caller_mod_id,
                fn_name,
                payload,
            },
            callee_fuel_budget,
        );
        self.interop_call_stack.pop();
        if set_root {
            self.interop_root_caller = None;
        }
        outcome
    }

    fn run_interop_callee(
        &mut self,
        index: usize,
        mut game: Option<&mut Game<'_>>,
        call: GuestCall<'_>,
        budget: u64,
    ) -> (std::result::Result<Vec<u8>, types::Error>, u64) {
        let Some(mut tier) = self.mods[index].gameplay.take() else {
            return (
                Err(gameplay::error(
                    ErrorCode::NotFound,
                    "callee gameplay instance is unavailable",
                )),
                0,
            );
        };
        tier.set_time(self.time);
        let mut running = GameplayStore {
            frame: CallFrame::new(self, index),
            index,
            tier: Some(tier),
        };
        let tier = running.tier.as_mut().expect("running tier");
        let start = Instant::now();
        let result = contain_host_panic(|| {
            tier.store.set_fuel(budget)?;
            ensure!(budget != 0, "interop callee fuel exhausted");
            let bridge = tier.store.data().bridge.clone();
            tier.store.data_mut().in_hook = false;
            tier.store.data_mut().in_shutdown = false;
            tier.store.data().scope.begin();
            let output = bridge.drive(running.frame.host, game.as_deref_mut(), call.run(tier))?;
            Ok(output)
        });
        let used = budget.saturating_sub(tier.store.get_fuel().unwrap_or(0));
        let elapsed = start.elapsed();
        let module = &mut running.frame.host.mods[index];
        module.frame_fuel = module.frame_fuel.saturating_sub(used);
        module.frame_time += elapsed;
        module
            .telemetry
            .record_call(elapsed.as_secs_f64() * 1_000_000.0, used, false, false);
        match result {
            Ok(bridge::GuestOutput::InteropCall(Ok(bytes))) => {
                if let Err(msg) =
                    crate::phase3d::validate_interop_payload("call-mod return", &bytes)
                {
                    tier.store.data().scope.rollback();
                    module.gameplay = running.tier.take();
                    return (Err(gameplay::error(ErrorCode::Failed, msg)), used);
                }
                tier.store.data().scope.commit();
                module.gameplay = running.tier.take();
                (Ok(bytes), used)
            }
            Ok(bridge::GuestOutput::InteropCall(Err(guest_err))) => {
                tier.store.data().scope.rollback();
                module.gameplay = running.tier.take();
                (Err(guest_err), used)
            }
            Ok(_) => {
                tier.store.data().scope.rollback();
                module.gameplay = running.tier.take();
                (
                    Err(gameplay::error(
                        ErrorCode::Failed,
                        "unexpected output from on-interop-call",
                    )),
                    used,
                )
            }
            Err(e) => {
                module.telemetry.record_fault(format!("{e:?}"));
                tracing::error!(
                    "codemod[{}]: interop callee stopped after {used} fuel: {e:?}",
                    module.id
                );
                let message = game.as_ref().map(|_| {
                    format!("Code mod {} stopped. See the log.", module.name)
                });
                drop(running);
                self.purge_faulted_boxes(game.as_deref_mut());
                if let (Some(game), Some(message)) = (game, message) {
                    game.code_mod_show_message(message);
                }
                (
                    Err(gameplay::error(
                        ErrorCode::Failed,
                        format!("interop callee trapped: {e}"),
                    )),
                    used,
                )
            }
        }
    }

    fn run_gameplay(
        &mut self,
        index: usize,
        mut game: Option<&mut Game<'_>>,
        call: GuestCall<'_>,
    ) -> Result<(bridge::GuestOutput, u64)> {
        let module = &mut self.mods[index];
        let mut tier = module
            .gameplay
            .take()
            .context("gameplay instance is unavailable")?;
        let budget = CALL_FUEL.min(module.frame_fuel);
        tier.set_time(self.time);
        let mut running = GameplayStore {
            frame: CallFrame::new(self, index),
            index,
            tier: Some(tier),
        };
        let tier = running.tier.as_mut().expect("running tier");
        let is_tick = matches!(
            call,
            GuestCall::Tick | GuestCall::Event(nvforever::api::events::Event::Tick(_))
        );
        let is_event = !is_tick
            && matches!(
                call,
                GuestCall::Event(_)
                    | GuestCall::EventV02(_)
                    | GuestCall::EventV03(_)
                    | GuestCall::PipboyInput(_)
                    | GuestCall::EventV031(_)
            );
        let start = Instant::now();
        let result = contain_host_panic(|| {
            tier.store.set_fuel(budget)?;
            ensure!(budget != 0, "gameplay frame fuel exhausted");
            let bridge = tier.store.data().bridge.clone();
            tier.store.data_mut().in_hook = matches!(call, GuestCall::Hook(..));
            tier.store.data_mut().in_shutdown = matches!(call, GuestCall::Shutdown);
            tier.store.data().scope.begin();
            let result = bridge.drive(running.frame.host, game.as_deref_mut(), call.run(tier));
            tier.store.data_mut().in_hook = false;
            tier.store.data_mut().in_shutdown = false;
            let result = result?;
            tier.store.data().scope.commit();
            Ok(result)
        });
        let used = budget - tier.store.get_fuel()?;
        let elapsed = start.elapsed();
        let module = &mut running.frame.host.mods[index];
        module.frame_fuel -= used;
        module.frame_time += elapsed;
        module.telemetry.record_call(
            elapsed.as_secs_f64() * 1_000_000.0,
            used,
            is_tick,
            is_event,
        );
        match result {
            Ok(value) => {
                module.gameplay = running.tier.take();
                Ok((value, used))
            }
            Err(e) => {
                module.telemetry.record_fault(format!("{e:?}"));
                tracing::error!(
                    "codemod[{}]: gameplay stopped after {used} fuel: {e:?}",
                    module.id
                );
                let message = game.as_ref().map(|_| {
                    format!("Code mod {} stopped. See the log.", module.name)
                });
                drop(running);
                self.purge_faulted_boxes(game.as_deref_mut());
                if let (Some(game), Some(message)) = (game, message) {
                    game.code_mod_show_message(message);
                }
                Err(e)
            }
        }
    }

    pub fn visual_frame(&mut self, dt: f32, budget: Duration) -> Result<()> {
        let start = Instant::now();
        self.visual_frame_with_clock(dt, budget, || start.elapsed());
        Ok(())
    }

    fn visual_frame_with_clock(
        &mut self,
        dt: f32,
        budget: Duration,
        mut elapsed: impl FnMut() -> Duration,
    ) {
        let Some(ticker) = &self.ticker else { return };
        let count = self.mods.len();
        if count == 0 {
            return;
        }
        let first = self.visual_start;
        self.visual_start = (first + 1) % count;
        for offset in 0..count {
            let module = &self.mods[(first + offset) % count];
            let mut visual = module.visual.lock().unwrap();
            let Some(tier) = visual.as_mut() else {
                continue;
            };
            if budget.saturating_sub(elapsed()) < EPOCH_PERIOD * VISUAL_TARGET_EPOCHS as u32 {
                break;
            }
            tier.set_time(self.time);
            tier.store.data().scope.begin();
            let result = {
                let _epoch = ticker.enter();
                let epochs = self.visual_epochs;
                contain_host_panic(|| Ok(tier.call_visual(dt, epochs)?))
            };
            match result {
                Ok(()) => tier.store.data().scope.commit(),
                Err(e) => {
                    tracing::error!("codemod[{}]: visual tier stopped: {e:?}", module.id);
                    // Rolls back the staged call, then retires the visual scope only.
                    tier.store.data().scope.retire(RetireReason::VisualFault);
                    *visual = None;
                }
            }
        }
    }

    /// Whether any active loaded API 0.3.1 mod has `audio.control` permission and is not faulted.
    pub fn has_audio_control_mods(&self) -> bool {
        self.mods.iter().any(|m| {
            !m.audio_faulted
                && m.api >= ApiVersion::V031
                && m.gameplay
                    .as_ref()
                    .is_some_and(|t| t.store.data().permissions.contains("audio.control"))
        })
    }

    /// Execute Code Mods 0.3.1 `AudioDecideSet` pass in deterministic load order:
    /// 1. Batched `on-sounds-start(items)` once per frame per subscribed mod (chained).
    /// 2. Batched `on-sounds-stop(ids)` once per frame.
    /// 3. `on-audio-tick(dt)` once per frame.
    ///
    /// Runs on the gameplay store that registered the hook, bounded by the dedicated
    /// per-mod cooperative epoch budget (`AUDIO_EPOCHS`).
    pub fn run_audio_decide(
        &mut self,
        dt: f32,
        mut started: Vec<crate::phase3_1_audio::SoundStartItem>,
        stopped: Vec<u64>,
    ) -> Vec<(u64, crate::phase3_1_audio::AudioDecision)> {
        if !self.call_stack.is_empty() || !self.has_audio_control_mods() {
            return Vec::new();
        }
        let Some(ticker) = &self.ticker else {
            return Vec::new();
        };
        let mut modified_ids = std::collections::BTreeSet::new();
        let mod_count = self.mods.len();
        for index in 0..mod_count {
            if self.mods[index].audio_faulted || self.mods[index].api < ApiVersion::V031 {
                continue;
            }
            let mod_id = self.mods[index].id.clone();
            let has_perm = self.mods[index]
                .gameplay
                .as_ref()
                .is_some_and(|t| t.store.data().permissions.contains("audio.control"));
            if !has_perm {
                continue;
            }

            let audio_epochs = self.audio_epochs;
            #[cfg(test)]
            let epoch_gate = self.audio_epoch_gate.clone();
            let run_on_tier = |tier: &mut Tier| -> Result<_> {
                let prev_fuel = tier.store.get_fuel().unwrap_or(CALL_FUEL);
                tier.set_time(self.time);
                tier.store.set_fuel(u64::MAX)?;
                #[cfg(test)]
                if let Some(gate) = epoch_gate.clone() {
                    tier.store.set_epoch_deadline(1);
                    tier.store.epoch_deadline_callback(move |_| {
                        if gate.load(Ordering::Acquire) {
                            Err(wasmtime::Error::msg("audio epoch deadline exceeded"))
                        } else {
                            Ok(wasmtime::UpdateDeadline::Continue(1))
                        }
                    });
                } else {
                    tier.store.set_epoch_deadline(audio_epochs);
                }
                #[cfg(not(test))]
                tier.store.set_epoch_deadline(audio_epochs);
                tier.store.data_mut().in_audio_decide = true;
                tier.store.data().scope.begin();
                let outcome = contain_host_panic(|| {
                    let mut edits = Vec::new();
                    if !started.is_empty() && tier.store.data().audio_hook_registered {
                        if let Some(func) = tier.on_sounds_start {
                            let cats = tier.store.data().audio_hook_categories.clone();
                            let mut matching_indices = Vec::new();
                            let mut batch = Vec::new();
                            for (idx, item) in started.iter().enumerate() {
                                if cats.is_empty() || cats.contains(&item.info.category) {
                                    matching_indices.push(idx);
                                    batch.push(v031::to_wit_sound_start_item(item));
                                }
                            }
                            if !batch.is_empty() {
                                let (decisions,) = Bridge::without_game(
                                    func.call_async(&mut tier.store, (batch,)),
                                )?;
                                for (slot, raw_dec) in
                                    matching_indices.into_iter().zip(decisions)
                                {
                                    let input = &started[slot].built_in;
                                    let dec = v031::from_wit_audio_decision(raw_dec)
                                        .validated_against(input);
                                    if &dec != input {
                                        edits.push((slot, dec));
                                    }
                                }
                            }
                        }
                    }
                    if !stopped.is_empty() {
                        if let Some(func) = tier.on_sounds_stop {
                            Bridge::without_game(
                                func.call_async(&mut tier.store, (stopped.to_vec(),)),
                            )?;
                        }
                    }
                    if dt > 0.0 && dt.is_finite() {
                        if let Some(func) = tier.on_audio_tick {
                            Bridge::without_game(func.call_async(&mut tier.store, (dt,)))?;
                        }
                    }
                    Ok(edits)
                });
                tier.store.data_mut().in_audio_decide = false;
                #[cfg(test)]
                if epoch_gate.is_some() {
                    tier.store.epoch_deadline_trap();
                }
                tier.store.set_epoch_deadline(u64::MAX / 2);
                let _ = tier.store.set_fuel(prev_fuel);
                match outcome {
                    Ok(edits) => {
                        tier.store.data().scope.commit();
                        Ok(edits)
                    }
                    Err(e) => {
                        tier.store.data().scope.rollback();
                        Err(e)
                    }
                }
            };

            let Some(tier) = self.mods[index].gameplay.as_mut() else { continue };
            let result = {
                let _epoch = ticker.enter();
                contain_host_panic(|| run_on_tier(tier))
            };
            match result {
                Ok(edits) => {
                    for (slot, decision) in edits {
                        started[slot].built_in = decision;
                        modified_ids.insert(started[slot].info.id);
                    }
                }
                Err(err) => {
                    tracing::error!(
                        "codemod[{mod_id}]: audio-decide fault/overrun (2ms budget); disabling audio callbacks and releasing overrides: {err:?}"
                    );
                    self.mods[index].audio_faulted = true;
                    self.mods[index]
                        .telemetry
                        .record_fault(format!("audio-decide: {err:#}"));
                    ownership::lock(&self.scope).retire_audio_live_mod(&mod_id);
                }
            }
        }

        started
            .into_iter()
            .filter(|item| modified_ids.contains(&item.info.id))
            .map(|item| (item.info.id, item.built_in))
            .collect()
    }
}

type InteropCallFunc =
    TypedFunc<(String, String, Vec<u8>), (std::result::Result<Vec<u8>, types::Error>,)>;
type EvalReplFunc = TypedFunc<(String,), (std::result::Result<String, String>,)>;
type OnSoundsStartFunc = TypedFunc<
    (Vec<v031::audio_live::SoundStartItem>,),
    (Vec<v031::audio_live::AudioDecision>,),
>;

struct Tier {
    store: Store<Data>,
    bindings: CodeModHost,
    on_visual_tick: Option<TypedFunc<(f32,), ()>>,
    on_event: Option<TypedFunc<(nvforever::api::events::Event,), ()>>,
    on_event_v02: Option<TypedFunc<(v02::events_v02::EventV02,), ()>>,
    on_event_v03: Option<TypedFunc<(v03::events_v03::EventV03,), ()>>,
    on_pipboy_input: Option<TypedFunc<(String,), ()>>,
    on_event_v031: Option<TypedFunc<(v031::events_v031::ExtensionEvent,), ()>>,
    on_event_v04: Option<v04::EventV04Func>,
    on_interop_call: Option<InteropCallFunc>,
    on_pre_damage: Option<
        TypedFunc<
            (v02::combat_pipeline::PreDamageEvent,),
            (v02::combat_pipeline::DamageDecision,),
        >,
    >,
    on_dialogue_choice: Option<
        TypedFunc<
            (v02::dialogue_audio::DialogueChoiceEvent,),
            (v02::dialogue_audio::DialogueResponse,),
        >,
    >,
    on_hook: Option<extensions::HookFunc>,
    on_config: Option<TypedFunc<(String,), ()>>,
    call_function:
        Option<TypedFunc<bridge::FunctionArgs, (std::result::Result<types::Value, String>,)>>,
    game_loaded: Option<TypedFunc<(), ()>>,
    tick: Option<TypedFunc<(), ()>>,
    eval_repl: Option<EvalReplFunc>,
    on_sounds_start: Option<OnSoundsStartFunc>,
    on_audio_tick: Option<TypedFunc<(f32,), ()>>,
    on_sounds_stop: Option<TypedFunc<(Vec<u64>,), ()>>,
    on_motion_prepare: Option<v04::MotionPrepareFunc>,
    on_pose_finalize: Option<v04::PoseFinalizeFunc>,
    /// Motion calls made on this instance (the first gets
    /// [`crate::phase4a::FIRST_MOTION_CALL_BUDGET_MS`]).
    motion_calls: u64,
}

impl Tier {
    fn call_visual(&mut self, dt: f32, epochs: u64) -> wasmtime::Result<()> {
        if let Some(log) = &self.store.data().visual_log {
            *log.lock().unwrap() = VisualLog::default();
        }
        self.store.set_fuel(u64::MAX)?;
        self.store.set_epoch_deadline(epochs);
        let tick = self
            .on_visual_tick
            .as_ref()
            .expect("visual tier requires a tick export");
        if let Some(state) = &mut self.store.data_mut().visual_state {
            state.in_tick = true;
        }
        let result = Bridge::without_game(tick.call_async(&mut self.store, (dt,)));
        if let Some(state) = &mut self.store.data_mut().visual_state {
            state.end_call();
        }
        result
    }
    fn set_time(&mut self, time: GameTime) {
        self.store.data_mut().time = time;
    }
}

/// The inputs of a motion instance's start, kept for a restart.
#[derive(Clone)]
struct MotionStart {
    pre: Prepared,
    manifest: Arc<Manifest>,
    total: Arc<MemoryBudget>,
    index: usize,
    generation: InstanceGeneration,
}

struct RunningMod {
    id: String,
    name: String,
    version: String,
    api: ApiVersion,
    runtime: Runtime,
    gameplay: Option<Tier>,
    visual: Arc<VisualSlot>,
    audio_faulted: bool,
    /// The 0.4 motion instance, when the mod exports the motion stages.
    motion: Option<Tier>,
    /// What started the motion instance, to start it again after it stopped.
    motion_start: Option<MotionStart>,
    /// Motion instances started again for this generation ([`MAX_MOTION_RESTARTS`]).
    motion_restarts: u32,
    /// Motion calls that ran past the frame's budget but within the hard
    /// limit (they finish; logged now and then).
    motion_overruns: u32,
    /// The mod's other motion instances, workers 1.. (`motion_workers`).
    motion_workers: Vec<Tier>,
    frame_fuel: u64,
    frame_time: Duration,
    last_frame_time: Duration,
    telemetry: crate::phase3g::ModTelemetryTracker,
}

impl RunningMod {
    /// Retire both scopes of the live generation without dropping the stores.
    fn retire(&self, reason: RetireReason) {
        if let Some(tier) = &self.gameplay {
            tier.store.data().scope.retire(reason);
        }
        if let Some(tier) = self.visual.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            tier.store.data().scope.retire(reason);
        }
        if let Some(tier) = &self.motion {
            tier.store.data().scope.retire(reason);
        }
    }
}

#[cfg(test)]
mod v02_tests;

#[cfg(test)]
mod phase2a_tests;

#[cfg(test)]
mod phase2b_tests;
#[cfg(test)]
mod phase2b1_tests;
#[cfg(test)]
mod phase2c_tests;
#[cfg(test)]
mod phase2c1_tests;
#[cfg(test)]
mod phase2d_tests;

#[cfg(test)]
mod phase3a_tests;
#[cfg(test)]
mod phase3b_tests;
#[cfg(test)]
mod phase3c_tests;

#[cfg(test)]
mod phase3d_tests;

#[cfg(test)]
mod surface_weather_tests;
#[cfg(test)]
mod phase3e_tests;
#[cfg(test)]
mod phase3f_tests;
#[cfg(test)]
mod phase3g_tests;
#[cfg(test)]
mod phase3h_tests;
#[cfg(test)]
mod phase4a_tests;
#[cfg(test)]
mod phase4b_tests;
#[cfg(test)]
mod motion_bench_tests;

#[cfg(test)]
mod phase3_1_world_tests;

#[cfg(test)]
mod phase3_1_audio_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod gameplay_tests;

#[cfg(test)]
mod reentry_tests;

#[cfg(test)]
mod m3a_tests;

#[cfg(test)]
mod script_host_tests;

#[cfg(test)]
mod visual_tests;
#[cfg(test)]
const _: fn() = || {
    fn send<T: Send>() {}
    send::<Tier>();
};
