//! Label the nearest available seat or trunk. The mod handles the key press.

use bevy::prelude::*;
use fnv_codemod::phase2d::SeatRole;
use fnv_util::words::{tr, trf};

use crate::activate::{Target, Targeted, outcome::Action, pick::Source};
use crate::codemod_p2d::{Phase2dBridge, VehicleSeatSnapshot};
use crate::furniture::PlayerSeat;
use crate::player::Player;

/// How close to a vehicle's chassis box (game units) the player must stand to use it.
const USE_RANGE: f32 = 150.0;
/// How far behind the chassis box the trunk point sits (game units, 0.25 m).
const TRUNK_BEHIND: f32 = 17.5;

/// What E does to a vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VehicleUse {
    Driver,
    Passenger,
    BackSeat,
    Trunk,
}

impl VehicleUse {
    fn verb(self) -> &'static str {
        match self {
            VehicleUse::Driver => tr("Drive"),
            VehicleUse::Passenger => tr("Passenger Seat"),
            VehicleUse::BackSeat => tr("Back Seat"),
            VehicleUse::Trunk => tr("Open Trunk"),
        }
    }
}

/// The vehicle's rotation; a degenerate one (zero length) counts as none, as the bridge
/// places the seats (`codemod_p2d`'s `rotate_vec3_by_quat`).
fn rotation(v: &VehicleSeatSnapshot) -> Quat {
    let raw = Quat::from_array(v.rot);
    if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn local_point(v: &VehicleSeatSnapshot, world: Vec3) -> Vec3 {
    rotation(v).inverse() * (world - Vec3::from_array(v.pos))
}

/// Distance from the local player position to the vehicle's chassis box (0 inside it).
/// A half extent's sign does not matter (`clamp` needs min <= max).
fn chassis_distance(v: &VehicleSeatSnapshot, p: Vec3) -> f32 {
    let he = Vec3::from_array(v.half_extents).abs();
    (p - p.clamp(-he, he)).length()
}

/// The use E takes on `v` for a player standing at `player`, and the chassis distance;
/// `None` when it is out of range or has no free seat and no trunk.
fn choose_use(v: &VehicleSeatSnapshot, player: Vec3) -> Option<(VehicleUse, f32)> {
    let p = local_point(v, player);
    let d = chassis_distance(v, p);
    if !d.is_finite() || d > USE_RANGE {
        return None;
    }
    let mut best: Option<(VehicleUse, f32)> = None;
    let mut consider = |u: VehicleUse, at: Vec3| {
        let dist = p.distance(at);
        if best.is_none_or(|(_, b)| dist < b) {
            best = Some((u, dist));
        }
    };
    // The first passenger seat in the mod's list is the front one, the others are back
    // seats, whatever other seats (a gunner's) come between them.
    let mut passengers = 0;
    for s in &v.seats {
        let usage = match s.role {
            SeatRole::Driver => VehicleUse::Driver,
            SeatRole::Passenger => {
                passengers += 1;
                if passengers > 1 {
                    VehicleUse::BackSeat
                } else {
                    VehicleUse::Passenger
                }
            }
            SeatRole::Gunner => continue,
        };
        if s.occupant.is_none() {
            consider(usage, Vec3::from_array(s.local_pos));
        }
    }
    if v.has_trunk {
        consider(
            VehicleUse::Trunk,
            Vec3::new(0.0, -(v.half_extents[1].abs() + TRUNK_BEHIND), 0.0),
        );
    }
    best.map(|(u, _)| (u, d))
}

fn prompt_for(v: &VehicleSeatSnapshot, u: VehicleUse, distance: f32) -> Targeted {
    let name = match u {
        VehicleUse::Trunk => trf("{name} Trunk", &[("name", &v.name)]),
        _ => v.name.clone(),
    };
    // Not a reference: `Source::Mod` keeps activation off it, the mod takes the key.
    Targeted {
        form_id: u32::default(),
        name,
        action: Action::Custom(u.verb().into()),
        distance,
        source: Source::Mod,
        crime: false,
        empty: false,
        through: None,
    }
}

/// Shows the vehicle prompt when nothing else is targeted.
fn show_vehicle_prompt(
    bridge: Option<Res<Phase2dBridge>>,
    player: Option<Res<Player>>,
    seat: Option<Res<PlayerSeat>>,
    mut target: ResMut<Target>,
) {
    if target.0.is_some() {
        return;
    }
    let (Some(bridge), Some(player)) = (bridge, player) else {
        return;
    };
    if seat.is_some_and(|s| s.hold.is_some() || s.on.is_some()) {
        return;
    }
    let feet = Vec3::from_array(player.feet);
    let vehicles = bridge.vehicles_snapshot();
    if vehicles.iter().any(|v| {
        v.seats
            .iter()
            .any(|s| s.occupant == Some(fnv_sim::FormId::PLAYER_REF.0))
    }) {
        return;
    }
    let best = vehicles
        .iter()
        .filter_map(|v| choose_use(v, feet).map(|(u, d)| (v, u, d)))
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((v, u, d)) = best {
        target.0 = Some(prompt_for(v, u, d));
    }
}

pub(crate) struct VehiclePromptPlugin;

impl Plugin for VehiclePromptPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            show_vehicle_prompt
                .in_set(crate::PlaySet::Activation)
                .after(crate::activate::find_target)
                .before(crate::quick_loot::follow)
                .run_if(in_state(crate::PlayState::Playing)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_p2d::SeatSnapshot;

    fn car() -> VehicleSeatSnapshot {
        let seat = |role, x, y| SeatSnapshot {
            role,
            local_pos: [x, y, 60.0],
            occupant: None,
        };
        VehicleSeatSnapshot {
            name: "Test Car".into(),
            pos: [1000.0, 2000.0, 0.0],
            rot: Quat::IDENTITY.to_array(),
            half_extents: [75.0, 180.0, 30.0],
            has_trunk: true,
            seats: vec![
                seat(SeatRole::Driver, -34.0, 24.0),
                seat(SeatRole::Passenger, 34.0, 24.0),
                seat(SeatRole::Passenger, -30.0, -36.0),
            ],
        }
    }

    #[test]
    fn prompt_names_the_vehicle_and_nearest_use() {
        let v = car();
        for (x, y, verb, name) in [
            (880., 2024., "Drive", "Test Car"),
            (1120., 2024., "Passenger Seat", "Test Car"),
            (880., 1964., "Back Seat", "Test Car"),
            (1000., 1760., "Open Trunk", "Test Car Trunk"),
        ] {
            let (usage, distance) = choose_use(&v, Vec3::new(x, y, 0.)).unwrap();
            let prompt = prompt_for(&v, usage, distance);
            assert_eq!(prompt.action, Action::Custom(verb.into()));
            assert_eq!(prompt.name, name);
        }
    }

    #[test]
    fn skips_taken_seats_and_missing_trunk() {
        let mut v = car();
        v.has_trunk = false;
        v.seats[0].occupant = Some(fnv_sim::FormId::PLAYER_REF.0);
        let feet = Vec3::new(880., 2024., 0.);
        assert_eq!(choose_use(&v, feet).unwrap().0, VehicleUse::BackSeat);
        v.seats.truncate(1);
        assert!(choose_use(&v, feet).is_none());
    }

    #[test]
    fn rotated_chassis_controls_range_and_trunk_position() {
        let mut v = car();
        v.rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
        let (usage, distance) = choose_use(&v, Vec3::new(1240., 2000., 0.)).unwrap();
        assert_eq!(usage, VehicleUse::Trunk);
        assert!((distance - 60.).abs() < 0.01);
        assert!(choose_use(&v, Vec3::new(1340., 2000., 0.)).is_none());
    }

    /// jojokengly's review of #8889: a zero rotation is no rotation (as the bridge places
    /// the seats), and a negative half extent measures like its positive one.
    #[test]
    fn degenerate_rotation_and_negative_extents_still_prompt() {
        let mut v = car();
        v.rot = [0.0; 4];
        let (usage, _) = choose_use(&v, Vec3::new(880., 2024., 0.)).expect("prompted");
        assert_eq!(usage, VehicleUse::Driver);
        let mut v = car();
        v.half_extents = [-75.0, -180.0, -30.0];
        let (usage, distance) = choose_use(&v, Vec3::new(880., 2024., 0.)).expect("prompted");
        assert_eq!(usage, VehicleUse::Driver);
        assert!((distance - 45.).abs() < 0.01);
        assert_eq!(choose_use(&v, Vec3::new(1000., 1760., 0.)).unwrap().0, VehicleUse::Trunk);
    }

    /// A gunner's seat between the driver's and the first passenger's does not make the
    /// front passenger seat a back seat.
    #[test]
    fn back_seats_count_passenger_seats_only() {
        let mut v = car();
        v.seats.insert(
            1,
            SeatSnapshot { role: SeatRole::Gunner, local_pos: [0.0, -60.0, 90.0], occupant: None },
        );
        assert_eq!(choose_use(&v, Vec3::new(1120., 2024., 0.)).unwrap().0, VehicleUse::Passenger);
        assert_eq!(choose_use(&v, Vec3::new(880., 1964., 0.)).unwrap().0, VehicleUse::BackSeat);
        // A taken front seat still counts: the next passenger seat stays a back seat.
        v.seats[2].occupant = Some(1);
        assert_eq!(choose_use(&v, Vec3::new(880., 1964., 0.)).unwrap().0, VehicleUse::BackSeat);
    }

    /// The prompt is a mod's own: activation must leave it alone (no `FormId(0)` reference).
    #[test]
    fn the_prompt_is_marked_as_the_mods() {
        let v = car();
        let (usage, distance) = choose_use(&v, Vec3::new(880., 2024., 0.)).unwrap();
        assert_eq!(prompt_for(&v, usage, distance).source, Source::Mod);
    }

    /// Each word of the prompt has a line in every shipped language file (`lang/`).
    #[test]
    fn prompt_words_are_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
        let mut files = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            files += 1;
            let id = p.file_stem().unwrap().to_string_lossy().to_string();
            let table = fnv_util::words::Table::parse(&id, &std::fs::read_to_string(&p).unwrap()).unwrap();
            for en in ["Drive", "Passenger Seat", "Back Seat", "Open Trunk", "{name} Trunk"] {
                assert!(table.get(en).is_some_and(|t| !t.is_empty()), "{id}: no line for {en:?}");
            }
        }
        assert!(files > 1, "no language files in {}", dir.display());
    }
}
