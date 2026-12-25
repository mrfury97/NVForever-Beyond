//! Owner-scoped scene state shared by native picking, animation and playback.
use super::*;
use fnv_codemod::phase3b::{FacialVoice, Interaction, MotionState};

type Rig = (OwnerScope, HandleToken);
#[derive(Default)]
pub(super) struct Scene {
    prompts: BTreeMap<u32, (OwnerScope, Interaction)>,
    poses: BTreeMap<Rig, [f32; 3]>,
    next_motion: u32,
    motions: BTreeMap<u32, Motion>,
    faces: BTreeMap<Rig, Face>,
    voices: BTreeMap<Rig, (HandleToken, FacialVoice)>,
}
struct Motion {
    owner: OwnerScope,
    rig: HandleToken,
    goal: [f32; 3],
    speed: f32,
    ground: bool,
    state: MotionState,
}
#[derive(Default)]
struct Face {
    targets: Vec<String>,
    explicit: BTreeMap<String, f32>,
    driven: BTreeMap<String, f32>,
}
impl Face {
    fn resolve(&self, name: &str) -> Result<&str, String> {
        let mut found = self
            .targets
            .iter()
            .filter(|n| n.as_str() == name || n.rsplit_once('/').is_some_and(|(_, s)| s == name));
        let first = found
            .next()
            .ok_or_else(|| format!("unknown morph {name:?}"))?;
        if found.next().is_some() {
            return Err(format!("ambiguous morph {name:?}; use mesh/target"));
        }
        Ok(first)
    }
}
impl Scene {
    pub(super) fn occupied(&self, id: u32) -> bool {
        self.prompts.contains_key(&id)
    }
    pub(super) fn retire(&mut self, o: &OwnerScope) {
        self.prompts.retain(|_, (owner, _)| owner != o);
        self.poses.retain(|(owner, _), _| owner != o);
        self.motions.retain(|_, m| &m.owner != o);
        self.faces.retain(|(owner, _), _| owner != o);
        self.voices.retain(|(owner, _), _| owner != o);
    }
    pub(super) fn remove(&mut self, t: HandleToken) {
        self.prompts.retain(|_, (_, p)| p.rig != Some(t));
        self.poses.retain(|(_, rig), _| *rig != t);
        self.motions.retain(|_, m| m.rig != t);
        self.faces.retain(|(_, rig), _| *rig != t);
        for (rig, (sound, _)) in &self.voices {
            if *sound == t {
                if let Some(f) = self.faces.get_mut(rig) {
                    f.driven.clear();
                }
            }
        }
        self.voices
            .retain(|(_, rig), (sound, _)| *rig != t && *sound != t);
    }
    fn anchor(&self, owner: &OwnerScope, p: &Interaction) -> Option<Vec3> {
        let base = match p.rig {
            Some(t) => Vec3::from_array(*self.poses.get(&(owner.clone(), t))?),
            None => Vec3::ZERO,
        };
        Some(base + Vec3::from_array(p.position))
    }
    pub(super) fn start(
        &mut self,
        owner: &OwnerScope,
        rig: HandleToken,
        goal: [f32; 3],
        speed: f32,
        ground: bool,
    ) -> Result<u32, String> {
        if !goal.iter().all(|x| x.is_finite() && x.abs() <= 1e7)
            || !(0.001..=10000.).contains(&speed)
        {
            return Err("invalid motion destination or speed".into());
        }
        let id = self
            .next_motion
            .checked_add(1)
            .ok_or("motion ticket space exhausted")?;
        self.cancel(owner, rig);
        if self.motions.values().filter(|m| &m.owner == owner).count() >= 128 {
            let old = self
                .motions
                .iter()
                .find(|(_, m)| &m.owner == owner && m.state != MotionState::Moving)
                .map(|(&i, _)| i)
                .ok_or("motion limit")?;
            self.motions.remove(&old);
        }
        self.next_motion = id;
        self.motions.insert(
            id,
            Motion {
                owner: owner.clone(),
                rig,
                goal,
                speed,
                ground,
                state: MotionState::Moving,
            },
        );
        Ok(id)
    }
    pub(super) fn cancel(&mut self, owner: &OwnerScope, rig: HandleToken) {
        for m in self
            .motions
            .values_mut()
            .filter(|m| &m.owner == owner && m.rig == rig && m.state == MotionState::Moving)
        {
            m.state = MotionState::Cancelled;
        }
    }
    pub(super) fn status(
        &mut self,
        owner: &OwnerScope,
        id: u32,
        cancel: bool,
    ) -> Result<MotionState, String> {
        let m = self
            .motions
            .get_mut(&id)
            .filter(|m| &m.owner == owner)
            .ok_or("unknown motion")?;
        let before = m.state;
        if cancel && before == MotionState::Moving {
            m.state = MotionState::Cancelled;
        }
        Ok(before)
    }
    pub(super) fn morph(
        &mut self,
        owner: &OwnerScope,
        rig: HandleToken,
        name: String,
        weight: Option<f32>,
    ) -> Result<(), String> {
        if weight.is_some_and(|w| !(0.0..=1.0).contains(&w)) {
            return Err("weight must be in 0..1".into());
        }
        let f = self
            .faces
            .get_mut(&(owner.clone(), rig))
            .ok_or("rig has no active morphs")?;
        let key = f.resolve(&name)?.to_owned();
        if let Some(w) = weight {
            f.explicit.insert(key, w);
        } else {
            f.explicit.remove(&key);
        }
        Ok(())
    }
    pub(super) fn validate_voice(
        &self,
        owner: &OwnerScope,
        rig: HandleToken,
        spec: &FacialVoice,
    ) -> Result<(), String> {
        let f = self
            .faces
            .get(&(owner.clone(), rig))
            .ok_or("rig has no active morphs")?;
        if spec.fade_ms > 5000
            || spec.channels.len() > fnv_voice::lip::CHANNELS
            || (spec.jaw.is_none() && (spec.lip.is_none() || spec.channels.is_empty()))
        {
            return Err("provide a jaw fallback or mapped lip channels; fade <= 5000 ms".into());
        }
        if let Some(jaw) = &spec.jaw {
            f.resolve(jaw)?;
        }
        for (channel, name) in &spec.channels {
            fnv_voice::lip::channel(channel).ok_or("unknown LIP channel")?;
            f.resolve(name)?;
        }
        Ok(())
    }
    pub(super) fn bind(
        &mut self,
        owner: &OwnerScope,
        rig: HandleToken,
        sound: HandleToken,
        spec: FacialVoice,
    ) {
        let key = (owner.clone(), rig);
        if let Some(f) = self.faces.get_mut(&key) {
            f.driven.clear();
        }
        self.voices.insert(key, (sound, spec));
    }
    pub(super) fn unregister(&mut self, owner: &OwnerScope, id: u32) -> bool {
        if self.prompts.get(&id).is_some_and(|(o, _)| o == owner) {
            self.prompts.remove(&id);
            true
        } else {
            false
        }
    }
}
impl Phase3bState {
    // [design] FormId zero cannot identify a real interior. Resolve the
    // owner's named cell at use time: registration can precede the queued
    // DefineInteriorCell command, and a removed cell must stop matching.
    fn interaction_here(&self, owner: &OwnerScope, prompt: &Interaction, loc: Location) -> bool {
        if prompt.world == 0 && prompt.interior == Some(0) {
            if let Some((key, name)) = prompt.key.strip_prefix("@cell/").and_then(|s| s.rsplit_once('/')) {
                let Some((id, address)) = loc.interior.and_then(|id| self.interior_by_form.get(&id).map(|a| (id, a))) else {
                    return false;
                };
                return !name.is_empty()
                    && address.1 == key
                    && self.interior_cells.get(address).is_some_and(|cell| cell.form_id == id && &cell.owner == owner);
            }
        }
        prompt.interior == loc.interior && (loc.interior.is_some() || prompt.world == loc.world)
    }

    pub(super) fn register(
        &mut self,
        owner: &OwnerScope,
        spec: Interaction,
    ) -> Result<u32, String> {
        if [&spec.key, &spec.label, &spec.action]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 96 || s.chars().any(char::is_control))
            || !spec.position.iter().all(|n| n.is_finite())
            || !(0.1..=96.).contains(&spec.radius)
        {
            return Err("invalid interaction text, anchor or radius".into());
        }
        let entries = &self.scene.prompts;
        if entries.values().filter(|(o, _)| o == owner).count() >= 128
            || entries
                .values()
                .any(|(o, p)| o == owner && p.key == spec.key)
        {
            return Err("duplicate interaction or prompt limit".into());
        }
        let id = self
            .alloc_portal_form_id()
            .ok_or("no free interaction ids")?;
        self.scene.prompts.insert(id, (owner.clone(), spec));
        Ok(id)
    }
}
impl Phase3bBridge {
    pub fn pick_interaction(
        &self,
        loc: Location,
        eye: [f32; 3],
        dir: [f32; 3],
        reach: f32,
        mut visible: impl FnMut([f32; 3]) -> bool,
    ) -> Option<(u32, String, String, f32)> {
        let s = self.lock();
        let scene = &s.scene;
        let mut best = None;
        for (&id, (owner, p)) in &scene.prompts {
            if !s.interaction_here(owner, p, loc) {
                continue;
            }
            let Some(at) = scene.anchor(owner, p) else {
                continue;
            };
            let delta = at - Vec3::from_array(eye);
            let proj = delta.dot(Vec3::from_array(dir));
            let dist = delta.length();
            if proj <= 0.
                || dist > reach
                || delta.length_squared() - proj * proj > p.radius * p.radius
            {
                continue;
            }
            if best.is_none_or(|(_, _, d)| dist < d) && visible(at.to_array()) {
                best = Some((id, p, dist));
            }
        }
        best.map(|(id, p, d)| (id, p.label.clone(), p.action.clone(), d))
    }
    pub fn activate_interaction(&self, id: u32, loc: Location, eye: [f32; 3], reach: f32) -> bool {
        let mut s = self.lock();
        let Some((owner, p)) = s.scene.prompts.get(&id) else {
            return false;
        };
        let Some(at) = s.scene.anchor(owner, p) else {
            return true;
        };
        if s.interaction_here(owner, p, loc)
            && at.distance(Vec3::from_array(eye)) <= reach
            && s.pending_v031_events.len() < 512
        {
            let ev = ExtensionEvent::InteractableActivated {
                owner_mod_id: owner.mod_id.to_string(),
                handle: id,
                key: p.key.clone(),
                position: at.to_array(),
            };
            let owner = owner.clone();
            s.pending_v031_events.push_back((owner, ev));
        }
        true
    }
    pub fn rig_ready(
        &self,
        o: &OwnerScope,
        t: HandleToken,
        pos: [f32; 3],
        mut targets: Vec<String>,
    ) {
        let mut s = self.lock();
        s.scene.poses.insert((o.clone(), t), pos);
        if !targets.is_empty() {
            targets.sort();
            targets.dedup();
            s.scene.faces.insert(
                (o.clone(), t),
                Face {
                    targets,
                    ..Default::default()
                },
            );
        }
    }
    pub fn advance_rig(
        &self,
        o: &OwnerScope,
        t: HandleToken,
        mut pos: [f32; 3],
        dt: f32,
        mut phys: Option<&mut crate::phys::PhysState>,
    ) -> [f32; 3] {
        let mut s = self.lock();
        if let Some(m) = s
            .scene
            .motions
            .values_mut()
            .find(|m| &m.owner == o && m.rig == t && m.state == MotionState::Moving)
        {
            let mut remaining = dt.max(0.) * m.speed;
            for _ in 0..64 {
                let from = Vec3::from_array(pos);
                let mut delta = Vec3::from_array(m.goal) - from;
                if m.ground {
                    delta.z = 0.;
                }
                let len = delta.length();
                let step = if m.ground {
                    remaining.min(8.)
                } else {
                    remaining
                };
                let mut next = from + delta.normalize_or_zero() * step.min(len);
                if m.ground {
                    let Some(p) = phys.as_deref_mut() else {
                        m.state = MotionState::NoSupport;
                        break;
                    };
                    let Some(hit) = p.ground_below(next.to_array(), 18., 32.) else {
                        m.state = MotionState::NoSupport;
                        break;
                    };
                    if hit.normal[2] < 0.65 {
                        m.state = MotionState::Blocked;
                        break;
                    }
                    next.z = hit.point[2];
                    let lift = Vec3::Z * 1.;
                    if p.codemod_sweep_capsule(
                        (from + lift).to_array(),
                        (next + lift).to_array(),
                        12.,
                        64.,
                        None,
                    )
                    .is_some()
                    {
                        m.state = MotionState::Blocked;
                        break;
                    }
                }
                pos = next.to_array();
                if step >= len {
                    m.state = MotionState::Arrived;
                    break;
                }
                remaining -= step;
                if remaining <= 0. {
                    break;
                }
            }
        }
        if let Some(at) = s.scene.poses.get_mut(&(o.clone(), t)) {
            *at = pos;
        }
        pos
    }
    pub fn mix_face(&self, o: &OwnerScope, t: HandleToken, names: &[String], weights: &mut [f32]) {
        let s = self.lock();
        if let Some(f) = s.scene.faces.get(&(o.clone(), t)) {
            for (n, w) in names.iter().zip(weights) {
                if let Some(v) = f.explicit.get(n).or_else(|| f.driven.get(n)) {
                    *w = *v;
                }
            }
        }
    }
    pub(crate) fn voice(&self, key: &Rig) -> Option<FacialVoice> {
        self.lock()
            .scene
            .voices
            .iter()
            .find(|((o, _), (sound, _))| *o == key.0 && *sound == key.1)
            .map(|(_, (_, v))| v.clone())
    }
    pub(crate) fn drive_voice(&self, key: &Rig, values: &[(String, f32)]) -> bool {
        let mut s = self.lock();
        let Some((rig, _)) = s
            .scene
            .voices
            .iter()
            .find(|((o, _), (sound, _))| *o == key.0 && *sound == key.1)
        else {
            return false;
        };
        let rig = rig.clone();
        let Some(f) = s.scene.faces.get_mut(&rig) else {
            return false;
        };
        f.driven.clear();
        for (name, v) in values {
            if let Ok(n) = f.resolve(name) {
                f.driven.insert(n.to_owned(), v.clamp(0., 1.));
            }
        }
        true
    }
}
