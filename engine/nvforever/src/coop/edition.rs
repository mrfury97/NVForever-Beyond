//! Store editions in co-op (#8026): players whose games come from different stores (Steam,
//! GOG, Epic Games Store) join each other when the only difference between their load orders
//! is a plugin one store ships on its own that holds no records.
//!
//! - [`STORE_ONLY`] lists those files, each with the edition it marks. GOG's
//!   `FalloutNV_lang.esp` is the first: in the GOG edition's `Data`, a 56-byte plugin with a
//!   `TES4` header only, no masters and no records; the ten masters are byte-identical to the
//!   Steam edition's [observed: the issue's comparison of a fresh GOG install with a Steam
//!   install, #8026]. The Epic edition was not checked; its files, if any, go here too.
//! - A file counts only when its name is on the list **and** it holds no records (the
//!   plugin opened has nothing but its header). A plugin of that name with records is a mod
//!   like any other and is compared.
//! - It is left out of the comparison only at the end of the load order (after it, nothing
//!   but other such files). A plugin's form IDs take its place in the load order at runtime
//!   (`fnv_esm::loadorder`), so one in the middle moves every plugin after it by one slot:
//!   two games that differ by it would name different records by the same form ID. There it
//!   stays in the comparison, and the games differ as before [design].
//! - What is left out names this game's edition ([`Compared::edition`], `""` for none),
//!   which goes to the other side with the join; a different one only brings a notice
//!   ([`notice`]), never a refusal. Any other difference still refuses the join.

use fnv_util::words::{tr, trf};

/// A plugin a store edition ships on its own, holding no records.
pub(super) struct StoreFile {
    /// The file's name (compared without regard to case).
    pub name: &'static str,
    /// The edition it marks, as the notice shows it.
    pub edition: &'static str,
}

/// The record-less store files known [observed: #8026, see the module's notes].
pub(super) const STORE_ONLY: &[StoreFile] = &[StoreFile { name: "FalloutNV_lang.esp", edition: "GOG" }];

/// One plugin of the load order: its name, and whether it holds no records (its header only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadOrderEntry {
    pub name: String,
    pub record_less: bool,
}

/// The load order as co-op compares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Compared {
    /// The plugins compared, in order.
    pub plugins: Vec<String>,
    /// The editions of the store files left out, `+`-joined in load order (`""`: none).
    pub edition: String,
    /// The store files left out, and those kept because a plugin loads after them (for the
    /// log).
    pub left_out: Vec<String>,
    pub kept: Vec<String>,
}

/// The store file `e` is, if it is one: its name on the list and no records in it.
fn store_file(e: &LoadOrderEntry) -> Option<&'static StoreFile> {
    if !e.record_less {
        return None;
    }
    STORE_ONLY.iter().find(|f| f.name.eq_ignore_ascii_case(&e.name))
}

/// The load order co-op compares: `plugins` without the record-less store files at its end.
pub(super) fn compared(plugins: &[LoadOrderEntry]) -> Compared {
    let tail = plugins.iter().rev().take_while(|e| store_file(e).is_some()).count();
    let (kept_part, tail_part) = plugins.split_at(plugins.len() - tail);
    let editions: Vec<&str> = tail_part.iter().filter_map(store_file).map(|f| f.edition).collect();
    Compared {
        plugins: kept_part.iter().map(|e| e.name.clone()).collect(),
        edition: editions.join("+"),
        left_out: tail_part.iter().map(|e| e.name.clone()).collect(),
        kept: kept_part.iter().filter(|e| store_file(e).is_some()).map(|e| e.name.clone()).collect(),
    }
}

/// How the notice names an edition: its name, or for none of the store files our own words.
fn label(edition: &str) -> String {
    if edition.is_empty() {
        tr("another store").to_string()
    } else {
        edition.to_string()
    }
}

/// What the player is told when the other side's edition differs (our own words; the
/// original has no co-op). `name`: the guest asking (on the host), None for the host.
pub(super) fn notice(name: Option<&str>, mine: &str, theirs: &str) -> String {
    let (mine, theirs) = (label(mine), label(theirs));
    match name {
        Some(name) => trf(
            "You and {name} have different editions of the game ({mine} / {theirs}). Co-op works, but the same edition is recommended.",
            &[("name", &name), ("mine", &mine), ("theirs", &theirs)],
        ),
        None => trf(
            "You and the host have different editions of the game ({mine} / {theirs}). Co-op works, but the same edition is recommended.",
            &[("mine", &mine), ("theirs", &theirs)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, record_less: bool) -> LoadOrderEntry {
        LoadOrderEntry { name: name.into(), record_less }
    }

    fn steam() -> Vec<LoadOrderEntry> {
        ["FalloutNV.esm", "DeadMoney.esm", "GunRunnersArsenal.esm"].iter().map(|n| entry(n, false)).collect()
    }

    /// GOG's record-less `FalloutNV_lang.esp` at the end is left out: the GOG game compares
    /// the same load order as the Steam one, and names its edition.
    #[test]
    fn a_record_less_store_file_at_the_end_is_left_out() {
        let mut gog = steam();
        gog.push(entry("falloutnv_lang.ESP", true));
        let (a, b) = (compared(&steam()), compared(&gog));
        assert_eq!(a.plugins, b.plugins);
        assert_eq!((a.edition.as_str(), b.edition.as_str()), ("", "GOG"));
        assert_eq!(b.left_out, vec!["falloutnv_lang.ESP".to_string()]);
    }

    /// A file of that name that holds records is a mod like any other: compared, no edition.
    #[test]
    fn a_store_files_name_with_records_is_compared() {
        let mut odd = steam();
        odd.push(entry("FalloutNV_lang.esp", false));
        let c = compared(&odd);
        assert_eq!(c.plugins.len(), 4);
        assert_eq!(c.edition, "");
        assert_ne!(c.plugins, compared(&steam()).plugins);
    }

    /// Any other difference still differs: a plugin one side has, and the store file in the
    /// middle of the load order (it would move the plugins after it by one slot).
    #[test]
    fn any_other_difference_is_compared() {
        let mut modded = steam();
        modded.push(entry("SomeMod.esp", false));
        assert_ne!(compared(&modded).plugins, compared(&steam()).plugins);
        let mut gog_modded = steam();
        gog_modded.push(entry("FalloutNV_lang.esp", true));
        gog_modded.push(entry("SomeMod.esp", false));
        let c = compared(&gog_modded);
        assert_ne!(c.plugins, compared(&modded).plugins);
        assert_eq!((c.edition.as_str(), c.kept.len()), ("", 1));
        // A record-less plugin not on the list is compared too.
        let mut empty = steam();
        empty.push(entry("Empty.esp", true));
        assert_ne!(compared(&empty).plugins, compared(&steam()).plugins);
    }

    /// The notice names both editions, and the guest asking on the host.
    #[test]
    fn the_notice_names_both_editions() {
        assert_eq!(
            notice(None, "", "GOG"),
            "You and the host have different editions of the game (another store / GOG). Co-op works, but the same edition is recommended."
        );
        assert_eq!(
            notice(Some("Courier"), "GOG", ""),
            "You and Courier have different editions of the game (GOG / another store). Co-op works, but the same edition is recommended."
        );
    }
}
