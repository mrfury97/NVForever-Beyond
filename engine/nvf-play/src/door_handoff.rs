//! The `child-world-door-handoff` settings row (Gameplay › Game), off by
//! default (#3052, maintainer decision 2026-12-13 on #4286).
//!
//! On, the persistent actors of a child worldspace (one with a parent worldspace: Freeside,
//! the Strip, Oasis) are handed to the AI, at its Low level while off screen, once a load
//! door into that worldspace is among the cells drawn, and that worldspace counts as
//! buffered meanwhile (`nvforever::residents::Core::take_cells`,
//! `nvforever::cell_buffer::CellBuffer::note_doors`). Off (the default), neither happens
//! and the residents and the buffer are what they were before the row: no such actor
//! joins ahead of the player.
//!
//! [design] The original has not been observed to hand such actors to its Low process
//! level at those doors (docs/design/actor-behaviour.md §5.9), so the row stays off until
//! it has.

use bevy::prelude::*;

use crate::settings::{add_setting, Setting};

/// The settings row `child-world-door-handoff`.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct ChildWorldHandoff {
    pub on: bool,
}

pub struct ChildWorldHandoffPlugin;

impl Plugin for ChildWorldHandoffPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChildWorldHandoff>();
        add_setting(
            app,
            Setting {
                key: "child-world-door-handoff",
                group: crate::pause::GROUP_MENUS,
                label: "Actors behind world doors",
                note: "Let persistent actors beyond a load door into a child worldspace start their routines before you enter. This door trigger is unconfirmed in the original game.",
                switches: "",
                get: |w| w.resource::<ChildWorldHandoff>().on,
                set: |w, on| w.resource_mut::<ChildWorldHandoff>().on = on,
                slider: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_is_off_until_switched_on() {
        let mut app = App::new();
        app.add_plugins(ChildWorldHandoffPlugin);
        let row = &app.world().resource::<crate::settings::Settings>().list()[0];
        assert_eq!(row.key, "child-world-door-handoff");
        let (get, set) = (row.get, row.set);
        assert!(!get(app.world()));
        set(app.world_mut(), true);
        assert!(app.world().resource::<ChildWorldHandoff>().on);
        set(app.world_mut(), false);
        assert!(!get(app.world()));
    }
}
