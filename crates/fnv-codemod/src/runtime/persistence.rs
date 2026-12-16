use super::{Host, RandomState, Tier};
use anyhow::{ensure, Context, Result};
use fnv_save::{CodeModRngState, CodeModSaveState, SaveBody, SaveHeader};
use rand_core::SeedableRng;
use std::collections::BTreeMap;

/// The combined UTF-8 key and payload length, per mod (design §6.2).
pub use fnv_save::MAX_CODE_MOD_STORAGE_BYTES as MAX_STORAGE_BYTES;

pub(super) fn storage_size(storage: &BTreeMap<String, Vec<u8>>) -> usize {
    storage.iter().fold(0_usize, |total, (key, value)| {
        total.saturating_add(key.len()).saturating_add(value.len())
    })
}

pub(super) fn restore_rng(saved: &CodeModRngState) -> Result<RandomState> {
    // ChaCha addresses 2^64 blocks of 16 words.
    ensure!(
        saved.word_pos < (1_u128 << 68),
        "invalid code-mod RNG word position"
    );
    let mut rng = RandomState::from_seed(saved.seed);
    rng.set_stream(saved.stream);
    rng.set_word_pos(saved.word_pos);
    Ok(rng)
}

pub(super) fn snapshot_tier(version: &str, tier: &Tier) -> CodeModSaveState {
    let data = tier.store.data();
    let rng = data.rng.lock().unwrap_or_else(|e| e.into_inner());
    CodeModSaveState {
        version: version.to_owned(),
        storage: data.storage.clone(),
        rng: CodeModRngState {
            seed: rng.get_seed(),
            stream: rng.get_stream(),
            word_pos: rng.get_word_pos(),
        },
    }
}

impl Host {
    /// Merge active state with the unchanged records for mods absent this session.
    pub fn snapshot(&self) -> BTreeMap<String, CodeModSaveState> {
        let mut out = self.saved.clone();
        for module in &self.mods {
            if let Some(tier) = &module.gameplay {
                out.insert(module.id.clone(), snapshot_tier(&module.version, tier));
            }
        }
        out
    }

    /// Restore before delivering any game-loaded notification. Records for
    /// mods loaded later are applied before their gameplay init.
    pub fn restore(&mut self, saved: BTreeMap<String, CodeModSaveState>) -> Result<()> {
        fnv_save::validate_code_mods(&saved).map_err(anyhow::Error::msg)?;
        ensure!(
            saved.len()
                + self
                    .mods
                    .iter()
                    .filter(|m| m.gameplay.is_some() && !saved.contains_key(&m.id))
                    .count()
                <= fnv_save::MAX_CODE_MODS,
            "too many code-mod save records after including active mods"
        );
        for state in saved.values() {
            semver::Version::parse(&state.version).context("invalid code-mod save version")?;
            restore_rng(&state.rng)?;
        }
        // Stage every record before changing any state, so a bad record
        // anywhere leaves the host exactly as it was.
        let mut staged = Vec::with_capacity(self.mods.len());
        for (index, module) in self.mods.iter().enumerate() {
            if module.gameplay.is_none() {
                continue;
            }
            staged.push((
                index,
                match saved.get(&module.id) {
                    Some(state) => (state.storage.clone(), restore_rng(&state.rng)?),
                    None => (
                        BTreeMap::new(),
                        super::initial_rngs(self.save_seed, &module.id, module.runtime, false)
                            .guest,
                    ),
                },
            ));
        }
        // The restored game is a new session: old layers and handles refer to
        // the previous world.
        self.begin_session()?;
        for (index, (storage, rng)) in staged {
            let tier = self.mods[index].gameplay.as_mut().expect("staged live tier");
            let data = tier.store.data_mut();
            data.storage = storage;
            *data.rng.lock().unwrap() = rng;
        }
        self.saved = saved;
        Ok(())
    }

    pub fn write_save<G>(&self, header: &mut SaveHeader, body: &mut SaveBody<G>) {
        body.codemods = self.snapshot();
        header.codemods = body
            .codemods
            .iter()
            .map(|(id, state)| (id.clone(), state.version.clone()))
            .collect();
    }
}
