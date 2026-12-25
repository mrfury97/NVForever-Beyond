//! The Pip-Boy's labels from the load order's string settings (#1443).
//!
//! The menu files name a game setting for most of the Pip-Boy's words (`inventory_menu.xml`'s
//! `IM_Headline_PlayerWGInfo` shows `&-sInventoryWeight;`, `stats_menu.xml`'s
//! `stats_tailline_status` shows `&-sStatsStatus;`, `map_menu.xml`'s `MM_Headline_Title`
//! `&-sData;`, `item_stats_display.xml`'s `WeightInfo` `&-sInventoryWeightUpper;`)
//! [documented: the menu files of `Fallout - Misc.bsa`]. The page names and tabs have
//! settings of their own that no menu file names (`sStats`, `sInventoryItems`,
//! `sInventoryWeapons` … `sInventoryAmmo`, `sLocalMapTabText` … `sCommsTabText`)
//! [observed: a Russian install's language plugin defines them, and each one's text there is
//! the word of the place it is used here, 2026-11-08, docs/spec-notes/pipboy.md §4 "The words"].
//!
//! The English masters define none of these settings [observed: FalloutNV.esm and the
//! add-ons, 2026-11-08], so an English install shows NVForever's own words, the ones
//! written beside each name at its use. A localized install's language plugin defines
//! them, and its words are drawn [design].
//!
//! The settings are read once, when the simulation's tables are built ([`set`]): the load
//! order is fixed for the run.

use fnv_sim::settings::Setting;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The load order's string settings by name without case, trimmed, empty ones left out.
static DEFINED: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Keep the load order's string settings for [`label`] (once a run; a later call is
/// ignored).
pub fn set(settings: &HashMap<String, Setting>) {
    let _ = DEFINED.set(strings(settings));
}

fn strings(settings: &HashMap<String, Setting>) -> HashMap<String, String> {
    settings
        .iter()
        .filter_map(|(k, v)| match v {
            Setting::Str(s) if !s.trim().is_empty() => Some((k.to_ascii_lowercase(), s.trim().to_string())),
            _ => None,
        })
        .collect()
}

/// The setting `name`'s text when the load order defines it, else `ours`, NVForever's own
/// word for that place.
pub fn label(name: &str, ours: &'static str) -> &'static str {
    label_in(DEFINED.get(), name, ours)
}

/// The setting `name`'s text when the load order defines it, else NVForever's own label
/// for it in the game strings table (`fnv_ui::strings::BUILT_IN`, written from the setting's
/// name and its menu's use; LEGAL.md): for the hints the hand-built pages had no word of
/// their own for (#1896, #1897) [design].
pub fn built_in_label(name: &str) -> &'static str {
    label(name, fnv_ui::strings::built_in(name).unwrap_or_default())
}

/// The setting `name`'s text when the load order defines it, else `ours` in the language
/// NVForever's own words are shown in (`lang/`): for the HUD, the prompts and the menus that
/// a localized install names in its language plugin and an English one leaves to our words
/// (#5956) [design].
pub fn word(name: &str, ours: &'static str) -> &'static str {
    label(name, fnv_util::words::tr(ours))
}

/// An armour's class as the item cards write it: the setting `sArmorWeightLight`,
/// `sArmorWeightMedium` or `sArmorWeightHeavy` when the load order defines it [documented: the
/// names, GECK wiki "Settings"; hypothesis: that the original's card reads them, from their
/// names], else NVForever's own word in the chosen language, on a line of its own: "Light" is
/// a lamp's and "Medium" a size elsewhere in the language files (#3399) [design].
pub fn armour_class(class: fnv_sim::forms::ArmorClass) -> &'static str {
    use fnv_sim::forms::ArmorClass;
    use fnv_util::words::tr_for;
    match class {
        ArmorClass::Light => label("sArmorWeightLight", tr_for("Light", "Light (armour class)")),
        ArmorClass::Medium => label("sArmorWeightMedium", tr_for("Medium", "Medium (armour class)")),
        ArmorClass::Heavy => label("sArmorWeightHeavy", tr_for("Heavy", "Heavy (armour class)")),
    }
}

/// A prompt's verb as [`word`], without the `:` a localized install's setting ends with
/// (`sTargetTypeOpen`, `sTargetTypeTake`, `sSteal`, `sSearch` … end with one) [observed:
/// the GMST records of a Russian install's `FalloutNV_lang.esp`, read with `fnvtool esm decode --edid`, 2026-12-14, #5956]: the prompt puts the name on the line below the verb [design; hypothesis:
/// the colon joins verb and name on one line in the original].
pub fn verb(name: &str, ours: &'static str) -> &'static str {
    no_colon(word(name, ours))
}

fn no_colon(w: &str) -> &str {
    let t = w.trim_end();
    t.strip_suffix(':').map_or(t, str::trim_end)
}

fn label_in<'a>(defined: Option<&'a HashMap<String, String>>, name: &str, ours: &'a str) -> &'a str {
    defined.and_then(|m| m.get(&name.to_ascii_lowercase())).map_or(ours, String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_defined_setting_wins_else_our_word() {
        let mut s = HashMap::new();
        s.insert("sinventoryweight".to_string(), Setting::Str("Вс".into()));
        s.insert("sinventorycaps".to_string(), Setting::Str("  ".into()));
        s.insert("fsomething".to_string(), Setting::Float(1.0));
        let m = strings(&s);
        assert_eq!(label_in(Some(&m), "sInventoryWeight", "Wg"), "Вс");
        // Empty, missing or not a string: our word.
        assert_eq!(label_in(Some(&m), "sInventoryCaps", "Caps"), "Caps");
        assert_eq!(label_in(Some(&m), "sStatsHP", "HP"), "HP");
        assert_eq!(label_in(Some(&m), "fSomething", "x"), "x");
        // Before the settings are read (tests, the viewer): our word.
        assert_eq!(label_in(None, "sInventoryWeight", "Wg"), "Wg");
    }

    #[test]
    fn a_verb_drops_the_settings_colon() {
        assert_eq!(no_colon("Xyzzy:"), "Xyzzy");
        assert_eq!(no_colon("Plugh: "), "Plugh");
        assert_eq!(no_colon("Open"), "Open");
        assert_eq!(no_colon("Open: Goodsprings"), "Open: Goodsprings");
        // Before the settings are read: our word.
        assert_eq!(verb("sTargetTypeOpen", "Open"), "Open");
    }

    #[test]
    fn the_hints_settings_have_built_in_labels() {
        // The hints that read NVForever's labels (`built_in_label`) each have one.
        for name in ["sInventoryEquip", "sInventoryDrop", "sInventoryHotKey", "sTravel", "sMakeActiveQuest", "sTune", "sPlaceMarker", "sShowLocation", "sShowActiveNotes", "sShowAllNotes", "sPlayAudio", "sStopAudio", "sNextChallenge"] {
            assert!(fnv_ui::strings::built_in(name).is_some_and(|w| !w.is_empty()), "{name}");
        }
    }
}
