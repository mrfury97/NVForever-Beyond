//! Code Mods 0.3 Pillar 6 (`ui-menus` / `ui.menus`) engine adapter (`engine/nvforever`).
//!
//! Pure Bevy UI Flex/Grid interactive menu framework with:
//! - Full retained widget set: `Label`, `Tabs` (with automatic `parent_tab` filtering),
//!   `Button`, `Slider`, `Toggle`, `TextInput`, `ScrollList`, `InventoryGrid` (mouse
//!   drag-and-drop + gamepad pick/move/drop), and embedded `Preview3d` (`.glb`/`.gltf`
//!   turntable viewport rendered on isolated `RenderLayers` 27/28/30/31 with bounding-box
//!   camera framing and dedicated preview lighting).
//! - Mouse, keyboard, and gamepad navigation with visible focus outlines.
//! - Safe modal cursor/input capture (`CodemodUiMenusState::has_modal_open` synced to
//!   `Phase3fBridge::set_modal_open`), 100% restored on close, hide, destroy, or `OwnerRetired`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, Hdr, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::window::PrimaryWindow;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b1::{Rgba, TextAlign};
use fnv_codemod::phase3a::EventV03;
use fnv_codemod::phase3f::{
    UiGridSlot, UiLayoutMode, UiMenuEvent, UiMenuEventKind, UiPanelSpec, UiPreview3dSpec,
    UiWidgetKind, UiWidgetSpec, UiWidgetValue, MAX_GLOBAL_PREVIEW_3D,
};
use nvf_play::codemod_p2a::{fnv_codemod, Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p3f::{Phase3fBridge, Phase3fEngineOp};
use nvf_play::ui_pointer::{Button as UiButton, PointerState};
use std::collections::BTreeMap;

/// Isolated `RenderLayers` reserved exclusively for embedded `preview-3d` viewports
/// (genuinely unused `< 32` layers across `nvf-assets`, `nvf-play`, and `nvforever`).
pub const PREVIEW_3D_LAYERS: [usize; MAX_GLOBAL_PREVIEW_3D] = [5, 6, 24, 27];

/// Global Z-index above `CodemodHudRoot` (200) so interactive menus sit cleanly on top.
const UI_MENUS_GLOBAL_Z: i32 = 260;

#[derive(Component)]
pub struct CodemodUiMenusRoot;

#[derive(Component)]
struct PanelRootMarker;

#[derive(Component)]
struct CloseButtonMarker {
    owner: OwnerScope,
    token: HandleToken,
}

#[derive(Component)]
struct TabButtonMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
    tab_index: u32,
}

#[derive(Component)]
struct WidgetButtonMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Component)]
struct SliderTrackMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Component)]
struct ToggleMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Component)]
struct TextInputMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Component)]
struct ListItemMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
    item_index: usize,
    item_id: String,
}

#[derive(Component)]
struct GridSlotMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
    slot_index: u32,
}

#[derive(Component)]
struct PreviewViewportMarker {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

/// Live isolated 3D turntable stage for a `Preview3d` widget.
struct LivePreview3d {
    layer_slot: usize,
    stage_origin: Vec3,
    camera_entity: Entity,
    model_root: Entity,
    light_entities: Vec<Entity>,
    image: Handle<Image>,
    asset_path: String,
    yaw_deg: f32,
    pitch_deg: f32,
    zoom: f32,
    auto_spin_deg_per_sec: f32,
}

struct LivePanel {
    spec: UiPanelSpec,
    visible: bool,
    active_tab: u32,
    widgets: BTreeMap<String, UiWidgetSpec>,
    list_scroll: BTreeMap<String, usize>,
    previews: BTreeMap<String, LivePreview3d>,
    root_entity: Option<Entity>,
    dirty: bool,
}

impl LivePanel {
    fn new(spec: UiPanelSpec) -> Self {
        let visible = spec.visible;
        Self {
            spec,
            visible,
            active_tab: 0,
            widgets: BTreeMap::new(),
            list_scroll: BTreeMap::new(),
            previews: BTreeMap::new(),
            root_entity: None,
            dirty: true,
        }
    }

    fn ordered_widget_ids(&self) -> Vec<String> {
        let mut pairs: Vec<(i32, &str)> = self
            .widgets
            .iter()
            .map(|(id, w)| (w.order, id.as_str()))
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        pairs.into_iter().map(|(_, id)| id.to_owned()).collect()
    }

    fn is_widget_visible_in_tab(&self, w: &UiWidgetSpec) -> bool {
        match w.parent_tab {
            None => true,
            Some(tab_idx) => tab_idx == self.active_tab,
        }
    }

    fn focusable_widget_ids(&self) -> Vec<String> {
        self.ordered_widget_ids()
            .into_iter()
            .filter(|id| {
                self.widgets.get(id).is_some_and(|w| {
                    self.is_widget_visible_in_tab(w) && is_widget_focusable(&w.kind)
                })
            })
            .collect()
    }
}

fn is_widget_focusable(kind: &UiWidgetKind) -> bool {
    matches!(
        kind,
        UiWidgetKind::Button(_)
            | UiWidgetKind::Slider(_)
            | UiWidgetKind::Toggle(_)
            | UiWidgetKind::TextInput(_)
            | UiWidgetKind::ScrollList(_)
            | UiWidgetKind::InventoryGrid(_)
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FocusTarget {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
    grid_slot: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GridDragState {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
    from_slot: u32,
    item_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PreviewOrbitDrag {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SliderDragState {
    owner: OwnerScope,
    token: HandleToken,
    widget_id: String,
}

#[derive(Resource, Default)]
pub struct CodemodUiMenusState {
    ui_root: Option<Entity>,
    panels: BTreeMap<(OwnerScope, HandleToken), LivePanel>,
    used_preview_slots: [bool; MAX_GLOBAL_PREVIEW_3D],
    icon_cache: BTreeMap<(String, String), Handle<Image>>,
    focused: Option<FocusTarget>,
    grid_drag: Option<GridDragState>,
    orbit_drag: Option<PreviewOrbitDrag>,
    slider_drag: Option<SliderDragState>,
    pub panels_created: u32,
}

impl CodemodUiMenusState {
    /// One visible panel with a focused text input.
    #[cfg(test)]
    pub(crate) fn focus_text_input_for_test(&mut self) {
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch};
        let owner = OwnerScope {
            mod_id: "alpha".into(),
            tier: fnv_codemod::modifiers::TierKind::Gameplay,
            session: SessionEpoch(1),
            generation: InstanceGeneration(1),
            worker: 0,
        };
        let token = HandleToken::new(1).expect("a token");
        let white = fnv_codemod::phase2b1::Rgba::new(1.0, 1.0, 1.0, 1.0);
        let mut panel = LivePanel::new(fnv_codemod::phase3f::UiPanelSpec {
            panel_key: "panel".into(),
            title: String::new(),
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            modal: false,
            layout: fnv_codemod::phase3f::UiLayoutMode::Grid,
            grid_columns: 1,
            bg_color: white,
            border_color: white,
            accent_color: white,
            visible: true,
        });
        panel.widgets.insert(
            "text".into(),
            UiWidgetSpec {
                widget_id: "text".into(),
                kind: UiWidgetKind::TextInput(fnv_codemod::phase3f::UiTextInputSpec {
                    label: String::new(),
                    placeholder: String::new(),
                    text: String::new(),
                    max_len: 8,
                }),
                parent_tab: None,
                order: 0,
                grid_span: 1,
            },
        );
        self.panels.insert((owner.clone(), token), panel);
        self.focused = Some(FocusTarget { owner, token, widget_id: "text".into(), grid_slot: 0 });
    }

    /// A mod panel's text input has the focus: typed characters go into it.
    pub(crate) fn text_input_focused(&self) -> bool {
        self.focused.as_ref().is_some_and(|f| {
            self.panels
                .get(&(f.owner.clone(), f.token))
                .is_some_and(|p| {
                    p.visible
                        && p.widgets.get(&f.widget_id).is_some_and(|w| {
                            p.is_widget_visible_in_tab(w)
                                && matches!(w.kind, UiWidgetKind::TextInput(_))
                        })
                })
        })
    }
}

impl CodemodUiMenusState {
    /// Whether any visible modal codemod UI panel is currently open.
    pub fn has_modal_open(&self) -> bool {
        self.panels.values().any(|p| p.spec.modal && p.visible)
    }

    fn clear_panel_interaction(&mut self, owner: &OwnerScope, token: HandleToken) {
        if self.focused.as_ref().is_some_and(|f| f.owner == *owner && f.token == token) {
            self.focused = None;
        }
        if self.grid_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token) {
            self.grid_drag = None;
        }
        if self.orbit_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token) {
            self.orbit_drag = None;
        }
        if self.slider_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token) {
            self.slider_drag = None;
        }
    }

    fn clear_widget_interaction(&mut self, owner: &OwnerScope, token: HandleToken, widget_id: &str) {
        if self.focused.as_ref().is_some_and(|f| f.owner == *owner && f.token == token && f.widget_id == widget_id) {
            self.focused = None;
        }
        if self.grid_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token && d.widget_id == widget_id) {
            self.grid_drag = None;
        }
        if self.orbit_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token && d.widget_id == widget_id) {
            self.orbit_drag = None;
        }
        if self.slider_drag.as_ref().is_some_and(|d| d.owner == *owner && d.token == token && d.widget_id == widget_id) {
            self.slider_drag = None;
        }
    }

    fn clear_owner_interaction(&mut self, owner: &OwnerScope) {
        if self.focused.as_ref().is_some_and(|f| f.owner == *owner) {
            self.focused = None;
        }
        if self.grid_drag.as_ref().is_some_and(|d| d.owner == *owner) {
            self.grid_drag = None;
        }
        if self.orbit_drag.as_ref().is_some_and(|d| d.owner == *owner) {
            self.orbit_drag = None;
        }
        if self.slider_drag.as_ref().is_some_and(|d| d.owner == *owner) {
            self.slider_drag = None;
        }
    }

    /// Number of currently active 3D preview viewports across all panels.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn active_preview_count(&self) -> usize {
        self.used_preview_slots.iter().filter(|&&u| u).count()
    }

    fn alloc_preview_slot(&mut self) -> Option<usize> {
        for (i, used) in self.used_preview_slots.iter_mut().enumerate() {
            if !*used {
                *used = true;
                return Some(i);
            }
        }
        None
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn free_preview_slot(&mut self, slot: usize) {
        if let Some(flag) = self.used_preview_slots.get_mut(slot) {
            *flag = false;
        }
    }

    fn top_visible_modal_key(&self) -> Option<(OwnerScope, HandleToken)> {
        self.panels
            .iter()
            .rev()
            .find(|(_, p)| p.visible && p.spec.modal)
            .map(|(k, _)| k.clone())
    }

    fn top_visible_panel_key(&self) -> Option<(OwnerScope, HandleToken)> {
        self.top_visible_modal_key().or_else(|| {
            self.panels
                .iter()
                .rev()
                .find(|(_, p)| p.visible)
                .map(|(k, _)| k.clone())
        })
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

/// Clamp and snap a slider value to `[min, max]` with optional `step > 0`.
pub fn snap_slider_value(min: f32, max: f32, step: f32, raw: f32) -> f32 {
    if !raw.is_finite() {
        return min;
    }
    let clamped = raw.clamp(min, max);
    if step > 1e-6 {
        let steps = ((clamped - min) / step).round();
        (min + steps * step).clamp(min, max)
    } else {
        clamped
    }
}

/// Compute turntable camera transform orbiting `stage_origin` at `(yaw_deg, pitch_deg, zoom)`.
pub fn preview_camera_transform(stage_origin: Vec3, yaw_deg: f32, pitch_deg: f32, zoom: f32) -> Transform {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.clamp(-85.0, 85.0).to_radians();
    let dist = (2.6 / zoom.clamp(0.2, 10.0)).max(0.3);
    let offset = Vec3::new(
        dist * pitch.cos() * yaw.sin(),
        dist * pitch.sin(),
        dist * pitch.cos() * yaw.cos(),
    );
    Transform::from_translation(stage_origin + offset).looking_at(stage_origin, Vec3::Y)
}

/// Compute world-space AABB `(min, max)` of a parsed glTF asset across all its nodes/primitives.
pub fn compute_gltf_bounds(asset: &crate::codemod_gltf::ParsedGltfAsset) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    fn visit(node: &crate::codemod_gltf::ParsedGltfNode, parent_mat: Mat4, min: &mut Vec3, max: &mut Vec3) {
        let mat = parent_mat * node.transform.to_matrix();
        for prim in &node.primitives {
            if let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
                prim.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            {
                for p in positions {
                    let wp = mat.transform_point3(Vec3::from_array(*p));
                    if wp.is_finite() {
                        *min = min.min(wp);
                        *max = max.max(wp);
                    }
                }
            }
        }
        for child in &node.children {
            visit(child, mat, min, max);
        }
    }
    for root in &asset.roots {
        visit(root, Mat4::IDENTITY, &mut min, &mut max);
    }
    if !min.is_finite() || !max.is_finite() {
        (Vec3::splat(-0.5), Vec3::splat(0.5))
    } else {
        (min, max)
    }
}

/// Compute normalized `(center, scale)` that fits a bounding box `(min, max)` cleanly inside a unit sphere.
pub fn compute_preview_normalization(min: Vec3, max: Vec3) -> (Vec3, f32) {
    let center = (min + max) * 0.5;
    let extent = (max - min).max(Vec3::splat(0.01));
    let radius = (extent.length() * 0.5).max(0.05);
    (center, 1.0 / radius)
}

/// Swap or move an inventory grid slot from `from_slot` to `to_slot`, returning the moved `item_id`.
pub fn apply_grid_drop(slots: &mut [UiGridSlot], capacity: u32, from_slot: u32, to_slot: u32) -> Option<String> {
    if from_slot == to_slot || from_slot >= capacity || to_slot >= capacity {
        return None;
    }
    let from_pos = slots.iter().position(|s| s.index == from_slot)?;
    let item_id = slots[from_pos].item_id.clone();
    if let Some(to_pos) = slots.iter().position(|s| s.index == to_slot) {
        slots[from_pos].index = to_slot;
        slots[to_pos].index = from_slot;
    } else {
        slots[from_pos].index = to_slot;
    }
    Some(item_id)
}

fn create_preview_image(images: &mut Assets<Image>, width: u32, height: u32) -> Handle<Image> {
    let size = Extent3d {
        width: width.max(64),
        height: height.max(64),
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_fill(
        size,
        TextureDimension::D2,
        &[12, 16, 22, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

#[allow(clippy::too_many_arguments)]
fn spawn_preview_stage(
    limits: crate::codemod_gltf::CodeModAssetBudget,
    commands: &mut Commands,
    state: &mut CodemodUiMenusState,
    p2a: Option<&Phase2aBridge>,
    mod_id: &str,
    widget_id: &str,
    spec: &UiPreview3dSpec,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    images: &mut Assets<Image>,
) -> Option<LivePreview3d> {
    let slot = state.alloc_preview_slot()?;
    let layer = RenderLayers::layer(PREVIEW_3D_LAYERS[slot]);
    let stage_origin = Vec3::new(0.0, 0.0, -50_000.0 - (slot as f32) * 500.0);
    let image = create_preview_image(images, spec.width_px, spec.height_px);

    // Load & normalize `.glb`/`.gltf` model onto the isolated preview layer.
    let model_root = if let Some(p2a) = p2a {
        match crate::codemod_gltf::load_mod_gltf(limits, p2a, mod_id, &spec.asset_path, None) {
            Ok(asset) => {
                let (min, max) = compute_gltf_bounds(&asset);
                let (center, scale) = compute_preview_normalization(min, max);
                let root_tf = Transform::from_translation(stage_origin - center * scale)
                    .with_scale(Vec3::splat(scale));
                let uploaded: BTreeMap<crate::codemod_gltf_pbr::ImageRoleKey, Handle<Image>> = asset
                    .images
                    .into_iter()
                    .map(|(key, img)| (key, images.add(img)))
                    .collect();
                let root = commands
                    .spawn((
                        Name::new(format!("CodemodUiPreviewModel {mod_id}:{widget_id}")),
                        root_tf,
                        Visibility::Visible,
                        layer.clone(),
                    ))
                    .id();
                #[allow(clippy::too_many_arguments)]
                fn spawn_on_layer(
                    commands: &mut Commands,
                    meshes: &mut Assets<Mesh>,
                    materials: &mut Assets<StandardMaterial>,
                    mut pbr_materials: Option<&mut Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
                    uploaded: &BTreeMap<crate::codemod_gltf_pbr::ImageRoleKey, Handle<Image>>,
                    parent: Entity,
                    node: crate::codemod_gltf::ParsedGltfNode,
                    layer: &RenderLayers,
                ) {
                    let entity = commands
                        .spawn((node.transform, Visibility::Inherited, layer.clone(), ChildOf(parent)))
                        .id();
                    for mut prim in node.primitives {
                        crate::codemod_gltf::attach_prim_textures(&mut prim, uploaded);
                        let mesh_h = meshes.add(prim.mesh);
                        if let (Some(ext), Some(pbr_mats)) =
                            (prim.pbr_ext, pbr_materials.as_deref_mut())
                        {
                            let mat_h = pbr_mats.add(crate::codemod_gltf_pbr::CodemodPbrMaterial {
                                base: prim.material,
                                extension: ext,
                            });
                            commands.spawn((
                                Mesh3d(mesh_h),
                                MeshMaterial3d(mat_h),
                                Transform::IDENTITY,
                                Visibility::Inherited,
                                layer.clone(),
                                ChildOf(entity),
                            ));
                        } else {
                            let mat_h = materials.add(prim.material);
                            commands.spawn((
                                Mesh3d(mesh_h),
                                MeshMaterial3d(mat_h),
                                Transform::IDENTITY,
                                Visibility::Inherited,
                                layer.clone(),
                                ChildOf(entity),
                            ));
                        }
                    }
                    for child in node.children {
                        spawn_on_layer(
                            commands,
                            meshes,
                            materials,
                            pbr_materials.as_deref_mut(),
                            uploaded,
                            entity,
                            child,
                            layer,
                        );
                    }
                }
                for root_node in asset.roots {
                    spawn_on_layer(
                        commands,
                        meshes,
                        materials,
                        pbr_materials.as_deref_mut(),
                        &uploaded,
                        root,
                        root_node,
                        &layer,
                    );
                }
                root
            }
            Err(err) => {
                warn!("ui-menus[{mod_id}]: failed to load preview-3d {:?}: {err}", spec.asset_path);
                let fallback_mesh = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
                let fallback_mat = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.9, 0.55, 0.15),
                    emissive: LinearRgba::new(0.25, 0.12, 0.02, 1.0),
                    metallic: 0.5,
                    perceptual_roughness: 0.35,
                    ..default()
                });
                commands
                    .spawn((
                        Mesh3d(fallback_mesh),
                        MeshMaterial3d(fallback_mat),
                        Transform::from_translation(stage_origin),
                        Visibility::Visible,
                        layer.clone(),
                    ))
                    .id()
            }
        }
    } else {
        commands
            .spawn((Transform::from_translation(stage_origin), Visibility::Visible, layer.clone()))
            .id()
    };

    // Dedicated preview studio lighting (isolated strictly to this preview's RenderLayer).
    let key_light = commands
        .spawn((
            DirectionalLight {
                illuminance: 18_000.0,
                color: Color::srgb(1.0, 0.96, 0.90),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(stage_origin + Vec3::new(3.0, 4.0, 3.0))
                .looking_at(stage_origin, Vec3::Y),
            layer.clone(),
        ))
        .id();
    let fill_light = commands
        .spawn((
            PointLight {
                intensity: 160_000.0,
                range: 30.0,
                color: Color::srgb(0.45, 0.85, 1.0),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(stage_origin + Vec3::new(-3.0, 1.5, -2.5)),
            layer.clone(),
        ))
        .id();
    let rim_light = commands
        .spawn((
            PointLight {
                intensity: 120_000.0,
                range: 30.0,
                color: Color::srgb(1.0, 0.72, 0.30),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(stage_origin + Vec3::new(2.5, -1.5, -3.0)),
            layer.clone(),
        ))
        .id();

    let aspect = spec.width_px as f32 / spec.height_px.max(1) as f32;
    let cam_tf = preview_camera_transform(stage_origin, spec.yaw_deg, spec.pitch_deg, spec.zoom);
    let camera_entity = commands
        .spawn((
            Name::new(format!("CodemodUiPreviewCam {mod_id}:{widget_id}")),
            Camera3d::default(),
            Camera {
                order: -40 - (slot as isize),
                is_active: true,
                clear_color: ClearColorConfig::Custom(rgba_to_color(spec.bg_color)),
                ..default()
            },
            RenderTarget::Image(ImageRenderTarget::from(image.clone())),
            Hdr,
            Tonemapping::ReinhardLuminance,
            Msaa::Off,
            Projection::Perspective(PerspectiveProjection {
                fov: 38_f32.to_radians(),
                near: 0.05,
                far: 100.0,
                aspect_ratio: aspect,
                ..default()
            }),
            layer,
            cam_tf,
        ))
        .id();

    Some(LivePreview3d {
        layer_slot: slot,
        stage_origin,
        camera_entity,
        model_root,
        light_entities: vec![key_light, fill_light, rim_light],
        image,
        asset_path: spec.asset_path.clone(),
        yaw_deg: spec.yaw_deg,
        pitch_deg: spec.pitch_deg,
        zoom: spec.zoom,
        auto_spin_deg_per_sec: spec.auto_spin_deg_per_sec,
    })
}

fn despawn_preview_stage(
    commands: &mut Commands,
    used_preview_slots: &mut [bool; MAX_GLOBAL_PREVIEW_3D],
    images: &mut Assets<Image>,
    preview: LivePreview3d,
) {
    commands.entity(preview.camera_entity).try_despawn();
    commands.entity(preview.model_root).try_despawn();
    for light in preview.light_entities {
        commands.entity(light).try_despawn();
    }
    images.remove(preview.image.id());
    if let Some(flag) = used_preview_slots.get_mut(preview.layer_slot) {
        *flag = false;
    }
}

fn despawn_panel_resources(
    commands: &mut Commands,
    used_preview_slots: &mut [bool; MAX_GLOBAL_PREVIEW_3D],
    images: &mut Assets<Image>,
    mut panel: LivePanel,
) {
    if let Some(root) = panel.root_entity.take() {
        commands.entity(root).try_despawn();
    }
    for (_, preview) in std::mem::take(&mut panel.previews) {
        despawn_preview_stage(commands, used_preview_slots, images, preview);
    }
}

fn ensure_ui_root(commands: &mut Commands, state: &mut CodemodUiMenusState) -> Entity {
    if let Some(root) = state.ui_root {
        return root;
    }
    let root = commands
        .spawn((
            CodemodUiMenusRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(UI_MENUS_GLOBAL_Z),
            Visibility::Inherited,
            Pickable::IGNORE,
        ))
        .id();
    state.ui_root = Some(root);
    root
}

fn load_icon_handle(
    icon_cache: &mut BTreeMap<(String, String), Handle<Image>>,
    p2a: Option<&Phase2aBridge>,
    mod_id: &str,
    asset: &str,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let key = (mod_id.to_owned(), asset.to_owned());
    if let Some(h) = icon_cache.get(&key) {
        return Some(h.clone());
    }
    let p2a = p2a?;
    let bytes = p2a
        .read_mod_asset(mod_id, asset, &[".png", ".dds"], MAX_MOD_ASSET_BYTES)
        .ok()?;
    let img = crate::codemod_vfx::decode_mod_texture_bytes(asset, &bytes)?;
    let handle = images.add(img);
    icon_cache.insert(key, handle.clone());
    Some(handle)
}

#[allow(clippy::too_many_arguments)]
fn rebuild_panel_ui(
    commands: &mut Commands,
    ui_root: Entity,
    owner: &OwnerScope,
    token: HandleToken,
    panel: &mut LivePanel,
    focused: Option<&FocusTarget>,
    grid_drag: Option<&GridDragState>,
    icon_cache: &mut BTreeMap<(String, String), Handle<Image>>,
    p2a: Option<&Phase2aBridge>,
    images: &mut Assets<Image>,
) {
    if let Some(old_root) = panel.root_entity.take() {
        commands.entity(old_root).try_despawn();
    }
    let border_col = rgba_to_color(panel.spec.border_color);
    let accent_col = rgba_to_color(panel.spec.accent_color);
    let bg_col = rgba_to_color(panel.spec.bg_color);
    let vis = if panel.visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };

    let panel_root = commands
        .spawn((
            PanelRootMarker,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(panel.spec.x * 100.0),
                top: Val::Percent(panel.spec.y * 100.0),
                width: Val::Percent(panel.spec.w * 100.0),
                height: Val::Percent(panel.spec.h * 100.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(bg_col),
            BorderColor::all(border_col),
            vis,
            ChildOf(ui_root),
        ))
        .id();

    // Header bar
    let header = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(36.0),
                flex_shrink: 0.0,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(4.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border: UiRect::bottom(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.06, 0.96)),
            BorderColor::all(border_col),
            ChildOf(panel_root),
        ))
        .id();

    commands.spawn((
        Text::new(panel.spec.title.clone()),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        TextColor(border_col),
        ChildOf(header),
    ));

    if panel.spec.modal {
        let close_btn = commands
            .spawn((
                UiButton,
                CloseButtonMarker {
                    owner: owner.clone(),
                    token,
                },
                Node {
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.22, 0.08, 0.08, 0.9)),
                BorderColor::all(border_col),
                ChildOf(header),
            ))
            .id();
        commands.spawn((
            Text::new("ESC [X]"),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(Color::srgba(1.0, 0.85, 0.75, 1.0)),
            ChildOf(close_btn),
        ));
    }

    // Body container
    let body_node = match panel.spec.layout {
        UiLayoutMode::FlexColumn => Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(10.0)),
            row_gap: Val::Px(8.0),
            overflow: Overflow::clip(),
            ..default()
        },
        UiLayoutMode::FlexRow => Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            padding: UiRect::all(Val::Px(10.0)),
            row_gap: Val::Px(8.0),
            column_gap: Val::Px(10.0),
            overflow: Overflow::clip(),
            ..default()
        },
        UiLayoutMode::Grid => Node {
            display: Display::Grid,
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            grid_template_columns: vec![RepeatedGridTrack::flex(
                panel.spec.grid_columns.clamp(1, 12) as u16,
                1.0,
            )],
            padding: UiRect::all(Val::Px(10.0)),
            row_gap: Val::Px(8.0),
            column_gap: Val::Px(10.0),
            align_items: AlignItems::Start,
            overflow: Overflow::clip(),
            ..default()
        },
    };
    let body = commands.spawn((body_node, ChildOf(panel_root))).id();

    let ordered_ids = panel.ordered_widget_ids();
    for wid in ordered_ids {
        let Some(widget) = panel.widgets.get(&wid) else {
            continue;
        };
        if !panel.is_widget_visible_in_tab(widget) {
            continue;
        }
        let is_focused = focused.is_some_and(|f| {
            f.owner == *owner && f.token == token && f.widget_id == widget.widget_id
        });
        let focus_border = if is_focused {
            Color::srgba(1.0, 0.95, 0.45, 1.0)
        } else {
            Color::srgba(0.32, 0.38, 0.46, 0.85)
        };
        let grid_column = if panel.spec.layout == UiLayoutMode::Grid {
            let span = if matches!(widget.kind, UiWidgetKind::Tabs(_)) {
                panel.spec.grid_columns.clamp(1, 12) as u16
            } else {
                widget.grid_span.clamp(1, panel.spec.grid_columns.clamp(1, 12)) as u16
            };
            GridPlacement::span(span)
        } else {
            GridPlacement::default()
        };

        match &widget.kind {
            UiWidgetKind::Label(l) => {
                let wrap = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            padding: UiRect::vertical(Val::Px(2.0)),
                            ..default()
                        },
                        ChildOf(body),
                    ))
                    .id();
                commands.spawn((
                    Text::new(l.text.clone()),
                    TextFont {
                        font_size: FontSize::Px(l.font_size),
                        ..default()
                    },
                    TextColor(rgba_to_color(l.color)),
                    TextLayout::justify(justify_for(l.align)),
                    ChildOf(wrap),
                ));
            }
            UiWidgetKind::Tabs(t) => {
                let bar = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(6.0),
                            padding: UiRect::bottom(Val::Px(4.0)),
                            border: UiRect::bottom(Val::Px(1.0)),
                            ..default()
                        },
                        BorderColor::all(Color::srgba(0.28, 0.34, 0.42, 0.8)),
                        ChildOf(body),
                    ))
                    .id();
                for (idx, lbl) in t.labels.iter().enumerate() {
                    let active = idx as u32 == panel.active_tab;
                    let tab_btn = commands
                        .spawn((
                            UiButton,
                            TabButtonMarker {
                                owner: owner.clone(),
                                token,
                                widget_id: widget.widget_id.clone(),
                                tab_index: idx as u32,
                            },
                            Node {
                                padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(if active {
                                Color::srgba(
                                    panel.spec.accent_color.r * 0.35,
                                    panel.spec.accent_color.g * 0.35,
                                    panel.spec.accent_color.b * 0.35,
                                    0.95,
                                )
                            } else {
                                Color::srgba(0.10, 0.12, 0.16, 0.85)
                            }),
                            BorderColor::all(if active { accent_col } else { Color::srgba(0.28, 0.33, 0.40, 0.8) }),
                            ChildOf(bar),
                        ))
                        .id();
                    commands.spawn((
                        Text::new(lbl.clone()),
                        TextFont {
                            font_size: FontSize::Px(13.5),
                            ..default()
                        },
                        TextColor(if active {
                            accent_col
                        } else {
                            Color::srgba(0.80, 0.83, 0.86, 0.95)
                        }),
                        ChildOf(tab_btn),
                    ));
                }
            }
            UiWidgetKind::Button(b) => {
                let bg = if !b.enabled {
                    Color::srgba(0.10, 0.11, 0.13, 0.65)
                } else if b.accent {
                    Color::srgba(
                        panel.spec.accent_color.r * 0.28,
                        panel.spec.accent_color.g * 0.28,
                        panel.spec.accent_color.b * 0.28,
                        0.95,
                    )
                } else {
                    Color::srgba(0.14, 0.17, 0.22, 0.95)
                };
                let btn = commands
                    .spawn((
                        UiButton,
                        WidgetButtonMarker {
                            owner: owner.clone(),
                            token,
                            widget_id: widget.widget_id.clone(),
                        },
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.5 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            ..default()
                        },
                        BackgroundColor(bg),
                        BorderColor::all(if is_focused {
                            focus_border
                        } else if b.accent {
                            accent_col
                        } else {
                            border_col
                        }),
                        ChildOf(body),
                    ))
                    .id();
                commands.spawn((
                    Text::new(b.label.clone()),
                    TextFont {
                        font_size: FontSize::Px(13.5),
                        ..default()
                    },
                    TextColor(if !b.enabled {
                        Color::srgba(0.55, 0.58, 0.62, 0.7)
                    } else if b.accent {
                        accent_col
                    } else {
                        Color::srgba(0.96, 0.96, 0.94, 1.0)
                    }),
                    ChildOf(btn),
                ));
            }
            UiWidgetKind::Slider(s) => {
                let frac = ((s.value - s.min) / (s.max - s.min).max(1e-6)).clamp(0.0, 1.0);
                let box_e = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(4.0),
                            padding: UiRect::all(Val::Px(6.0)),
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.09, 0.11, 0.15, 0.90)),
                        BorderColor::all(focus_border),
                        ChildOf(body),
                    ))
                    .id();
                let top_row = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            justify_content: JustifyContent::SpaceBetween,
                            ..default()
                        },
                        ChildOf(box_e),
                    ))
                    .id();
                commands.spawn((
                    Text::new(s.label.clone()),
                    TextFont { font_size: FontSize::Px(13.0), ..default() },
                    TextColor(Color::srgba(0.90, 0.92, 0.95, 1.0)),
                    ChildOf(top_row),
                ));
                commands.spawn((
                    Text::new(format!("{:.0}", s.value)),
                    TextFont { font_size: FontSize::Px(13.0), ..default() },
                    TextColor(accent_col),
                    ChildOf(top_row),
                ));
                let track = commands
                    .spawn((
                        UiButton,
                        SliderTrackMarker {
                            owner: owner.clone(),
                            token,
                            widget_id: widget.widget_id.clone(),
                        },
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(14.0),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.04, 0.05, 0.07, 1.0)),
                        BorderColor::all(Color::srgba(0.32, 0.38, 0.46, 0.9)),
                        ChildOf(box_e),
                    ))
                    .id();
                commands.spawn((
                    Node {
                        width: Val::Percent(frac * 100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(accent_col),
                    ChildOf(track),
                ));
            }
            UiWidgetKind::Toggle(t) => {
                let row = commands
                    .spawn((
                        UiButton,
                        ToggleMarker {
                            owner: owner.clone(),
                            token,
                            widget_id: widget.widget_id.clone(),
                        },
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.09, 0.11, 0.15, 0.90)),
                        BorderColor::all(focus_border),
                        ChildOf(body),
                    ))
                    .id();
                commands.spawn((
                    Text::new(t.label.clone()),
                    TextFont { font_size: FontSize::Px(13.0), ..default() },
                    TextColor(Color::srgba(0.92, 0.93, 0.95, 1.0)),
                    ChildOf(row),
                ));
                let pill = commands
                    .spawn((
                        Node {
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            ..default()
                        },
                        BackgroundColor(if t.checked {
                            Color::srgba(
                                panel.spec.accent_color.r * 0.35,
                                panel.spec.accent_color.g * 0.35,
                                panel.spec.accent_color.b * 0.35,
                                1.0,
                            )
                        } else {
                            Color::srgba(0.16, 0.16, 0.19, 1.0)
                        }),
                        BorderColor::all(if t.checked { accent_col } else { Color::srgba(0.4, 0.4, 0.45, 1.0) }),
                        ChildOf(row),
                    ))
                    .id();
                commands.spawn((
                    Text::new(if t.checked { "ON" } else { "OFF" }),
                    TextFont { font_size: FontSize::Px(12.0), ..default() },
                    TextColor(if t.checked { accent_col } else { Color::srgba(0.65, 0.68, 0.72, 1.0) }),
                    ChildOf(pill),
                ));
            }
            UiWidgetKind::TextInput(ti) => {
                let wrap = commands
                    .spawn((
                        UiButton,
                        TextInputMarker {
                            owner: owner.clone(),
                            token,
                            widget_id: widget.widget_id.clone(),
                        },
                        Node {
                            width: Val::Percent(100.0),
                            grid_column,
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(3.0),
                            padding: UiRect::all(Val::Px(6.0)),
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.06, 0.09, 0.96)),
                        BorderColor::all(if is_focused { accent_col } else { focus_border }),
                        ChildOf(body),
                    ))
                    .id();
                if !ti.label.is_empty() {
                    commands.spawn((
                        Text::new(ti.label.clone()),
                        TextFont { font_size: FontSize::Px(11.5), ..default() },
                        TextColor(Color::srgba(0.70, 0.76, 0.84, 0.95)),
                        ChildOf(wrap),
                    ));
                }
                let (shown, col) = if ti.text.is_empty() {
                    (
                        if is_focused { "_".to_owned() } else { ti.placeholder.clone() },
                        Color::srgba(0.50, 0.55, 0.62, 0.85),
                    )
                } else {
                    (
                        if is_focused { format!("{}_", ti.text) } else { ti.text.clone() },
                        Color::srgba(0.98, 0.98, 0.95, 1.0),
                    )
                };
                commands.spawn((
                    Text::new(shown),
                    TextFont { font_size: FontSize::Px(13.5), ..default() },
                    TextColor(col),
                    ChildOf(wrap),
                ));
            }
            UiWidgetKind::ScrollList(sl) => {
                let offset = panel.list_scroll.get(&widget.widget_id).copied().unwrap_or(0);
                let visible_rows = ((sl.max_height_px / 34.0).floor() as usize).max(2);
                let container = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            max_height: Val::Px(sl.max_height_px),
                            grid_column,
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(4.0),
                            padding: UiRect::all(Val::Px(6.0)),
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.06, 0.09, 0.92)),
                        BorderColor::all(focus_border),
                        ChildOf(body),
                    ))
                    .id();
                for (idx, item) in sl.items.iter().enumerate().skip(offset).take(visible_rows) {
                    let selected = sl.selected_id.as_deref() == Some(item.id.as_str());
                    let row = commands
                        .spawn((
                            UiButton,
                            ListItemMarker {
                                owner: owner.clone(),
                                token,
                                widget_id: widget.widget_id.clone(),
                                item_index: idx,
                                item_id: item.id.clone(),
                            },
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(3.0)),
                                ..default()
                            },
                            BackgroundColor(if selected {
                                Color::srgba(
                                    panel.spec.accent_color.r * 0.25,
                                    panel.spec.accent_color.g * 0.25,
                                    panel.spec.accent_color.b * 0.25,
                                    0.95,
                                )
                            } else {
                                Color::srgba(0.10, 0.12, 0.16, 0.85)
                            }),
                            BorderColor::all(if selected {
                                accent_col
                            } else {
                                Color::srgba(0.22, 0.26, 0.32, 0.75)
                            }),
                            ChildOf(container),
                        ))
                        .id();
                    let left_col = commands
                        .spawn((
                            Node {
                                flex_direction: FlexDirection::Column,
                                ..default()
                            },
                            ChildOf(row),
                        ))
                        .id();
                    commands.spawn((
                        Text::new(item.label.clone()),
                        TextFont { font_size: FontSize::Px(13.0), ..default() },
                        TextColor(if selected { accent_col } else { Color::srgba(0.95, 0.95, 0.93, 1.0) }),
                        ChildOf(left_col),
                    ));
                    if let Some(sub) = &item.sublabel {
                        commands.spawn((
                            Text::new(sub.clone()),
                            TextFont { font_size: FontSize::Px(11.0), ..default() },
                            TextColor(Color::srgba(0.66, 0.72, 0.78, 0.9)),
                            ChildOf(left_col),
                        ));
                    }
                    if let Some(badge) = &item.badge {
                        let b_node = commands
                            .spawn((
                                Node {
                                    padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                                    border_radius: BorderRadius::all(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.18, 0.22, 0.28, 0.95)),
                                ChildOf(row),
                            ))
                            .id();
                        commands.spawn((
                            Text::new(badge.clone()),
                            TextFont { font_size: FontSize::Px(11.0), ..default() },
                            TextColor(border_col),
                            ChildOf(b_node),
                        ));
                    }
                }
            }
            UiWidgetKind::InventoryGrid(g) => {
                let grid_box = commands
                    .spawn((
                        Node {
                            display: Display::Grid,
                            width: Val::Percent(100.0),
                            grid_column,
                            grid_template_columns: vec![RepeatedGridTrack::flex(g.cols as u16, 1.0)],
                            row_gap: Val::Px(5.0),
                            column_gap: Val::Px(5.0),
                            padding: UiRect::all(Val::Px(6.0)),
                            border: UiRect::all(Val::Px(if is_focused { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(Val::Px(4.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.06, 0.09, 0.92)),
                        BorderColor::all(focus_border),
                        ChildOf(body),
                    ))
                    .id();
                let slot_map: BTreeMap<u32, &UiGridSlot> =
                    g.slots.iter().map(|s| (s.index, s)).collect();
                let total = g.cols * g.rows;
                for idx in 0..total {
                    let occupied = slot_map.get(&idx).copied();
                    let is_drag_source = grid_drag.is_some_and(|d| {
                        d.owner == *owner
                            && d.token == token
                            && d.widget_id == widget.widget_id
                            && d.from_slot == idx
                    });
                    let is_focused_slot = is_focused && focused.is_some_and(|f| f.grid_slot == idx);
                    let tile_border = if is_drag_source {
                        Color::srgba(0.35, 1.0, 0.55, 1.0)
                    } else if is_focused_slot {
                        Color::srgba(1.0, 0.95, 0.45, 1.0)
                    } else if let Some(s) = occupied {
                        s.tint.map_or(border_col, rgba_to_color)
                    } else {
                        Color::srgba(0.22, 0.26, 0.32, 0.75)
                    };
                    let tile = commands
                        .spawn((
                            UiButton,
                            GridSlotMarker {
                                owner: owner.clone(),
                                token,
                                widget_id: widget.widget_id.clone(),
                                slot_index: idx,
                            },
                            Node {
                                min_height: Val::Px(50.0),
                                flex_direction: FlexDirection::Column,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                padding: UiRect::all(Val::Px(4.0)),
                                border: UiRect::all(Val::Px(if is_drag_source || is_focused_slot { 2.0 } else { 1.0 })),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(if is_drag_source {
                                Color::srgba(0.14, 0.30, 0.20, 0.95)
                            } else if occupied.is_some() {
                                Color::srgba(0.12, 0.15, 0.20, 0.95)
                            } else {
                                Color::srgba(0.07, 0.08, 0.11, 0.80)
                            }),
                            BorderColor::all(tile_border),
                            ChildOf(grid_box),
                        ))
                        .id();
                    if let Some(s) = occupied {
                        if let Some(icon_path) = &s.icon_path {
                            if let Some(img_h) = load_icon_handle(icon_cache, p2a, &owner.mod_id, icon_path, images) {
                                commands.spawn((
                                    ImageNode::new(img_h),
                                    Node {
                                        width: Val::Px(22.0),
                                        height: Val::Px(22.0),
                                        ..default()
                                    },
                                    ChildOf(tile),
                                ));
                            }
                        }
                        let txt = if s.count > 1 {
                            format!("{} x{}", s.label, s.count)
                        } else {
                            s.label.clone()
                        };
                        commands.spawn((
                            Text::new(txt),
                            TextFont { font_size: FontSize::Px(11.0), ..default() },
                            TextColor(Color::srgba(0.95, 0.95, 0.92, 1.0)),
                            TextLayout::justify(Justify::Center),
                            ChildOf(tile),
                        ));
                    } else {
                        commands.spawn((
                            Text::new(format!("#{}", idx + 1)),
                            TextFont { font_size: FontSize::Px(10.5), ..default() },
                            TextColor(Color::srgba(0.40, 0.44, 0.50, 0.7)),
                            ChildOf(tile),
                        ));
                    }
                }
            }
            UiWidgetKind::Preview3d(p) => {
                let frame = commands
                    .spawn((
                        UiButton,
                        PreviewViewportMarker {
                            owner: owner.clone(),
                            token,
                            widget_id: widget.widget_id.clone(),
                        },
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(p.height_px as f32),
                            grid_column,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(5.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(rgba_to_color(p.bg_color)),
                        BorderColor::all(accent_col),
                        ChildOf(body),
                    ))
                    .id();
                if let Some(live) = panel.previews.get(&widget.widget_id) {
                    commands.spawn((
                        ImageNode::new(live.image.clone()),
                        Node {
                            width: Val::Px(p.width_px as f32),
                            height: Val::Px(p.height_px as f32),
                            ..default()
                        },
                        ChildOf(frame),
                    ));
                }
            }
        }
    }

    panel.root_entity = Some(panel_root);
    panel.dirty = false;
}

#[allow(clippy::too_many_arguments)]
fn push_ui_event(
    bridge: &Phase3fBridge,
    owner: &OwnerScope,
    token: HandleToken,
    panel_key: &str,
    widget_id: &str,
    kind: UiMenuEventKind,
    int_value: i32,
    float_value: f32,
    text_value: String,
    from_slot: u32,
    to_slot: u32,
) {
    bridge.push_event(UiMenuEvent {
        target_mod_id: owner.mod_id.to_string(),
        panel_token: token.get(),
        panel_key: panel_key.to_owned(),
        widget_id: widget_id.to_owned(),
        kind,
        int_value,
        float_value,
        text_value,
        from_slot,
        to_slot,
    });
}

/// Apply queued `Phase3fEngineOp`s from `Phase3fBridge` and rebuild dirty panels.
#[allow(clippy::too_many_arguments)]
fn apply_phase3f_ops_system(
    budget: Option<Res<crate::codemod_gltf::budget::AssetBudget>>,
    mut commands: Commands,
    mut state: ResMut<CodemodUiMenusState>,
    bridge: Option<Res<Phase3fBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut pbr_materials: Option<ResMut<Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(bridge) = bridge else { return };
    let ops = bridge.drain_engine_ops();
    for op in ops {
        match op {
            Phase3fEngineOp::CreatePanel { owner, token, spec } => {
                let key = (owner, token);
                if let Some(old) = state.panels.remove(&key) {
                    despawn_panel_resources(
                        &mut commands,
                        &mut state.used_preview_slots,
                        &mut images,
                        old,
                    );
                }
                state.panels.insert(key, LivePanel::new(spec));
                state.panels_created = state.panels_created.saturating_add(1);
            }
            Phase3fEngineOp::SetPanelVisible {
                owner,
                token,
                visible,
            } => {
                if let Some(panel) = state.panels.get_mut(&(owner.clone(), token)) {
                    if panel.visible != visible {
                        panel.visible = visible;
                        panel.dirty = true;
                    }
                }
                if !visible {
                    state.clear_panel_interaction(&owner, token);
                }
            }
            Phase3fEngineOp::UpsertWidget {
                owner,
                token,
                widget,
            } => {
                let key = (owner.clone(), token);
                // If replacing/creating a Preview3d, reconcile preview stage first.
                let new_preview_spec = match &widget.kind {
                    UiWidgetKind::Preview3d(p) => Some(p.clone()),
                    _ => None,
                };
                let wid = widget.widget_id.clone();

                // Remove old preview if widget kind changed or asset path changed.
                let needs_new_preview = if let Some(panel) = state.panels.get_mut(&key) {
                    if let Some(ref pspec) = new_preview_spec {
                        match panel.previews.get_mut(&wid) {
                            Some(existing) if existing.asset_path == pspec.asset_path => {
                                existing.yaw_deg = pspec.yaw_deg;
                                existing.pitch_deg = pspec.pitch_deg;
                                existing.zoom = pspec.zoom;
                                existing.auto_spin_deg_per_sec = pspec.auto_spin_deg_per_sec;
                                false
                            }
                            Some(_) => {
                                if let Some(old) = panel.previews.remove(&wid) {
                                    despawn_preview_stage(
                                        &mut commands,
                                        &mut state.used_preview_slots,
                                        &mut images,
                                        old,
                                    );
                                }
                                true
                            }
                            None => true,
                        }
                    } else {
                        if let Some(old) = panel.previews.remove(&wid) {
                            despawn_preview_stage(
                                &mut commands,
                                &mut state.used_preview_slots,
                                &mut images,
                                old,
                            );
                        }
                        false
                    }
                } else {
                    false
                };

                let spawned_preview = if needs_new_preview {
                    new_preview_spec.as_ref().and_then(|pspec| {
                        spawn_preview_stage(
                            budget.as_deref().map(|s| s.effective()).unwrap_or_default(),
                            &mut commands,
                            &mut state,
                            p2a.as_deref(),
                            &owner.mod_id,
                            &wid,
                            pspec,
                            &mut meshes,
                            &mut materials,
                            pbr_materials.as_deref_mut(),
                            &mut images,
                        )
                    })
                } else {
                    None
                };

                if let Some(panel) = state.panels.get_mut(&key) {
                    if let Some(prev) = spawned_preview {
                        panel.previews.insert(wid.clone(), prev);
                    }
                    if let UiWidgetKind::Tabs(t) = &widget.kind {
                        panel.active_tab = t.active_index;
                    }
                    panel.widgets.insert(wid, widget);
                    panel.dirty = true;
                } else if let Some(prev) = spawned_preview {
                    despawn_preview_stage(
                        &mut commands,
                        &mut state.used_preview_slots,
                        &mut images,
                        prev,
                    );
                }
            }
            Phase3fEngineOp::RemoveWidget {
                owner,
                token,
                widget_id,
            } => {
                let removed_prev = if let Some(panel) = state.panels.get_mut(&(owner.clone(), token)) {
                    panel.widgets.remove(&widget_id);
                    panel.list_scroll.remove(&widget_id);
                    panel.dirty = true;
                    panel.previews.remove(&widget_id)
                } else {
                    None
                };
                if let Some(prev) = removed_prev {
                    despawn_preview_stage(
                        &mut commands,
                        &mut state.used_preview_slots,
                        &mut images,
                        prev,
                    );
                }
                state.clear_widget_interaction(&owner, token, &widget_id);
            }
            Phase3fEngineOp::SetWidgetValue {
                owner,
                token,
                widget_id,
                value,
            } => {
                let mut tab_switched = false;
                if let Some(panel) = state.panels.get_mut(&(owner.clone(), token)) {
                    if let Some(widget) = panel.widgets.get_mut(&widget_id) {
                        match (&mut widget.kind, value) {
                            (UiWidgetKind::Label(l), UiWidgetValue::Text(s)) => {
                                l.text = s;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::Button(b), UiWidgetValue::Text(s)) => {
                                b.label = s;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::TextInput(ti), UiWidgetValue::Text(s)) => {
                                let truncated: String = s.chars().take(ti.max_len as usize).collect();
                                ti.text = truncated;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::Slider(s), UiWidgetValue::Slider(v)) => {
                                s.value = snap_slider_value(s.min, s.max, s.step, v);
                                panel.dirty = true;
                            }
                            (UiWidgetKind::Toggle(t), UiWidgetValue::Toggle(b)) => {
                                t.checked = b;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::Tabs(t), UiWidgetValue::ActiveTab(idx)) => {
                                let clamped = idx.min(t.labels.len().saturating_sub(1) as u32);
                                if panel.active_tab != clamped {
                                    tab_switched = true;
                                }
                                t.active_index = clamped;
                                panel.active_tab = clamped;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::ScrollList(sl), UiWidgetValue::ListSelection(sel)) => {
                                sl.selected_id = sel;
                                panel.dirty = true;
                            }
                            (UiWidgetKind::InventoryGrid(g), UiWidgetValue::GridSlots(slots)) => {
                                let cap = g.cols * g.rows;
                                g.slots = slots.into_iter().filter(|s| s.index < cap).collect();
                                panel.dirty = true;
                            }
                            (UiWidgetKind::Preview3d(p), UiWidgetValue::PreviewAngles(a)) => {
                                p.yaw_deg = a.yaw_deg;
                                p.pitch_deg = a.pitch_deg;
                                p.zoom = a.zoom;
                                if let Some(live) = panel.previews.get_mut(&widget_id) {
                                    live.yaw_deg = a.yaw_deg;
                                    live.pitch_deg = a.pitch_deg;
                                    live.zoom = a.zoom;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if tab_switched {
                    state.clear_panel_interaction(&owner, token);
                }
            }
            Phase3fEngineOp::DestroyPanel { owner, token } => {
                if let Some(panel) = state.panels.remove(&(owner.clone(), token)) {
                    despawn_panel_resources(
                        &mut commands,
                        &mut state.used_preview_slots,
                        &mut images,
                        panel,
                    );
                }
                state.clear_panel_interaction(&owner, token);
            }
            Phase3fEngineOp::RetireOwner { owner } => {
                let keys: Vec<(OwnerScope, HandleToken)> = state
                    .panels
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for k in keys {
                    if let Some(panel) = state.panels.remove(&k) {
                        despawn_panel_resources(
                            &mut commands,
                            &mut state.used_preview_slots,
                            &mut images,
                            panel,
                        );
                    }
                }
                state.clear_owner_interaction(&owner);
                state.icon_cache.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
            }
        }
    }

    // Rebuild any dirty panels in one pass.
    let any_dirty = state.panels.values().any(|p| p.dirty);
    if any_dirty {
        let ui_root = ensure_ui_root(&mut commands, &mut state);
        let focused = state.focused.clone();
        let grid_drag = state.grid_drag.clone();
        let state_ref = state.into_inner();
        for ((owner, token), panel) in &mut state_ref.panels {
            if panel.dirty {
                rebuild_panel_ui(
                    &mut commands,
                    ui_root,
                    owner,
                    *token,
                    panel,
                    focused.as_ref(),
                    grid_drag.as_ref(),
                    &mut state_ref.icon_cache,
                    p2a.as_deref(),
                    &mut images,
                );
            }
        }
        bridge.set_modal_open(state_ref.has_modal_open());
    } else {
        bridge.set_modal_open(state.has_modal_open());
    }
}

/// Handle mouse pointer interactions (clicks, slider drags, grid drag-drop, preview orbit, wheel scroll).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn ui_menus_mouse_input_system(
    mut state: ResMut<CodemodUiMenusState>,
    bridge: Option<Res<Phase3fBridge>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut mouse_motion: MessageReader<MouseMotion>,
    mut wheel_events: MessageReader<MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    close_q: Query<(&PointerState, &CloseButtonMarker), Changed<PointerState>>,
    tab_q: Query<(&PointerState, &TabButtonMarker), Changed<PointerState>>,
    btn_q: Query<(&PointerState, &WidgetButtonMarker), Changed<PointerState>>,
    slider_q: Query<(&PointerState, &SliderTrackMarker, &ComputedNode, &UiGlobalTransform)>,
    toggle_q: Query<(&PointerState, &ToggleMarker), Changed<PointerState>>,
    input_q: Query<(&PointerState, &TextInputMarker), Changed<PointerState>>,
    list_q: Query<(&PointerState, &ListItemMarker), Changed<PointerState>>,
    grid_q: Query<(&PointerState, &GridSlotMarker)>,
    preview_q: Query<(&PointerState, &PreviewViewportMarker)>,
) {
    let Some(bridge) = bridge else { return };
    if state.panels.is_empty() {
        mouse_motion.clear();
        wheel_events.clear();
        return;
    }

    // Close button clicks
    let mut closed_panels = Vec::new();
    for (interaction, marker) in &close_q {
        if *interaction == PointerState::Pressed {
            if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                panel.visible = false;
                panel.dirty = true;
                closed_panels.push((marker.owner.clone(), marker.token));
                push_ui_event(
                    &bridge,
                    &marker.owner,
                    marker.token,
                    &panel.spec.panel_key,
                    "",
                    UiMenuEventKind::PanelClosed,
                    0,
                    0.0,
                    String::new(),
                    0,
                    0,
                );
            }
        }
    }
    for (owner, token) in closed_panels {
        state.clear_panel_interaction(&owner, token);
    }

    // Tab clicks
    let mut switched_tab_panels = Vec::new();
    for (interaction, marker) in &tab_q {
        if *interaction == PointerState::Pressed {
            if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                if panel.active_tab != marker.tab_index {
                    panel.active_tab = marker.tab_index;
                    let mut tab_label = String::new();
                    if let Some(w) = panel.widgets.get_mut(&marker.widget_id) {
                        if let UiWidgetKind::Tabs(t) = &mut w.kind {
                            t.active_index = marker.tab_index;
                            tab_label = t
                                .labels
                                .get(marker.tab_index as usize)
                                .cloned()
                                .unwrap_or_default();
                        }
                    }
                    panel.dirty = true;
                    switched_tab_panels.push((marker.owner.clone(), marker.token));
                    push_ui_event(
                        &bridge,
                        &marker.owner,
                        marker.token,
                        &panel.spec.panel_key,
                        &marker.widget_id,
                        UiMenuEventKind::TabChanged,
                        marker.tab_index as i32,
                        0.0,
                        tab_label,
                        0,
                        0,
                    );
                }
            }
        }
    }
    for (owner, token) in switched_tab_panels {
        state.clear_panel_interaction(&owner, token);
    }

    // Button clicks
    for (interaction, marker) in &btn_q {
        if *interaction == PointerState::Pressed {
            if let Some(panel) = state.panels.get(&(marker.owner.clone(), marker.token)) {
                if let Some(w) = panel.widgets.get(&marker.widget_id) {
                    if let UiWidgetKind::Button(b) = &w.kind {
                        if b.enabled {
                            push_ui_event(
                                &bridge,
                                &marker.owner,
                                marker.token,
                                &panel.spec.panel_key,
                                &marker.widget_id,
                                UiMenuEventKind::Clicked,
                                1,
                                0.0,
                                b.label.clone(),
                                0,
                                0,
                            );
                        }
                    }
                }
            }
        }
    }

    // Slider press/continuous drag in physical pixels (HiDPI-safe across panel rebuilds).
    if mouse_buttons.just_pressed(MouseButton::Left) {
        for (interaction, marker, _, _) in &slider_q {
            if matches!(*interaction, PointerState::Pressed | PointerState::Hovered) {
                state.slider_drag = Some(SliderDragState {
                    owner: marker.owner.clone(),
                    token: marker.token,
                    widget_id: marker.widget_id.clone(),
                });
                break;
            }
        }
    }
    if !mouse_buttons.pressed(MouseButton::Left) {
        state.slider_drag = None;
    }
    if let Some(drag) = state.slider_drag.clone() {
        let physical_cursor = windows
            .single()
            .ok()
            .and_then(Window::physical_cursor_position);
        if let Some(cursor) = physical_cursor {
            for (_, marker, computed, global_tf) in &slider_q {
                if marker.owner == drag.owner
                    && marker.token == drag.token
                    && marker.widget_id == drag.widget_id
                {
                    let size = computed.size();
                    let center = global_tf.translation;
                    let left = center.x - size.x * 0.5;
                    let frac = ((cursor.x - left) / size.x.max(1.0)).clamp(0.0, 1.0);
                    if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                        if let Some(w) = panel.widgets.get_mut(&marker.widget_id) {
                            if let UiWidgetKind::Slider(s) = &mut w.kind {
                                let next = snap_slider_value(
                                    s.min,
                                    s.max,
                                    s.step,
                                    s.min + frac * (s.max - s.min),
                                );
                                if (next - s.value).abs() > 1e-4 {
                                    s.value = next;
                                    panel.dirty = true;
                                    push_ui_event(
                                        &bridge,
                                        &marker.owner,
                                        marker.token,
                                        &panel.spec.panel_key,
                                        &marker.widget_id,
                                        UiMenuEventKind::SliderChanged,
                                        next.round() as i32,
                                        next,
                                        String::new(),
                                        0,
                                        0,
                                    );
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }

    // Toggle clicks
    for (interaction, marker) in &toggle_q {
        if *interaction == PointerState::Pressed {
            if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                if let Some(w) = panel.widgets.get_mut(&marker.widget_id) {
                    if let UiWidgetKind::Toggle(t) = &mut w.kind {
                        t.checked = !t.checked;
                        let checked = t.checked;
                        panel.dirty = true;
                        push_ui_event(
                            &bridge,
                            &marker.owner,
                            marker.token,
                            &panel.spec.panel_key,
                            &marker.widget_id,
                            UiMenuEventKind::ToggleChanged,
                            i32::from(checked),
                            if checked { 1.0 } else { 0.0 },
                            String::new(),
                            0,
                            0,
                        );
                    }
                }
            }
        }
    }

    // TextInput focus click
    for (interaction, marker) in &input_q {
        if *interaction == PointerState::Pressed {
            state.focused = Some(FocusTarget {
                owner: marker.owner.clone(),
                token: marker.token,
                widget_id: marker.widget_id.clone(),
                grid_slot: 0,
            });
            if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                panel.dirty = true;
            }
        }
    }

    // ScrollList item selection
    for (interaction, marker) in &list_q {
        if *interaction == PointerState::Pressed {
            if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                if let Some(w) = panel.widgets.get_mut(&marker.widget_id) {
                    if let UiWidgetKind::ScrollList(sl) = &mut w.kind {
                        sl.selected_id = Some(marker.item_id.clone());
                        panel.dirty = true;
                        push_ui_event(
                            &bridge,
                            &marker.owner,
                            marker.token,
                            &panel.spec.panel_key,
                            &marker.widget_id,
                            UiMenuEventKind::ListSelected,
                            marker.item_index as i32,
                            0.0,
                            marker.item_id.clone(),
                            0,
                            0,
                        );
                    }
                }
            }
        }
    }

    // Mouse wheel scrolling on visible ScrollLists
    let mut wheel_delta_y = 0.0f32;
    for ev in wheel_events.read() {
        wheel_delta_y += ev.y;
    }
    if wheel_delta_y.abs() > 0.01 {
        if let Some(top_key) = state.top_visible_panel_key() {
            if let Some(panel) = state.panels.get_mut(&top_key) {
                let mut changed = false;
                for (wid, w) in &panel.widgets {
                    if panel.is_widget_visible_in_tab(w) {
                        if let UiWidgetKind::ScrollList(sl) = &w.kind {
                            let visible_rows = ((sl.max_height_px / 34.0).floor() as usize).max(2);
                            let max_off = sl.items.len().saturating_sub(visible_rows);
                            let entry = panel.list_scroll.entry(wid.clone()).or_insert(0);
                            let prev = *entry;
                            if wheel_delta_y > 0.0 {
                                *entry = entry.saturating_sub(1);
                            } else {
                                *entry = (*entry + 1).min(max_off);
                            }
                            if *entry != prev {
                                changed = true;
                            }
                        }
                    }
                }
                if changed {
                    panel.dirty = true;
                }
            }
        }
    }

    // InventoryGrid mouse drag-and-drop
    if mouse_buttons.just_pressed(MouseButton::Left) {
        let mut started_drag = None;
        for (interaction, marker) in &grid_q {
            if matches!(*interaction, PointerState::Pressed | PointerState::Hovered) {
                if let Some(panel) = state.panels.get_mut(&(marker.owner.clone(), marker.token)) {
                    if let Some(w) = panel.widgets.get(&marker.widget_id) {
                        if let UiWidgetKind::InventoryGrid(g) = &w.kind {
                            if let Some(slot) = g.slots.iter().find(|s| s.index == marker.slot_index) {
                                started_drag = Some(GridDragState {
                                    owner: marker.owner.clone(),
                                    token: marker.token,
                                    widget_id: marker.widget_id.clone(),
                                    from_slot: marker.slot_index,
                                    item_id: slot.item_id.clone(),
                                });
                                panel.dirty = true;
                                break;
                            }
                        }
                    }
                }
            }
        }
        if let Some(d) = started_drag {
            state.grid_drag = Some(d);
        }
    }
    if mouse_buttons.just_released(MouseButton::Left) {
        if let Some(drag) = state.grid_drag.take() {
            let mut drop_slot = None;
            for (interaction, marker) in &grid_q {
                if matches!(*interaction, PointerState::Hovered | PointerState::Pressed)
                    && marker.owner == drag.owner
                    && marker.token == drag.token
                    && marker.widget_id == drag.widget_id
                {
                    drop_slot = Some(marker.slot_index);
                    break;
                }
            }
            if let Some(panel) = state.panels.get_mut(&(drag.owner.clone(), drag.token)) {
                panel.dirty = true;
                if let Some(to_slot) = drop_slot {
                    if let Some(w) = panel.widgets.get_mut(&drag.widget_id) {
                        if let UiWidgetKind::InventoryGrid(g) = &mut w.kind {
                            let cap = g.cols * g.rows;
                            if let Some(moved_id) = apply_grid_drop(&mut g.slots, cap, drag.from_slot, to_slot) {
                                push_ui_event(
                                    &bridge,
                                    &drag.owner,
                                    drag.token,
                                    &panel.spec.panel_key,
                                    &drag.widget_id,
                                    UiMenuEventKind::GridDropped,
                                    to_slot as i32,
                                    0.0,
                                    moved_id,
                                    drag.from_slot,
                                    to_slot,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // Preview3d drag-orbit
    if mouse_buttons.just_pressed(MouseButton::Left) {
        for (interaction, marker) in &preview_q {
            if matches!(*interaction, PointerState::Pressed | PointerState::Hovered) {
                state.orbit_drag = Some(PreviewOrbitDrag {
                    owner: marker.owner.clone(),
                    token: marker.token,
                    widget_id: marker.widget_id.clone(),
                });
                break;
            }
        }
    }
    if !mouse_buttons.pressed(MouseButton::Left) {
        state.orbit_drag = None;
    }
    let mut motion_delta = Vec2::ZERO;
    for ev in mouse_motion.read() {
        motion_delta += ev.delta;
    }
    if motion_delta != Vec2::ZERO {
        if let Some(orbit) = state.orbit_drag.clone() {
            if let Some(panel) = state.panels.get_mut(&(orbit.owner, orbit.token)) {
                if let Some(live) = panel.previews.get_mut(&orbit.widget_id) {
                    live.yaw_deg = (live.yaw_deg + motion_delta.x * 0.45) % 360.0;
                    live.pitch_deg = (live.pitch_deg - motion_delta.y * 0.35).clamp(-80.0, 80.0);
                }
            }
        }
    }
}

/// Handle keyboard & gamepad navigation, text input editing, slider adjust, tab switching, and Escape/East modal close.
fn ui_menus_keyboard_gamepad_system(
    mut state: ResMut<CodemodUiMenusState>,
    bridge: Option<Res<Phase3fBridge>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut key_events: MessageReader<KeyboardInput>,
    gamepads: Query<&Gamepad>,
) {
    let Some(bridge) = bridge else { return };
    let Some(panel_key) = state.top_visible_panel_key() else {
        key_events.clear();
        return;
    };

    let pad_south = gamepads.iter().any(|g| g.just_pressed(GamepadButton::South));
    let pad_east = gamepads.iter().any(|g| g.just_pressed(GamepadButton::East));
    let pad_up = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadUp));
    let pad_down = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadDown));
    let pad_left = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadLeft));
    let pad_right = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadRight));
    let pad_lb = gamepads.iter().any(|g| g.just_pressed(GamepadButton::LeftTrigger));
    let pad_rb = gamepads.iter().any(|g| g.just_pressed(GamepadButton::RightTrigger));

    // Escape or Gamepad East closes top visible modal panel.
    if keys.just_pressed(KeyCode::Escape) || pad_east {
        if let Some(modal_key) = state.top_visible_modal_key() {
            if let Some(panel) = state.panels.get_mut(&modal_key) {
                panel.visible = false;
                panel.dirty = true;
                push_ui_event(
                    &bridge,
                    &modal_key.0,
                    modal_key.1,
                    &panel.spec.panel_key,
                    "",
                    UiMenuEventKind::PanelClosed,
                    0,
                    0.0,
                    String::new(),
                    0,
                    0,
                );
            }
            state.clear_panel_interaction(&modal_key.0, modal_key.1);
            key_events.clear();
            return;
        }
    }

    // LB / RB switches tabs on the active panel.
    if pad_lb || pad_rb {
        let mut switched = false;
        if let Some(panel) = state.panels.get_mut(&panel_key) {
            let tab_wid = panel
                .widgets
                .iter()
                .find_map(|(id, w)| matches!(w.kind, UiWidgetKind::Tabs(_)).then(|| id.clone()));
            if let Some(wid) = tab_wid {
                if let Some(w) = panel.widgets.get_mut(&wid) {
                    if let UiWidgetKind::Tabs(t) = &mut w.kind {
                        let n = t.labels.len() as u32;
                        if n > 1 {
                            let next = if pad_rb {
                                (panel.active_tab + 1) % n
                            } else {
                                (panel.active_tab + n - 1) % n
                            };
                            panel.active_tab = next;
                            t.active_index = next;
                            let lbl = t.labels.get(next as usize).cloned().unwrap_or_default();
                            panel.dirty = true;
                            switched = true;
                            push_ui_event(
                                &bridge,
                                &panel_key.0,
                                panel_key.1,
                                &panel.spec.panel_key,
                                &wid,
                                UiMenuEventKind::TabChanged,
                                next as i32,
                                0.0,
                                lbl,
                                0,
                                0,
                            );
                        }
                    }
                }
            }
        }
        if switched {
            state.clear_panel_interaction(&panel_key.0, panel_key.1);
        }
    }

    // Drop stale focus if its panel is hidden or its widget is not visible in the active tab.
    if let Some(ref f) = state.focused {
        let still_visible = state
            .panels
            .get(&(f.owner.clone(), f.token))
            .is_some_and(|p| {
                p.visible
                    && p.widgets
                        .get(&f.widget_id)
                        .is_some_and(|w| p.is_widget_visible_in_tab(w))
            });
        if !still_visible {
            state.focused = None;
        }
    }

    // Check if focused widget is a visible TextInput for printable character editing.
    let focused_is_text = state.text_input_focused();

    if focused_is_text {
        let focus = state.focused.clone().unwrap();
        let mut submitted = false;
        let mut changed_text: Option<String> = None;
        for ev in key_events.read() {
            if ev.state != ButtonState::Pressed {
                continue;
            }
            if let Some(panel) = state.panels.get_mut(&(focus.owner.clone(), focus.token)) {
                if let Some(w) = panel.widgets.get_mut(&focus.widget_id) {
                    if let UiWidgetKind::TextInput(ti) = &mut w.kind {
                        match ev.key_code {
                            KeyCode::Backspace => {
                                if ti.text.pop().is_some() {
                                    changed_text = Some(ti.text.clone());
                                    panel.dirty = true;
                                }
                            }
                            KeyCode::Enter => {
                                submitted = true;
                                changed_text = Some(ti.text.clone());
                            }
                            _ => {
                                if let Some(text) = &ev.text {
                                    for ch in text.chars() {
                                        if !ch.is_control()
                                            && ti.text.chars().count() < ti.max_len as usize
                                            && ti.text.len() + ch.len_utf8() <= ti.max_len as usize
                                        {
                                            ti.text.push(ch);
                                            changed_text = Some(ti.text.clone());
                                            panel.dirty = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(txt) = changed_text {
            if let Some(panel) = state.panels.get(&(focus.owner.clone(), focus.token)) {
                push_ui_event(
                    &bridge,
                    &focus.owner,
                    focus.token,
                    &panel.spec.panel_key,
                    &focus.widget_id,
                    if submitted {
                        UiMenuEventKind::TextSubmitted
                    } else {
                        UiMenuEventKind::TextChanged
                    },
                    txt.len() as i32,
                    0.0,
                    txt,
                    0,
                    0,
                );
            }
        }
        if !keys.just_pressed(KeyCode::Tab) {
            return;
        }
    } else {
        key_events.clear();
    }

    // Focus cycling: Tab / Up / Down / D-Pad Up / D-Pad Down
    let nav_next = keys.just_pressed(KeyCode::Tab) || keys.just_pressed(KeyCode::ArrowDown) || pad_down;
    let nav_prev = keys.just_pressed(KeyCode::ArrowUp) || pad_up;
    if nav_next || nav_prev {
        let focusables = state
            .panels
            .get(&panel_key)
            .map(LivePanel::focusable_widget_ids)
            .unwrap_or_default();
        if !focusables.is_empty() {
            let cur_idx = state.focused.as_ref().and_then(|f| {
                if f.owner == panel_key.0 && f.token == panel_key.1 {
                    focusables.iter().position(|id| id == &f.widget_id)
                } else {
                    None
                }
            });
            let next_idx = match cur_idx {
                Some(i) if nav_next => (i + 1) % focusables.len(),
                Some(i) => (i + focusables.len() - 1) % focusables.len(),
                None => 0,
            };
            state.focused = Some(FocusTarget {
                owner: panel_key.0.clone(),
                token: panel_key.1,
                widget_id: focusables[next_idx].clone(),
                grid_slot: 0,
            });
            if let Some(panel) = state.panels.get_mut(&panel_key) {
                panel.dirty = true;
            }
        }
    }

    // Left / Right adjusts focused slider, ScrollList selection, or InventoryGrid cursor.
    let step_left = keys.just_pressed(KeyCode::ArrowLeft) || pad_left;
    let step_right = keys.just_pressed(KeyCode::ArrowRight) || pad_right;
    if step_left || step_right {
        if let Some(focus) = state.focused.clone() {
            let dir = if step_right { 1.0 } else { -1.0 };
            let mut updated_grid_slot = None;
            if let Some(panel) = state.panels.get_mut(&(focus.owner.clone(), focus.token)) {
                let active_tab = panel.active_tab;
                let panel_visible = panel.visible;
                let panel_key_str = panel.spec.panel_key.clone();
                if panel_visible {
                    let mut list_scroll_update: Option<(String, usize)> = None;
                    if let Some(w) = panel.widgets.get_mut(&focus.widget_id) {
                        if w.parent_tab.is_none_or(|t| t == active_tab) {
                            match &mut w.kind {
                                UiWidgetKind::Slider(s) => {
                                    let inc = if s.step > 1e-6 {
                                        s.step
                                    } else {
                                        (s.max - s.min) * 0.05
                                    };
                                    let next = snap_slider_value(s.min, s.max, s.step, s.value + dir * inc);
                                    if (next - s.value).abs() > 1e-4 {
                                        s.value = next;
                                        panel.dirty = true;
                                        push_ui_event(
                                            &bridge,
                                            &focus.owner,
                                            focus.token,
                                            &panel_key_str,
                                            &focus.widget_id,
                                            UiMenuEventKind::SliderChanged,
                                            next.round() as i32,
                                            next,
                                            String::new(),
                                            0,
                                            0,
                                        );
                                    }
                                }
                                UiWidgetKind::ScrollList(sl) if !sl.items.is_empty() => {
                                    let len = sl.items.len();
                                    let cur = sl
                                        .selected_id
                                        .as_deref()
                                        .and_then(|id| sl.items.iter().position(|it| it.id == id));
                                    let next_idx = match cur {
                                        Some(i) if step_right => (i + 1) % len,
                                        Some(i) => (i + len - 1) % len,
                                        None => 0,
                                    };
                                    let next_id = sl.items[next_idx].id.clone();
                                    sl.selected_id = Some(next_id.clone());
                                    let visible_rows = ((sl.max_height_px / 34.0).floor() as usize).max(2);
                                    let cur_off = panel.list_scroll.get(&focus.widget_id).copied().unwrap_or(0);
                                    let new_off = if next_idx < cur_off {
                                        next_idx
                                    } else if next_idx >= cur_off + visible_rows {
                                        next_idx + 1 - visible_rows
                                    } else {
                                        cur_off
                                    };
                                    list_scroll_update = Some((focus.widget_id.clone(), new_off));
                                    panel.dirty = true;
                                    push_ui_event(
                                        &bridge,
                                        &focus.owner,
                                        focus.token,
                                        &panel_key_str,
                                        &focus.widget_id,
                                        UiMenuEventKind::ListSelected,
                                        next_idx as i32,
                                        0.0,
                                        next_id,
                                        0,
                                        0,
                                    );
                                }
                                UiWidgetKind::InventoryGrid(g) => {
                                    let total = (g.cols * g.rows).max(1);
                                    let next_slot = if step_right {
                                        (focus.grid_slot + 1) % total
                                    } else {
                                        (focus.grid_slot + total - 1) % total
                                    };
                                    updated_grid_slot = Some(next_slot);
                                    panel.dirty = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Some((wid, new_off)) = list_scroll_update {
                        panel.list_scroll.insert(wid, new_off);
                    }
                }
            }
            if let Some(ns) = updated_grid_slot {
                if let Some(f) = state.focused.as_mut() {
                    f.grid_slot = ns;
                }
            }
        }
    }

    // Enter / Space / Gamepad South activates focused widget.
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) || pad_south {
        if let Some(focus) = state.focused.clone() {
            let existing_drag = state.grid_drag.clone();
            let mut new_drag = None;
            let mut drop_drag = false;
            if let Some(panel) = state.panels.get_mut(&(focus.owner.clone(), focus.token)) {
                let active_tab = panel.active_tab;
                let panel_visible = panel.visible;
                let panel_key_str = panel.spec.panel_key.clone();
                if panel_visible {
                    if let Some(w) = panel.widgets.get_mut(&focus.widget_id) {
                        if w.parent_tab.is_none_or(|t| t == active_tab) {
                            match &mut w.kind {
                                UiWidgetKind::Button(b) if b.enabled => {
                                    push_ui_event(
                                        &bridge,
                                        &focus.owner,
                                        focus.token,
                                        &panel_key_str,
                                        &focus.widget_id,
                                        UiMenuEventKind::Clicked,
                                        1,
                                        0.0,
                                        b.label.clone(),
                                        0,
                                        0,
                                    );
                                }
                                UiWidgetKind::Toggle(t) => {
                                    t.checked = !t.checked;
                                    let checked = t.checked;
                                    panel.dirty = true;
                                    push_ui_event(
                                        &bridge,
                                        &focus.owner,
                                        focus.token,
                                        &panel_key_str,
                                        &focus.widget_id,
                                        UiMenuEventKind::ToggleChanged,
                                        i32::from(checked),
                                        if checked { 1.0 } else { 0.0 },
                                        String::new(),
                                        0,
                                        0,
                                    );
                                }
                                UiWidgetKind::ScrollList(sl) if !sl.items.is_empty() => {
                                    let idx = sl
                                        .selected_id
                                        .as_deref()
                                        .and_then(|id| sl.items.iter().position(|it| it.id == id))
                                        .unwrap_or(0);
                                    let id = sl.items[idx].id.clone();
                                    sl.selected_id = Some(id.clone());
                                    panel.dirty = true;
                                    push_ui_event(
                                        &bridge,
                                        &focus.owner,
                                        focus.token,
                                        &panel_key_str,
                                        &focus.widget_id,
                                        UiMenuEventKind::ListSelected,
                                        idx as i32,
                                        0.0,
                                        id,
                                        0,
                                        0,
                                    );
                                }
                                UiWidgetKind::InventoryGrid(g) => {
                                    if let Some(drag) = existing_drag.as_ref() {
                                        if drag.owner == focus.owner
                                            && drag.token == focus.token
                                            && drag.widget_id == focus.widget_id
                                        {
                                            let cap = g.cols * g.rows;
                                            if let Some(moved_id) =
                                                apply_grid_drop(&mut g.slots, cap, drag.from_slot, focus.grid_slot)
                                            {
                                                push_ui_event(
                                                    &bridge,
                                                    &focus.owner,
                                                    focus.token,
                                                    &panel_key_str,
                                                    &focus.widget_id,
                                                    UiMenuEventKind::GridDropped,
                                                    focus.grid_slot as i32,
                                                    0.0,
                                                    moved_id,
                                                    drag.from_slot,
                                                    focus.grid_slot,
                                                );
                                            }
                                            drop_drag = true;
                                            panel.dirty = true;
                                        }
                                    } else if let Some(slot) = g.slots.iter().find(|s| s.index == focus.grid_slot) {
                                        new_drag = Some(GridDragState {
                                            owner: focus.owner.clone(),
                                            token: focus.token,
                                            widget_id: focus.widget_id.clone(),
                                            from_slot: focus.grid_slot,
                                            item_id: slot.item_id.clone(),
                                        });
                                        panel.dirty = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            if drop_drag {
                state.grid_drag = None;
            } else if let Some(d) = new_drag {
                state.grid_drag = Some(d);
            }
        }
    }
}

/// Spin active 3D preview turntables and update their camera transforms each frame.
fn tick_preview_3d_system(
    time: Res<Time>,
    mut state: ResMut<CodemodUiMenusState>,
    mut transforms: Query<&mut Transform>,
    mut cameras: Query<&mut Camera>,
) {
    let dt = time.delta_secs().min(0.1);
    for panel in state.panels.values_mut() {
        let panel_visible = panel.visible;
        let active_tab = panel.active_tab;
        let widgets = &panel.widgets;
        for (wid, preview) in &mut panel.previews {
            let widget_visible = panel_visible
                && widgets
                    .get(wid)
                    .is_some_and(|w| w.parent_tab.is_none_or(|t| t == active_tab));
            if let Ok(mut cam) = cameras.get_mut(preview.camera_entity) {
                cam.is_active = widget_visible;
            }
            if !widget_visible {
                continue;
            }
            if preview.auto_spin_deg_per_sec.abs() > 1e-4 {
                preview.yaw_deg = (preview.yaw_deg + preview.auto_spin_deg_per_sec * dt) % 360.0;
            }
            if let Ok(mut tf) = transforms.get_mut(preview.camera_entity) {
                *tf = preview_camera_transform(
                    preview.stage_origin,
                    preview.yaw_deg,
                    preview.pitch_deg,
                    preview.zoom,
                );
            }
        }
    }
}

/// Dispatch queued `UiMenuEvent`s from `Phase3fBridge` into `events-v03`.
fn dispatch_ui_menu_events_system(
    bridge: Option<Res<Phase3fBridge>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
) {
    let Some(bridge) = bridge else { return };
    let (Some(sc), Some(sim_st)) = (script.as_deref_mut(), sim.as_deref_mut()) else {
        return;
    };
    let Some(rt) = sc.rt.as_mut() else {
        return;
    };
    let events = bridge.drain_pending_events();
    if events.is_empty() {
        return;
    }
    for ev in events {
        nvf_play::codemods::dispatch_event_v03(rt, sim_st, EventV03::UiMenu(ev));
    }
}

pub struct CodemodUiMenusPlugin;

impl Plugin for CodemodUiMenusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodUiMenusState>()
            .init_resource::<DialogueV04OverlayState>()
            .add_systems(
                Update,
                (
                    apply_phase3f_ops_system,
                    ui_menus_mouse_input_system,
                    ui_menus_keyboard_gamepad_system,
                    tick_preview_3d_system,
                    dispatch_ui_menu_events_system,
                    sync_dialogue_v04_overlay,
                )
                    .chain(),
            );
    }
}

/// Global Z-index for `dialogue-v04` modal scenes (above custom UI panels at 260).
const DIALOGUE_V04_GLOBAL_Z: i32 = 265;

#[derive(Component)]
struct DialogueV04RootMarker;

#[derive(Component)]
struct DialogueV04ChoiceMarker {
    scene: HandleToken,
    choice_id: String,
}

#[derive(Resource, Default)]
struct DialogueV04OverlayState {
    root: Option<Entity>,
    rendered_revision: u64,
    rendered_scene: Option<HandleToken>,
}

#[allow(clippy::too_many_arguments)]
fn sync_dialogue_v04_overlay(
    mut commands: Commands,
    p4c: Option<Res<nvf_play::codemod_p4c_world::Phase4cWorldBridge>>,
    p2c: Option<Res<nvf_play::codemod_p2c::Phase2cBridge>>,
    p3f: Option<Res<Phase3fBridge>>,
    ui_state: Res<CodemodUiMenusState>,
    mut overlay: ResMut<DialogueV04OverlayState>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    choice_buttons: Query<(&PointerState, &DialogueV04ChoiceMarker), Changed<PointerState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
) {
    let Some(p4c) = p4c else { return };

    // 1. Forward any optional 0.3.1 voice lip-sync cues into Phase2cBridge.
    let cues = p4c.drain_voice_cues();
    if !cues.is_empty() {
        if let Some(p2c_ref) = p2c.as_deref() {
            p2c_ref.ingest_dialogue_v04_voice_cues(cues);
        }
    }

    // 2. Process choice clicks and Escape dismissal.
    for (pointer, marker) in &choice_buttons {
        if *pointer == PointerState::Pressed {
            p4c.select_dialogue_choice(marker.scene, &marker.choice_id);
        }
    }
    if keys
        .as_deref()
        .is_some_and(|k| k.just_pressed(KeyCode::Escape))
    {
        if let Some(active) = p4c.active_dialogue_scene() {
            if active.spec.allow_escape {
                p4c.close_dialogue_scene_with_reason(
                    active.token,
                    fnv_codemod::phase4b::DialogueCloseReason::Escaped,
                );
            }
        }
    }

    // 3. Synchronize modal input lease with `Phase3fBridge` so modal dialogue
    // acquires and releases cursor/input cleanly alongside UI panels.
    let any_modal = ui_state.has_modal_open() || p4c.has_modal_dialogue_open();
    if let Some(p3f_ref) = p3f.as_deref() {
        p3f_ref.set_modal_open(any_modal);
    }

    // 4. Rebuild or despawn live dialogue UI overlay when scene/stage changes.
    let active = p4c.active_dialogue_scene();
    let rev = p4c.dialogue_revision();
    let active_tok = active.as_ref().map(|a| a.token);
    if overlay.rendered_scene != active_tok || overlay.rendered_revision != rev {
        if let Some(old_root) = overlay.root.take() {
            commands.entity(old_root).despawn();
        }
        overlay.rendered_scene = active_tok;
        overlay.rendered_revision = rev;

        if let Some(scene) = active {
            let is_wheel = scene.spec.stage.layout
                == fnv_codemod::phase4c_world::DialogueLayout::Wheel;
            let root = commands
                .spawn((
                    DialogueV04RootMarker,
                    GlobalZIndex(DIALOGUE_V04_GLOBAL_Z),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(18.0),
                        right: Val::Percent(18.0),
                        bottom: Val::Px(48.0),
                        padding: UiRect::all(Val::Px(18.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(10.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.07, 0.05, 0.90)),
                ))
                .with_children(|parent| {
                    parent.spawn((
                        Text::new(scene.spec.stage.speaker.clone()),
                        TextFont {
                            font_size: FontSize::Px(20.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.95, 0.80, 0.35)),
                    ));
                    for line in &scene.spec.stage.lines {
                        parent.spawn((
                            Text::new(line.clone()),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.92, 0.96, 0.90)),
                        ));
                    }
                    parent
                        .spawn(Node {
                            display: if is_wheel { Display::Grid } else { Display::Flex },
                            flex_direction: FlexDirection::Column,
                            grid_template_columns: if is_wheel {
                                RepeatedGridTrack::flex(2, 1.0)
                            } else {
                                Vec::new()
                            },
                            row_gap: Val::Px(6.0),
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|choices_parent| {
                            for choice in &scene.spec.stage.choices {
                                let text_col = if choice.enabled {
                                    Color::srgb(0.95, 0.90, 0.55)
                                } else {
                                    Color::srgb(0.45, 0.45, 0.45)
                                };
                                choices_parent
                                    .spawn((
                                        UiButton,
                                        DialogueV04ChoiceMarker {
                                            scene: scene.token,
                                            choice_id: choice.id.clone(),
                                        },
                                        Node {
                                            padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.12, 0.16, 0.12, 0.85)),
                                    ))
                                    .with_children(|btn| {
                                        btn.spawn((
                                            Text::new(choice.label.clone()),
                                            TextFont {
                                                font_size: FontSize::Px(15.0),
                                                ..default()
                                            },
                                            TextColor(text_col),
                                        ));
                                    });
                            }
                        });
                })
                .id();
            overlay.root = Some(root);
        }
    }

    // 5. Dispatch `dialogue-choice` and `dialogue-closed` events into loaded API 0.4 mods.
    let events = p4c.drain_v04_events();
    if !events.is_empty() {
        if let (Some(script_st), Some(sim_st)) = (script.as_deref_mut(), sim.as_deref_mut()) {
            if let Some(rt) = script_st.rt.as_mut() {
                for ev in events {
                    nvf_play::codemods::dispatch_event_v04(rt, sim_st, ev);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::TierKind;
    use fnv_codemod::phase3f::{
        Phase3fAction, Phase3fCommand, Phase3fHost, UiButtonSpec, UiInventoryGridSpec,
        UiLabelSpec, UiSliderSpec, UiTabsSpec, UiTextInputSpec, UiToggleSpec,
    };
    use fnv_codemod::{RetireReason, ScopeEvent};

    fn owner(id: &str) -> OwnerScope {
        OwnerScope {
            mod_id: id.into(),
            tier: TierKind::Gameplay,
            session: fnv_codemod::modifiers::SessionEpoch(1),
            generation: fnv_codemod::modifiers::InstanceGeneration(1),
            worker: 0,
        }
    }

    fn sample_panel_spec(modal: bool) -> UiPanelSpec {
        UiPanelSpec {
            panel_key: "cyberware".into(),
            title: "Cyberware".into(),
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
            modal,
            layout: UiLayoutMode::Grid,
            grid_columns: 2,
            bg_color: Rgba { r: 0.05, g: 0.06, b: 0.08, a: 0.94 },
            border_color: Rgba { r: 0.95, g: 0.68, b: 0.22, a: 1.0 },
            accent_color: Rgba { r: 0.22, g: 0.85, b: 0.95, a: 1.0 },
            visible: true,
        }
    }

    #[test]
    fn slider_snap_and_clamp_handles_step_and_nan() {
        assert_eq!(snap_slider_value(0.0, 100.0, 5.0, 73.0), 75.0);
        assert_eq!(snap_slider_value(0.0, 100.0, 5.0, 150.0), 100.0);
        assert_eq!(snap_slider_value(10.0, 50.0, 0.0, -5.0), 10.0);
        assert_eq!(snap_slider_value(10.0, 50.0, 1.0, f32::NAN), 10.0);
    }

    #[test]
    fn grid_drop_swaps_and_rejects_out_of_bounds() {
        let mut slots = vec![
            UiGridSlot {
                index: 0,
                item_id: "optic_mk2".into(),
                label: "Optic".into(),
                count: 1,
                icon_path: None,
                tint: None,
            },
            UiGridSlot {
                index: 3,
                item_id: "reflex_core".into(),
                label: "Reflex".into(),
                count: 2,
                icon_path: None,
                tint: None,
            },
        ];
        // Move to empty slot
        assert_eq!(apply_grid_drop(&mut slots, 8, 0, 5).as_deref(), Some("optic_mk2"));
        assert_eq!(slots[0].index, 5);
        // Swap with occupied slot
        assert_eq!(apply_grid_drop(&mut slots, 8, 5, 3).as_deref(), Some("optic_mk2"));
        assert_eq!(slots[0].index, 3);
        assert_eq!(slots[1].index, 5);
        // Out of bounds / no-op rejected
        assert_eq!(apply_grid_drop(&mut slots, 8, 3, 3), None);
        assert_eq!(apply_grid_drop(&mut slots, 8, 3, 99), None);
        assert_eq!(apply_grid_drop(&mut slots, 8, 7, 1), None);
    }

    #[test]
    fn tab_filtering_and_focus_order() {
        let mut panel = LivePanel::new(sample_panel_spec(true));
        panel.widgets.insert(
            "tabs".into(),
            UiWidgetSpec {
                widget_id: "tabs".into(),
                kind: UiWidgetKind::Tabs(UiTabsSpec {
                    labels: vec!["Loadout".into(), "Implants".into()],
                    active_index: 0,
                }),
                parent_tab: None,
                order: 0,
                grid_span: 2,
            },
        );
        panel.widgets.insert(
            "btn_tab0".into(),
            UiWidgetSpec {
                widget_id: "btn_tab0".into(),
                kind: UiWidgetKind::Button(UiButtonSpec {
                    label: "Apply".into(),
                    enabled: true,
                    accent: true,
                }),
                parent_tab: Some(0),
                order: 1,
                grid_span: 1,
            },
        );
        panel.widgets.insert(
            "btn_tab1".into(),
            UiWidgetSpec {
                widget_id: "btn_tab1".into(),
                kind: UiWidgetKind::Button(UiButtonSpec {
                    label: "Install".into(),
                    enabled: true,
                    accent: false,
                }),
                parent_tab: Some(1),
                order: 2,
                grid_span: 1,
            },
        );
        assert_eq!(panel.focusable_widget_ids(), vec!["btn_tab0"]);
        panel.active_tab = 1;
        assert_eq!(panel.focusable_widget_ids(), vec!["btn_tab1"]);
    }

    #[test]
    fn preview_camera_framing_and_normalization_never_produce_nan() {
        let (center, scale) = compute_preview_normalization(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 4.0, 2.0));
        assert_eq!(center, Vec3::new(0.0, 2.0, 0.0));
        assert!(scale > 0.0 && scale.is_finite());
        let cam = preview_camera_transform(Vec3::new(0.0, 0.0, -50_000.0), 35.0, 15.0, 1.2);
        assert!(cam.translation.is_finite());
        assert!(cam.rotation.is_finite());
        // Camera looks at stage origin from positive distance
        let dist = (cam.translation - Vec3::new(0.0, 0.0, -50_000.0)).length();
        assert!((dist - (2.6 / 1.2)).abs() < 1e-3);
    }

    #[test]
    fn modal_open_close_keyboard_slider_text_and_retire_cleanup() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<KeyboardInput>();
        app.add_message::<MouseMotion>();
        app.add_message::<MouseWheel>();
        let bridge = Phase3fBridge::new();
        app.insert_resource(bridge.clone());
        app.add_plugins(CodemodUiMenusPlugin);

        let own = owner("cyberware");
        let tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::CreatePanel {
                    token: tok,
                    spec: sample_panel_spec(true),
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "voltage".into(),
                        kind: UiWidgetKind::Slider(UiSliderSpec {
                            label: "Voltage".into(),
                            min: 0.0,
                            max: 100.0,
                            step: 5.0,
                            value: 70.0,
                        }),
                        parent_tab: None,
                        order: 1,
                        grid_span: 1,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "profile".into(),
                        kind: UiWidgetKind::TextInput(UiTextInputSpec {
                            label: "Profile".into(),
                            placeholder: "Name".into(),
                            text: "AB".into(),
                            max_len: 4,
                        }),
                        parent_tab: None,
                        order: 2,
                        grid_span: 1,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "boost".into(),
                        kind: UiWidgetKind::Toggle(UiToggleSpec {
                            label: "Boost".into(),
                            checked: false,
                        }),
                        parent_tab: None,
                        order: 3,
                        grid_span: 1,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "header_lbl".into(),
                        kind: UiWidgetKind::Label(UiLabelSpec {
                            text: "Ready".into(),
                            font_size: 14.0,
                            color: Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                            align: TextAlign::Left,
                        }),
                        parent_tab: None,
                        order: 0,
                        grid_span: 2,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "inv".into(),
                        kind: UiWidgetKind::InventoryGrid(UiInventoryGridSpec {
                            cols: 4,
                            rows: 2,
                            slots: vec![],
                        }),
                        parent_tab: None,
                        order: 4,
                        grid_span: 2,
                    },
                },
            },
        ]);

        app.update();
        assert!(app.world().resource::<CodemodUiMenusState>().has_modal_open());
        assert!(bridge.has_modal_open());

        // Focus first widget (slider "voltage") via Tab and nudge right (+5 -> 75).
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();

        let events = bridge.drain_pending_events();
        assert!(events.iter().any(|e| {
            e.widget_id == "voltage"
                && e.kind == UiMenuEventKind::SliderChanged
                && (e.float_value - 75.0).abs() < 1e-3
        }));

        // Focus TextInput ("profile") via Tab and type "XYZ" -> clamped to max_len=4 ("ABXY").
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyX,
            logical_key: bevy::input::keyboard::Key::Character("XYZ".into()),
            state: ButtonState::Pressed,
            text: Some("XYZ".into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        let evs = bridge.drain_pending_events();
        assert!(evs.iter().any(|e| e.widget_id == "profile" && e.text_value == "ABXY"));

        // OwnerRetired cleans up everything and clears modal_open!
        bridge.apply_actions(&[Phase3fAction::Scope(ScopeEvent::OwnerRetired {
            owner: own,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        app.update();
        assert!(!app.world().resource::<CodemodUiMenusState>().has_modal_open());
        assert!(!bridge.has_modal_open());
        assert_eq!(app.world().resource::<CodemodUiMenusState>().active_preview_count(), 0);
    }

    #[test]
    fn preview_3d_slot_pool_is_bounded_and_reclaimed() {
        let mut state = CodemodUiMenusState::default();
        let mut allocated = Vec::new();
        for _ in 0..MAX_GLOBAL_PREVIEW_3D {
            allocated.push(state.alloc_preview_slot().expect("within global cap"));
        }
        assert_eq!(state.active_preview_count(), MAX_GLOBAL_PREVIEW_3D);
        assert_eq!(state.alloc_preview_slot(), None);
        state.free_preview_slot(allocated[0]);
        assert_eq!(state.active_preview_count(), MAX_GLOBAL_PREVIEW_3D - 1);
        assert_eq!(state.alloc_preview_slot(), Some(allocated[0]));
    }

    #[test]
    fn scroll_list_keyboard_navigation_and_hidden_tab_focus_rejection() {
        use fnv_codemod::phase3f::{UiListItem, UiScrollListSpec};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<KeyboardInput>();
        app.add_message::<MouseMotion>();
        app.add_message::<MouseWheel>();
        let bridge = Phase3fBridge::new();
        app.insert_resource(bridge.clone());
        app.add_plugins(CodemodUiMenusPlugin);

        let own = owner("cyberware");
        let tok = HandleToken::new(2).unwrap();
        bridge.apply_actions(&[
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::CreatePanel {
                    token: tok,
                    spec: sample_panel_spec(true),
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "tabs".into(),
                        kind: UiWidgetKind::Tabs(UiTabsSpec {
                            labels: vec!["TabA".into(), "TabB".into()],
                            active_index: 0,
                        }),
                        parent_tab: None,
                        order: 0,
                        grid_span: 2,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "list".into(),
                        kind: UiWidgetKind::ScrollList(UiScrollListSpec {
                            items: vec![
                                UiListItem { id: "a".into(), label: "Item A".into(), sublabel: None, badge: None },
                                UiListItem { id: "b".into(), label: "Item B".into(), sublabel: None, badge: None },
                                UiListItem { id: "c".into(), label: "Item C".into(), sublabel: None, badge: None },
                                UiListItem { id: "d".into(), label: "Item D".into(), sublabel: None, badge: None },
                            ],
                            selected_id: Some("a".into()),
                            max_height_px: 70.0, // 2 visible rows
                        }),
                        parent_tab: Some(0),
                        order: 1,
                        grid_span: 1,
                    },
                },
            },
            Phase3fAction::Command {
                owner: own.clone(),
                command: Phase3fCommand::UpsertWidget {
                    token: tok,
                    widget: UiWidgetSpec {
                        widget_id: "tab_b_btn".into(),
                        kind: UiWidgetKind::Button(UiButtonSpec {
                            label: "Tab B Action".into(),
                            enabled: true,
                            accent: true,
                        }),
                        parent_tab: Some(1),
                        order: 2,
                        grid_span: 1,
                    },
                },
            },
        ]);
        app.update();

        // Focus ScrollList via Tab, then step Right twice ("a" -> "b" -> "c") and confirm with Enter.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        for _ in 0..2 {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        }
        let evs = bridge.drain_pending_events();
        assert!(evs.iter().any(|e| e.widget_id == "list" && e.kind == UiMenuEventKind::ListSelected && e.text_value == "c" && e.int_value == 2));
        // Scroll offset kept item index 2 ("c") visible in the 2-row viewport (offset >= 1).
        let scroll_off = app
            .world()
            .resource::<CodemodUiMenusState>()
            .panels
            .get(&(own.clone(), tok))
            .and_then(|p| p.list_scroll.get("list").copied())
            .unwrap_or(0);
        assert!(scroll_off >= 1, "expected scroll offset to track selected item, got {scroll_off}");

        // Confirm with Enter emits ListSelected for "c".
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        let confirm_evs = bridge.drain_pending_events();
        assert!(confirm_evs.iter().any(|e| e.widget_id == "list" && e.kind == UiMenuEventKind::ListSelected && e.text_value == "c"));

        // Switch to Tab 1 via SetWidgetValue::ActiveTab -> stale focus on Tab 0 "list" MUST clear!
        bridge.apply_actions(&[Phase3fAction::Command {
            owner: own.clone(),
            command: Phase3fCommand::SetWidgetValue {
                token: tok,
                widget_id: "tabs".into(),
                value: UiWidgetValue::ActiveTab(1),
            },
        }]);
        app.update();
        assert!(app.world().resource::<CodemodUiMenusState>().focused.is_none());

        // Even if focus were stale on inactive Tab 0 widget, pressing ArrowRight/Enter must NOT emit events for it.
        app.world_mut().resource_mut::<CodemodUiMenusState>().focused = Some(FocusTarget {
            owner: own.clone(),
            token: tok,
            widget_id: "list".into(),
            grid_slot: 0,
        });
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert!(bridge.drain_pending_events().is_empty());
        assert!(app.world().resource::<CodemodUiMenusState>().focused.is_none());
    }

    #[test]
    fn dialogue_v04_closed_before_overlay_tick_emits_zero_voice_cues_to_phase2c() {
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch};
        use fnv_codemod::phase4b::DialogueCloseReason;
        use fnv_codemod::phase4c_world::{
            DialogueLayout, DialogueSceneSpec, DialogueStageSpec, Phase4cWorldCommand,
            Phase4cWorldHost,
        };
        use nvf_play::codemod_p2c::Phase2cBridge;
        use nvf_play::codemod_p4c_world::Phase4cWorldBridge;

        let p4c = Phase4cWorldBridge::new();
        let p2c = Phase2cBridge::default();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "voice_scene_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok = HandleToken::new(77).unwrap();
        p4c.execute(Phase4cWorldCommand::OpenDialogueScene {
            owner,
            token: tok,
            spec: DialogueSceneSpec {
                key: "briefing".into(),
                stage: DialogueStageSpec {
                    speaker: "Courier".into(),
                    lines: vec!["Do not play after close".into()],
                    layout: DialogueLayout::List,
                    choices: vec![],
                    voice_asset: Some("audio/briefing.ogg".into()),
                    voice_actor: Some(0x14),
                    voice_duration_secs: Some(2.5),
                },
                modal_input: true,
                allow_escape: true,
            },
        })
        .unwrap();
        // Close scene BEFORE the UI overlay system runs.
        assert!(p4c.close_dialogue_scene_with_reason(tok, DialogueCloseReason::Escaped));

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(p4c);
        app.insert_resource(p2c.clone());
        app.insert_resource(Phase3fBridge::new());
        app.init_resource::<CodemodUiMenusState>();
        app.init_resource::<DialogueV04OverlayState>();
        app.add_systems(Update, sync_dialogue_v04_overlay);
        app.update();

        assert!(
            p2c.drain_pending_voice().is_empty(),
            "closed dialogue scene must never deliver queued voice cues to Phase2cBridge"
        );
    }
}
