//! Which picture the menus show of an item (docs/spec-notes/item-fields.md §2.1, #9643):
//! the one answer for the Pip-Boy, barter, containers, item mods, repair, crafting and the
//! weapon wheel. The game layer keeps the paths scripts set and copies them here, as it
//! does the names ([`World::renamed`]), because the menus see only the world.

use crate::forms::ItemKind;
use crate::{FormId, World};
use std::collections::HashMap;

/// What decides an item's picture besides its record: the paths scripts set and the
/// player's sex. Not saved; the game layer gives them ([`World::set_item_icons`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemIcons {
    /// The game layer's revision of the paths scripts set: 0 for none.
    pub stamp: u64,
    /// The player is female.
    pub female_player: bool,
    /// ICON as scripts set it (SetTexturePath, SetIconPath, a biped setter's male icon).
    pub icon: HashMap<FormId, String>,
    /// ICO2 as scripts set it (SetBipedIconPath and SetBipedIconPathAlt's female icon).
    pub female_icon: HashMap<FormId, String>,
}

impl World<'_> {
    /// The paths scripts set and the player's sex, for [`World::item_icon`].
    pub fn set_item_icons(&mut self, icons: ItemIcons) {
        self.item_icons = icons;
    }

    /// The player's sex alone, the paths as they are.
    pub fn set_item_icons_sex(&mut self, female: bool) {
        self.item_icons.female_player = female;
    }

    /// What [`World::set_item_icons`] gave last.
    pub fn item_icons(&self) -> &ItemIcons {
        &self.item_icons
    }

    /// The picture the menus show of `item`, a path under `textures\`: a female player's
    /// apparel shows its female icon (ICO2) when it has one [hypothesis: observer check
    /// 9643-female-inventory-icon], everything else its icon (ICON). A path a script set
    /// stands in for the record's field, so an empty one leaves that field empty [design].
    /// A clone (TempCloneForm) without a path of its own shows its original's.
    pub fn item_icon(&self, item: FormId) -> Option<String> {
        let original = self.clone_original(item);
        let it = self.forms.item(original);
        let path = |set: &HashMap<FormId, String>, record: Option<&str>| {
            let set = set.get(&item).or_else(|| set.get(&original)).map(String::as_str);
            set.or(record).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string)
        };
        let female = self.item_icons.female_player && it.as_ref().is_some_and(|i| i.kind == ItemKind::Armor);
        female
            .then(|| path(&self.item_icons.female_icon, self.forms.female_icon(original)))
            .flatten()
            .or_else(|| path(&self.item_icons.icon, it.as_ref().and_then(|i| i.icon.as_deref())))
    }
}
