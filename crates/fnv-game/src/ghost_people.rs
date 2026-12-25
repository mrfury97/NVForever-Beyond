//! Dead Money's Ghost People: who they are, for the rules that are theirs alone (#8449).
//!
//! - **Who** [observed: the creature weapons audit of the ten masters, owner's install,
//!   docs/spec-notes/actors.md §10.6 "What it found"; the Ghost People's clips in
//!   `meshes\nvdlc01\creatures\ghosts`, `fnvtool bsa list` of DeadMoney - Main.bsa,
//!   docs/design/combat-ai.md §17.1]: a creature whose skeleton (MODL, followed through a
//!   template with Use Model/Animation, `crate::live_reads::skeleton_model`) is in the
//!   folder `nvdlc01\creatures\ghosts`, the one folder the Trappers, Harvesters and
//!   Seekers share. No EditorID, faction or combat style is read: the skeleton is what
//!   their clips (the sidesteps, the `1gt` throw) come with.
//! - **What is theirs** (owner decision 2026-12-19, #8905: the change narrowed to the
//!   Ghost People, every other actor as before): their combat style's dodge chance reads
//!   the usual encumbered speed (`crate::combat_style::encumbered_speed`), their dodges
//!   and steps back are sidesteps facing their target (nvforever `creature_pace`,
//!   `fnv_ai::Ai::sidesteps`), and a Ghost whose weapon list holds a grenade it carries
//!   holds it for a far target and throws it (`crate::rearm`, "Thrown at range";
//!   nvforever `npc_grenades`).

use fnv_sim::FormId;

use crate::game::Game;

/// The skeleton folder of the Ghost People, lower case, below `meshes\` (module notes).
pub const GHOST_PEOPLE_FOLDER: &str = "nvdlc01\\creatures\\ghosts\\";

/// Whether the skeleton model `model` (a MODL path as stored: either slash, any case,
/// with or without `meshes\`) is in the Ghost People's folder.
pub fn ghost_people_skeleton(model: &str) -> bool {
    let path = model.trim().to_ascii_lowercase().replace('/', "\\");
    let path = path.strip_prefix("meshes\\").unwrap_or(&path);
    path.starts_with(GHOST_PEOPLE_FOLDER)
}

impl Game<'_> {
    /// Whether `actor` (a reference) is one of Dead Money's Ghost People: a creature on
    /// their skeleton (module notes).
    pub fn is_ghost_people(&self, actor: FormId) -> bool {
        actor != FormId::PLAYER_REF && crate::live_reads::is_creature(self, actor) == Some(true) && ghost_people_skeleton(&crate::live_reads::skeleton_model(self, actor))
    }

    /// The speed `actor`'s combat style's Encumbered Speed Modifier reads in its dodge
    /// chance (docs/design/combat-ai.md §17.1), `walk` being its walking speed in units a
    /// second as slowed: for the Ghost People the usual encumbered speed times the share
    /// of its speed it keeps (`crate::combat_style::encumbered_speed`, #8449), for
    /// everyone else `walk`, as before (module notes).
    pub fn dodge_speed(&self, actor: FormId, walk: f32) -> f32 {
        if self.is_ghost_people(actor) {
            crate::combat_style::encumbered_speed(self.awareness.pace_of(actor))
        } else {
            walk
        }
    }

    /// Give the actor base `base` the skeleton model `model`, as SetCRESkeletonModel does
    /// (`crate::nvse_jip8`); for tests that make a fixture's creature one of the Ghost
    /// People.
    pub fn set_skeleton_model(&mut self, base: FormId, model: &str) {
        self.field_overrides.insert((base, "MODL/".to_string()), fnv_script::vm::XVal::Str(model.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ghost_people_folder_in_any_spelling() {
        for yes in ["NVDLC01\\Creatures\\Ghosts\\skeleton.nif", "meshes/nvdlc01/creatures/ghosts/skeleton.nif", " nvdlc01\\creatures\\ghosts\\Skeleton.NIF"] {
            assert!(ghost_people_skeleton(yes), "{yes}");
        }
        for no in ["Creatures\\Dog\\Skeleton.nif", "Creatures\\Ghoul\\Skeleton.nif", "creatures\\smspinebreaker\\skeleton.nif", "nvdlc01\\creatures\\ghostsx\\skeleton.nif", ""] {
            assert!(!ghost_people_skeleton(no), "{no}");
        }
    }
}
