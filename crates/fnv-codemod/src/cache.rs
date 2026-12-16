use crate::files::read_bounded_handle;
use anyhow::{ensure, Context, Result};
use fnv_vfs::anchored::AnchoredDir;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use wasmtime::{component::Component, Engine};

const WASMTIME_VERSION: &str = "51.0.1";
const CACHE_FORMAT: &[u8] = b"nvforever-codemod-cache-v4";
const TAG_BYTES: usize = 32;
pub const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
type CacheMac = Hmac<Sha256>;

/// Opt-in native cache with a private authentication key.
pub struct CacheTrust<'a> {
    root: &'a Path,
    key: [u8; 32],
}

impl<'a> CacheTrust<'a> {
    /// Generate the process key on first use. Cache hits last for this process.
    pub fn ephemeral(root: &'a Path) -> Result<Self> {
        static KEY: OnceLock<[u8; 32]> = OnceLock::new();
        if let Some(key) = KEY.get() {
            return Ok(Self { root, key: *key });
        }
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(anyhow::Error::msg)?;
        Ok(Self {
            root,
            key: *KEY.get_or_init(|| key),
        })
    }

    /// Use a key maintained by a trusted host to enable hits across processes.
    ///
    /// # Safety
    ///
    /// The caller must guarantee that the key is generated with a cryptographic
    /// RNG and kept secret in independently trusted storage outside the
    /// untrusted cache root. Cache files, their names, mod packages and guest
    /// input must never supply or control this key. The key must be dedicated
    /// to caches using this protocol, and every holder of it must authenticate
    /// only native artifacts serialized by its trusted Wasmtime engine.
    pub unsafe fn from_raw_key(root: &'a Path, key: [u8; 32]) -> Self {
        Self { root, key }
    }
}

pub(crate) struct Cache {
    directory: AnchoredDir,
    key: [u8; 32],
}

impl Cache {
    pub(crate) fn open(trust: CacheTrust<'_>) -> Result<Self> {
        let mut directory = AnchoredDir::open(trust.root)?;
        directory.descend(OsStr::new("codemods"), true)?;
        Ok(Self {
            directory,
            key: trust.key,
        })
    }

    fn entry(&self, name: &OsStr) -> Result<Vec<u8>> {
        let (file, metadata) = self.directory.open_file(name, true)?;
        Ok(read_bounded_handle(file, metadata, MAX_CACHE_BYTES)?)
    }

    pub(crate) fn compile(&self, engine: &Engine, bytes: &[u8]) -> Result<(Component, bool)> {
        let mut config = DefaultHasher::new();
        engine.precompile_compatibility_hash().hash(&mut config);
        let mut hash = Sha256::new();
        hash.update(CACHE_FORMAT);
        hash.update(WASMTIME_VERSION.as_bytes());
        hash.update(config.finish().to_le_bytes());
        hash.update(bytes);
        let hash = hash.finalize();
        let name = hex::encode(hash);
        let name = OsStr::new(&name);
        let mac = || {
            let mut mac = CacheMac::new_from_slice(&self.key).expect("HMAC accepts a 32-byte key");
            mac.update(&hash);
            mac
        };

        if let Ok(entry) = self.entry(name) {
            if let Some((tag, native)) = entry.split_at_checked(TAG_BYTES) {
                let mut auth = mac();
                auth.update(native);
                if auth.verify_slice(tag).is_ok() {
                    // SAFETY: the dedicated HMAC key comes from independently trusted
                    // storage or from the process RNG, never from the cache. This MAC
                    // authenticates the exact
                    // in-memory native bytes and binds them to the source and engine
                    // fingerprint. This host signs only its own Wasmtime serialization.
                    if let Ok(component) = unsafe { Component::deserialize(engine, native) } {
                        return Ok((component, true));
                    }
                }
            }
        }

        let component = Component::new(engine, bytes)?;
        let save = || -> Result<()> {
            let native = component.serialize()?;
            ensure!(
                native.len() <= MAX_CACHE_BYTES - TAG_BYTES,
                "precompiled component exceeds cache entry limit"
            );
            let mut auth = mac();
            auth.update(&native);
            self.directory
                .publish(name, |file| {
                    file.write_all(&auth.finalize().into_bytes())?;
                    file.write_all(&native)
                })
                .context("publish code-mod cache entry")?;
            Ok(())
        };
        if let Err(e) = save() {
            tracing::debug!("code-mod cache write: {e:#}");
        }
        Ok((component, false))
    }
}
