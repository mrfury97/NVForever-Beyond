//! The state `nvse` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use crate::live_reads::{field_override, record_value};
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// Wrapper around the session `field_overrides` map that also indexes weapon-model keys
/// (`MODL/`, `WNAM/`, `MWD1/`–`MWD7/`, `WNM1/`–`WNM7/`) and caches [`Game::weapon_model_stamp`]
/// so per-frame renderer polls stay O(1) instead of scanning or hashing overrides every
/// frame [design].
pub struct FieldOverrides {
    pub map: std::collections::HashMap<(FormId, String), XVal>,
    pub weapon_model_keys: std::collections::HashSet<(FormId, String)>,
    pub weapon_model_stamp_dirty: std::sync::atomic::AtomicBool,
    pub weapon_model_stamp_cache: std::sync::atomic::AtomicU64,
    /// [`next_revision`] at the last insert or removal of a weapon-model key; 0 before any.
    pub weapon_model_rev: u64,
    /// The icon keys (`ICON/`, `ICO2/`) set, for [`Game::sync_world_icons`] (#9643).
    pub icon_keys: std::collections::HashSet<(FormId, String)>,
    /// [`next_revision`] at the last change of an icon key; 0 before any.
    pub icon_rev: u64,
}

/// The owner [`extender_registry`] names for a function the script VM, `Game::ext_call`'s
/// handlers before `nvse::call` or the script compiler (flow statements) answer.
pub const OWNER_SCRIPT: &str = "script";

/// The registry of the implemented extender functions (#7895), checked in as
/// `crates/fnv-game/data/extender_registry.tsv`: every extender name and alias of the
/// function catalogue that reaches a handler, lower case, with its owner (a dispatcher of
/// `nvse::NVSE_DISPATCHERS` by name, `nvse::OWNER_CALL` or [`OWNER_SCRIPT`]). `nvse::call` reads it to
/// go straight to a function's dispatcher. The test `extender_registry` probes every
/// catalogue name (`nvse::probe_handler`) and fails when a listed name no longer reaches its
/// owner, an unlisted one does, or two dispatchers answer one name: removing an
/// implementation needs the list edited in the same change, in view of review.
pub const EXTENDER_REGISTRY_TSV: &str = include_str!("../../data/extender_registry.tsv");

/// [`EXTENDER_REGISTRY_TSV`]'s rows: (name, owner), in the file's (name) order. Lines
/// starting with `#` and blank lines are comments.
pub fn extender_registry() -> &'static [(&'static str, &'static str)] {
    static ROWS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| {
        EXTENDER_REGISTRY_TSV
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect()
    })
}

impl Game<'_> {
    /// Effective `DNAM/flags1` bitmask for a `WEAP` (session override first, else
    /// authored record; `0` when the weapon has no `DNAM`), or `None` for non-weapons.
    pub fn weapon_flags1(&self, weapon: FormId) -> Option<u8> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        match record_value(self, weapon, "DNAM", "flags1") {
            Some(XVal::Num(n)) if n.is_finite() => Some((n.trunc() as i64 as u64 & 0xFF) as u8),
            _ => Some(0),
        }
    }

    /// The name a script gave `form` (SetName, SetNameEx, SetFullNameAlt, LNSetName: the
    /// session's) or a save baked in, which GetName reads before the record's FULL
    /// ([`shown_name`]). `None`: the record's name stands.
    pub fn renamed(&self, form: FormId) -> Option<&str> {
        self.name_overrides.get(&form).or_else(|| self.forms.saved_names.get(&form)).map(String::as_str)
    }

    /// Sets the session's name of `form` (SetName and its family).
    pub fn set_name_override(&mut self, form: FormId, name: String) {
        self.name_overrides.insert(form, name);
        self.names_changed();
    }

    /// Notes a change to the set names (`name_overrides` or `forms.saved_names`) for
    /// [`Game::sync_world_names`].
    pub fn names_changed(&mut self) {
        self.names_stamp += 1;
    }
}

impl Default for FieldOverrides {
    fn default() -> Self {
        Self {
            map: std::collections::HashMap::new(),
            weapon_model_keys: std::collections::HashSet::new(),
            weapon_model_stamp_dirty: std::sync::atomic::AtomicBool::new(false),
            weapon_model_stamp_cache: std::sync::atomic::AtomicU64::new(0),
            weapon_model_rev: 0,
            icon_keys: std::collections::HashSet::new(),
            icon_rev: 0,
        }
    }
}

impl FieldOverrides {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn is_weapon_model_key(key: &str) -> bool {
        matches!(
            key.as_bytes(),
            b"MODL/"
                | b"WNAM/"
                | [b'M', b'W', b'D', b'1'..=b'7', b'/']
                | [b'W', b'N', b'M', b'1'..=b'7', b'/']
        )
    }

    #[inline]
    pub fn is_icon_key(key: &str) -> bool {
        matches!(key, "ICON/" | "ICO2/")
    }

    pub fn insert(&mut self, k: (FormId, String), v: XVal) -> Option<XVal> {
        let is_wm = Self::is_weapon_model_key(&k.1);
        if is_wm {
            self.weapon_model_keys.insert(k.clone());
        }
        // The same path again changes nothing: a script that sets its icons over and over
        // costs no copy to the world.
        if Self::is_icon_key(&k.1) && self.map.get(&k) != Some(&v) {
            self.icon_keys.insert(k.clone());
            self.icon_rev = next_revision();
        }
        let prev = self.map.insert(k, v);
        if is_wm {
            self.weapon_model_stamp_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            self.weapon_model_rev = next_revision();
        }
        prev
    }

    pub fn remove(&mut self, k: &(FormId, String)) -> Option<XVal> {
        let prev = self.map.remove(k);
        if prev.is_some() && Self::is_weapon_model_key(&k.1) {
            self.weapon_model_keys.remove(k);
            self.weapon_model_stamp_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            self.weapon_model_rev = next_revision();
        }
        if self.icon_keys.remove(k) {
            self.icon_rev = next_revision();
        }
        prev
    }

    /// The revision of the weapon-model keys (`MODL/` among them): 0 while none was ever
    /// set, else a [`next_revision`] taken at their last change.
    #[inline]
    pub fn weapon_model_rev(&self) -> u64 {
        self.weapon_model_rev
    }

    pub fn weapon_model_keys(&self) -> impl Iterator<Item = (&(FormId, String), &XVal)> {
        self.weapon_model_keys.iter().filter_map(|k| self.map.get_key_value(k))
    }

    #[inline]
    pub fn cached_weapon_model_stamp(&self) -> Option<u64> {
        if self.weapon_model_stamp_dirty.load(std::sync::atomic::Ordering::Relaxed) {
            None
        } else {
            Some(self.weapon_model_stamp_cache.load(std::sync::atomic::Ordering::Relaxed))
        }
    }

    #[inline]
    pub fn store_weapon_model_stamp(&self, stamp: u64) {
        self.weapon_model_stamp_cache.store(stamp, std::sync::atomic::Ordering::Relaxed);
        self.weapon_model_stamp_dirty.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

impl std::ops::Deref for FieldOverrides {
    type Target = std::collections::HashMap<(FormId, String), XVal>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::Index<&(FormId, String)> for FieldOverrides {
    type Output = XVal;
    #[inline]
    fn index(&self, key: &(FormId, String)) -> &Self::Output {
        &self.map[key]
    }
}

/// A number no earlier call in this process returned (never 0), for the revisions per-frame
/// readers compare instead of rebuilding what they read: one from another `Game` of the
/// same process never matches, and a later change is always the largest yet [design].
pub fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Game<'_> {
    /// Gives the world a copy of [`Game::renamed`]'s names when it does not hold the
    /// latest (`fnv_sim::World::renamed`): the menus read names from the world (#7305).
    /// Each frame runs it; a caller that builds a menu right after a script renamed
    /// something may run it first.
    pub fn sync_world_names(&mut self) {
        if self.world.renamed_stamp() == self.names_stamp {
            return;
        }
        let mut names = self.forms.saved_names.clone();
        names.extend(self.name_overrides.iter().map(|(&f, n)| (f, n.clone())));
        self.world.set_renamed(self.names_stamp, std::sync::Arc::new(names));
    }

    /// The icon path a script gave `form` (ICON: SetTexturePath, SetIconPath), over its
    /// record's; an empty one is a form left without an icon.
    pub fn icon_override(&self, form: FormId) -> Option<String> {
        match field_override(self, form, "ICON", "") {
            Some(XVal::Str(path)) => Some(path),
            _ => None,
        }
    }

    /// Gives the world the icon paths scripts set and the player's sex when it does not
    /// hold the latest (`fnv_sim::World::item_icon`), as [`Game::sync_world_names`] does
    /// the names and at the same times (#9643).
    pub fn sync_world_icons(&mut self) {
        let female_player = self.actor_female(FormId::PLAYER_REF);
        let stamp = self.field_overrides.icon_rev;
        let held = self.world.item_icons();
        if held.stamp == stamp {
            if held.female_player != female_player {
                self.world.set_item_icons_sex(female_player);
            }
            return;
        }
        let mut icons = fnv_sim::item_icons::ItemIcons { stamp, female_player, ..Default::default() };
        for key in &self.field_overrides.icon_keys {
            if let Some(XVal::Str(path)) = self.field_overrides.get(key) {
                let set = if key.1 == "ICO2/" { &mut icons.female_icon } else { &mut icons.icon };
                set.insert(key.0, path.clone());
            }
        }
        self.world.set_item_icons(icons);
    }
}
