//! Code Mods 0.2 Phase 2B.1 `hud-overlay` (`ui.overlay`) engine adapter (`engine/nvforever`).
//!
//! Renders a clean Bevy 2D UI overlay canvas in normalized `0.0..=1.0` screen
//! coordinates (top-left `(0, 0)` -> bottom-right `(1, 1)`), respecting `HudView.shown`
//! visibility (pause/menus/screenshots), publishing the live main gameplay camera
//! projection snapshot for `world-to-screen`, caching sandboxed package-local
//! `.png`/`.dds` icons with a bounded decoded memory budget, driving radial-menu
//! selection (`radial-select` in `events-v02`), and retiring every owned element
//! automatically on TTL expiry, `release-handle`, reload, or unload.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use nvf_play::codemod_p2a::fnv_codemod;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase2b1::{
    HudBarSpec, HudIconSpec, HudRectSpec, HudTextSpec, Phase2b1Action, Phase2b1Command,
    RadialMenuSpec, Rgba, TextAlign,
};
use fnv_codemod::ScopeEvent;
use nvf_play::codemod_p2a::{Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p2b1::{CameraProjectionSnapshot, Phase2b1Bridge};
use nvf_play::hud::HudView;
use std::collections::BTreeMap;

/// Maximum cumulative decoded icon RGBA bytes cached across all mods (64 MiB).
pub const MAX_HUD_ICON_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum cached HUD icon textures per mod.
pub const MAX_HUD_ICONS_PER_MOD: usize = 64;

#[derive(Component)]
pub struct CodemodHudRoot;

struct BarRefs {
    fill_entity: Entity,
    label_entity: Option<Entity>,
}

struct RadialRefs {
    spec: RadialMenuSpec,
    segment_entities: Vec<Entity>,
    selected_index: usize,
}

enum HudElementKind {
    Stroke { spec: HudRectSpec, radius: Option<f32> },
    Rect,
    Bar(BarRefs),
    Text,
    Icon,
    Radial(RadialRefs),
}

struct LiveHudElement {
    entity: Entity,
    kind: HudElementKind,
    remaining_ttl: Option<f32>,
}

#[derive(Resource, Default)]
pub struct CodemodHudState {
    stroke_viewport: Vec2,
    root: Option<Entity>,
    elements: BTreeMap<(OwnerScope, HandleToken), LiveHudElement>,
    icon_cache: BTreeMap<(String, String), (Handle<Image>, usize)>,
    icon_cache_bytes: usize,
    pub elements_spawned: u32,
}

impl CodemodHudState {
    pub fn element_entity(
        &self,
        mod_id: &str,
        owner_gen: u64,
        token: HandleToken,
    ) -> Option<Entity> {
        self.elements
            .iter()
            .find(|((owner, tok), _)| {
                owner.mod_id.as_ref() == mod_id
                    && owner.generation.0 == owner_gen
                    && *tok == token
            })
            .map(|(_, e)| e.entity)
    }

    #[cfg(test)]
    pub(crate) fn insert_test_element(
        &mut self,
        owner: OwnerScope,
        token: HandleToken,
        entity: Entity,
    ) {
        self.elements.insert(
            (owner, token),
            LiveHudElement {
                entity,
                kind: HudElementKind::Rect,
                remaining_ttl: None,
            },
        );
    }
}

fn rgba_to_color(c: Rgba) -> Color {
    Color::srgba(c.r, c.g, c.b, c.a)
}

fn justify_for(align: TextAlign) -> Justify {
    match align {
        TextAlign::Left => Justify::Left,
        TextAlign::Center => Justify::Center,
        TextAlign::Right => Justify::Right,
    }
}

fn ensure_root(commands: &mut Commands, state: &mut CodemodHudState, shown: bool) -> Entity {
    if let Some(root) = state.root {
        return root;
    }
    let root = commands
        .spawn((
            CodemodHudRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(200),
            if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
            Pickable::IGNORE,
        ))
        .id();
    state.root = Some(root);
    root
}

fn load_hud_icon(
    state: &mut CodemodHudState,
    p2a: &Phase2aBridge,
    mod_id: &str,
    asset: &str,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let key = (mod_id.to_owned(), asset.to_owned());
    if let Some((handle, _)) = state.icon_cache.get(&key) {
        return Some(handle.clone());
    }
    let mod_count = state.icon_cache.keys().filter(|(m, _)| m == mod_id).count();
    if mod_count >= MAX_HUD_ICONS_PER_MOD {
        warn!("codemod[{mod_id}]: hud icon cache limit ({MAX_HUD_ICONS_PER_MOD}) exceeded");
        return None;
    }
    let bytes = match p2a.read_mod_asset(mod_id, asset, &[".png", ".dds"], MAX_MOD_ASSET_BYTES) {
        Ok(b) => b,
        Err(e) => {
            warn!("codemod[{mod_id}]: failed to read hud icon {asset:?}: {e}");
            return None;
        }
    };
    let img = crate::codemod_vfx::decode_mod_texture_bytes(asset, &bytes)?;
    let decoded_bytes = img.data.as_ref().map_or(0, Vec::len);
    if state.icon_cache_bytes.saturating_add(decoded_bytes) > MAX_HUD_ICON_CACHE_BYTES {
        warn!("codemod[{mod_id}]: hud icon decoded memory budget (64 MiB) exceeded");
        return None;
    }
    let handle = images.add(img);
    state.icon_cache_bytes += decoded_bytes;
    state.icon_cache.insert(key, (handle.clone(), decoded_bytes));
    Some(handle)
}

fn apply_rect_node(node: &mut Node, spec: &HudRectSpec) {
    node.left = Val::Percent(spec.x * 100.0);
    node.top = Val::Percent(spec.y * 100.0);
    node.width = Val::Percent(spec.w * 100.0);
    node.height = Val::Percent(spec.h * 100.0);
    node.border = UiRect::all(Val::Px(spec.border_width));
    node.border_radius = if spec.border_width > 0.0 {
        BorderRadius::all(Val::Px(4.0))
    } else {
        BorderRadius::ZERO
    };
}

fn stroke_geometry(spec: &HudRectSpec, radius: Option<f32>, viewport: Vec2) -> (Node, UiTransform) {
    let start = viewport * Vec2::new(spec.x, spec.y);
    let end = viewport * Vec2::new(spec.w, spec.h);
    let (centre, size, angle) = if let Some(r) = radius {
        (start, Vec2::splat(2.0 * r), 0.0)
    } else {
        ((start + end) * 0.5, Vec2::new(start.distance(end), spec.border_width), (end - start).to_angle())
    };
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(centre.x - 0.5 * size.x),
        top: Val::Px(centre.y - 0.5 * size.y),
        width: Val::Px(size.x),
        height: Val::Px(size.y),
        border: UiRect::all(Val::Px(if radius.is_some() { spec.border_width } else { 0.0 })),
        border_radius: if radius.is_some() { BorderRadius::all(Val::Percent(50.0)) } else { BorderRadius::ZERO },
        ..default()
    };
    (node, UiTransform { rotation: Rot2::radians(angle), ..UiTransform::IDENTITY })
}

fn spawn_rect(commands: &mut Commands, root: Entity, spec: &HudRectSpec) -> Entity {
    let mut node = Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    apply_rect_node(&mut node, spec);
    commands
        .spawn((
            node,
            BackgroundColor(rgba_to_color(spec.fill)),
            BorderColor::all(rgba_to_color(spec.border_color)),
            ZIndex(spec.z_order),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id()
}

fn spawn_bar(commands: &mut Commands, root: Entity, spec: &HudBarSpec) -> (Entity, BarRefs) {
    let outer = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(spec.x * 100.0),
                top: Val::Percent(spec.y * 100.0),
                width: Val::Percent(spec.w * 100.0),
                height: Val::Percent(spec.h * 100.0),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                overflow: Overflow::clip(),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(rgba_to_color(spec.bg)),
            BorderColor::all(rgba_to_color(spec.border_color)),
            ZIndex(spec.z_order),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();

    let fill_entity = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(spec.value.clamp(0.0, 1.0) * 100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(rgba_to_color(spec.fill)),
            Pickable::IGNORE,
            ChildOf(outer),
        ))
        .id();

    let label_entity = spec.label.as_ref().map(|label| {
        commands
            .spawn((
                Text::new(label.clone()),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                TextShadow::default(),
                ZIndex(1),
                Pickable::IGNORE,
                ChildOf(outer),
            ))
            .id()
    });

    (
        outer,
        BarRefs {
            fill_entity,
            label_entity,
        },
    )
}

fn spawn_text(commands: &mut Commands, root: Entity, spec: &HudTextSpec) -> Entity {
    let mut e = commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(spec.x * 100.0),
            top: Val::Percent(spec.y * 100.0),
            ..default()
        },
        Text::new(spec.text.clone()),
        TextFont {
            font_size: FontSize::Px(spec.font_size),
            ..default()
        },
        TextColor(rgba_to_color(spec.color)),
        TextLayout::new(justify_for(spec.align), LineBreak::WordBoundary),
        ZIndex(spec.z_order),
        Pickable::IGNORE,
        ChildOf(root),
    ));
    if spec.shadow {
        e.insert(TextShadow::default());
    }
    e.id()
}

fn spawn_icon(
    commands: &mut Commands,
    root: Entity,
    spec: &HudIconSpec,
    image: Handle<Image>,
) -> Entity {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(spec.x * 100.0),
                top: Val::Percent(spec.y * 100.0),
                width: Val::Percent(spec.w * 100.0),
                height: Val::Percent(spec.h * 100.0),
                ..default()
            },
            ImageNode {
                image,
                color: rgba_to_color(spec.tint),
                ..default()
            },
            ZIndex(spec.z_order),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id()
}

fn spawn_radial_menu(
    commands: &mut Commands,
    root: Entity,
    spec: &RadialMenuSpec,
    state: &mut CodemodHudState,
    p2a: Option<&Phase2aBridge>,
    mod_id: &str,
    images: &mut Assets<Image>,
) -> (Entity, RadialRefs) {
    let container = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            ZIndex(spec.z_order),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();

    // Subtle central hub ring.
    let hub_d = (spec.inner_radius * 2.0).max(0.04);
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent((spec.center_x - hub_d * 0.5) * 100.0),
            top: Val::Percent((spec.center_y - hub_d * 0.5) * 100.0),
            width: Val::Percent(hub_d * 100.0),
            height: Val::Percent(hub_d * 100.0),
            border: UiRect::all(Val::Px(2.0)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(Color::srgba(0.08, 0.1, 0.12, 0.72)),
        BorderColor::all(Color::srgba(0.95, 0.75, 0.25, 0.85)),
        Pickable::IGNORE,
        ChildOf(container),
    ));

    let n = spec.entries.len();
    let mid_r = (spec.inner_radius + spec.outer_radius) * 0.5;
    let card_w = ((spec.outer_radius - spec.inner_radius) * 1.15).clamp(0.08, 0.18);
    let card_h = 0.055f32;
    let mut segment_entities = Vec::with_capacity(n);

    for (i, entry) in spec.entries.iter().enumerate() {
        // Angle 0 at top (-PI/2), clockwise.
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / (n as f32);
        let cx = spec.center_x + mid_r * angle.cos();
        let cy = spec.center_y + mid_r * angle.sin();
        let is_selected = i == 0;
        let bg = if is_selected {
            Color::srgba(
                (entry.color.r * 1.25).min(1.0),
                (entry.color.g * 1.25).min(1.0),
                (entry.color.b * 1.25).min(1.0),
                (entry.color.a + 0.15).min(1.0),
            )
        } else {
            rgba_to_color(entry.color)
        };
        let border = if is_selected {
            Color::srgba(1.0, 0.9, 0.4, 1.0)
        } else {
            Color::srgba(0.85, 0.85, 0.85, 0.45)
        };
        let seg = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent((cx - card_w * 0.5) * 100.0),
                    top: Val::Percent((cy - card_h * 0.5) * 100.0),
                    width: Val::Percent(card_w * 100.0),
                    height: Val::Percent(card_h * 100.0),
                    border: UiRect::all(Val::Px(if is_selected { 2.5 } else { 1.5 })),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    column_gap: Val::Px(6.0),
                    padding: UiRect::horizontal(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(bg),
                BorderColor::all(border),
                Pickable::IGNORE,
                ChildOf(container),
            ))
            .id();

        if let (Some(icon_path), Some(p2a_bridge)) = (entry.icon.as_deref(), p2a) {
            if let Some(img) = load_hud_icon(state, p2a_bridge, mod_id, icon_path, images) {
                commands.spawn((
                    Node {
                        width: Val::Px(20.0),
                        height: Val::Px(20.0),
                        ..default()
                    },
                    ImageNode::new(img),
                    Pickable::IGNORE,
                    ChildOf(seg),
                ));
            }
        }

        commands.spawn((
            Text::new(format!("{}. {}", i + 1, entry.label)),
            TextFont {
                font_size: FontSize::Px(13.0),
                ..default()
            },
            TextColor(Color::WHITE),
            TextShadow::default(),
            Pickable::IGNORE,
            ChildOf(seg),
        ));

        segment_entities.push(seg);
    }

    (
        container,
        RadialRefs {
            spec: spec.clone(),
            segment_entities,
            selected_index: 0,
        },
    )
}

/// Publish the live main gameplay camera projection matrix every frame so
/// `hud-overlay.world-to-screen` always sees an accurate, non-stale snapshot.
pub fn publish_camera_projection(
    bridge: Option<Res<Phase2b1Bridge>>,
    cam_q: Query<(&Camera, &GlobalTransform), crate::fly::WorldCamera>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let Ok((cam, gt)) = cam_q.single() else {
        bridge.publish_camera(CameraProjectionSnapshot::default());
        return;
    };
    let m = gt.to_matrix();
    let det = m.determinant();
    if !det.is_finite() || det.abs() <= 1e-12 {
        bridge.publish_camera(CameraProjectionSnapshot::default());
        return;
    }
    let view_from_world = m.inverse();
    let view_proj = cam.clip_from_view() * view_from_world;
    let cam_pos = gt.translation();
    let cam_forward = gt.forward().as_vec3();
    let valid = view_proj.is_finite() && cam_pos.is_finite() && cam_forward.is_finite();
    bridge.publish_camera(CameraProjectionSnapshot {
        view_proj,
        cam_pos,
        cam_forward,
        valid,
    });
}

#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_hud(
    mut commands: Commands,
    bridge: Option<Res<Phase2b1Bridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    hud_view: Option<Res<HudView>>,
    mut state: ResMut<CodemodHudState>,
    time: Res<Time>,
    mut images: ResMut<Assets<Image>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut root_vis_q: Query<&mut Visibility, With<CodemodHudRoot>>,
    mut node_q: Query<(&mut Node, &mut BackgroundColor, &mut BorderColor, &mut ZIndex), Without<CodemodHudRoot>>,
    mut text_q: Query<(&mut Text, &mut TextFont, &mut TextColor, &mut TextLayout)>,
) {
    let shown = hud_view.as_deref().is_none_or(|v| v.shown);
    if let Some(root) = state.root {
        if let Ok(mut vis) = root_vis_q.get_mut(root) {
            vis.set_if_neq(if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
    }

    let Some(bridge) = bridge.as_deref() else {
        return;
    };

    let viewport = window_q.single().map_or(Vec2::new(1280.0, 720.0), |w| Vec2::new(w.width(), w.height()));
    if viewport != state.stroke_viewport {
        state.stroke_viewport = viewport;
        for element in state.elements.values() {
            if let HudElementKind::Stroke { spec, radius } = &element.kind {
                commands.entity(element.entity).try_insert(stroke_geometry(spec, *radius, viewport));
            }
        }
    }
    let actions = bridge.drain_hud();
    for action in actions {
        match action {
            Phase2b1Action::Command(cmd) => match cmd {
                Phase2b1Command::DrawStroke { owner, token, spec, radius } => {
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let (node, transform) = stroke_geometry(&spec, radius, viewport);
                    let color = rgba_to_color(spec.fill);
                    let entity = commands.spawn((
                        node, transform,
                        BorderColor::all(color),
                        BackgroundColor(if radius.is_some() { Color::NONE } else { color }),
                        ZIndex(spec.z_order), Pickable::IGNORE, ChildOf(root),
                    )).id();
                    state.elements.insert((owner, token), LiveHudElement {
                        entity, remaining_ttl: spec.ttl_secs, kind: HudElementKind::Stroke { spec, radius },
                    });
                    state.elements_spawned += 1;
                }
                Phase2b1Command::DrawRect { owner, token, spec } => {
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let entity = spawn_rect(&mut commands, root, &spec);
                    state.elements.insert(
                        (owner, token),
                        LiveHudElement {
                            entity,
                            kind: HudElementKind::Rect,
                            remaining_ttl: spec.ttl_secs,
                        },
                    );
                    state.elements_spawned += 1;
                }
                Phase2b1Command::UpdateRect { owner, token, spec } => {
                    if let Some(entry) = state.elements.get_mut(&(owner, token)) {
                        entry.remaining_ttl = spec.ttl_secs;
                        if let Ok((mut node, mut bg, mut border, mut z)) =
                            node_q.get_mut(entry.entity)
                        {
                            apply_rect_node(&mut node, &spec);
                            bg.0 = rgba_to_color(spec.fill);
                            *border = BorderColor::all(rgba_to_color(spec.border_color));
                            z.0 = spec.z_order;
                        }
                    }
                }
                Phase2b1Command::DrawBar { owner, token, spec } => {
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let (entity, refs) = spawn_bar(&mut commands, root, &spec);
                    state.elements.insert(
                        (owner, token),
                        LiveHudElement {
                            entity,
                            kind: HudElementKind::Bar(refs),
                            remaining_ttl: spec.ttl_secs,
                        },
                    );
                    state.elements_spawned += 1;
                }
                Phase2b1Command::UpdateBar { owner, token, spec } => {
                    crate::codemod_probe::add(crate::codemod_probe::K::BarUpdates, 1);
                    if let Some(entry) = state.elements.get_mut(&(owner, token)) {
                        entry.remaining_ttl = spec.ttl_secs;
                        if let Ok((mut node, mut bg, mut border, mut z)) =
                            node_q.get_mut(entry.entity)
                        {
                            node.left = Val::Percent(spec.x * 100.0);
                            node.top = Val::Percent(spec.y * 100.0);
                            node.width = Val::Percent(spec.w * 100.0);
                            node.height = Val::Percent(spec.h * 100.0);
                            bg.0 = rgba_to_color(spec.bg);
                            *border = BorderColor::all(rgba_to_color(spec.border_color));
                            z.0 = spec.z_order;
                        }
                        if let HudElementKind::Bar(ref mut refs) = entry.kind {
                            if let Ok((mut fill_node, mut fill_bg, _, _)) =
                                node_q.get_mut(refs.fill_entity)
                            {
                                fill_node.width =
                                    Val::Percent(spec.value.clamp(0.0, 1.0) * 100.0);
                                fill_bg.0 = rgba_to_color(spec.fill);
                            }
                            match (refs.label_entity, spec.label.as_ref()) {
                                (Some(label_e), Some(new_label)) => {
                                    if let Ok((mut txt, _, _, _)) = text_q.get_mut(label_e) {
                                        if crate::codemod_probe::on() {
                                            crate::codemod_probe::add(crate::codemod_probe::K::BarLabelWrites, 1);
                                            if txt.0 == *new_label {
                                                crate::codemod_probe::add(crate::codemod_probe::K::BarLabelSame, 1);
                                            }
                                        }
                                        txt.0 = new_label.clone();
                                    }
                                }
                                (None, Some(new_label)) => {
                                    crate::codemod_probe::add(crate::codemod_probe::K::BarLabelSpawns, 1);
                                    let label_e = commands
                                        .spawn((
                                            Text::new(new_label.clone()),
                                            TextFont {
                                                font_size: FontSize::Px(14.0),
                                                ..default()
                                            },
                                            TextColor(Color::WHITE),
                                            TextShadow::default(),
                                            ZIndex(1),
                                            Pickable::IGNORE,
                                            ChildOf(entry.entity),
                                        ))
                                        .id();
                                    refs.label_entity = Some(label_e);
                                }
                                (Some(label_e), None) => {
                                    crate::codemod_probe::add(crate::codemod_probe::K::BarLabelRemoves, 1);
                                    commands.entity(label_e).try_despawn();
                                    refs.label_entity = None;
                                }
                                (None, None) => {}
                            }
                        }
                    }
                }
                Phase2b1Command::DrawText { owner, token, spec } => {
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let entity = spawn_text(&mut commands, root, &spec);
                    state.elements.insert(
                        (owner, token),
                        LiveHudElement {
                            entity,
                            kind: HudElementKind::Text,
                            remaining_ttl: spec.ttl_secs,
                        },
                    );
                    state.elements_spawned += 1;
                }
                Phase2b1Command::UpdateText { owner, token, spec } => {
                    crate::codemod_probe::add(crate::codemod_probe::K::TextUpdates, 1);
                    if let Some(entry) = state.elements.get_mut(&(owner, token)) {
                        entry.remaining_ttl = spec.ttl_secs;
                        if let Ok((mut node, _, _, mut z)) = node_q.get_mut(entry.entity) {
                            node.left = Val::Percent(spec.x * 100.0);
                            node.top = Val::Percent(spec.y * 100.0);
                            z.0 = spec.z_order;
                        }
                        if let Ok((mut txt, mut font, mut color, mut layout)) =
                            text_q.get_mut(entry.entity)
                        {
                            if crate::codemod_probe::on() && txt.0 == spec.text {
                                crate::codemod_probe::add(crate::codemod_probe::K::TextSame, 1);
                            }
                            txt.0 = spec.text;
                            font.font_size = FontSize::Px(spec.font_size);
                            color.0 = rgba_to_color(spec.color);
                            layout.justify = justify_for(spec.align);
                        }
                        if spec.shadow {
                            commands.entity(entry.entity).insert(TextShadow::default());
                        } else {
                            commands.entity(entry.entity).remove::<TextShadow>();
                        }
                    }
                }
                Phase2b1Command::DrawIcon { owner, token, spec } => {
                    let Some(p2a_bridge) = p2a.as_deref() else {
                        bridge.report_finished_handle(owner, token);
                        continue;
                    };
                    let Some(image) = load_hud_icon(
                        &mut state,
                        p2a_bridge,
                        &owner.mod_id,
                        &spec.asset,
                        &mut images,
                    ) else {
                        bridge.report_finished_handle(owner, token);
                        continue;
                    };
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let entity = spawn_icon(&mut commands, root, &spec, image);
                    state.elements.insert(
                        (owner, token),
                        LiveHudElement {
                            entity,
                            kind: HudElementKind::Icon,
                            remaining_ttl: spec.ttl_secs,
                        },
                    );
                    state.elements_spawned += 1;
                }
                Phase2b1Command::DrawRadialMenu { owner, token, spec } => {
                    let root = ensure_root(&mut commands, &mut state, shown);
                    let (entity, refs) = spawn_radial_menu(
                        &mut commands,
                        root,
                        &spec,
                        &mut state,
                        p2a.as_deref(),
                        &owner.mod_id,
                        &mut images,
                    );
                    state.elements.insert(
                        (owner, token),
                        LiveHudElement {
                            entity,
                            kind: HudElementKind::Radial(refs),
                            remaining_ttl: None,
                        },
                    );
                    state.elements_spawned += 1;
                }
                Phase2b1Command::SpawnProjectile { .. } => {}
            },
            Phase2b1Action::Scope(event) => match event {
                ScopeEvent::HandlesReleased { owner, released } => {
                    for (token, res) in released {
                        if res.kind == HandleKind::HudElement {
                            if let Some(entry) = state.elements.remove(&(owner.clone(), token)) {
                                commands.entity(entry.entity).try_despawn();
                            }
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let to_remove: Vec<_> = state
                        .elements
                        .keys()
                        .filter(|(o, _)| o == &owner)
                        .cloned()
                        .collect();
                    for key in to_remove {
                        if let Some(entry) = state.elements.remove(&key) {
                            commands.entity(entry.entity).try_despawn();
                        }
                    }
                    let mod_id = owner.mod_id.as_ref();
                    let mut evicted_bytes = 0usize;
                    state.icon_cache.retain(|(m, _), (_, bytes)| {
                        if m == mod_id {
                            evicted_bytes = evicted_bytes.saturating_add(*bytes);
                            false
                        } else {
                            true
                        }
                    });
                    state.icon_cache_bytes = state.icon_cache_bytes.saturating_sub(evicted_bytes);
                }
                ScopeEvent::LayersCleared { .. } => {}
            },
        }
    }

    // Drive radial menu hover/keyboard selection & confirmation only while HUD is visible.
    if shown {
        let cursor_norm = window_q.single().ok().and_then(|win| {
            let pos = win.cursor_position()?;
            let w = win.width().max(1.0);
            let h = win.height().max(1.0);
            Some(Vec2::new(pos.x / w, pos.y / h))
        });
        let confirm_pressed = mouse
            .as_deref()
            .is_some_and(|m| m.just_pressed(MouseButton::Left))
            || keys
                .as_deref()
                .is_some_and(|k| k.just_pressed(KeyCode::Enter));
        let step_next = keys
            .as_deref()
            .is_some_and(|k| k.just_pressed(KeyCode::ArrowRight));
        let step_prev = keys
            .as_deref()
            .is_some_and(|k| k.just_pressed(KeyCode::ArrowLeft));

        for ((owner, token), elem) in &mut state.elements {
            if let HudElementKind::Radial(ref mut radial) = elem.kind {
                let n = radial.spec.entries.len();
                if n == 0 {
                    continue;
                }
                let prev_sel = radial.selected_index;
                if let Some(cur) = cursor_norm {
                    let dx = cur.x - radial.spec.center_x;
                    let dy = cur.y - radial.spec.center_y;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist >= radial.spec.inner_radius * 0.5
                        && dist <= radial.spec.outer_radius * 1.4
                    {
                        // Angle from top (-PI/2), clockwise into [0, TAU).
                        let raw = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
                        let wrapped = raw.rem_euclid(std::f32::consts::TAU);
                        let sector = std::f32::consts::TAU / (n as f32);
                        let idx = ((wrapped + sector * 0.5) / sector).floor() as usize % n;
                        radial.selected_index = idx;
                    }
                }
                if step_next {
                    radial.selected_index = (radial.selected_index + 1) % n;
                } else if step_prev {
                    radial.selected_index = (radial.selected_index + n - 1) % n;
                }
                if radial.selected_index != prev_sel {
                    for (i, &seg_e) in radial.segment_entities.iter().enumerate() {
                        if let Ok((mut node, mut bg, mut border, _)) = node_q.get_mut(seg_e) {
                            let entry = &radial.spec.entries[i];
                            let is_sel = i == radial.selected_index;
                            node.border = UiRect::all(Val::Px(if is_sel { 2.5 } else { 1.5 }));
                            bg.0 = if is_sel {
                                Color::srgba(
                                    (entry.color.r * 1.25).min(1.0),
                                    (entry.color.g * 1.25).min(1.0),
                                    (entry.color.b * 1.25).min(1.0),
                                    (entry.color.a + 0.15).min(1.0),
                                )
                            } else {
                                rgba_to_color(entry.color)
                            };
                            *border = BorderColor::all(if is_sel {
                                Color::srgba(1.0, 0.9, 0.4, 1.0)
                            } else {
                                Color::srgba(0.85, 0.85, 0.85, 0.45)
                            });
                        }
                    }
                }
                if confirm_pressed {
                    let entry_id = radial.spec.entries[radial.selected_index].id.clone();
                    bridge.push_radial_select(owner.mod_id.to_string(), token.get(), entry_id);
                }
            }
        }
    }

    // Expire timed HUD elements and reclaim their handles.
    let dt = time.delta_secs().clamp(0.0, 0.25);
    let mut expired = Vec::new();
    for (key, elem) in &mut state.elements {
        if let Some(ref mut ttl) = elem.remaining_ttl {
            *ttl -= dt;
            if *ttl <= 0.0 {
                expired.push(key.clone());
            }
        }
    }
    for key in expired {
        if let Some(elem) = state.elements.remove(&key) {
            commands.entity(elem.entity).try_despawn();
            bridge.report_finished_handle(key.0, key.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase2b1::{Phase2b1Host, RadialEntry};
    use fnv_codemod::RetireReason;

    fn test_owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            mod_id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    fn setup_hud_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Phase2b1Bridge>()
            .init_resource::<CodemodHudState>()
            .init_resource::<HudView>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Update, (publish_camera_projection, drive_codemod_hud));
        app.world_mut().resource_mut::<HudView>().shown = true;
        app
    }

    #[test]
    fn circle_and_line_each_use_one_retained_element() {
        let mut app = setup_hud_app();
        let bridge = app.world().resource::<Phase2b1Bridge>();
        for (id, radius) in [(1, None), (2, Some(12.0))] {
            bridge.apply_action(Phase2b1Action::Command(Phase2b1Command::DrawStroke {
                owner: test_owner("app"),
                token: HandleToken::new(id).unwrap(),
                spec: HudRectSpec {
                    x: 0.1, y: 0.2, w: 0.4, h: 0.5, fill: Rgba::WHITE,
                    border_color: Rgba::WHITE, border_width: 2.0, z_order: 0, ttl_secs: None,
                },
                radius,
            }));
        }
        app.update();
        let state = app.world().resource::<CodemodHudState>();
        assert_eq!(state.elements.len(), 2);
        let circle = &state.elements[&(test_owner("app"), HandleToken::new(2).unwrap())];
        assert_eq!(app.world().get::<Node>(circle.entity).unwrap().width, Val::Px(24.0));
    }

    #[test]
    fn owner_retired_evicts_icon_cache_and_reclaims_bytes() {
        let mut app = setup_hud_app();
        {
            let mut state = app.world_mut().resource_mut::<CodemodHudState>();
            state.icon_cache.insert(
                ("mod-a".into(), "assets/a.png".into()),
                (Handle::default(), 4096),
            );
            state.icon_cache.insert(
                ("mod-b".into(), "assets/b.png".into()),
                (Handle::default(), 8192),
            );
            state.icon_cache_bytes = 4096 + 8192;
        }
        let bridge = app.world().resource::<Phase2b1Bridge>().clone();
        bridge.apply_action(Phase2b1Action::Scope(ScopeEvent::OwnerRetired {
            owner: test_owner("mod-a"),
            reason: RetireReason::Reload,
            targets: Vec::new(),
            released: Vec::new(),
        }));
        app.update();

        let state = app.world().resource::<CodemodHudState>();
        assert!(!state.icon_cache.contains_key(&("mod-a".into(), "assets/a.png".into())));
        assert!(state.icon_cache.contains_key(&("mod-b".into(), "assets/b.png".into())));
        assert_eq!(state.icon_cache_bytes, 8192);
    }

    #[test]
    fn radial_menu_ignores_input_while_hidden() {
        let mut app = setup_hud_app();
        let owner = test_owner("mod-radial");
        let token = HandleToken::new(1).unwrap();
        let bridge = app.world().resource::<Phase2b1Bridge>().clone();
        bridge.apply_action(Phase2b1Action::Command(Phase2b1Command::DrawRadialMenu {
            owner: owner.clone(),
            token,
            spec: RadialMenuSpec {
                center_x: 0.5,
                center_y: 0.5,
                inner_radius: 0.05,
                outer_radius: 0.2,
                entries: vec![
                    RadialEntry {
                        id: "one".into(),
                        label: "One".into(),
                        icon: None,
                        color: Rgba::WHITE,
                    },
                    RadialEntry {
                        id: "two".into(),
                        label: "Two".into(),
                        icon: None,
                        color: Rgba::WHITE,
                    },
                ],
                z_order: 1,
            },
        }));
        app.update();

        // Hide HUD and press ArrowRight + Enter: selection must NOT advance and no event emitted.
        app.world_mut().resource_mut::<HudView>().shown = false;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowRight);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();

        let state = app.world().resource::<CodemodHudState>();
        let elem = state.elements.get(&(owner.clone(), token)).unwrap();
        let HudElementKind::Radial(ref r) = elem.kind else {
            panic!("expected radial");
        };
        assert_eq!(r.selected_index, 0);
        assert!(bridge.drain_radial_events().is_empty());
    }

    #[test]
    fn publish_camera_projection_handles_singular_transform() {
        let mut app = setup_hud_app();
        // Zero-scale GlobalTransform produces a singular matrix (det == 0).
        app.world_mut().spawn((
            Camera3d::default(),
            Camera::default(),
            crate::fly::FlyCam {
                yaw: 0.0,
                pitch: 0.0,
                speed: 0.0,
            },
            GlobalTransform::from(Transform::from_scale(Vec3::ZERO)),
        ));
        app.update();
        let bridge = app.world().resource::<Phase2b1Bridge>();
        assert!(bridge.world_to_screen([0.0, 100.0, 0.0]).is_none());
    }

    #[test]
    fn update_bar_adds_updates_and_removes_label() {
        let mut app = setup_hud_app();
        let owner = test_owner("mod-bar");
        let token = HandleToken::new(7).unwrap();
        let bridge = app.world().resource::<Phase2b1Bridge>().clone();
        let base_spec = HudBarSpec {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.04,
            value: 0.5,
            fill: Rgba::WHITE,
            bg: Rgba::TRANSPARENT,
            border_color: Rgba::WHITE,
            label: None,
            z_order: 1,
            ttl_secs: None,
        };

        // 1. Spawn without label.
        bridge.apply_action(Phase2b1Action::Command(Phase2b1Command::DrawBar {
            owner: owner.clone(),
            token,
            spec: base_spec.clone(),
        }));
        app.update();
        {
            let state = app.world().resource::<CodemodHudState>();
            let HudElementKind::Bar(ref refs) = state.elements[&(owner.clone(), token)].kind else {
                panic!("expected bar");
            };
            assert!(refs.label_entity.is_none());
        }

        // 2. Update with label -> spawns label entity.
        bridge.apply_action(Phase2b1Action::Command(Phase2b1Command::UpdateBar {
            owner: owner.clone(),
            token,
            spec: HudBarSpec {
                label: Some("SHIELD 50%".into()),
                ..base_spec.clone()
            },
        }));
        app.update();
        let label_e = {
            let state = app.world().resource::<CodemodHudState>();
            let HudElementKind::Bar(ref refs) = state.elements[&(owner.clone(), token)].kind else {
                panic!("expected bar");
            };
            refs.label_entity.expect("label should be spawned")
        };
        assert_eq!(app.world().get::<Text>(label_e).unwrap().0, "SHIELD 50%");

        // 3. Update with None -> despawns label entity and clears ref.
        bridge.apply_action(Phase2b1Action::Command(Phase2b1Command::UpdateBar {
            owner: owner.clone(),
            token,
            spec: HudBarSpec {
                label: None,
                ..base_spec
            },
        }));
        app.update();
        {
            let state = app.world().resource::<CodemodHudState>();
            let HudElementKind::Bar(ref refs) = state.elements[&(owner.clone(), token)].kind else {
                panic!("expected bar");
            };
            assert!(refs.label_entity.is_none());
        }
        assert!(app.world().get_entity(label_e).is_err());
    }

    #[test]
    fn update_rect_syncs_border_radius_across_zero_and_positive_transitions() {
        let mut app = setup_hud_app();
        let owner = test_owner("mod-rect");
        let token = HandleToken::new(11).unwrap();
        let ref_token = HandleToken::new(12).unwrap();
        let rect_spec = |border_width: f32| HudRectSpec {
            x: 0.1,
            y: 0.2,
            w: 0.3,
            h: 0.15,
            fill: Rgba::WHITE,
            border_color: Rgba::WHITE,
            border_width,
            z_order: 2,
            ttl_secs: None,
        };
        let draw = |app: &mut App, tok: HandleToken, spec: HudRectSpec| {
            app.world()
                .resource::<Phase2b1Bridge>()
                .apply_action(Phase2b1Action::Command(Phase2b1Command::DrawRect {
                    owner: owner.clone(),
                    token: tok,
                    spec,
                }));
            app.update();
        };
        let update = |app: &mut App, tok: HandleToken, spec: HudRectSpec| {
            app.world()
                .resource::<Phase2b1Bridge>()
                .apply_action(Phase2b1Action::Command(Phase2b1Command::UpdateRect {
                    owner: owner.clone(),
                    token: tok,
                    spec,
                }));
            app.update();
        };
        let rect_node_of = |app: &App, tok: HandleToken| -> Node {
            let entity = app.world().resource::<CodemodHudState>().elements[&(owner.clone(), tok)].entity;
            app.world().get::<Node>(entity).unwrap().clone()
        };

        // 0 -> >0
        draw(&mut app, token, rect_spec(0.0));
        assert_eq!(rect_node_of(&app, token).border_radius, BorderRadius::ZERO);

        update(&mut app, token, rect_spec(2.0));
        draw(&mut app, ref_token, rect_spec(2.0));
        assert_eq!(rect_node_of(&app, token).border, rect_node_of(&app, ref_token).border);
        assert_eq!(rect_node_of(&app, token).border_radius, BorderRadius::all(Val::Px(4.0)));
        assert_eq!(rect_node_of(&app, token).border_radius, rect_node_of(&app, ref_token).border_radius);

        // positive -> positive
        update(&mut app, token, rect_spec(5.0));
        let ref_token2 = HandleToken::new(13).unwrap();
        draw(&mut app, ref_token2, rect_spec(5.0));
        assert_eq!(rect_node_of(&app, token).border, rect_node_of(&app, ref_token2).border);
        assert_eq!(rect_node_of(&app, token).border_radius, rect_node_of(&app, ref_token2).border_radius);

        // >0 -> 0
        update(&mut app, token, rect_spec(0.0));
        let ref_token3 = HandleToken::new(14).unwrap();
        draw(&mut app, ref_token3, rect_spec(0.0));
        assert_eq!(rect_node_of(&app, token).border, rect_node_of(&app, ref_token3).border);
        assert_eq!(rect_node_of(&app, token).border_radius, BorderRadius::ZERO);
        assert_eq!(rect_node_of(&app, token).border_radius, rect_node_of(&app, ref_token3).border_radius);
    }
}
