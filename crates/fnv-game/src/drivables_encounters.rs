//! Session-backed Drivables encounter and race requests [design].

use std::collections::BTreeMap;

use fnv_script::vm::{Value, XVal};
use fnv_sim::FormId;

use crate::functions::{Args, Ctx};
use crate::trace::EventKind;
use crate::Game;

#[derive(Debug, Clone)]
pub struct EncounterSpec {
    pub anchor: FormId,
    /// The first base supplies the leader.
    pub actor_bases: Vec<FormId>,
    /// Names supplied by the encounter configuration.
    pub required_variables: Vec<String>,
}

#[derive(Debug)]
pub struct Encounter {
    pub leader: FormId,
    pub members: Vec<FormId>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RaceSetup {
    pub laps: u32,
    pub player_vehicle: Option<FormId>,
    pub opponents: Vec<FormId>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum RaceState {
    #[default]
    Idle,
    SetupQueued(RaceSetup),
    Running(RaceSetup),
    EndQueued,
}

#[derive(Debug, Default)]
pub struct DrivablesEncounters {
    pub traffic_driver_pool: Vec<FormId>,
    /// Assigned drivers start in wander mode. Phase 5A consumes these assignments.
    pub wandering: BTreeMap<FormId, FormId>,
    pub encounter_specs: BTreeMap<FormId, EncounterSpec>,
    pub encounters: BTreeMap<FormId, Encounter>,
    pub race: RaceState,
}

impl DrivablesEncounters {
    /// Forget references created after the save being loaded.
    pub(crate) fn for_world(mut self, world: &fnv_sim::World<'_>) -> Self {
        let exists = |id: FormId| !id.is_dynamic() || world.peek(id).is_some_and(|r| !r.deleted());
        self.wandering.retain(|&vehicle, driver| exists(vehicle) && exists(*driver));
        self.encounters.retain(|_, encounter| {
            if !exists(encounter.leader) {
                return false;
            }
            encounter.members.retain(|&member| exists(member));
            !encounter.members.is_empty()
        });
        self
    }

    /// Acknowledge setup only after the host has created a race.
    pub fn race_started(&mut self) -> bool {
        if !matches!(self.race, RaceState::SetupQueued(_)) {
            return false;
        }
        let RaceState::SetupQueued(setup) = std::mem::take(&mut self.race) else {
            unreachable!()
        };
        self.race = RaceState::Running(setup);
        true
    }

    /// Acknowledge completion or cancellation after processing the end request.
    pub fn race_ended(&mut self) -> bool {
        if self.race != RaceState::EndQueued {
            return false;
        }
        self.race = RaceState::Idle;
        true
    }
}

fn actor_base(game: &Game, id: FormId) -> bool {
    matches!(
        game.data.sig(id).as_ref(),
        Some(b"NPC_" | b"CREA" | b"LVLN" | b"LVLC")
    )
}

impl Game<'_> {
    fn add_drivable_driver(&mut self, vehicle: FormId, explicit: Option<FormId>) -> Option<FormId> {
        if !self.present(vehicle) || self.other.drivables.encounters.wandering.contains_key(&vehicle) {
            return None;
        }
        let base = explicit.or_else(|| {
            self.other
                .drivables
                .encounters
                .traffic_driver_pool
                .iter()
                .copied()
                .find(|&base| actor_base(self, base))
        })?;
        if !actor_base(self, base) {
            return None;
        }
        let reference = self.world.get(vehicle).ok()?;
        let (vehicle_base, cell, pos, rot) =
            (reference.base, reference.cell, reference.pos, reference.rot);
        if !self.other.drivables.definitions.contains_key(&vehicle_base) {
            return None;
        }
        let driver = self.create_at(base, cell, pos, rot).ok()?;
        if self.def_following(driver, |_| false).is_none() {
            let _ = self.world.set_deleted(driver, true);
            return None;
        }
        self.other
            .drivables
            .encounters
            .wandering
            .insert(vehicle, driver);
        Some(driver)
    }

    fn start_drivable_encounter(&mut self, quest: FormId) -> Result<FormId, &'static str> {
        if !self.quests.get(&quest).is_some_and(|state| state.running) {
            return Err("The encounter quest is not running.");
        }
        if self
            .other
            .drivables
            .encounters
            .encounters
            .contains_key(&quest)
        {
            return Err("The encounter is already active.");
        }
        let spec = self
            .other
            .drivables
            .encounters
            .encounter_specs
            .get(&quest)
            .ok_or("The encounter has no spawn configuration.")?;
        let variables = self
            .data
            .quests
            .get(&quest)
            .and_then(|def| def.script)
            .and_then(|script| self.data.enabled_script(script))
            .map(|unit| &unit.unit.variables)
            .ok_or("The encounter quest has no compiled script.")?;
        if spec.required_variables.is_empty()
            || !spec.required_variables.iter().all(|name| {
                variables
                    .iter()
                    .any(|var| var.name.eq_ignore_ascii_case(name))
            })
        {
            return Err("The quest script is missing encounter variables.");
        }
        if spec.actor_bases.is_empty()
            || !spec.actor_bases.iter().all(|&base| actor_base(self, base))
        {
            return Err("The encounter has no valid member bases.");
        }
        if !self.present(spec.anchor) {
            return Err("The encounter anchor is unavailable.");
        }
        let anchor = self
            .world
            .get(spec.anchor)
            .map_err(|_| "The encounter anchor is unavailable.")?;
        let (cell, pos, rot) = (anchor.cell, anchor.pos, anchor.rot);
        let bases = spec.actor_bases.clone();
        let mut members = Vec::with_capacity(bases.len());
        for base in bases {
            if let Ok(member) = self.create_at(base, cell, pos, rot) {
                members.push(member);
                if self.def_following(member, |_| false).is_some() {
                    continue;
                }
            }
            for member in members {
                let _ = self.world.set_deleted(member, true);
            }
            return Err("An encounter member could not be spawned.");
        }
        let leader = members[0];
        self.other
            .drivables
            .encounters
            .encounters
            .insert(quest, Encounter { leader, members });
        self.dispatch_event(
            "Drv:OnEncounterSpawn",
            vec![XVal::Ref(quest.0), XVal::Ref(leader.0)],
            Some(quest),
        );
        Ok(leader)
    }

    fn drivable_encounter_alive(&self, quest: FormId) -> usize {
        self.other
            .drivables
            .encounters
            .encounters
            .get(&quest)
            .map_or(0, |encounter| {
                encounter
                    .members
                    .iter()
                    .filter(|&&member| self.present(member) && !self.is_dead(member))
                    .count()
            })
    }

    /// End the encounter after the host observes its termination.
    pub fn finish_drivable_encounter(&mut self, quest: FormId) -> bool {
        if self
            .other
            .drivables
            .encounters
            .encounters
            .remove(&quest)
            .is_none()
        {
            return false;
        }
        self.dispatch_event("Drv:OnEncounterEnd", vec![XVal::Ref(quest.0)], Some(quest));
        true
    }

    fn queue_drivable_race(&mut self, args: &Args) -> bool {
        if self.other.drivables.encounters.race != RaceState::Idle {
            return false;
        }
        let Ok(laps) = (if args.is_empty() {
            Ok(3.0)
        } else {
            args.num(0)
        }) else {
            return false;
        };
        if laps.fract() != 0.0 || !(1.0..=f64::from(u32::MAX)).contains(&laps) {
            return false;
        }
        let player_vehicle = args.opt_form(1);
        if args.len() > 1
            && !player_vehicle.is_some_and(|base| self.other.drivables.definitions.contains_key(&base))
        {
            return false;
        }
        let opponents = if args.len() > 2 {
            let Some(list) = args
                .opt_form(2)
                .filter(|&id| self.data.sig(id) == Some(*b"FLST"))
            else {
                return false;
            };
            let bases = crate::functions::list_members(self, list);
            if bases.len() > 16
                || !bases
                    .iter()
                    .all(|base| self.other.drivables.definitions.contains_key(base))
            {
                return false;
            }
            bases
        } else {
            Vec::new()
        };
        self.other.drivables.encounters.race = RaceState::SetupQueued(RaceSetup {
            laps: laps as u32,
            player_vehicle,
            opponents,
        });
        true
    }

    fn refuse_drivable_encounter(&mut self, reason: &str) {
        self.emit(EventKind::MessageShown {
            message: FormId(0),
            text: Some(reason.into()),
            buttons: Vec::new(),
            hidden: Vec::new(),
        });
        (crate::ext_calls::EXTENDER.queue_corner_message)(self, reason, "", crate::ext_state::nvse_hud::CORNER_SECONDS);
    }
}

pub(crate) fn call(game: &mut Game, ctx: &Ctx, args: &Args) -> Result<Value, String> {
    let value = match ctx.opcode {
        0x42EF => {
            let subject = ctx.on.or(ctx.self_ref);
            let base = if args.is_empty() {
                Some(None)
            } else {
                args.opt_form(0).map(Some)
            };
            let driver = subject
                .zip(base)
                .and_then(|(vehicle, base)| game.add_drivable_driver(vehicle, base));
            Value::Ref(driver.map_or(0, |driver| driver.0))
        }
        0x42F0 => {
            let started = args
                .opt_form(0)
                .ok_or("Choose an encounter quest.")
                .and_then(|quest| game.start_drivable_encounter(quest));
            match started {
                Ok(leader) => Value::Ref(leader.0),
                Err(reason) => {
                    game.refuse_drivable_encounter(reason);
                    Value::Ref(0)
                }
            }
        }
        0x42F1 => Value::Num(
            args.opt_form(0)
                .map_or(0, |quest| game.drivable_encounter_alive(quest)) as f64,
        ),
        0x42F6 => Value::bool(game.queue_drivable_race(args)),
        0x42F7 => {
            let race = &mut game.other.drivables.encounters.race;
            let queued = matches!(race, RaceState::SetupQueued(_) | RaceState::Running(_));
            if queued {
                *race = RaceState::EndQueued;
            }
            Value::bool(queued)
        }
        _ => unreachable!(),
    };
    Ok(value)
}
