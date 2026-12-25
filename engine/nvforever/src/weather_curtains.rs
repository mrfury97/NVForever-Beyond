//! [design] Cosmetic rain only. The surface field owns water and event lifetimes.
use crate::surface_weather::{Front, WeatherField};
use bevy::{light::NotShadowCaster, prelude::*, transform::TransformSystems};

pub(crate) struct WeatherCurtainsPlugin;

impl Plugin for WeatherCurtainsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            draw.run_if(active_or_cleanup)
                .after(crate::surface_weather::update)
                .before(TransformSystems::Propagate),
        );
    }
}

const FRONTS: usize = 4;
const STRANDS: usize = 11;
const SPLASHES: usize = 8;
const SPRAY: usize = 5;
const DRIPS: usize = 16;
const LIMIT: usize = FRONTS * STRANDS + SPLASHES * SPRAY + DRIPS;
const FAR: f32 = 32000.;
const GRAVITY: f32 = 980.0;

#[derive(Component)]
struct CurtainPart;

struct Palette {
    quad: Handle<Mesh>,
    // Soft veils at four densities, then the much brighter nearby drops.
    colors: [Handle<StandardMaterial>; 5],
}

impl Palette {
    fn new(
        meshes: &mut Assets<Mesh>,
        images: &mut Assets<Image>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let streak = images.add(crate::codemod_weather::soft_streak_image());
        Self {
            quad: meshes.add(Rectangle::new(1., 1.)),
            colors: [0.04, 0.09, 0.15, 0.22, 0.82].map(|alpha| {
                materials.add(StandardMaterial {
                    base_color: Color::srgba(0.74, 0.82, 0.91, alpha),
                    base_color_texture: Some(streak.clone()),
                    alpha_mode: AlphaMode::Blend,
                    unlit: true,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                })
            }),
        }
    }
}

struct Part {
    transform: Transform,
    color: usize,
}

#[derive(Clone, Copy)]
struct Drop {
    start: Vec3,
    age: f32,
    lifetime: f32,
}

#[derive(Default)]
struct Rain {
    palette: Option<Palette>,
    pool: Vec<Entity>,
    visible: usize,
    frame: Vec<Part>,
    splashes: Vec<Drop>,
    drips: Vec<Drop>,
    phase: f32,
    next_drip: f32,
    outlet: usize,
}

fn wind_velocity([x, y]: [f32; 2]) -> Vec3 {
    let v = Vec3::new(x, 0., -y);
    if v.is_finite() {
        v.clamp_length_max(500.)
    } else {
        Vec3::ZERO
    }
}

fn facing(camera: Vec3, at: Vec3) -> Quat {
    let d = camera - at;
    Quat::from_rotation_y(d.x.atan2(d.z))
}

fn curtain(frame: &mut Vec<Part>, front: &Front, eye: Vec3, ground: f32, wind: Vec3, phase: f32) {
    let [x, z] = front.center;
    let center = Vec3::new(x, ground, z);
    if !center.is_finite()
        || !front.radius.is_finite()
        || front.radius <= 0.
        || !front.rain.is_finite()
        || front.rain <= 0.
    {
        return;
    }
    let radius = front.radius.min(18000.);
    if !eye.is_finite() || (center - eye).xz().length_squared() >= (FAR + radius).powi(2) {
        return;
    }
    let height = (radius * 1.4).clamp(600., 5200.);
    // World-anchored columns span the moving footprint. Only their faces turn
    // to the viewer. A weak crosswind bends the bottoms downwind.
    for i in 0..STRANDS {
        let angle = i as f32 * 2.399963;
        let r = radius * (i as f32 / STRANDS as f32).sqrt();
        let anchor = center + Vec3::new(angle.cos(), 0., angle.sin()) * r;
        let distance = (anchor - eye).xz().length();
        let fade = ((FAR - distance) / 6000.).clamp(0., 1.);
        let density = front.rain.min(1.) * ((distance - 600.) / 1200.).clamp(0., 1.) * fade;
        if density <= 0.01 {
            continue;
        }
        let rotation = facing(eye, anchor);
        let lean = (wind.dot(rotation * Vec3::X) / 1500.).clamp(-0.27, 0.27);
        let fall = (phase + angle).sin();
        let pos = anchor + Vec3::Y * height * (0.39 - 0.06 * fall);
        let width = radius * (0.95 + 0.19 * (angle + phase * 0.5).cos());
        frame.push(Part {
            transform: Transform::from_translation(pos)
                .with_rotation(rotation * Quat::from_rotation_z(lean))
                .with_scale(Vec3::new(width, 1.6 * height, 1.)),
            color: ((density * 4.) as usize).min(3),
        });
    }
}

fn age(drops: &mut Vec<Drop>, dt: f32) {
    drops.retain_mut(|d| {
        d.age += dt;
        d.age < d.lifetime
    });
}

fn roof_drop(start: Vec3, ground: f32) -> Option<Drop> {
    let gap = start.y - ground;
    if !start.is_finite() || !gap.is_finite() || gap < 4. {
        return None;
    }
    Some(Drop {
        start,
        age: 0.,
        lifetime: (2. * gap / GRAVITY).sqrt().min(1.5),
    })
}

fn splash_drop(start: Vec3, water: f32) -> Option<Drop> {
    if !start.is_finite() || !water.is_finite() || water < 0.01 {
        return None;
    }
    Some(Drop {
        start,
        age: 0.,
        lifetime: 0.14 + 0.19 * water.min(1.),
    })
}

fn particles(state: &mut Rain, field: &WeatherField, eye: Vec3, wind: Vec3, dt: f32) {
    age(&mut state.splashes, dt);
    age(&mut state.drips, dt);
    for &point in field.impacts.iter().take(SPLASHES) {
        if state.splashes.len() == SPLASHES {
            break;
        }
        if point.distance_squared(eye) > 900. * 900. {
            continue;
        }
        let Some(cell) = field.local(point) else {
            continue;
        };
        if let Some(hit) = splash_drop(
            point,
            cell.pool
                .max(cell.flood)
                .max(cell.runoff)
                .max(cell.wetness * 0.25),
        ) {
            state.splashes.push(hit);
        }
    }
    // The producer selects runoff outlets. Do not gate these on direct rain:
    // an eave can still be draining above a sheltered cell.
    state.next_drip -= dt;
    if state.next_drip <= 0. && !field.drips.is_empty() {
        state.next_drip = 0.075;
        for _ in 0..field.drips.len().min(3) {
            if state.drips.len() == DRIPS {
                break;
            }
            let point = field.drips[state.outlet % field.drips.len()];
            state.outlet = state.outlet.wrapping_add(1);
            if point.distance_squared(eye) >= 1200. * 1200. {
                continue;
            }
            if let Some(drop) = field
                .local(point)
                .and_then(|cell| roof_drop(point, cell.ground_height))
            {
                state.drips.push(drop);
            }
        }
    }
    for d in &state.drips {
        let pos = d.start + (wind * 0.08 - Vec3::Y * (0.5 * GRAVITY)) * d.age.powi(2);
        state.frame.push(Part {
            transform: Transform::from_translation(pos)
                .with_rotation(facing(eye, pos))
                .with_scale(Vec3::new(3., 3. + 22. * d.age.min(0.7), 1.)),
            color: 4,
        });
    }
    for hit in &state.splashes {
        let t = hit.age;
        let fade = 1. - t / hit.lifetime;
        let rotation = facing(eye, hit.start);
        for i in 0..SPRAY {
            let angle = i as f32 * std::f32::consts::TAU / SPRAY as f32;
            let side = Vec3::new(angle.cos(), 0., angle.sin()) * (46. + 22. * angle.sin());
            let rise = 0.5 * GRAVITY * t * (hit.lifetime - t);
            let pos = hit.start + (side + wind * 0.025) * t + Vec3::Y * (1.5 + rise);
            state.frame.push(Part {
                transform: Transform::from_translation(pos)
                    .with_rotation(
                        rotation * Quat::from_rotation_z(-0.8 * side.dot(rotation * Vec3::X) / 68.),
                    )
                    .with_scale(Vec3::new(5. * fade, 7. * fade, 1.)),
                color: 4,
            });
        }
    }
}

// Skip the render system (including asset access) when no mod supplies a field.
// Run once after deactivation so pooled entities and handles can be released.
fn active_or_cleanup(field: Option<Res<WeatherField>>, mut previous: Local<bool>) -> bool {
    let enabled = field.as_deref().is_some_and(WeatherField::enabled);
    let run = enabled || *previous;
    *previous = enabled;
    run
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    field: Option<Res<WeatherField>>,
    submerged: Option<Res<crate::underwater::CameraSubmerged>>,
    camera: Query<&GlobalTransform, With<crate::FlyCam>>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut parts: Query<
        (
            &mut Transform,
            &mut Visibility,
            &mut MeshMaterial3d<StandardMaterial>,
        ),
        With<CurtainPart>,
    >,
    mut rain: Local<Rain>,
) {
    let state = &mut *rain;
    let active = field
        .as_deref()
        .filter(|f| f.enabled() && !submerged.as_deref().is_some_and(|v| v.0));
    let (Some(field), Ok(camera)) = (active, camera.single()) else {
        if !state.pool.is_empty() {
            for e in state.pool.drain(..) {
                commands.entity(e).try_despawn();
            }
            *state = Rain::default();
        }
        return;
    };
    if field.fronts.is_empty()
        && field.impacts.is_empty()
        && field.drips.is_empty()
        && state.splashes.is_empty()
        && state.drips.is_empty()
        && state.visible == 0
    {
        return;
    }
    let eye = camera.translation();
    let wind = wind_velocity(field.wind);
    let dt = time.delta_secs().clamp(0., 0.1);
    state.phase = (state.phase + dt * 1.6) % (2. * std::f32::consts::TAU);
    state.frame.clear();
    if !field.fronts.is_empty() {
        let ground = field.local(eye).map_or(eye.y - 100., |c| c.ground_height);
        for front in field.fronts.iter().take(FRONTS) {
            curtain(&mut state.frame, front, eye, ground, wind, state.phase);
        }
    }
    particles(state, field, eye, wind, dt);
    debug_assert!(state.frame.len() <= LIMIT);
    if !state.frame.is_empty() {
        let palette = state
            .palette
            .get_or_insert_with(|| Palette::new(&mut meshes, &mut images, &mut materials));
        for (i, part) in state.frame.iter().enumerate() {
            let color = &palette.colors[part.color];
            if let Some((mut transform, mut visibility, mut material)) = state
                .pool
                .get(i)
                .and_then(|&entity| parts.get_mut(entity).ok())
            {
                *transform = part.transform;
                if i >= state.visible {
                    *visibility = Visibility::Inherited;
                }
                if material.0 != *color {
                    material.0 = color.clone();
                }
            } else {
                let id = commands
                    .spawn((
                        CurtainPart,
                        Mesh3d(palette.quad.clone()),
                        MeshMaterial3d(color.clone()),
                        part.transform,
                        NotShadowCaster,
                    ))
                    .id();
                if i == state.pool.len() {
                    state.pool.push(id);
                } else {
                    state.pool[i] = id;
                }
            }
        }
    }
    for &entity in state.pool.iter().take(state.visible).skip(state.frame.len()) {
        if let Ok((_, mut visibility, _)) = parts.get_mut(entity) {
            *visibility = Visibility::Hidden;
        }
    }
    state.visible = state.frame.len();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_field_skips_render_resources() {
        let mut app = App::new();
        app.add_plugins(WeatherCurtainsPlugin);
        // No render assets, clock or weather producer installed.
        app.update();
        app.update();
        assert!(!app.world().contains_resource::<Assets<Mesh>>());
    }

    #[test]
    fn wind_flips_game_y_and_bounds_extreme_input() {
        assert_eq!(wind_velocity([23., 42.]), Vec3::new(23., 0., -42.));
        assert_eq!(wind_velocity([f32::NAN, 0.]), Vec3::ZERO);
        assert!(wind_velocity([2000., 0.]).length() <= 500.);
    }

    #[test]
    fn dry_or_nearby_front_allocates_nothing() {
        let mut frame = Vec::new();
        let mut front = Front {
            center: [2500., 0.],
            radius: 300.,
            rain: 0.,
        };
        curtain(&mut frame, &front, Vec3::ZERO, 0., Vec3::ZERO, 0.);
        front.center = [0., 0.];
        front.rain = 1.;
        curtain(&mut frame, &front, Vec3::ZERO, 0., Vec3::ZERO, 0.);
        front.center = [FAR + front.radius + 1., 0.];
        curtain(&mut frame, &front, Vec3::ZERO, 0., Vec3::ZERO, 0.);
        assert_eq!(frame.capacity(), 0);
    }

    #[test]
    fn distant_veil_follows_front_and_animates() {
        let mut frame = Vec::new();
        let mut front = Front {
            center: [4000., 2000.],
            radius: 1200.,
            rain: 0.8,
        };
        curtain(&mut frame, &front, Vec3::ZERO, 25., Vec3::ZERO, 0.);
        assert_eq!(frame.len(), STRANDS);
        let first = frame[0].transform;
        frame.clear();
        front.center[0] += 128.;
        curtain(&mut frame, &front, Vec3::ZERO, 25., Vec3::X * 200., 1.);
        let moved = frame[0].transform;
        assert_eq!(moved.translation.x - first.translation.x, 128.);
        assert_ne!(moved.translation.y, first.translation.y);
        assert_ne!(moved.rotation, first.rotation);
        assert!(frame
            .iter()
            .all(|p| p.color < 4 && p.transform.scale.min_element() > 0.));
    }

    #[test]
    fn drops_expire_at_ground_and_dry_hits_have_no_spray() {
        assert!(roof_drop(Vec3::Y, 4.).is_none());
        assert!(splash_drop(Vec3::ZERO, 0.).is_none());
        let d = roof_drop(Vec3::Y * 510., 20.).unwrap();
        assert_eq!(d.lifetime, 1.);
        let mut drops = vec![d, splash_drop(Vec3::ZERO, 1.).unwrap()];
        age(&mut drops, 0.5);
        assert_eq!(drops.len(), 1);
        age(&mut drops, 0.5);
        assert!(drops.is_empty());
    }

    #[test]
    fn full_frame_stays_within_pool_and_reuses_storage() {
        let field = WeatherField::default();
        let mut rain = Rain {
            splashes: vec![splash_drop(Vec3::ZERO, 0.7).unwrap(); SPLASHES],
            drips: vec![roof_drop(Vec3::Y * 120., 0.).unwrap(); DRIPS],
            ..default()
        };
        let front = Front {
            center: [5000., 0.],
            radius: 1000.,
            rain: 1.,
        };
        for _ in 0..FRONTS {
            curtain(&mut rain.frame, &front, Vec3::ZERO, 0., Vec3::ZERO, 0.);
        }
        particles(&mut rain, &field, Vec3::ZERO, Vec3::ZERO, 0.01);
        assert_eq!(rain.frame.len(), LIMIT);
        let capacity = rain.frame.capacity();
        rain.frame.clear();
        particles(&mut rain, &field, Vec3::ZERO, Vec3::ZERO, 0.01);
        assert_eq!(rain.frame.capacity(), capacity);
        assert_eq!(rain.frame.len(), SPLASHES * SPRAY + DRIPS);
    }
}
