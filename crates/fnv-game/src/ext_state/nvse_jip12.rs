//! What `nvse_jip12` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use crate::cond::Condition;
use fnv_sim::FormId;

/// ShowTextInputMenu's menu: what the engine draws and how the typing is held.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInput {
    pub callback: XVal,
    pub title: String,
    pub size: (f32, f32),
    pub offset: (f32, f32),
    pub min: usize,
    pub max: usize,
    pub digits_only: bool,
    pub enter_closes: bool,
    /// Current live text of the input box (kept synchronized with `TextEditMenu`'s input
    /// tile while open; updated by `SetTextInputString` and engine typing).
    pub text: String,
    /// SetTextInputString's text, for the engine to take.
    pub set_text: Option<String>,
}

/// A light the engine sees, for GetLightAmountAtPoint: where (game units), its reach and
/// its strength (as the detection round counts it).
pub type PointLight = ([f32; 3], f32, f32);

/// What the engine measures light from (`nvforever::detection`): the base light outdoors
/// in the sun, outdoors in shade, indoors (the cell's ambient), 0 to 1 each, and the lights.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightField {
    pub outdoors: Option<(f32, f32)>,
    pub interior: f32,
    pub lights: Vec<PointLight>,
}

/// The barter menu's trade, as the engine shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct BarterView {
    /// The caps the merchant has to trade with [documented: GetBarterGoldAlt, "the value
    /// displayed on the upper-right corner"].
    pub merchant_caps: i32,
    /// The merchant's container (whose items the player buys) and the player.
    pub stock: FormId,
    /// The items put up: bought from the merchant, sold by the player.
    pub bought: Vec<FormId>,
    pub sold: Vec<FormId>,
    /// The price multipliers shown, the discount of ShowBarterMenu counted: buying, selling.
    pub mult: [f32; 2],
    /// The same without the discount, for GetBarterPriceMult [observed: capture job
    /// `p53f_discount_prices_7355`, 2026-12-24, #9879].
    pub plain_mult: [f32; 2],
}

/// An item menu's list as the engine shows it: each row's index in the menu's whole list,
/// the item, and whether the row is shown (the filter lets it through). No owner: an
/// empty list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuList {
    pub owner: Option<FormId>,
    pub rows: Vec<(usize, FormId, bool)>,
}

/// An item menu's filters and lists, left (the player's) and right.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemMenuView {
    pub filter: [u8; 2],
    pub lists: [MenuList; 2],
}

/// A category-filter step applied synchronously by a script click (`ClickMenuButton` /
/// `ClickMenuTile`) on an open `ContainerMenu` (1008) or `BarterMenu` (1053), already
/// reflected in [`Jip12State::item_menus`] / [`Jip12State::item_filters`] and queued for
/// the engine's item-menu model to apply once without double-stepping [design].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingItemFilterStep {
    pub menu: u16,
    /// `0` = player list (`CM_Items*` / `BM_Items*`), `1` = container/merchant list (`CM_Container*` / `BM_Container*`).
    pub side: u8,
    pub delta: i32,
}

/// ShowQuantityMenu's menu.
#[derive(Debug, Clone, PartialEq)]
pub struct QuantityAsk {
    pub callback: XVal,
    pub max: i32,
    pub initial: i32,
}

/// What this batch keeps; all of it for the session [hypothesis: the pages say nothing
/// of saving, but the climate the page's ForceClimate locks is also lost to a load].
#[derive(Debug, Default)]
pub struct Jip12State {
    /// ForceClimate's climate.
    pub forced_climate: Option<FormId>,
    /// SetCurrentClimate's climate, and the worldspace it was set in.
    pub set_climate: Option<(FormId, FormId)>,
    /// SetWindDirection's angle.
    pub wind: Option<f32>,
    /// SetMoonTexture's paths, by phase.
    pub moons: BTreeMap<u8, String>,
    /// TriggerLightningFX asked for a flash.
    pub lightning: bool,
    /// The cells the engine keeps (exterior and interior).
    pub buffered: BTreeSet<FormId>,
    /// The engine has told the buffered cells.
    pub buffered_told: bool,
    pub light: Option<LightField>,
    /// Fast travels since the start, and each script's count at its last ask.
    pub fast_travels: u32,
    pub travels_seen: BTreeMap<(Option<FormId>, Option<FormId>), u32>,
    /// The loaded save's load order differs from this one.
    pub load_order_changed: bool,
    /// TogglePurgeOnUnload's references.
    pub purge: BTreeSet<FormId>,
    /// SetInternalMarker's forms.
    pub internal: BTreeMap<FormId, bool>,
    pub barter: Option<BarterView>,
    /// SetBarterPriceMult's multipliers, buying and selling, for the trade open.
    pub price_mults: [Option<f32>; 2],
    pub item_menus: BTreeMap<u16, ItemMenuView>,
    /// Each item menu's filters when it was last open, kept after it closes.
    pub item_filters: BTreeMap<u16, [u8; 2]>,
    /// Synchronous script-click category steps awaiting engine `MenuModel` application.
    pub pending_filter_steps: Vec<PendingItemFilterStep>,
    /// Counts of queued `By::Script` clicks on item-menu filter controls already applied
    /// synchronously, keyed by `(menu_code, tile)` so tile input does not double-advance.
    pub consumed_script_filter_clicks: Vec<(u16, fnv_ui::TileId, usize)>,
    /// The recipe menu: its category and the recipe highlighted.
    pub recipe_menu: Option<(Option<FormId>, Option<FormId>)>,
    /// AddRecipeCondition's conditions.
    pub recipe_conditions: BTreeMap<FormId, Vec<Condition>>,
    pub text_input: Option<TextInput>,
    pub quantity: Option<QuantityAsk>,
}

/// If `tile` is a category heading or filter arrow (or a child of one) in `ContainerMenu`
/// (1008) or `BarterMenu` (1053), returns `(menu_code, side, step)` where `side` is `0`
/// for the player list (`CM_Items*` / `BM_Items*`) and `1` for the container/merchant list
/// (`CM_Container*` / `BM_Container*`), and `step` is `+1` or `-1` [documented:
/// `menus\container_menu.xml`, `menus\barter_menu.xml`].
pub fn item_menu_filter_target(ui: &fnv_ui::Ui, tile: fnv_ui::TileId) -> Option<(u16, u8, i32)> {
    if !ui.is_live(tile) {
        return None;
    }
    let root = ui.root_of(tile);
    let menu = ui.tile(root).name.as_str();
    let code = if menu.eq_ignore_ascii_case("ContainerMenu") {
        crate::runner::CONTAINER_MENU
    } else if menu.eq_ignore_ascii_case("BarterMenu") {
        crate::game::menus::BARTER
    } else {
        return None;
    };
    let mut at = tile;
    while at != root {
        let name = ui.tile(at).name.as_str();
        let hit = if code == crate::runner::CONTAINER_MENU {
            if name.eq_ignore_ascii_case("CM_ItemsTitle") || name.eq_ignore_ascii_case("CM_Items_RightFilterArrow") {
                Some((0, 1))
            } else if name.eq_ignore_ascii_case("CM_Items_LeftFilterArrow") {
                Some((0, -1))
            } else if name.eq_ignore_ascii_case("CM_ContainerTitle") || name.eq_ignore_ascii_case("CM_Container_RightFilterArrow") {
                Some((1, 1))
            } else if name.eq_ignore_ascii_case("CM_Container_LeftFilterArrow") {
                Some((1, -1))
            } else {
                None
            }
        } else if name.eq_ignore_ascii_case("BM_ItemsTitle") || name.eq_ignore_ascii_case("BM_Items_RightFilterArrow") {
            Some((0, 1))
        } else if name.eq_ignore_ascii_case("BM_Items_LeftFilterArrow") {
            Some((0, -1))
        } else if name.eq_ignore_ascii_case("BM_ContainerTitle") || name.eq_ignore_ascii_case("BM_Container_RightFilterArrow") {
            Some((1, 1))
        } else if name.eq_ignore_ascii_case("BM_Container_LeftFilterArrow") {
            Some((1, -1))
        } else {
            None
        };
        if let Some((side, step)) = hit {
            return Some((code, side, step));
        }
        let Some(parent) = ui.tile(at).parent else { break };
        at = parent;
    }
    None
}

impl Game<'_> {
    /// The references TogglePurgeOnUnload marked in cells that leave the loaded area are
    /// deleted [documented: "deleted once its 3D is unloaded"].
    pub fn purge_left(&mut self, left: &[FormId]) {
        if self.other.jip12.purge.is_empty() {
            return;
        }
        let gone: Vec<FormId> = self.other.jip12.purge.iter().copied().filter(|&r| self.cell_of(r).is_some_and(|c| left.contains(&c))).collect();
        for r in gone {
            self.other.jip12.purge.remove(&r);
            let _ = self.world.set_deleted(r, true);
            // What scripts had it do ends with it, as on MarkForDelete (#7043).
            crate::functions::refs::drop_orders(self, r);
        }
    }

    /// Synchronously step `ContainerMenu` (1008) / `BarterMenu` (1053) JIP filter state
    /// when a script clicks one of their category headings or filter arrows (`ClickMenuButton`
    /// / `ClickMenuTile`), so an immediate `GetMenuItemFilter` read in the same script
    /// handler sees the updated category while queuing one engine-side model step without
    /// double-advancing when the queued tile clicks drain [design].
    pub fn apply_script_item_filter_click(&mut self, tile: fnv_ui::TileId, times: usize) -> bool {
        if times == 0 {
            return false;
        }
        let Some((code, side, step)) = item_menu_filter_target(&self.ui_tree, tile) else {
            return false;
        };
        if self.menu != Some(code) {
            return false;
        }
        let Some(view) = self.other.jip12.item_menus.get_mut(&code) else {
            return false;
        };
        let delta = step * (times as i32);
        let side_idx = usize::from(side);
        let next = (i32::from(view.filter[side_idx]) + delta).rem_euclid(6) as u8;
        view.filter[side_idx] = next;
        if self.tweaks.sync_categories {
            view.filter[1 - side_idx] = next;
        }
        let updated = view.filter;
        self.other.jip12.item_filters.insert(code, updated);
        self.other.jip12.pending_filter_steps.push(PendingItemFilterStep { menu: code, side, delta });
        if let Some((_, _, count)) = self.other.jip12.consumed_script_filter_clicks.iter_mut().find(|(m, t, _)| *m == code && *t == tile) {
            *count += times;
        } else {
            self.other.jip12.consumed_script_filter_clicks.push((code, tile, times));
        }
        true
    }

    /// Consume one already-applied script filter click for `tile`, returning `true` if
    /// the corresponding category step was already queued via [`Self::take_pending_item_filter_steps`].
    pub fn take_consumed_script_filter_click(&mut self, tile: fnv_ui::TileId) -> bool {
        let Some(pos) = self.other.jip12.consumed_script_filter_clicks.iter().position(|(_, t, count)| *t == tile && *count > 0) else {
            return false;
        };
        self.other.jip12.consumed_script_filter_clicks[pos].2 -= 1;
        if self.other.jip12.consumed_script_filter_clicks[pos].2 == 0 {
            self.other.jip12.consumed_script_filter_clicks.remove(pos);
        }
        true
    }

    /// ShowTextInputMenu's menu while open.
    pub fn text_input(&self) -> Option<&TextInput> {
        self.other.jip12.text_input.as_ref()
    }

    /// Whether SetWheelDisabled switched the companion wheel off for an actor.
    pub fn wheel_disabled(&self, actor: FormId) -> bool {
        self.jip_flags.contains(&(actor, "no_wheel"))
    }
}

impl Game<'_> {
    /// The recipe menu's category and highlighted recipe (`None`: closed).
    pub fn set_recipe_menu(&mut self, v: Option<(Option<FormId>, Option<FormId>)>) {
        self.other.jip12.recipe_menu = v;
    }
}
