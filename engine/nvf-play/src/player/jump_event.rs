use fnv_extender::traits::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_phys::character::CharacterStep;
use fnv_sim::FormId;

use crate::script::{with_world, ScriptState};
use crate::sim::SimState;

#[derive(Message)]
pub(super) struct JumpStarted(FormId);

#[derive(SystemParam)]
pub(super) struct JumpEvents<'w> {
    script: Option<Res<'w, ScriptState>>,
    out: MessageWriter<'w, JumpStarted>,
}

impl JumpEvents<'_> {
    pub(super) fn record(&mut self, actor: FormId, step: &CharacterStep) {
        if step.jump_started && self.script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.has_itr_jump_start_handlers()) {
            self.out.write(JumpStarted(actor));
        }
    }
}

pub(super) fn dispatch(mut jumps: MessageReader<JumpStarted>, mut script: Option<ResMut<ScriptState>>, mut sim: Option<ResMut<SimState>>) {
    for &JumpStarted(actor) in jumps.read() {
        if let (Some(rt), Some(sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim.as_deref_mut()) {
            with_world(rt, sim, |rt| rt.game.itr_jump_start(actor));
        }
    }
}

#[cfg(test)]
mod tests;
