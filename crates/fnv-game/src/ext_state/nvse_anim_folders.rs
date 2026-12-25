//! The state `nvse_anim_folders` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use rand_core::SeedableRng;
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use std::collections::{HashMap, HashSet};

/// What the folders give.
#[derive(Debug)]
pub struct AnimFolders {
    pub loaded: bool,
    /// The folders being read on a thread of their own ([`Game::prefetch_anim_folders`]),
    /// with the roots' revision they are read under: taken by the first use when the roots
    /// are still the same, else that use reads them again.
    pub pending: Option<(u64, std::thread::JoinHandle<Vec<FolderEntry>>)>,
    pub entries: FolderEntries,
    /// Indices into `entries` of non-polled (`!poll_condition`) entries that matched each
    /// actor at the last full `REFRESH_FRAMES` (or `refresh_anim_folders_for`) evaluation,
    /// reused on intermediate frames so per-frame polling evaluates strictly
    /// `pollCondition: true` entries [design].
    pub cached_non_polled: HashMap<FormId, Vec<usize>>,
    /// The files each actor's entries give now, by (actor, first person), the lowest
    /// priority first (a later file of the same group wins, as with the engine's
    /// replacements).
    pub active: HashMap<(FormId, bool), Vec<String>>,
    /// Condition texts that failed, warned about once.
    pub warned: HashSet<String>,
    /// Dedicated RNG for `chances.txt` weighted picks, kept separate from `Game::rng` so
    /// animation packs never shift unrelated gameplay/script rolls [design]. Not saved.
    pub rng: ChaCha8Rng,
    /// Stable `chances.txt` picks per actor, retained until the actor's equipped weapon,
    /// weapon mods, or matching entry set changes [design]. Not saved.
    pub picks: HashMap<FormId, CachedActorPicks>,
    /// True strictly while evaluating a kNVSE `AnimGroupOverride` JSON condition so the
    /// `[design]` 1-arg `ref.HasKeyword "keyword"` compatibility form is scoped to kNVSE
    /// JSON conditions and never accepted in ordinary scripts (`nvse_jip2.rs`) [design].
    pub evaluating_condition: bool,
}

/// The authored entries and their lazily built form index. Mutable access to
/// the list invalidates the index before an entry or its forms can change [design].
#[derive(Debug, Default)]
pub struct FolderEntries {
    pub entries: Vec<FolderEntry>,
    pub index: Option<FolderIndex>,
}

#[derive(Debug, Clone)]
pub struct CachedActorPicks {
    pub context: ActorPickContext,
    pub chosen: HashMap<PoolKey, String>,
}

/// One entry of a JSON file.
#[derive(Debug, Clone, Default)]
pub struct FolderEntry {
    /// The forms it is for: actor references, base actors or weapons; empty for every
    /// actor [observed: 68 of 778 entries have no `mod`/`form`, their conditions test
    /// the actor (`GetCreatureType == -1`, `GetIsSex Female`)].
    pub forms: Vec<FormId>,
    /// The plugins (load-order indices, a form ID's top byte) whose forms it is for: an
    /// entry naming a plugin and no form. It holds for an actor whose reference, base, race or
    /// equipped weapon comes from one of them [documented: kNVSE README, "a mod's
    /// forms"; hypothesis: which of the actor's forms count, #8613].
    pub plugins: Vec<u32>,
    /// The folder under [`ROOT`], as the file spells it.
    pub folder: String,
    /// A script condition, tested on the actor [observed: `this != Player`].
    pub condition: Option<String>,
    /// JSON `pollCondition: true`: evaluate this entry every frame instead of only on
    /// the periodic `REFRESH_FRAMES` cadence [observed: 12 of 778 entries in the 25-mod
    /// survey of 2026-11-03 set `"pollCondition": true`; hypothesis: continual polling
    /// in kNVSE; design: per-frame evaluation for this entry only, pending owner
    /// agreement to overturn the prior decision in `knvse-anim-folders.md` §3].
    pub poll_condition: bool,
    /// Higher wins over lower [hypothesis: values 1, 2 and 10 next to entries without
    /// one, the more special case given the higher number].
    pub priority: i64,
    /// Where it came in the files read (later wins at the same priority).
    pub order: usize,
    /// Its unconditional third-person (`_male` or direct) and first-person (`_1stPerson`
    /// or direct) base files (weapon-mod mask 0), under meshes.
    pub third: Vec<String>,
    pub first: Vec<String>,
    /// Weighted variant pools (`chances.txt`) at weapon-mod mask 0.
    pub third_weighted: Vec<WeightedGroup>,
    pub first_weighted: Vec<WeightedGroup>,
    /// Weapon-mod-gated buckets (`Mod1`–`Mod3` and combinations), sorted by
    /// `(mask.count_ones(), mask)` so more specific mod combinations override single-mod
    /// and base files [design: specificity ordering].
    pub third_mods: Vec<ModFilesBucket>,
    pub first_mods: Vec<ModFilesBucket>,
}

/// Candidate entries in authored order [design].
#[derive(Debug, Default)]
pub struct FolderIndex {
    pub global: Vec<usize>,
    pub by_form: HashMap<FormId, Vec<usize>>,
    pub by_plugin: HashMap<u32, Vec<usize>>,
}

/// Context identifying an actor's current matching `AnimGroupOverride` state: equipped
/// weapon, equipped weapon-mod mask, and sorted matching entry orders. While this stays
/// unchanged across periodic polls, `chances.txt` picks remain stable [design].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorPickContext {
    pub weapon: Option<FormId>,
    pub weapon_mods: u8,
    pub entry_orders: Vec<usize>,
}

/// Identifies one `chances.txt` weighted pool within an actor's view:
/// `(first_person, entry.order, mod_mask, pool_index)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PoolKey {
    pub first: bool,
    pub entry_order: usize,
    pub mod_mask: u8,
    pub pool_index: usize,
}

/// One weighted variant pool parsed from a directory's `chances.txt`: each `(path,
/// weight)` pair is a `.kf` path under meshes with a finite weight `> 0.0`, ordered
/// deterministically by path. Selection picks one file with probability proportional to
/// its weight [hypothesis: explicit file weights in `chances.txt`; design: fail-closed
/// validation and deterministic sampling via a dedicated `AnimFolders` RNG].
#[derive(Debug, Clone, PartialEq)]
pub struct WeightedGroup {
    pub candidates: Vec<(String, f64)>,
}

/// Weapon-mod-gated animation files for a non-zero 3-bit weapon-mod mask (`1` = Mod 1,
/// `2` = Mod 2, `4` = Mod 3, or bitwise combinations `Mod12`, `Mod13`, `Mod23`, `Mod123`)
/// [documented: kNVSE Animation Plugin Nexus page (mod 71336) for `Mod1`–`Mod3`; GECK
/// wiki `GetEquippedWeaponModFlags` for bits 1, 2, 4; hypothesis: combined bitmask
/// folders].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModFilesBucket {
    pub mask: u8,
    pub files: Vec<String>,
    pub weighted: Vec<WeightedGroup>,
}

impl FolderEntry {
    pub fn has_any_files(&self) -> bool {
        !self.third.is_empty()
            || !self.first.is_empty()
            || !self.third_weighted.is_empty()
            || !self.first_weighted.is_empty()
            || self.third_mods.iter().any(|b| !b.files.is_empty() || !b.weighted.is_empty())
            || self.first_mods.iter().any(|b| !b.files.is_empty() || !b.weighted.is_empty())
    }
}

impl FolderIndex {
    pub fn new(entries: &[FolderEntry]) -> Self {
        let mut index = Self::default();
        for (i, entry) in entries.iter().enumerate() {
            if entry.forms.is_empty() && entry.plugins.is_empty() {
                index.global.push(i);
            }
            for &form in &entry.forms {
                index.by_form.entry(form).or_default().push(i);
            }
            for &plugin in &entry.plugins {
                index.by_plugin.entry(plugin).or_default().push(i);
            }
        }
        index
    }

    pub fn for_actor(&self, forms: &[FormId]) -> Vec<usize> {
        let mut candidates = self.global.clone();
        for form in forms {
            if let Some(matches) = self.by_form.get(form) {
                candidates.extend_from_slice(matches);
            }
            if let Some(matches) = self.by_plugin.get(&plugin_of(*form)) {
                candidates.extend_from_slice(matches);
            }
        }
        // The original walk evaluates each matching entry once, in file order,
        // including conditions shared by multiple entries.
        candidates.sort_unstable();
        candidates.dedup();
        candidates
    }
}

impl FolderEntries {
    pub fn indexed(&mut self) -> (&[FolderEntry], &FolderIndex) {
        let entries = self.entries.as_slice();
        let index = self.index.get_or_insert_with(|| FolderIndex::new(entries));
        (entries, index)
    }
}

impl std::ops::Deref for FolderEntries {
    type Target = Vec<FolderEntry>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl std::ops::DerefMut for FolderEntries {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.index = None;
        &mut self.entries
    }
}

impl Default for AnimFolders {
    fn default() -> Self {
        Self::with_seed(0)
    }
}

impl AnimFolders {
    pub fn with_seed(seed: u64) -> Self {
        Self {
            loaded: false,
            pending: None,
            entries: FolderEntries::default(),
            cached_non_polled: HashMap::new(),
            active: HashMap::new(),
            warned: HashSet::new(),
            rng: ChaCha8Rng::seed_from_u64(seed ^ CHANCES_RNG_MIX),
            picks: HashMap::new(),
            evaluating_condition: false,
        }
    }
}

/// Domain-separated seed mix for `AnimFolders`'s dedicated `chances.txt` RNG so weighted
/// animation picks never perturb `Game::rng` [design].
pub const CHANCES_RNG_MIX: u64 = 0xA11F_01D5;

/// The plugin a form comes from: its load-order index, the ID's top byte.
pub fn plugin_of(form: FormId) -> u32 {
    form.0 >> 24
}
