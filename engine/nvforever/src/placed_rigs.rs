//! The door or activator rig a placed reference's node hierarchy gets
//! ([`nvf_play::script_draw::RigRole`]), attached the same way whether render streaming
//! drew the reference (world.rs) or a script enabled it at run time
//! (`nvf_play::script_draw`, #2420, #9139).

use crate::activators::ActivatorRig;
use crate::doors::DoorRig;
use bevy::prelude::*;
use nvf_assets::model::PreparedModel;
use nvf_play::script_draw::{RigRole, ScriptDrawnRole};
use std::collections::HashMap;
use std::sync::Arc;

/// What [`attach`] puts on a rig root.
pub struct Rigged<'a> {
    pub role: RigRole,
    pub reference: u32,
    pub base: u32,
    pub model: Arc<PreparedModel>,
    pub path: &'a str,
    pub nodes: HashMap<String, Entity>,
    /// ONAM "Open by Default" of the placement (doors).
    pub open_by_default: bool,
}

/// Put the rig of its role on the rig root `root`.
pub fn attach(commands: &mut Commands, root: Entity, r: Rigged) {
    match r.role {
        RigRole::Door => {
            commands.entity(root).insert(DoorRig::new(r.reference, r.model, r.path, r.nodes, r.open_by_default));
        }
        RigRole::Activator => {
            commands.entity(root).insert(ActivatorRig::new(r.reference, r.base, r.model, r.path, r.nodes));
        }
    }
}

/// A reference a script enabled at run time gets the rig render streaming's do: a door is
/// posed open and shut (#2420), a radio plays its Open and Close and lights its dial when
/// switched on (#9139).
pub fn script_drawn(mut commands: Commands, mut models: nvf_assets::model::ModelCtx, added: Query<(Entity, &ScriptDrawnRole), Added<ScriptDrawnRole>>) {
    for (e, d) in &added {
        let Some(model) = models.model(&d.path) else { continue };
        let role = d.role;
        attach(&mut commands, e, Rigged { role, reference: d.reference, base: d.base, model, path: &d.path, nodes: d.nodes.clone(), open_by_default: d.open_by_default });
        info!("{}: 0x{:08X} drawn at run time, rigged as render streaming's", if role == RigRole::Door { "door" } else { "activator" }, d.reference);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn rigged(app: &mut App, role: RigRole) -> Entity {
        app.world_mut()
            .run_system_once(move |mut commands: Commands| {
                let root = commands.spawn_empty().id();
                let model = Arc::new(PreparedModel::default());
                attach(&mut commands, root, Rigged { role, reference: 0x0A0C_C200, base: 0x0001_2345, model, path: "clutter\\radio.nif", nodes: HashMap::new(), open_by_default: false });
                root
            })
            .unwrap()
    }

    /// Issue #9139: a reference of the activator role (a script-enabled radio) gets the
    /// rig `activators::drive` plays its Open and Close on, keyed by its base for the
    /// receiver lookup; a door gets the door rig.
    #[test]
    fn an_activator_gets_the_activator_rig_and_a_door_the_door_rig() {
        let mut app = App::new();
        let radio = rigged(&mut app, RigRole::Activator);
        let rig = app.world().get::<ActivatorRig>(radio).expect("activator rig");
        assert_eq!((rig.form_id, rig.base), (0x0A0C_C200, 0x0001_2345));
        assert!(app.world().get::<DoorRig>(radio).is_none());
        let door = rigged(&mut app, RigRole::Door);
        assert!(app.world().get::<DoorRig>(door).is_some());
        assert!(app.world().get::<ActivatorRig>(door).is_none());
    }
}
