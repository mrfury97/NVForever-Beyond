//! What `nvse_items` and the rules share, apart from the functions that work on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

impl Game<'_> {
    /// The ammo a weapon can load: its NAM0, an AMMO or a form list of them.
    pub fn weapon_ammo(&self, weapon: FormId) -> Vec<FormId> {
        let a = match crate::live_reads::record_value(self, weapon, "NAM0", "") {
            Some(XVal::Ref(r)) if r != 0 => FormId(r),
            _ => return Vec::new(),
        };
        if self.data.sig(a) == Some(*b"FLST") {
            crate::functions::list_members(self, a)
        } else {
            vec![a]
        }
    }

    /// A reference's position and rotation (radians).
    pub fn ref_pos_rot(&mut self, r: FormId) -> Option<([f32; 3], [f32; 3])> {
        self.world.get(r).ok().map(|s| (s.pos, s.rot))
    }
}
