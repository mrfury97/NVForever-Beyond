use super::{
    visual_log::{SharedLog, MAX_VISUAL_LOG_BYTES},
    Data, SharedRng,
};
use rand_core::RngCore;
use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::AsyncWrite;
use wasmtime::component::{HasSelf, Linker, Resource, ResourceTable};
use wasmtime_wasi::cli::{IsTerminal, StdoutStream};
use wasmtime_wasi::clocks::HostWallClock;
use wasmtime_wasi::p2::{
    bindings::{
        clocks::monotonic_clock,
        random::{insecure, insecure_seed as seed, random},
    },
    DynPollable, OutputStream, Pollable, StreamResult,
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

pub(super) struct State {
    ctx: WasiCtx,
    table: ResourceTable,
}

pub(super) fn insecure_seed(rng: &mut super::RandomState) -> u128 {
    u128::from(rng.next_u64()) << 64 | u128::from(rng.next_u64())
}

impl State {
    pub(super) fn new(
        id: &str,
        start_time: Duration,
        rng: SharedRng,
        insecure_seed: u128,
        visual_log: Option<SharedLog>,
    ) -> Self {
        let mut builder = WasiCtx::builder();
        let sink = |is_err| LogOutput {
            id: id.to_owned(),
            is_err,
            visual_log: visual_log.clone(),
        };
        let ctx = builder
            .stdout(sink(false))
            .stderr(sink(true))
            .wall_clock(FixedWallClock(start_time))
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .max_random_size(8192)
            .secure_random(WasiRandom(rng.clone()))
            .insecure_random(WasiRandom(rng))
            .insecure_random_seed(insecure_seed)
            .build();
        let mut table = ResourceTable::new();
        table.set_max_capacity(1024);
        Self { ctx, table }
    }
}

impl WasiView for Data {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi.ctx,
            table: &mut self.wasi.table,
        }
    }
}

pub(super) fn link(linker: &mut Linker<Data>) -> wasmtime::Result<()> {
    wasmtime_wasi::p2::add_to_linker_sync(linker)?;
    // WASI's default monotonic clock subscribes to real timers. A synchronous
    // guest must never wait on wall time inside a host import.
    linker.allow_shadowing(true);
    monotonic_clock::add_to_linker::<_, HasSelf<_>>(linker, |data| data)?;
    random::add_to_linker::<_, HasSelf<_>>(linker, |data| data)?;
    insecure::add_to_linker::<_, HasSelf<_>>(linker, |data| data)?;
    seed::add_to_linker::<_, HasSelf<_>>(linker, |data| data)?;
    linker.allow_shadowing(false);
    Ok(())
}

impl random::Host for Data {
    fn get_random_bytes(&mut self, len: u64) -> wasmtime::Result<Vec<u8>> {
        self.check_random_stage()?;
        random::Host::get_random_bytes(self.wasi.ctx.random(), len)
    }

    fn get_random_u64(&mut self) -> wasmtime::Result<u64> {
        self.check_random_stage()?;
        random::Host::get_random_u64(self.wasi.ctx.random())
    }
}

impl insecure::Host for Data {
    fn get_insecure_random_bytes(&mut self, len: u64) -> wasmtime::Result<Vec<u8>> {
        self.check_random_stage()?;
        insecure::Host::get_insecure_random_bytes(self.wasi.ctx.random(), len)
    }

    fn get_insecure_random_u64(&mut self) -> wasmtime::Result<u64> {
        self.check_random_stage()?;
        insecure::Host::get_insecure_random_u64(self.wasi.ctx.random())
    }
}

impl seed::Host for Data {
    fn insecure_seed(&mut self) -> wasmtime::Result<(u64, u64)> {
        self.check_random_stage()?;
        seed::Host::insecure_seed(self.wasi.ctx.random())
    }
}

impl monotonic_clock::Host for Data {
    fn now(&mut self) -> wasmtime::Result<u64> {
        Ok(self.time.frame)
    }
    fn resolution(&mut self) -> wasmtime::Result<u64> {
        Ok(1)
    }
    fn subscribe_instant(&mut self, _: u64) -> wasmtime::Result<Resource<DynPollable>> {
        Err(wasmtime::Error::msg(
            "WASI timers are unavailable to code mods",
        ))
    }
    fn subscribe_duration(&mut self, _: u64) -> wasmtime::Result<Resource<DynPollable>> {
        Err(wasmtime::Error::msg(
            "WASI timers are unavailable to code mods",
        ))
    }
}

struct FixedWallClock(Duration);
impl HostWallClock for FixedWallClock {
    fn now(&self) -> Duration {
        self.0
    }
    fn resolution(&self) -> Duration {
        Duration::from_secs(1)
    }
}

struct WasiRandom(SharedRng);
impl rand::TryRng for WasiRandom {
    type Error = Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Ok(self.0.lock().unwrap().next_u32())
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Ok(self.0.lock().unwrap().next_u64())
    }
    fn try_fill_bytes(&mut self, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.0.lock().unwrap().fill_bytes(bytes);
        Ok(())
    }
}

#[derive(Clone)]
struct LogOutput {
    id: String,
    is_err: bool,
    visual_log: Option<SharedLog>,
}

impl LogOutput {
    fn log(&self, data: &[u8]) {
        if let Some(budget) = &self.visual_log {
            if data.len() <= MAX_VISUAL_LOG_BYTES {
                let text = String::from_utf8_lossy(data);
                if budget.lock().unwrap().allow(text.len()) {
                    self.write_line(&text);
                }
            }
            return;
        }
        for line in String::from_utf8_lossy(data).lines() {
            self.write_line(line);
        }
    }

    fn write_line(&self, line: &str) {
        if self.is_err {
            tracing::warn!("codemod[{}]: {line}", self.id);
        } else {
            tracing::info!("codemod[{}]: {line}", self.id);
        }
    }
}

impl IsTerminal for LogOutput {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdoutStream for LogOutput {
    fn async_stream(&self) -> Box<dyn AsyncWrite + Send + Sync> {
        Box::new(self.clone())
    }
    fn p2_stream(&self) -> Box<dyn OutputStream> {
        Box::new(self.clone())
    }
}

impl AsyncWrite for LogOutput {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.log(buf);
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[async_trait::async_trait]
impl Pollable for LogOutput {
    async fn ready(&mut self) {}
}

impl OutputStream for LogOutput {
    fn write(&mut self, bytes: bytes::Bytes) -> StreamResult<()> {
        self.log(&bytes);
        Ok(())
    }
    fn flush(&mut self) -> StreamResult<()> {
        Ok(())
    }
    fn check_write(&mut self) -> StreamResult<usize> {
        Ok(8192)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{
        log,
        tests::{fixture, host, visual_manifest},
        visual_log::{MAX_VISUAL_LOG_BYTES, MAX_VISUAL_LOG_CALLS},
    };

    #[test]
    fn visual_api_and_wasi_output_share_both_caps() {
        let mut host = host();
        let wasm = fixture("", "", "", "", "");
        host.load(&visual_manifest("hello"), &wasm).unwrap();
        let mut visual = host.mods[0].visual.lock().unwrap();
        let tier = visual.as_mut().unwrap();
        let budget = tier.store.data().visual_log.clone().unwrap();
        let stdout = LogOutput {
            id: "hello".into(),
            is_err: false,
            visual_log: Some(budget.clone()),
        };
        let stderr = LogOutput {
            id: "hello".into(),
            is_err: true,
            visual_log: Some(budget.clone()),
        };
        for _ in 0..MAX_VISUAL_LOG_CALLS - 2 {
            stdout.log(b"");
        }
        stderr.log(b"\xff");
        log::Host::write(tier.store.data_mut(), log::Level::Info, "hello".into());
        assert!(
            !budget.lock().unwrap().allow(0),
            "API and both WASI streams share the call cap"
        );

        *budget.lock().unwrap() = Default::default();
        stdout.log(&vec![b'x'; MAX_VISUAL_LOG_BYTES - 3]);
        stderr.log(b"\xff");
        assert!(
            !budget.lock().unwrap().allow(1),
            "the byte cap includes UTF-8 replacement bytes"
        );
        drop(visual);
        host.visual_frame_with_clock(0.0, Duration::from_millis(2), || Duration::ZERO);
        assert!(
            budget.lock().unwrap().allow(MAX_VISUAL_LOG_BYTES),
            "a new tick resets the visual cap"
        );
    }
}
