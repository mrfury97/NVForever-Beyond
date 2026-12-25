//! Pack identity, read-only ride eligibility, vehicle status queries, lifecycle commands, horse state, and NPC rides/routes.
//! See ext-drivables.md, ext-drivables-status.md, ext-drivables-lifecycle.md, ext-drivables-horses.md, and ext-drivables-rides.md.
use crate::functions::{base_of, Args, Ctx};
use crate::game::Game;
use crate::{mod_files, GameData};
use fnv_script::vm::{Value, XVal};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

const ADDONS: &str = "config/NewVegasDrivables/addons";
const SESSION_LIMIT: usize = 64;
const ACCESS_LIMIT: usize = 1024;
const MAX_RESTORE_DISTANCE: f32 = 256.0;

#[derive(Debug, Clone, Copy)]
pub struct VehicleSpec {
    pub max_health: f64,
    pub fuel_capacity: Option<f64>,
    pub tyre_count: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct Restoration {
    pub component: FormId,
    pub repair_skill: u8,
}

#[derive(Debug)]
pub struct VehicleDefinition {
    pub pack: String,
    pub id: String,
    pub template: Option<String>,
    pub living_mount: bool,
}

/// Vehicle type codes documented in the Drivables author guide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum VehicleType {
    #[default]
    Unknown = 0,
    Road = 1,
    Motorcycle = 2,
    HumanPowered = 3,
    Hover = 4,
    Aircraft = 5,
    Boat = 6,
    LivingMount = 7,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleState {
    pub vehicle_type: VehicleType,
    pub locked: bool,
    pub fault: Option<String>,
    pub wrecked: bool,
    pub driver: Option<FormId>,
    /// Passenger seats are one-based and omit the driver and empty seats.
    pub passengers: BTreeMap<u32, FormId>,
    pub speed_mps: Option<f64>,
    pub health: Option<f64>,
    /// Rounded health percentage reported by the vehicle system.
    pub condition_percent: Option<u8>,
    pub fuel_litres: Option<f64>,
    pub fuel_capacity_litres: Option<f64>,
    pub engine_running: bool,
    pub reserved_for: Option<FormId>,
    pub required_race: Option<FormId>,
    pub player_key: Option<FormId>,
    pub water_blocked: bool,
    pub theft_confirmation_required: bool,
    pub hostile: bool,
    pub not_ready: bool,
    pub supports_npc_driver: bool,
    pub spec: Option<VehicleSpec>,
    pub parking_cell: Option<FormId>,
    pub parking_pos: [f32; 3],
    pub parking_rot: [f32; 3],
    pub punctured: BTreeSet<u8>,
    pub restoration: Option<Restoration>,
    pub service_restricted: bool,
    pub recovery_restricted: bool,
}

impl VehicleState {
    pub fn from_spec(
        spec: VehicleSpec,
        cell: Option<FormId>,
        pos: [f32; 3],
        rot: [f32; 3],
    ) -> Self {
        Self {
            spec: Some(spec),
            parking_cell: cell,
            parking_pos: pos,
            parking_rot: rot,
            health: Some(spec.max_health),
            condition_percent: Some(100),
            fuel_litres: spec.fuel_capacity,
            fuel_capacity_litres: spec.fuel_capacity,
            ..Self::default()
        }
    }

    fn occupied(&self) -> bool {
        self.driver.is_some() || !self.passengers.is_empty() || self.reserved_for.is_some()
    }

    fn claims(&self, actor: FormId) -> bool {
        self.driver == Some(actor)
            || self.passengers.values().any(|&passenger| passenger == actor)
            || self.reserved_for == Some(actor)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum HorseCommand {
    #[default]
    Free = 0,
    Follow = 1,
    Wait = 2,
}

/// A registered horse's state, keyed by its placed actor reference.
#[derive(Debug, Clone)]
pub struct HorseState {
    pub player_owned: bool,
    pub command: HorseCommand,
    pub name: Option<String>,
    pub bond: f64,
    /// Speed, endurance and nerve, in that order.
    pub traits: [u8; 3],
    pub stamina: f64,
    pub stamina_enabled: bool,
    pub panicking: bool,
    pub has_tack: bool,
    pub moving: bool,
    pub manure_queued: bool,
}

impl Default for HorseState {
    fn default() -> Self {
        Self {
            player_owned: false,
            command: HorseCommand::Free,
            name: None,
            bond: 0.0,
            traits: [3; 3],
            stamina: 100.0,
            stamina_enabled: true,
            panicking: false,
            has_tack: true,
            moving: false,
            manure_queued: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct DrivablesHorses {
    pub stable: BTreeMap<FormId, HorseState>,
    pub selected: Option<FormId>,
    pub mounted: Option<FormId>,
}

impl DrivablesHorses {
    /// Keep horse state only for dynamic references in the restored world.
    pub(crate) fn for_world(mut self, world: &fnv_sim::World<'_>) -> Self {
        let exists =
            |id: FormId| !id.is_dynamic() || world.peek(id).is_some_and(|r| !r.deleted());
        self.stable.retain(|&horse, _| exists(horse));
        self.selected = self.selected.filter(|&horse| exists(horse));
        self.mounted = self.mounted.filter(|&horse| exists(horse));
        self
    }

    fn set_command(&mut self, id: FormId, command: HorseCommand) {
        if command == HorseCommand::Follow {
            for (&other, horse) in &mut self.stable {
                if other != id && horse.command == HorseCommand::Follow {
                    horse.command = HorseCommand::Wait;
                }
            }
        }
        self.stable.get_mut(&id).expect("validated horse").command = command;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RideVehicle {
    pub seats: u8,
    pub ready: bool,
}

#[derive(Debug)]
pub enum RideGoal {
    Route(Vec<RoutePoint>),
    Wander,
    Destination(FormId),
    Chase(FormId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RideEnd {
    Arrived = 0,
    Aborted = 1,
    Stopped = 2,
    DriverLost = 3,
    Wrecked = 4,
    Handover = 5,
    WorldReset = 6,
    Robbed = 7,
}

#[derive(Debug, Clone)]
pub struct RoutePoint {
    pub position: [f32; 3],
    pub mark: Option<(String, f64)>,
}

#[derive(Debug)]
pub struct Ride {
    pub driver: FormId,
    pub goal: RideGoal,
    pub pending: bool,
    pub speed: Option<f64>,
    pub aggression: f64,
    pub player_seat: Option<u8>,
    next_point: usize,
    wait: Option<f64>,
}

impl Ride {
    fn state(&self) -> u8 {
        if self.pending {
            return 1;
        }
        match self.goal {
            RideGoal::Route(_) => 2,
            RideGoal::Wander => 3,
            RideGoal::Destination(_) => 4,
            RideGoal::Chase(_) => 5,
        }
    }
}

#[derive(Debug, Default)]
pub struct DrivablesRides {
    /// Phase 1 registered vehicle references and Phase 3 availability snapshots.
    pub vehicles: BTreeMap<FormId, RideVehicle>,
    pub rides: BTreeMap<FormId, Ride>,
    /// Occupied one-based seats published by the Phase 2/3 occupancy owner.
    pub occupied_seats: BTreeMap<FormId, Vec<u8>>,
    pub routes: BTreeMap<String, Vec<RoutePoint>>,
    /// The motion policy requested by DrvStopRide, for the host to consume.
    pub stopped_motion: BTreeMap<FormId, bool>,
    recording: Option<(String, Vec<RoutePoint>)>,
}

fn route_key(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')))
    .then(|| name.to_ascii_lowercase())
}

impl DrivablesRides {
    /// Discard requests that refer to dynamic references absent in the loaded world.
    pub(crate) fn for_world(mut self, world: &fnv_sim::World<'_>) -> Self {
        let exists =
            |id: FormId| !id.is_dynamic() || world.peek(id).is_some_and(|r| !r.deleted());
        self.vehicles.retain(|&vehicle, _| exists(vehicle));
        self.occupied_seats.retain(|&vehicle, _| exists(vehicle));
        self.stopped_motion.retain(|&vehicle, _| exists(vehicle));
        self.rides.retain(|&vehicle, ride| {
            exists(vehicle)
                && exists(ride.driver)
                && match ride.goal {
                    RideGoal::Destination(target) | RideGoal::Chase(target) => exists(target),
                    RideGoal::Route(_) | RideGoal::Wander => true,
                }
        });
        self
    }

    /// Record a sample from the host's current mounted transform.
    pub fn sample_route(&mut self, position: [f32; 3]) -> bool {
        let Some((_, points)) = self.recording.as_mut() else {
            return false;
        };
        if !position.iter().all(|v| v.is_finite()) {
            return false;
        }
        points.push(RoutePoint {
            position,
            mark: None,
        });
        true
    }

    fn player_ride(&self) -> Option<FormId> {
        self.rides
            .iter()
            .find_map(|(&id, ride)| ride.player_seat.map(|_| id))
    }
}

#[derive(Debug, Default)]
pub struct DrivablesState {
    pub pack_names: BTreeMap<String, String>,
    pub definitions: BTreeMap<FormId, VehicleDefinition>,
    pub lifecycle_specs: BTreeMap<FormId, VehicleSpec>,
    pub references: BTreeMap<FormId, VehicleState>,
    pub mounting: BTreeSet<FormId>,
    pub horses: DrivablesHorses,
    pub rides: DrivablesRides,
    pub encounters: crate::drivables_encounters::DrivablesEncounters,
}

impl DrivablesState {
    /// Register a vehicle base with its lifecycle spec on the shared store.
    pub fn register_base(&mut self, base: FormId, spec: VehicleSpec) -> bool {
        if base.0 == 0
            || !spec.max_health.is_finite()
            || spec.max_health <= 0.0
            || spec
                .fuel_capacity
                .is_some_and(|value| !value.is_finite() || value <= 0.0)
            || spec.tyre_count > 6
        {
            return false;
        }
        self.lifecycle_specs.insert(base, spec);
        true
    }

    pub fn vehicle(&self, vehicle: FormId) -> Option<&VehicleState> {
        self.references.get(&vehicle)
    }

    /// Set the session restrictions supplied by the host's race state.
    pub fn set_restrictions(&mut self, vehicle: FormId, service: bool, recovery: bool) -> bool {
        let Some(status) = self.references.get_mut(&vehicle) else {
            return false;
        };
        status.service_restricted = service;
        status.recovery_restricted = recovery;
        true
    }

    /// Reconcile carried vehicle state and driver/passenger seats with a restored world.
    pub(crate) fn restore_session(
        &mut self,
        specs: BTreeMap<FormId, VehicleSpec>,
        mut references: BTreeMap<FormId, VehicleState>,
        world: &fnv_sim::World<'_>,
    ) {
        self.lifecycle_specs = specs;
        let exists =
            |id: FormId| !id.is_dynamic() || world.peek(id).is_some_and(|r| !r.deleted());
        references.retain(|&vehicle, state| {
            state.driver = state.driver.filter(|&actor| exists(actor));
            state.passengers.retain(|_, &mut actor| exists(actor));
            state.reserved_for = state.reserved_for.filter(|&actor| exists(actor));
            exists(vehicle)
        });
        self.references = references;
    }

    fn driven_by(&self, actor: FormId) -> Option<FormId> {
        self.references
            .iter()
            .find_map(|(&reference, status)| (status.driver == Some(actor)).then_some(reference))
    }

    fn ride_of(&self, actor: FormId) -> Option<(FormId, &VehicleState)> {
        self.references.iter().find_map(|(&vehicle, status)| {
            (status.driver == Some(actor)
                || status.passengers.values().any(|&passenger| passenger == actor))
            .then_some((vehicle, status))
        })
    }

    pub(crate) fn load(data: &GameData) -> Self {
        let mut state = Self::default();
        let mut folders = mod_files::entries_in(ADDONS);
        folders.sort_unstable_by_key(|name| name.to_ascii_lowercase());
        for folder in folders {
            if let Err(reason) = state.load_pack(data, &format!("{ADDONS}/{folder}")) {
                tracing::warn!("Drivables pack {folder}: {reason}");
            }
        }
        state
    }

    fn load_pack(&mut self, data: &GameData, folder: &str) -> Result<(), String> {
        let manifest_path = format!("{folder}/pack.ini");
        // Other entries in the add-ons directory need no processing.
        let Some(bytes) = mod_files::read_data_file(&manifest_path) else {
            return Ok(());
        };
        let manifest = parse_ini(&bytes)?;
        let version = field(&manifest, "pack", "iformatversion")?;
        if version != "1" {
            return Err(format!("unsupported format version {version}"));
        }
        let id = field(&manifest, "pack", "sid")?.to_ascii_lowercase();
        let name = field(&manifest, "pack", "sname")?.to_owned();
        if self.pack_names.contains_key(&id) {
            return Err(format!("duplicate pack ID {id}"));
        }
        if let Some(required) = manifest
            .get("pack")
            .and_then(|pack| pack.get("srequiredplugins"))
        {
            for plugin in list(required) {
                plugin_index(data, plugin)?;
            }
        }

        let mut definitions = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for path in list(field(&manifest, "files", "svehicles")?) {
            if !path.to_ascii_lowercase().ends_with(".ini")
                || path.contains([':', '\0'])
                || path
                    .split(['/', '\\'])
                    .any(|p| p.is_empty() || p.ends_with([' ', '.']))
            {
                return Err(format!("invalid vehicle path {path}"));
            }
            let bytes = mod_files::read_data_file(&format!("{folder}/{path}"))
                .ok_or_else(|| format!("missing vehicle file {path}"))?;
            let sections = parse_ini(&bytes)?;
            let mut found = false;
            for (section, fields) in &sections {
                let Some(vehicle_id) = section
                    .strip_prefix("vehicle ")
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                else {
                    continue;
                };
                found = true;
                let base = resolve_form(data, field(&sections, section, "sform")?)?;
                let living_mount = match data.sig(base).as_ref() {
                    Some(b"CONT") => false,
                    Some(b"CREA" | b"NPC_") => true,
                    _ => {
                        return Err(format!(
                            "{path}: vehicle {vehicle_id} must name a CONT or actor base"
                        ))
                    }
                };
                if self.definitions.contains_key(&base)
                    || definitions.contains_key(&base)
                    || !ids.insert(vehicle_id.to_owned())
                {
                    return Err(format!(
                        "{path}: duplicate vehicle ownership for {vehicle_id} ({base})"
                    ));
                }
                definitions.insert(
                    base,
                    VehicleDefinition {
                        pack: id.clone(),
                        id: vehicle_id.to_owned(),
                        template: fields.get("stemplate").cloned(),
                        living_mount,
                    },
                );
            }
            if !found {
                return Err(format!("{path}: no named Vehicle section"));
            }
        }
        if definitions.is_empty() {
            return Err("empty vehicle list".into());
        }
        self.pack_names.insert(id, name);
        self.definitions.extend(definitions);
        Ok(())
    }
}

type Ini = BTreeMap<String, BTreeMap<String, String>>;

fn parse_ini(bytes: &[u8]) -> Result<Ini, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| e.to_string())?
        .trim_start_matches('\u{feff}');
    let mut sections = Ini::new();
    let mut section = None;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            let name = name.trim().to_ascii_lowercase();
            if name.is_empty() || sections.contains_key(&name) {
                return Err(format!(
                    "invalid or duplicate section on line {}",
                    index + 1
                ));
            }
            section = Some(sections.entry(name).or_default());
        } else if let (Some(fields), Some((key, value))) =
            (section.as_deref_mut(), line.split_once('='))
        {
            let key = key.trim().to_ascii_lowercase();
            if key.is_empty() || fields.insert(key, value.trim().to_owned()).is_some() {
                return Err(format!("invalid or duplicate key on line {}", index + 1));
            }
        } else {
            return Err(format!("invalid INI line {}", index + 1));
        }
    }
    Ok(sections)
}

fn field<'a>(ini: &'a Ini, section: &str, key: &str) -> Result<&'a str, String> {
    ini.get(section)
        .and_then(|s| s.get(key))
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing [{section}] {key}"))
}

fn list(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim).filter(|s| !s.is_empty())
}

fn plugin_index(data: &GameData, plugin: &str) -> Result<u32, String> {
    data.load_order
        .iter()
        .position(|name| name.eq_ignore_ascii_case(plugin))
        .filter(|&index| index < 0xff)
        .map(|index| index as u32)
        .ok_or_else(|| format!("inactive plugin {plugin}"))
}

fn resolve_form(data: &GameData, value: &str) -> Result<FormId, String> {
    let invalid = || format!("invalid qualified FormID {value}");
    let (plugin, local) = value.split_once('|').ok_or_else(invalid)?;
    let local = local.trim();
    let local = local
        .strip_prefix("0x")
        .or_else(|| local.strip_prefix("0X"))
        .unwrap_or(local);
    let local = u32::from_str_radix(local, 16)
        .ok()
        .filter(|&id| id > 0 && id <= 0x00ff_ffff)
        .ok_or_else(invalid)?;
    Ok(FormId((plugin_index(data, plugin.trim())? << 24) | local))
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleUseFailure {
    Allowed = 0,
    Vehicle = 1,
    Actor = 2,
    DeadOrWrecked = 3,
    Occupied = 4,
    AlreadyAboard = 5,
    Race = 6,
    Fault = 7,
    Locked = 8,
    MissingKey = 9,
    Water = 10,
    Ownership = 11,
    HostileHorse = 12,
    NotReady = 13,
    UnsupportedNpc = 14,
    Capacity = 15,
}

impl Game<'_> {
    fn vehicle_definition(&self, vehicle: FormId) -> Option<&VehicleDefinition> {
        let definitions = &self.other.drivables.definitions;
        if definitions.is_empty()
            || self.temp_item(vehicle).is_some()
            || self.world.peek(vehicle).is_some_and(|s| s.deleted())
        {
            return None;
        }
        definitions.get(&base_of(self, vehicle)?)
    }

    pub fn is_drivable(&self, vehicle: FormId) -> bool {
        self.vehicle_definition(vehicle).is_some()
    }

    pub fn vehicle_use_failure(&mut self, vehicle: FormId, actor: FormId) -> VehicleUseFailure {
        use VehicleUseFailure::*;
        let Some(definition) = self.vehicle_definition(vehicle) else {
            return Vehicle;
        };
        if !self.present(vehicle) {
            return Vehicle;
        }
        let player = actor == FormId::PLAYER_REF;
        let valid_actor = if player {
            self.world.peek(actor).is_none() || self.present(actor)
        } else {
            self.present(actor) && self.def_following(actor, |_| false).is_some()
        };
        if actor == vehicle || !valid_actor {
            return Actor;
        }
        let drivables = &self.other.drivables;
        let existing = drivables.references.get(&vehicle);
        let defaults = VehicleState::default();
        let state = existing.unwrap_or(&defaults);
        let horse = definition.living_mount;
        let key = state.player_key;
        if self.is_dead(actor) || state.wrecked || (horse && self.is_dead(vehicle)) {
            return DeadOrWrecked;
        }
        if state.occupied() {
            return Occupied;
        }
        if drivables.mounting.contains(&actor)
            || drivables
                .references
                .values()
                .any(|state| state.claims(actor))
        {
            return AlreadyAboard;
        }
        if state
            .required_race
            .is_some_and(|race| self.actor_race(actor) != Some(race))
        {
            return Race;
        }
        if state.fault.is_some() {
            return Fault;
        }
        if state.locked {
            return Locked;
        }
        if player && key.is_some_and(|key| self.world.item_count(actor, key).unwrap_or(0) <= 0) {
            return MissingKey;
        }
        if state.water_blocked {
            Water
        } else if state.theft_confirmation_required
            || (player && self.owned_by_other(vehicle).is_some())
        {
            Ownership
        } else if horse && state.hostile {
            HostileHorse
        } else if state.not_ready {
            NotReady
        } else if !player && !state.supports_npc_driver {
            UnsupportedNpc
        } else if (existing.is_none() && drivables.references.len() >= ACCESS_LIMIT)
            || drivables
                .references
                .values()
                .filter(|state| state.occupied())
                .count()
                >= SESSION_LIMIT
        {
            Capacity
        } else {
            Allowed
        }
    }
}

/// The two eligibility conditions report an invalid actor for a null argument.
pub(crate) fn checks_condition_actor(opcode: u16) -> bool {
    matches!(opcode, 0x430b | 0x430c)
}

pub fn call(
    g: &mut Game,
    name: &str,
    subject: Option<FormId>,
    args: &[XVal],
) -> Option<Result<XVal, String>> {
    use crate::live_reads::as_form;
    let vehicle = subject.unwrap_or(FormId(0));
    let value = match name {
        "isdrivable" => u8::from(g.is_drivable(vehicle)),
        "drvgetvehicleusefailure" | "canusevehicle" => {
            let result = g.vehicle_use_failure(vehicle, as_form(args.first()).unwrap_or(FormId(0)));
            if name == "canusevehicle" {
                u8::from(result == VehicleUseFailure::Allowed)
            } else {
                result as u8
            }
        }
        _ => return None,
    };
    Some(Ok(XVal::Num(f64::from(value))))
}

fn form_value(form: Option<FormId>) -> Value {
    Value::Ref(form.map_or(0, |form| form.0))
}

/// Read the session snapshot for a Phase 2 status command from `Game::other.drivables`.
pub(crate) fn query(game: &mut Game, ctx: &Ctx, args: &Args) -> Result<Value, String> {
    let subject = ctx.on.or(ctx.self_ref);
    let state = &game.other.drivables;
    let value = match ctx.opcode {
        0x42E3 => form_value(state.ride_of(FormId::PLAYER_REF).map(|(vehicle, _)| vehicle)),
        0x42FA..=0x42FC | 0x42FE | 0x42FF => {
            let actor = subject.filter(|&actor| {
                actor.0 != 0
                    && (actor == FormId::PLAYER_REF
                        || game.def_following(actor, |_| false).is_some())
            });
            let ride = actor.and_then(|actor| state.ride_of(actor));
            match ctx.opcode {
                0x42FA => Value::bool(
                    ride.is_some_and(|(_, v)| {
                        v.driver == actor && v.vehicle_type != VehicleType::LivingMount
                    }),
                ),
                0x42FB => Value::bool(
                    ride.is_some_and(|(_, v)| {
                        v.driver == actor && v.vehicle_type == VehicleType::LivingMount
                    }),
                ),
                0x42FC => form_value(ride.map(|(vehicle, _)| vehicle)),
                0x42FE => Value::bool(ride.is_some_and(|(_, v)| v.driver != actor)),
                0x42FF => {
                    Value::bool(ride.is_some_and(|(vehicle, _)| args.opt_form(0) == Some(vehicle)))
                }
                _ => unreachable!(),
            }
        }
        _ => {
            let vehicle = match ctx.opcode {
                0x42E4 | 0x42E5 | 0x42F3 if !args.is_empty() => args.opt_form(0),
                _ => subject,
            };
            let status = vehicle.and_then(|vehicle| state.references.get(&vehicle));
            match ctx.opcode {
                0x42E4 => Value::Num(status.and_then(|v| v.health).unwrap_or(-1.0)),
                0x42E5 => Value::Num(status.and_then(|v| v.fuel_litres).unwrap_or(-1.0)),
                0x42F3 => Value::bool(status.is_some_and(|v| v.fault.is_some())),
                0x42FD => form_value(status.and_then(|v| v.driver)),
                0x4301 => Value::Num(status.map_or(0.0, |v| f64::from(v.vehicle_type as u8))),
                0x4302 => Value::Num(status.map_or(0.0, |v| v.passengers.len() as f64)),
                0x4303 => {
                    let seat = args
                        .int(0)
                        .ok()
                        .and_then(|seat| u32::try_from(seat).ok())
                        .filter(|&seat| seat > 0);
                    form_value(
                        status
                            .zip(seat)
                            .and_then(|(v, seat)| v.passengers.get(&seat).copied()),
                    )
                }
                0x4304 => Value::Num(status.and_then(|v| v.speed_mps).unwrap_or(-1.0)),
                0x4305 => Value::bool(status.is_some_and(|v| {
                    v.engine_running
                        && !matches!(
                            v.vehicle_type,
                            VehicleType::HumanPowered | VehicleType::LivingMount
                        )
                })),
                0x4306 => Value::bool(status.is_some_and(|v| v.locked)),
                0x4307 => Value::bool(
                    status.is_some_and(|v| v.driver.is_some() || !v.passengers.is_empty()),
                ),
                0x4308 => Value::bool(status.is_some_and(|v| v.wrecked)),
                0x4309 => {
                    Value::Num(status.and_then(|v| v.condition_percent).map_or(-1.0, f64::from))
                }
                0x430A => {
                    Value::Num(status.and_then(|v| v.fuel_capacity_litres).unwrap_or(-1.0))
                }
                _ => unreachable!(),
            }
        }
    };
    Ok(value)
}

impl Game<'_> {
    fn track_drivable(&mut self, vehicle: FormId) -> bool {
        if !self.present(vehicle) {
            return false;
        }
        if let Some(existing) = self.other.drivables.references.get(&vehicle) {
            if existing.spec.is_some() {
                return true;
            }
        }
        let Ok(reference) = self.world.get(vehicle) else {
            return false;
        };
        let Some(&spec) = self.other.drivables.lifecycle_specs.get(&reference.base) else {
            return false;
        };
        let (cell, pos, rot) = (reference.cell, reference.pos, reference.rot);
        let entry = self
            .other
            .drivables
            .references
            .entry(vehicle)
            .or_insert_with(|| VehicleState::from_spec(spec, cell, pos, rot));
        if entry.spec.is_none() {
            entry.spec = Some(spec);
            entry.parking_cell = cell;
            entry.parking_pos = pos;
            entry.parking_rot = rot;
            entry.health.get_or_insert(spec.max_health);
            if entry.condition_percent.is_none() {
                let h = entry.health.unwrap_or(spec.max_health);
                entry.condition_percent =
                    Some(((h / spec.max_health) * 100.0).round().clamp(0.0, 100.0) as u8);
            }
            if entry.fuel_litres.is_none() {
                entry.fuel_litres = spec.fuel_capacity;
            }
            if entry.fuel_capacity_litres.is_none() {
                entry.fuel_capacity_litres = spec.fuel_capacity;
            }
        }
        true
    }

    /// Commit a driver's seat for the host or the player-facing mount command.
    pub fn mount_drivable_actor(&mut self, vehicle: FormId, actor: FormId) -> bool {
        if actor == vehicle
            || !self.present(actor)
            || self.is_dead(actor)
            || (actor != FormId::PLAYER_REF && self.def_following(actor, |_| false).is_none())
            || self.other.drivables.ride_of(actor).is_some()
            || !self.track_drivable(vehicle)
        {
            return false;
        }
        let status = self.other.drivables.references.get_mut(&vehicle).unwrap();
        if status.wrecked || status.locked || status.fault.is_some() || status.driver.is_some() {
            return false;
        }
        status.driver = Some(actor);
        self.notify_drivable_seat("Drv:OnMount", "drv:onmount", vehicle, actor);
        true
    }

    /// Release the actor's driver seat and notify after committing the change.
    pub fn dismount_drivable_actor(&mut self, actor: FormId) -> bool {
        let Some(vehicle) = self.other.drivables.driven_by(actor) else {
            return false;
        };
        self.other
            .drivables
            .references
            .get_mut(&vehicle)
            .unwrap()
            .driver = None;
        self.notify_drivable_seat("Drv:OnDismount", "drv:ondismount", vehicle, actor);
        true
    }

    fn notify_drivable_seat(&mut self, name: &str, key: &str, vehicle: FormId, actor: FormId) {
        if self.handled(key) {
            self.dispatch_event(
                name,
                vec![XVal::Ref(vehicle.0), XVal::Ref(actor.0)],
                Some(vehicle),
            );
        }
    }

    fn damage_drivable(&mut self, vehicle: FormId, amount: f64) -> bool {
        let status = self.other.drivables.references.get_mut(&vehicle).unwrap();
        let Some(spec) = status.spec else {
            return false;
        };
        if amount < 0.0 || status.wrecked {
            return false;
        }
        let current = status.health.unwrap_or(spec.max_health);
        let next = (current - amount).clamp(0.0, spec.max_health);
        status.health = Some(next);
        status.condition_percent =
            Some(((next / spec.max_health) * 100.0).round().clamp(0.0, 100.0) as u8);
        status.wrecked = next <= 0.0;
        if status.wrecked {
            let actor = status.driver.take();
            if let Some(actor) = actor {
                self.notify_drivable_seat("Drv:OnDismount", "drv:ondismount", vehicle, actor);
            }
            if self.handled("drv:onvehiclewrecked") {
                self.dispatch_event(
                    "Drv:OnVehicleWrecked",
                    vec![XVal::Ref(vehicle.0)],
                    Some(vehicle),
                );
            }
        }
        true
    }

    fn same_drivable_area(&self, a: Option<FormId>, b: Option<FormId>) -> bool {
        let area = |cell: Option<FormId>| cell.map(|c| self.world.placed.world_of(c).unwrap_or(c));
        a.is_some() && area(a) == area(b)
    }

    fn spawn_drivable(&mut self, base: FormId, at: FormId) -> Option<FormId> {
        let spec = *self.other.drivables.lifecycle_specs.get(&base)?;
        if !self.present(at)
            || !self.same_drivable_area(self.cell_of(FormId::PLAYER_REF), self.cell_of(at))
        {
            return None;
        }
        let anchor = self.world.get(at).ok()?;
        let (cell, pos, heading) = (anchor.cell, anchor.pos, anchor.rot[2]);
        let rot = [0.0, 0.0, heading];
        let vehicle = self.create_at(base, cell, pos, rot).ok()?;
        self.other
            .drivables
            .references
            .insert(vehicle, VehicleState::from_spec(spec, cell, pos, rot));
        Some(vehicle)
    }

    fn recover_drivable(&mut self, vehicle: FormId) -> bool {
        let status = &self.other.drivables.references[&vehicle];
        if status.recovery_restricted || status.driver.is_some() || status.wrecked {
            return false;
        }
        let (cell, pos, rot) = (status.parking_cell, status.parking_pos, status.parking_rot);
        let Ok(reference) = self.world.get(vehicle) else {
            return false;
        };
        (reference.cell, reference.pos, reference.rot) = (cell, pos, rot);
        self.note_relocated(vehicle, cell, pos);
        true
    }

    fn restore_drivable(&mut self, vehicle: FormId) -> bool {
        let status = &self.other.drivables.references[&vehicle];
        let Some(requirement) = status.restoration else {
            return false;
        };
        if status.locked || status.driver.is_some() || status.fault.is_none() {
            return false;
        }
        let Some(reference) = self.world.peek(vehicle) else {
            return false;
        };
        if !reference
            .cell
            .is_some_and(|cell| self.loaded_cells.contains(&cell))
            || !self.same_drivable_area(reference.cell, self.cell_of(FormId::PLAYER_REF))
        {
            return false;
        }
        let pos = reference.pos;
        let Ok(player) = self.world.get(FormId::PLAYER_REF) else {
            return false;
        };
        let squared_distance: f32 = player
            .pos
            .into_iter()
            .zip(pos)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        if !squared_distance.is_finite()
            || squared_distance > MAX_RESTORE_DISTANCE.powi(2)
            || !crate::functions::actor_value(self, FormId::PLAYER_REF, crate::actor_values::REPAIR)
                .is_ok_and(|skill| skill >= f64::from(requirement.repair_skill))
            || self
                .world
                .remove_item(FormId::PLAYER_REF, requirement.component, 1)
                .ok()
                != Some(1)
        {
            return false;
        }
        self.other
            .drivables
            .references
            .get_mut(&vehicle)
            .unwrap()
            .fault = None;
        true
    }

    fn seat_occupied_in_drivables(&self, vehicle: FormId, seat: u8) -> bool {
        self.other
            .drivables
            .rides
            .occupied_seats
            .get(&vehicle)
            .is_some_and(|seats| seats.contains(&seat))
            || self
                .other
                .drivables
                .references
                .get(&vehicle)
                .is_some_and(|status| status.passengers.contains_key(&u32::from(seat)))
    }

    /// Accept a ride from scripts or Phase 5B traffic. The host owns movement.
    pub fn start_drivable_ride(&mut self, vehicle: FormId, driver: FormId, goal: RideGoal) -> bool {
        let state = &self.other.drivables.rides;
        let Some(&spec) = state.vehicles.get(&vehicle) else {
            return false;
        };
        if vehicle == driver
            || driver == FormId::PLAYER_REF
            || !self.present(vehicle)
            || !self.present(driver)
            || self.is_dead(driver)
            || self.def_following(driver, |_| false).is_none()
            || state
                .rides
                .iter()
                .any(|(&id, ride)| id != vehicle && ride.driver == driver)
        {
            return false;
        }

        let drivables = &mut self.other.drivables;
        let state = &mut drivables.rides;
        let active = if let Some(ride) = state.rides.get_mut(&vehicle) {
            if ride.driver != driver {
                return false;
            }
            ride.goal = goal;
            ride.next_point = 0;
            ride.wait = None;
            !ride.pending
        } else {
            let pending = !spec.ready;
            state.rides.insert(
                vehicle,
                Ride {
                    driver,
                    goal,
                    pending,
                    speed: None,
                    aggression: 1.0,
                    player_seat: None,
                    next_point: 0,
                    wait: None,
                },
            );
            !pending
        };
        state.stopped_motion.remove(&vehicle);
        if active {
            drivables.references.entry(vehicle).or_default().driver = Some(driver);
        }
        true
    }

    /// Publish that a pending vehicle is ready, then notify a queued passenger.
    pub fn activate_drivable_ride(&mut self, vehicle: FormId) -> bool {
        let Some((driver, queued_seat)) = ({
            let state = &mut self.other.drivables.rides;
            let Some(ride) = state.rides.get_mut(&vehicle) else {
                return false;
            };
            if !std::mem::take(&mut ride.pending) {
                return false;
            }
            if let Some(spec) = state.vehicles.get_mut(&vehicle) {
                spec.ready = true;
            }
            Some((ride.driver, ride.player_seat))
        }) else {
            return false;
        };
        self.other
            .drivables
            .references
            .entry(vehicle)
            .or_default()
            .driver = Some(driver);
        if let Some(seat) = queued_seat {
            if self.seat_occupied_in_drivables(vehicle, seat) {
                if let Some(ride) = self.other.drivables.rides.rides.get_mut(&vehicle) {
                    ride.player_seat = None;
                }
            } else {
                self.other
                    .drivables
                    .references
                    .entry(vehicle)
                    .or_default()
                    .passengers
                    .insert(u32::from(seat), FormId::PLAYER_REF);
                self.passenger_event("Drv:OnPassengerEnter", vehicle);
            }
        }
        true
    }

    fn seat_drivable_player(&mut self, vehicle: FormId, seat: u8) -> bool {
        if let Some(existing) = self.other.drivables.rides.player_ride() {
            return existing == vehicle
                && (seat == 0
                    || self.other.drivables.rides.rides[&existing].player_seat == Some(seat));
        }
        let Some(spec) = self.other.drivables.rides.vehicles.get(&vehicle).copied() else {
            return false;
        };
        if !self.other.drivables.rides.rides.contains_key(&vehicle) {
            return false;
        }
        let selected = if seat == 0 {
            (1..=spec.seats).find(|&seat| !self.seat_occupied_in_drivables(vehicle, seat))
        } else {
            (seat <= spec.seats && !self.seat_occupied_in_drivables(vehicle, seat)).then_some(seat)
        };
        let Some(seat) = selected else { return false };
        let pending = {
            let ride = self
                .other
                .drivables
                .rides
                .rides
                .get_mut(&vehicle)
                .expect("checked ride");
            ride.player_seat = Some(seat);
            ride.pending
        };
        if !pending {
            self.other
                .drivables
                .references
                .entry(vehicle)
                .or_default()
                .passengers
                .insert(u32::from(seat), FormId::PLAYER_REF);
            self.passenger_event("Drv:OnPassengerEnter", vehicle);
        }
        true
    }

    /// Cancel a pending seat or leave an occupied one.
    pub fn leave_drivable_passenger_seat(&mut self, vehicle: FormId) -> bool {
        let Some(ride) = self.other.drivables.rides.rides.get_mut(&vehicle) else {
            return false;
        };
        let Some(seat) = ride.player_seat.take() else {
            return false;
        };
        let pending = ride.pending;
        if let Some(status) = self.other.drivables.references.get_mut(&vehicle) {
            if status.passengers.get(&u32::from(seat)) == Some(&FormId::PLAYER_REF) {
                status.passengers.remove(&u32::from(seat));
            }
        }
        if !pending {
            self.passenger_event("Drv:OnPassengerExit", vehicle);
        }
        true
    }

    fn passenger_event(&mut self, event: &str, vehicle: FormId) {
        self.dispatch_event(
            event,
            vec![XVal::Ref(vehicle.0), XVal::Ref(FormId::PLAYER_REF.0)],
            Some(vehicle),
        );
    }

    /// Report a world transition from the seat/physics host after it has occurred.
    pub fn finish_drivable_ride(
        &mut self,
        vehicle: FormId,
        reason: RideEnd,
        retain_motion: bool,
    ) -> bool {
        let drivables = &mut self.other.drivables;
        let state = &mut drivables.rides;
        let Some(ride) = state.rides.remove(&vehicle) else {
            return false;
        };
        if reason == RideEnd::Stopped {
            state.stopped_motion.insert(vehicle, retain_motion);
        }
        if let Some(status) = drivables.references.get_mut(&vehicle) {
            if status.driver == Some(ride.driver) {
                status.driver = None;
            }
            if let Some(seat) = ride.player_seat {
                if status.passengers.get(&u32::from(seat)) == Some(&FormId::PLAYER_REF) {
                    status.passengers.remove(&u32::from(seat));
                }
            }
        }
        let args = vec![XVal::Ref(vehicle.0), XVal::Ref(ride.driver.0)];
        if !ride.pending && ride.player_seat.is_some() {
            if reason == RideEnd::Arrived {
                self.dispatch_event("Drv:OnRideArrive", args.clone(), Some(vehicle));
            }
            self.passenger_event("Drv:OnPassengerExit", vehicle);
        }
        let mut end = args;
        end.push(XVal::Num(f64::from(reason as u8)));
        self.dispatch_event("Drv:OnRideEnd", end, Some(vehicle));
        true
    }

    /// Advance the route cursor and emit a mark once after entering its wait state.
    pub fn reach_drivable_waypoint(&mut self, vehicle: FormId, index: usize) -> bool {
        let Some(ride) = self.other.drivables.rides.rides.get_mut(&vehicle) else {
            return false;
        };
        let RideGoal::Route(points) = &ride.goal else {
            return false;
        };
        if ride.pending || ride.wait.is_some() || index != ride.next_point {
            return false;
        }
        let Some(point) = points.get(index) else {
            return false;
        };
        ride.next_point += 1;
        if let Some((name, wait)) = &point.mark {
            ride.wait = (*wait != 0.0).then_some(*wait);
            let args = vec![
                XVal::Ref(vehicle.0),
                XVal::Ref(ride.driver.0),
                XVal::Str(name.clone()),
                XVal::Num(if *wait == 0.0 { 0.0 } else { 1.0 }),
            ];
            self.dispatch_event("Drv:OnRideWaypoint", args, Some(vehicle));
        }
        true
    }

    /// Advance a timed mark; an indefinite wait requires DrvContinueRide.
    pub fn tick_drivable_waypoint_wait(&mut self, vehicle: FormId, seconds: f64) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        if let Some(ride) = self.other.drivables.rides.rides.get_mut(&vehicle) {
            if let Some(wait) = ride.wait.filter(|wait| *wait > 0.0) {
                ride.wait = (wait > seconds).then_some(wait - seconds);
            }
        }
    }

    fn record_drivable_route(&mut self, args: &Args) -> usize {
        if args.is_empty() {
            let Some((name, points)) = self.other.drivables.rides.recording.take() else {
                return 0;
            };
            let count = points.len();
            self.other.drivables.rides.routes.insert(name, points);
            return count;
        }
        let Some(name) = args.peek_str(0).and_then(route_key) else {
            return 0;
        };
        if self.other.drivables.rides.recording.is_some() {
            return 0;
        }
        self.other.drivables.rides.recording = Some((name, Vec::new()));
        1
    }

    fn mark_drivable_route(&mut self, args: &Args) -> bool {
        let Some(name) = args.peek_str(0).filter(|name| !name.trim().is_empty()) else {
            return false;
        };
        let wait = args.num_or(1, 0.0);
        let Ok(player) = self.world.get(FormId::PLAYER_REF) else {
            return false;
        };
        if !wait.is_finite() || !self.other.drivables.rides.sample_route(player.pos) {
            return false;
        }
        if let Some(point) = self
            .other
            .drivables
            .rides
            .recording
            .as_mut()
            .and_then(|(_, points)| points.last_mut())
        {
            point.mark = Some((name.to_owned(), wait));
        }
        true
    }
}

fn target(subject: Option<FormId>, args: &Args, index: usize) -> Option<FormId> {
    if args.len() > index {
        args.opt_form(index)
    } else {
        subject
    }
}

fn number(args: &Args, index: usize) -> Option<f64> {
    args.num(index).ok().filter(|n| n.is_finite())
}

fn integer(args: &Args, index: usize, min: i32, max: i32) -> Option<i32> {
    number(args, index)
        .filter(|&value| value.fract() == 0.0 && (f64::from(min)..=f64::from(max)).contains(&value))
        .map(|value| value as i32)
}

pub(crate) fn lifecycle_command(
    game: &mut Game,
    ctx: &Ctx,
    args: &Args,
) -> Result<Value, String> {
    // The author classifies all lifecycle commands as script/console only.
    if ctx.in_condition {
        return Ok(Value::ZERO);
    }
    let subject = ctx.on.or(ctx.self_ref);
    match ctx.opcode {
        0x42E7 => {
            let anchor = target(subject.or(Some(FormId::PLAYER_REF)), args, 1);
            let vehicle = args
                .opt_form(0)
                .zip(anchor)
                .and_then(|(base, at)| game.spawn_drivable(base, at));
            return Ok(Value::Ref(vehicle.map_or(0, |vehicle| vehicle.0)));
        }
        0x42E8 => {
            return Ok(Value::bool(target(subject, args, 0).is_some_and(|vehicle| {
                game.mount_drivable_actor(vehicle, FormId::PLAYER_REF)
            })))
        }
        0x42E9 => return Ok(Value::bool(game.dismount_drivable_actor(FormId::PLAYER_REF))),
        _ => {}
    }
    let index = match ctx.opcode {
        0x42E6 | 0x42EB | 0x42EC | 0x42ED | 0x42F2 => 1,
        0x42F4 => 2,
        _ => 0,
    };
    let Some(vehicle) =
        target(subject, args, index).filter(|&vehicle| game.track_drivable(vehicle))
    else {
        return Ok(Value::ZERO);
    };
    let success = match ctx.opcode {
        0x42EA => game.recover_drivable(vehicle),
        0x42EB => number(args, 0).is_some_and(|amount| game.damage_drivable(vehicle, amount)),
        0x42F5 => game.restore_drivable(vehicle),
        _ => mutate_drivable(game, vehicle, ctx.opcode, args),
    };
    Ok(Value::bool(success))
}

fn mutate_drivable(game: &mut Game, vehicle: FormId, opcode: u16, args: &Args) -> bool {
    let restoration = if opcode == 0x42F4 {
        let Some(component) = args
            .opt_form(0)
            .filter(|&form| game.data.sig(form) == Some(*b"MISC"))
        else {
            return false;
        };
        let Some(skill) = integer(args, 1, 0, 100) else {
            return false;
        };
        Some(Restoration {
            component,
            repair_skill: skill as u8,
        })
    } else {
        None
    };
    let status = game.other.drivables.references.get_mut(&vehicle).unwrap();
    let Some(spec) = status.spec else {
        return false;
    };
    if matches!(opcode, 0x42E1 | 0x42E2) && status.service_restricted {
        return false;
    }
    match opcode {
        0x42E1 => {
            status.health = Some(spec.max_health);
            status.condition_percent = Some(100);
            status.wrecked = false;
            status.punctured.clear();
        }
        0x42E2 | 0x42E6 => {
            let Some(capacity) = spec.fuel_capacity else {
                return false;
            };
            let amount = if opcode == 0x42E2 {
                Some(capacity)
            } else {
                number(args, 0)
            };
            let Some(amount) = amount else {
                return false;
            };
            status.fuel_litres = Some(amount.clamp(0.0, capacity));
            status.fuel_capacity_litres = Some(capacity);
        }
        0x42EC => {
            let Some(slot) = integer(args, 0, -1, i32::from(spec.tyre_count) - 1) else {
                return false;
            };
            if spec.tyre_count == 0 {
                return false;
            }
            if slot == -1 {
                status.punctured.extend(0..spec.tyre_count);
            } else {
                status.punctured.insert(slot as u8);
            }
        }
        0x42ED => {
            let Some(locked) = integer(args, 0, 0, 1) else {
                return false;
            };
            status.locked = locked == 1;
        }
        0x42F2 => {
            let Some(reason) = args.peek_str(0) else {
                return false;
            };
            status.fault = (!reason.is_empty()).then(|| reason.to_owned());
        }
        0x42F4 => status.restoration = restoration,
        _ => unreachable!(),
    }
    true
}

fn horse_registered(game: &Game, id: FormId) -> bool {
    game.other.drivables.horses.stable.contains_key(&id)
        && game.def_following(id, |_| false).is_some()
}

fn horse_available(game: &Game, id: FormId) -> bool {
    horse_registered(game, id) && game.world.is_enabled(id).unwrap_or(false) && !game.is_dead(id)
}

fn horse_integer(args: &Args, index: usize) -> Option<i32> {
    let n = args.num(index).ok()?;
    (n.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&n))
        .then_some(n as i32)
}

/// Phase 4 Drivables horse queries and commands backed by `Game::other.drivables`.
pub(crate) fn horse_command(game: &mut Game, ctx: &Ctx, args: &Args) -> Result<Value, String> {
    if ctx.opcode == 0x430D {
        let selected = game
            .other
            .drivables
            .horses
            .selected
            .filter(|&id| horse_registered(game, id));
        return Ok(Value::Ref(selected.map_or(0, |id| id.0)));
    }

    let subject = ctx.on.or(ctx.self_ref);
    let mounted = game.other.drivables.horses.mounted.or_else(|| {
        game.other
            .drivables
            .ride_of(FormId::PLAYER_REF)
            .filter(|(_, v)| {
                v.driver == Some(FormId::PLAYER_REF) && v.vehicle_type == VehicleType::LivingMount
            })
            .map(|(vehicle, _)| vehicle)
    });
    let id = match ctx.opcode {
        0x42EE if args.len() > 1 => args.opt_form(1),
        0x42F9 if !args.is_empty() => args.opt_form(0),
        0x42F9 => ctx.on.or_else(|| {
            ctx.self_ref
                .filter(|&id| horse_registered(game, id))
                .or(mounted)
        }),
        _ => subject,
    };
    let Some(id) = id.filter(|&id| horse_registered(game, id)) else {
        return Ok(match ctx.opcode {
            0x430F | 0x4311..=0x4313 => Value::Num(-1.0),
            _ => Value::ZERO,
        });
    };

    let living_enabled = horse_available(game, id);
    let horses = &mut game.other.drivables.horses;
    let horse = horses.stable.get_mut(&id).expect("validated horse");
    let value = match ctx.opcode {
        0x430E => Value::bool(true),
        0x430F => Value::Num(f64::from(horse.command as u8)),
        0x4311 => Value::Num(horse.bond),
        0x4312 => {
            let trait_index = horse_integer(args, 0).and_then(|n| usize::try_from(n).ok());
            Value::Num(
                trait_index
                    .and_then(|i| horse.traits.get(i))
                    .map_or(-1.0, |&n| f64::from(n)),
            )
        }
        0x4313 => Value::Num(if horse.stamina_enabled {
            horse.stamina
        } else {
            100.0
        }),
        0x4314 => Value::bool(mounted == Some(id) && horse.panicking),
        0x4310 if living_enabled => {
            let command = match horse_integer(args, 0) {
                Some(0) => HorseCommand::Free,
                Some(1) => HorseCommand::Follow,
                Some(2) => HorseCommand::Wait,
                _ => return Ok(Value::ZERO),
            };
            horses.set_command(id, command);
            Value::bool(true)
        }
        0x4315 if living_enabled && horse.player_owned => {
            let name: String = args
                .str(0)?
                .trim()
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\''))
                .take(31)
                .collect();
            horse.name = (!name.is_empty()).then_some(name);
            Value::bool(true)
        }
        0x4317
            if living_enabled
                && (ctx.unit.as_ref() == "console" || ctx.unit.starts_with("console|CONS ")) =>
        {
            let percent = args.num(0)?;
            if !percent.is_finite() {
                return Ok(Value::ZERO);
            }
            horse.bond = percent.clamp(0.0, 100.0);
            Value::bool(true)
        }
        0x42EE if living_enabled => {
            let tack = match horse_integer(args, 0) {
                Some(0) => false,
                Some(1) => true,
                _ => return Ok(Value::ZERO),
            };
            horse.has_tack = tack;
            Value::bool(true)
        }
        0x42F9 if living_enabled && !horse.panicking && !horse.moving && !horse.manure_queued => {
            horse.manure_queued = true;
            Value::bool(true)
        }
        _ => Value::ZERO,
    };
    Ok(value)
}

fn ride_target(args: &Args, index: usize, fallback: Option<FormId>) -> Option<FormId> {
    if args.len() > index {
        args.opt_form(index)
    } else {
        fallback
    }
}

fn ride_unsigned(args: &Args, index: usize, max: u8) -> Option<u8> {
    if args.len() <= index {
        return Some(0);
    }
    let n = args.num(index).ok()?;
    (n.fract() == 0.0 && (0.0..=f64::from(max)).contains(&n)).then_some(n as u8)
}

/// Phase 5A Drivables NPC ride and route commands backed by `Game::other.drivables`.
pub(crate) fn ride_command(game: &mut Game, ctx: &Ctx, args: &Args) -> Result<Value, String> {
    let caller = ctx.on.or(ctx.self_ref);
    let value = match ctx.opcode {
        0x42D8..=0x42DA => {
            let Some((vehicle, driver)) = args.opt_form(0).zip(args.opt_form(1)) else {
                return Ok(Value::ZERO);
            };
            let goal = match ctx.opcode {
                0x42D8 if args.len() == 2 => Some(RideGoal::Wander),
                0x42D8 => args
                    .peek_str(2)
                    .and_then(route_key)
                    .and_then(|key| game.other.drivables.rides.routes.get(&key))
                    .filter(|points| !points.is_empty())
                    .cloned()
                    .map(RideGoal::Route),
                0x42D9 => args
                    .opt_form(2)
                    .filter(|&id| game.world.placed.get(id).is_some() && game.present(id))
                    .map(RideGoal::Destination),
                0x42DA => args
                    .opt_form(2)
                    .filter(|&id| {
                        id != vehicle
                            && game.present(id)
                            && (id == FormId::PLAYER_REF
                                || game.other.drivables.rides.vehicles.contains_key(&id)
                                || game.def_following(id, |_| false).is_some())
                    })
                    .map(RideGoal::Chase),
                _ => unreachable!(),
            };
            Value::bool(goal.is_some_and(|goal| game.start_drivable_ride(vehicle, driver, goal)))
        }
        0x42DB => Value::bool(
            ride_target(args, 0, caller)
                .zip(ride_unsigned(args, 1, 1))
                .is_some_and(|(vehicle, motion)| {
                    game.finish_drivable_ride(vehicle, RideEnd::Stopped, motion == 1)
                }),
        ),
        0x42DC..=0x42DE => {
            let ride = args
                .opt_form(0)
                .and_then(|id| game.other.drivables.rides.rides.get(&id));
            match ctx.opcode {
                0x42DC => Value::Num(ride.map_or(0.0, |ride| f64::from(ride.state()))),
                0x42DD => Value::Ref(ride.map_or(0, |ride| ride.driver.0)),
                _ => Value::Ref(
                    ride.and_then(|ride| match ride.goal {
                        RideGoal::Chase(target) => Some(target.0),
                        _ => None,
                    })
                    .unwrap_or(0),
                ),
            }
        }
        0x42DF | 0x42E0 => {
            let ride = args
                .opt_form(0)
                .and_then(|id| game.other.drivables.rides.rides.get_mut(&id))
                .filter(|ride| !ride.pending);
            let n = args
                .num(1)
                .ok()
                .filter(|value| value.is_finite() && *value >= 0.0);
            Value::bool(ride.zip(n).is_some_and(|(ride, n)| {
                if ctx.opcode == 0x42DF {
                    ride.speed = Some(n);
                } else {
                    ride.aggression = n;
                }
                true
            }))
        }
        0x40EC => Value::bool(
            ride_target(args, 1, caller)
                .zip(ride_unsigned(args, 0, u8::MAX))
                .is_some_and(|(vehicle, seat)| game.seat_drivable_player(vehicle, seat)),
        ),
        0x40ED => Value::Num(game.record_drivable_route(args) as f64),
        0x40EE => Value::bool(game.mark_drivable_route(args)),
        0x40EF => {
            let fallback = caller
                .filter(|id| game.other.drivables.rides.rides.contains_key(id))
                .or_else(|| game.other.drivables.rides.player_ride());
            Value::bool(
                ride_target(args, 0, fallback)
                    .and_then(|id| game.other.drivables.rides.rides.get_mut(&id))
                    .is_some_and(|ride| ride.wait.take().is_some()),
            )
        }
        _ => unreachable!(),
    };
    Ok(value)
}
