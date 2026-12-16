//! Which of its weapons a creature may fight with: those its weapon list (CREA LNAM, a
//! form list) holds (docs/spec-notes/creature-weapon-list.md, issue #6656).
//!
//! - **The rule** [hypothesis, fitted to the data]: a creature fights with a weapon it
//!   carries only when its weapon list holds it, the list as scripts left it
//!   (AddFormToFormList; [`crate::functions::refs::list_members_contains`]); a creature
//!   with no list fights with none of them, so with its own attack. Of the 807 creature
//!   records of the base game and its DLCs that carry an embedded weapon, all but the
//!   golden geckos' 28 (the fire gecko's breath in their inventory, no list) and 13
//!   others hold every one in their list once templates and the DLCs' script additions
//!   are counted [observed: a survey of the ten masters, docs/spec-notes]. The DLCs'
//!   scripts add their new creature weapons to `EmbeddedWeapons` one by one (Lonesome
//!   Road's sentry bot and turret guns, Old World Blues' legendary bloatfly dart)
//!   [observed: the scripts' source in the masters]: the list is what lets a creature use
//!   a weapon.
//! - **Which record's list**: the record that supplies the creature's inventory (template
//!   flag "Inventory"), so the list and the weapons come together [hypothesis: the one
//!   flag every templated weapon carrier of the data sets; the GECK's page for the
//!   field was not read].
//! - NPCs are not limited by it (NPC_ LNAM is the hair length).

use crate::data::ActorDef;
use crate::functions::base_of;
use crate::functions::refs::list_members_contains;
use crate::game::Game;
use fnv_sim::zones::LevelAt;
use fnv_sim::FormId;

impl<'a> Game<'a> {
    /// Whether the actor placed as `base` (its leveled picks seeded by `seed`, read at
    /// `at`: `Game::pick_seed`, `Game::leveled_at`) may fight with `weapon` (module
    /// notes). `base` and the pick are given, as the engine's systems that ask hold the
    /// world apart from the game.
    pub fn creature_may_fight_with(&self, base: FormId, seed: FormId, at: LevelAt, weapon: FormId) -> bool {
        match self.runtime_template_source(base, seed, at, |d| d.template_inventory) {
            Some((_, def)) => self.list_allows(def, weapon),
            // Not an actor base the data knows: as before.
            None => true,
        }
    }

    /// [`Game::creature_may_fight_with`] for a reference in the world.
    pub fn may_fight_with(&self, r: FormId, weapon: FormId) -> bool {
        let Some(base) = base_of(self, r) else { return true };
        self.creature_may_fight_with(base, self.pick_seed(r), self.leveled_at(r), weapon)
    }

    fn list_allows(&self, def: &ActorDef, weapon: FormId) -> bool {
        if &def.sig != b"CREA" {
            return true;
        }
        def.weapon_list.is_some_and(|list| list_members_contains(self, list, weapon))
    }
}

#[cfg(test)]
mod tests {
    use crate::data::{ActorDef, GameData};
    use crate::game::{Game, GameConfig};
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::zones::LevelAt;
    use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

    fn empty() -> (GameData, FormStore, RefTable) {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        (data, forms, refs)
    }

    const FIRE_BREATH: FormId = FormId(0x9001);
    const BITE: FormId = FormId(0x9002);
    const FIRE_LIST: FormId = FormId(0x9100);
    const EMBEDDED_LIST: FormId = FormId(0x9101);
    const FIRE_GECKO: FormId = FormId(0x9200);
    const GOLDEN_GECKO: FormId = FormId(0x9201);
    const YOUNG_GOLDEN: FormId = FormId(0x9202);
    const TURRET: FormId = FormId(0x9203);
    const NPC: FormId = FormId(0x9204);
    const AT: LevelAt = LevelAt::plain(1);

    fn crea(weapon_list: Option<FormId>) -> ActorDef {
        ActorDef { sig: *b"CREA", weapon_list, ..Default::default() }
    }

    /// The fire gecko's list holds its breath; the golden gecko carries the same breath
    /// and has no list, as in FalloutNV.esm (NVCrFireGecko LNAM NVFireGeckoWeapons;
    /// NVCrGoldenGecko and VCrTier2GoldenGeckoSmall without LNAM).
    fn fixture() -> GameData {
        let (mut data, _, _) = empty();
        data.form_lists.insert(FIRE_LIST, vec![FIRE_BREATH]);
        data.form_lists.insert(EMBEDDED_LIST, vec![BITE]);
        data.actors.insert(FIRE_GECKO, crea(Some(FIRE_LIST)));
        data.actors.insert(GOLDEN_GECKO, crea(None));
        // The young one takes its traits from the adult but keeps its own inventory.
        data.actors.insert(YOUNG_GOLDEN, ActorDef { template: Some(GOLDEN_GECKO), template_traits: true, ..crea(None) });
        data.actors.insert(TURRET, crea(Some(EMBEDDED_LIST)));
        data.actors.insert(NPC, ActorDef { sig: *b"NPC_", ..Default::default() });
        data
    }

    #[test]
    fn a_creature_fights_only_with_the_weapons_its_list_holds() {
        let data = fixture();
        let (_, forms, refs) = empty();
        let g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let may = |base, weapon| g.creature_may_fight_with(base, base, AT, weapon);
        assert!(may(FIRE_GECKO, FIRE_BREATH));
        // Issue #6656: the golden geckos carry the breath but have no list.
        assert!(!may(GOLDEN_GECKO, FIRE_BREATH));
        assert!(!may(YOUNG_GOLDEN, FIRE_BREATH));
        // A list without the weapon.
        assert!(!may(TURRET, FIRE_BREATH));
        assert!(may(TURRET, BITE));
        // NPCs and forms that are no actor: unlimited.
        assert!(may(NPC, FIRE_BREATH));
        assert!(may(FormId(0x9999), FIRE_BREATH));
    }

    #[test]
    fn the_list_is_read_from_the_inventory_template_and_as_scripts_left_it() {
        let mut data = fixture();
        // A young fire gecko whose inventory is its template's: the template's list.
        let young_fire = FormId(0x9205);
        data.actors.insert(young_fire, ActorDef { template: Some(FIRE_GECKO), template_inventory: true, ..crea(None) });
        let (_, forms, refs) = empty();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        assert!(g.creature_may_fight_with(young_fire, young_fire, AT, FIRE_BREATH));
        // A weapon a script adds to the list (AddFormToFormList, as Lonesome Road does
        // for its turrets' guns) is one the creature may use from then on.
        assert!(!g.creature_may_fight_with(TURRET, TURRET, AT, FIRE_BREATH));
        g.form_lists.entry(EMBEDDED_LIST).or_default().insert(0, FIRE_BREATH);
        assert!(g.creature_may_fight_with(TURRET, TURRET, AT, FIRE_BREATH));
    }
}
