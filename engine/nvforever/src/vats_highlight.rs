//! The classic VATS style's selected body part lit on the target (docs/design/
//! vats-classic.md §12).
//!
//! While targets are chosen, the part the next attack would be queued on, with every part of
//! the same limb condition (`VatsMode::lit_parts`, #9449), is covered on
//! the target's own body in the interface's colour with level lines through it and a hard
//! line round it [observed: the owner's screenshots of the original's VATS, 2026-11-10: a
//! Jackal Gang Member's and a raider's head, flat colour, fine lines, a crisp outline].
//!
//! It is a piece of the HUD, not of the picture: the picture's depth of field, bloom and
//! smoothing do not touch it [design: the fork owner 2026-11-10, after three tries drawn
//! in the world, each of which came out soft: "move all the VATS/Dead Eye HUD elements to
//! the same level as rest of the hud elements so they are not effected by effects like
//! bloom/depth of field"].
//!
//! - **The mask**: a camera of its own at the player's camera ([`MASK_LAYER`], the same
//!   place and field of view) draws into a picture the size of the window: every drawn
//!   shape of the target in black, so the target hides its own parts as it does in the
//!   world (a hand before a head), and over them the selected part in white. Nothing else
//!   of the world is in it: the part shows through whatever stands between it and the
//!   player.
//! - **How much of a vertex is the part's**: a body part is a chain of the skeleton's
//!   bones (`crate::limbs::LimbRig::chains`); a bone in no chain goes with the nearest
//!   chain above it (a hand with its arm, the fingers with the hand). A skinned vertex is
//!   assigned by its weights on the part's bones. [design, #2659] A triangle belongs to
//!   the part when its mean share reaches [`PART_TRIANGLE_SHARE`], and has full mask
//!   alpha, so mixed-mesh legs fill as strongly as whole-mesh heads. A shape hung from
//!   one bone (a hat, a horn) is the part's whole
//!   when that bone is. The bones are the ones the hit volumes use, so what is lit is what
//!   a shot at the part can hit [design: the original's rule is not known]. A target
//!   without parts is lit whole.
//! - **Hair, beards, lashes**: a shape drawn through its texture's alpha is in the mask
//!   through that texture, so hair is lit as hair and not as the cards it is drawn on.
//! - **On the screen**: one node over the whole view, under the target screen's boxes,
//!   drawn from the mask by `vats_mask.wesl`: the fill with its lines where the mask is
//!   white, the outline where it is not but is within the line's width of where it is.
//!   The fill and the outline are the HUD's colour (`hud_rgb`), as the boxes are
//!   [design: the fork owner 2026-11-10, "make the inner colored stripes follow the main
//!   HUD color"]. The outline is the mask grown by a round brush, its edge smoothed over a
//!   pixel, so it runs on round a corner instead of ending in a point [design: the same
//!   day, "the corners/ends of the highlight stroke are very sharp, could they be more
//!   connected/less sharp"].
//! - **The weapon in its hand** (`crate::weapons::HeldWeapon`, the part numbered
//!   `hitvol::WEAPON_PART`): its shapes are in the mask as the body's are, in black, and in
//!   white when the weapon is the part selected; a shape on its back (`OnBack`, the
//!   flamer's tank) is no part of that, as it is none of the weapon's hit volume.
//! - **Skins**: a copy is drawn skinned exactly when its mesh is, with its shape's own
//!   skin; a skinned mesh whose skin cannot be used loses its joint attributes
//!   ([`copy_draw`]). The held weapon's copy without its shape's skin stopped the game on
//!   a GPU validation error (#7627).
//! - **It pulses** as the enemy bar's ticks for the damage in sight do, with them
//!   (`nvf_play::hud::sight_alpha`, real time) [design: the fork owner 2026-11-10, "make
//!   the highlighted bodypart pulse the same way the predicted damage on healthbar does"]:
//!   the fill and the outline both.
//! - **Life**: the shapes' copies are made when the selected target or part changes and
//!   removed when the screen goes. The mask's camera is there only while a part is lit and
//!   [`CAMERA_KEPT`] after, so nothing is rendered for it the rest of the time. Before
//!   #1753 (`fly::WorldCamera`, the main camera by its own marker) the world's systems
//!   found the view with a query for the one 3D camera that is not the reflection's
//!   (`world::stream`, `lod`, `grass`, `nav`, ..., `Query::single`), which found none
//!   while a second one existed: kept for good from the first lit part, as it was until
//!   2026-11-10, this camera stopped them all for the rest of the run, no cell loaded any
//!   more, and a door's loading screen waited out its 120 s for "cells to draw"
//!   [observed on the branch before #1753 was merged into it: the fork owner's playtest,
//!   "stuck in an infinite loading screen when entering goodsprings store after a
//!   gunfight and vats use"; a run with one VATS kill and then the store's door]. The
//!   picture and the node stay.
//!
//! Log: `vats highlight: <actor> part <n>: <t> triangles on <s> shapes`, `vats highlight:
//! off`, and at exit `vats highlight summary: <n> shown`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::Indices;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages};
use bevy::shader::ShaderRef;
use bevy::ui_render::prelude::{MaterialNode, UiMaterial};
use bevy::window::PrimaryWindow;
use nvf_assets::actor::{skin_weights, LimbShape};
use nvf_assets::NifMaterial;
use nvf_play::vats_mode::VatsMode;
use nvf_play::RefVisual;

use crate::limbs::{ActorRig, LimbRig};
use crate::weapons::{HeldWeapon, OnBack};
use nvf_play::hitvol::WEAPON_PART;

/// The render layer the mask's camera sees and nothing else does.
pub const MASK_LAYER: usize = 15;
/// How much of the amber covers the part, and what is left of that on each line's faint
/// half [design: by eye against the owner's screenshots; "the inner line should have less
/// opacity to not be so bright"].
pub const STRENGTH: f32 = 0.5;
pub const SCAN_FAINT: f32 = 0.3;
/// The lines [observed: the owner's screenshots of the original's VATS, some 6 pixels
/// apart at 720 lines]: their period as a part of the view's height, and the least in
/// pixels.
pub const SCAN_PERIOD: f32 = 6.0 / 720.0;
pub const SCAN_LEAST: f32 = 4.0;
/// The outline's width as a part of the view's height, and the least in pixels [design:
/// "a hard outline around the whole bodypart"; some 3 pixels at 720 lines on the
/// screenshots].
pub const OUTLINE_SHARE: f32 = 0.004;
pub const OUTLINE_LEAST: f32 = 2.0;
/// A point of the mask is the part's above this (the part's edge is where a vertex's share
/// is a half; a hair's strand counts from a quarter of its texture's alpha).
pub const MASK_ON: f32 = 0.25;
/// A shape drawn through its texture's alpha is in the mask where that alpha is above
/// this, when its own material names no cut [design].
const SOFT_CUT: f32 = 0.12;
/// The light the part's white is drawn with in the mask ([`coats`]).
const MASK_LIGHT: f32 = 1.0e6;
/// The node's stacking level: under the target screen's boxes
/// (`nvf_play::tiles::vats_menu::VATS_Z`), over the marks.
const MASK_Z: i32 = nvf_play::tiles::vats_menu::VATS_Z - 1;

const SHADER: &str = "embedded://nvforever/vats_mask.wesl";

/// The numbers of `vats_mask.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct MaskUniform {
    /// The fill's colour and how much of it covers the part.
    pub fill: Vec4,
    /// The outline's colour.
    pub line: Vec4,
    /// A pixel of the mask as a part of it (x, y), the outline's width and the lines'
    /// period, both in pixels.
    pub shape: Vec4,
    /// What is left of the fill on a line's faint half, above what the mask is the
    /// part's, and how much of the fill and the outline is drawn now (the pulse).
    pub more: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct PartMaskMaterial {
    #[uniform(0)]
    pub u: MaskUniform,
    #[texture(1)]
    #[sampler(2)]
    pub mask: Handle<Image>,
}

impl UiMaterial for PartMaskMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
}

/// Marks a shape's copy in the mask.
#[derive(Component)]
struct PartGlow;

/// The mask's camera goes this many real seconds after the last part was lit (the
/// module's notes, Life) [design: longer than the frames between two parts' turns].
pub const CAMERA_KEPT: f32 = 0.5;

/// The mask's camera (while a part is lit, and how long none has been), its picture and
/// the node drawn from it.
struct View {
    camera: Option<Entity>,
    unlit_for: f32,
    node: Entity,
    image: Handle<Image>,
    material: Handle<PartMaskMaterial>,
    size: (u32, u32),
}

/// What is lit: `VatsMode::lit_parts`.
type Lit = (u32, Option<Vec<u8>>);

#[derive(Resource, Default)]
struct Glow {
    /// The target and the parts lit now (no list: a target without parts, whole).
    on: Option<Lit>,
    /// The black and the white a plain shape is drawn in.
    plain: Option<[Handle<StandardMaterial>; 2]>,
    /// The same for a shape drawn through its texture, by the texture and its cut.
    cut: std::collections::HashMap<(AssetId<Image>, u8), [Handle<StandardMaterial>; 2]>,
    overlays: Vec<Entity>,
    /// The meshes whose copy could not use their shape's skin, each told of once
    /// ([`copy_draw`]).
    warned: std::collections::HashSet<AssetId<Mesh>>,
    shown: u32,
    view: Option<View>,
}

impl Glow {
    /// The black and the white for a shape that stands in the mask as `cover`; `None` for
    /// one that does not stand in it.
    fn coats_for(&mut self, materials: &mut Assets<StandardMaterial>, cover: Cover) -> Option<[Handle<StandardMaterial>; 2]> {
        match cover {
            Cover::None => None,
            Cover::Plain => Some(self.plain.get_or_insert_with(|| coats(materials, None)).clone()),
            Cover::Through(tex, cut) => Some(self.cut.entry((tex.id(), (cut * 255.0).round() as u8)).or_insert_with(|| coats(materials, Some((tex, cut)))).clone()),
        }
    }
}

pub struct VatsHighlightPlugin;

impl Plugin for VatsHighlightPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "vats_mask.wesl");
        app.add_plugins(bevy::ui_render::UiMaterialPlugin::<PartMaskMaterial>::default())
            .init_resource::<Glow>()
            .add_systems(Update, (glow, view).chain().after(nvf_play::vats_mode::VatsUpdate))
            .add_systems(Last, report);
    }
}

/// The part each skeleton node goes with: its chain's, else that of the nearest node above
/// it that is in a chain; `None` for a node above every chain.
pub fn node_parts(parents: &[Option<usize>], chains: &[(u8, Vec<usize>)]) -> Vec<Option<u8>> {
    let mut own: Vec<Option<u8>> = vec![None; parents.len()];
    for (part, nodes) in chains {
        for &n in nodes {
            if let Some(slot) = own.get_mut(n) {
                *slot = Some(*part);
            }
        }
    }
    (0..parents.len())
        .map(|i| {
            let mut at = Some(i);
            let mut steps = 0;
            while let Some(n) = at {
                if let Some(p) = own.get(n).copied().flatten() {
                    return Some(p);
                }
                at = parents.get(n).copied().flatten();
                steps += 1;
                if steps > 256 {
                    break;
                }
            }
            None
        })
        .collect()
}

/// How much of a vertex is the part's: the share of its weights on the part's joints
/// (`lit[j]` for joint j).
pub fn vertex_share(joints: &[u16; 4], weights: &[f32; 4], lit: &[bool]) -> f32 {
    let (mut on, mut all) = (0.0, 0.0);
    for k in 0..4 {
        let w = weights[k].max(0.0);
        all += w;
        if lit.get(joints[k] as usize).copied().unwrap_or(false) {
            on += w;
        }
    }
    if all <= 0.0 {
        return 0.0;
    }
    (on / all).clamp(0.0, 1.0)
}

/// [design, #2659] Majority ownership sets the triangle boundary, never fill opacity.
const PART_TRIANGLE_SHARE: f32 = 0.5;

/// [design, #2659] The triangles whose mean bone-weight share belongs to the part.
pub fn touched_triangles(indices: &[u32], share: &[f32]) -> Vec<u32> {
    indices.as_chunks::<3>().0.iter().filter(|t| t.iter().map(|&v| share.get(v as usize).copied().unwrap_or(0.0)).sum::<f32>() / 3.0 >= PART_TRIANGLE_SHARE).flatten().copied().collect()
}

/// How a shape's copy in the mask is drawn (#7627).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyDraw {
    /// With a copy of the shape's skin.
    Skinned,
    /// As it is, with no skin.
    Rigid,
    /// With its joint attributes taken off and no skin: a skin it cannot use.
    Unskinned,
    /// Not at all: a skin it cannot use on a mesh it cannot see into.
    Skip,
}

/// The most joints a copy's skin may have: Bevy's per-skin limit (`bevy_pbr`
/// `skin::MAX_JOINTS`, the size of a skin's uniform binding where skins are uniforms).
pub const COPY_MAX_JOINTS: usize = 256;

/// How a copy of a shape is drawn, from whether its mesh carries both joint attributes
/// (`None`: the mesh is not in the main world to look at) and how many joints the shape's
/// own skin has (`None`: no skin).
///
/// Bevy picks a draw's pipeline by its mesh (skinned when it carries `JOINT_INDEX` and
/// `JOINT_WEIGHT`) and its mesh bind group by its entity (skinned when the entity's skin
/// was given room in the joints' buffer) [observed: engine/vendor/bevy_pbr
/// `render/mesh.rs` `is_skinned` and `SetMeshBindGroup`, `render/skin.rs` `add_skin`]. A
/// draw with one and not the other is a GPU validation error that stops the game: the
/// held weapon's copy, a skinned shape (`nvf_assets::actor::skin_in_place`) copied
/// without its skin, did on raiders (#7627). So a copy takes the skin only with a mesh
/// that is skinned, and a skinned mesh whose skin cannot be used (none, no joints, more
/// than [`COPY_MAX_JOINTS`]) loses its joint attributes. A mesh not to be seen into is
/// drawn as its shape is, which draws [design].
pub fn copy_draw(mesh_skinned: Option<bool>, skin_joints: Option<usize>) -> CopyDraw {
    let usable = skin_joints.map(|n| (1..=COPY_MAX_JOINTS).contains(&n));
    match (mesh_skinned, usable) {
        (Some(true), Some(true)) | (None, Some(true)) => CopyDraw::Skinned,
        (Some(false), _) | (None, None) => CopyDraw::Rigid,
        (Some(true), _) => CopyDraw::Unskinned,
        (None, Some(false)) => CopyDraw::Skip,
    }
}

/// A mesh extracted to the render world has no attributes left to read: unskinned here,
/// never a panic (#7847).
fn mesh_is_skinned(m: &Mesh) -> bool {
    let has = |a| matches!(m.try_attribute_option(a), Ok(Some(_)));
    has(Mesh::ATTRIBUTE_JOINT_INDEX) && has(Mesh::ATTRIBUTE_JOINT_WEIGHT)
}

/// A copy of one of the target's shapes for the mask.
struct Overlay<'a> {
    /// The shape it hangs on.
    parent: Entity,
    mesh: Handle<Mesh>,
    /// What to read the mesh's attributes from when the main world no longer holds it.
    layout: Option<&'a Mesh>,
    skin: Option<&'a SkinnedMesh>,
    material: Handle<StandardMaterial>,
    layer: &'a RenderLayers,
}

/// Spawn a copy (the module's notes) drawn as [`copy_draw`] says; `None` when it is not.
/// A copy that cannot use its shape's skin is told of once per mesh.
fn put_copy(commands: &mut Commands, meshes: &mut Assets<Mesh>, warned: &mut std::collections::HashSet<AssetId<Mesh>>, o: Overlay) -> Option<Entity> {
    // A mesh extracted to the render world is still in `Assets<Mesh>` with its
    // attributes gone (reading them panics, #7847): only one the main world keeps is read.
    let seen = meshes.get(&o.mesh).filter(|m| m.asset_usage.contains(RenderAssetUsages::MAIN_WORLD)).or(o.layout);
    let how = copy_draw(seen.map(mesh_is_skinned), o.skin.map(|s| s.joints.len()));
    if matches!(how, CopyDraw::Unskinned | CopyDraw::Skip) && warned.insert(o.mesh.id()) {
        warn!(
            "vats highlight: a shape's skin of {} joints cannot be used for its copy: {}",
            o.skin.map_or(0, |s| s.joints.len()),
            if how == CopyDraw::Skip { "left out" } else { "drawn unskinned" }
        );
    }
    let mesh = match how {
        CopyDraw::Skip => return None,
        CopyDraw::Unskinned => {
            let mut bare = seen?.clone();
            bare.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
            bare.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
            meshes.add(bare)
        }
        CopyDraw::Skinned | CopyDraw::Rigid => o.mesh,
    };
    let mut c = commands.spawn((Mesh3d(mesh), MeshMaterial3d(o.material), Transform::IDENTITY, PartGlow, o.layer.clone(), NoFrustumCulling, bevy::light::NotShadowCaster));
    if let (CopyDraw::Skinned, Some(skin)) = (how, o.skin) {
        c.insert(skin.clone());
    }
    let x = c.id();
    commands.entity(o.parent).add_child(x);
    Some(x)
}

fn mesh_indices(m: &Mesh) -> Vec<u32> {
    match m.indices() {
        Some(Indices::U32(i)) => i.clone(),
        Some(Indices::U16(i)) => i.iter().map(|&x| u32::from(x)).collect(),
        None => Vec::new(),
    }
}

/// How a shape stands in the mask, from its own material.
#[derive(Debug, PartialEq)]
enum Cover {
    /// Whole.
    Plain,
    /// Through its texture's alpha, above the cut: a cut-out or blended shape (hair, a
    /// beard, lashes), so it hides and is lit as what is seen of it.
    Through(Handle<Image>, f32),
    /// Not at all: a refracting shape (heat haze) shows no surface.
    None,
}

fn cover_of(m: &NifMaterial) -> Cover {
    if m.extension.refract {
        return Cover::None;
    }
    let cut = match m.base.alpha_mode {
        AlphaMode::Opaque if m.extension.alpha_cut <= 0.0 => return Cover::Plain,
        AlphaMode::Opaque => m.extension.alpha_cut,
        AlphaMode::Mask(c) => c,
        _ => SOFT_CUT,
    };
    match &m.base.base_color_texture {
        Some(t) => Cover::Through(t.clone(), cut.clamp(0.02, 0.98)),
        None => Cover::Plain,
    }
}

/// The black a shape hides with and the white the part is drawn in, for a shape drawn
/// whole or through `texture`. [design, #2659] The white is blended after the black at
/// its depth with full vertex alpha; only the texture can cut out its silhouette.
fn coats(materials: &mut Assets<StandardMaterial>, texture: Option<(Handle<Image>, f32)>) -> [Handle<StandardMaterial>; 2] {
    let (image, mode) = match texture {
        Some((t, cut)) => (Some(t), AlphaMode::Mask(cut)),
        None => (None, AlphaMode::Opaque),
    };
    let black = StandardMaterial { base_color: Color::BLACK, base_color_texture: image.clone(), unlit: true, alpha_mode: mode, ..default() };
    // The white is the material's own light, not its colour: a colour is multiplied by
    // the texture's (dark hair came out dark in the mask and was not lit), a light is
    // not, and the texture still gives the alpha. Far more than the camera's exposure
    // takes off, so it is white in the picture.
    let white = StandardMaterial { base_color: Color::BLACK, base_color_texture: image, emissive: LinearRgba::rgb(MASK_LIGHT, MASK_LIGHT, MASK_LIGHT), alpha_mode: AlphaMode::Blend, ..default() };
    [materials.add(black), materials.add(white)]
}

/// Put the selected target's shapes into the mask (the module's notes) when the target or
/// the part changes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn glow(
    mut commands: Commands,
    vats: Option<Res<VatsMode>>,
    mut st: ResMut<Glow>,
    rigs: Query<(&ActorRig, Option<&LimbRig>)>,
    shapes: Query<(Entity, &RefVisual, &LimbShape, Option<&SkinnedMesh>, Option<&MeshMaterial3d<NifMaterial>>, Option<&Mesh3d>)>,
    held: Query<(Entity, &HeldWeapon, Option<&MeshMaterial3d<NifMaterial>>, &Mesh3d, Has<OnBack>, Option<&SkinnedMesh>)>,
    glows: Query<(), With<PartGlow>>,
    mut meshes: ResMut<Assets<Mesh>>,
    own_materials: Res<Assets<NifMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let want = vats.as_deref().and_then(|v| v.lit_parts());
    // The mask's shapes hang on the target's own: when the target's shapes are built again
    // (its gear changed, a limb went) they go with them, and the part is lit anew.
    let lost = st.on.is_some() && st.overlays.iter().any(|e| !glows.contains(*e));
    if want == st.on && !lost {
        return;
    }
    for e in st.overlays.drain(..) {
        commands.entity(e).try_despawn();
    }
    let was = st.on.is_some();
    st.on.clone_from(&want);
    let Some((actor, part)) = want else {
        if was {
            info!("vats highlight: off");
        }
        return;
    };
    // No model yet (the target's rig is still loading): nothing is lit, and the next
    // frame looks again.
    let Some((rig, limb)) = rigs.iter().find(|(r, _)| r.reference == actor) else {
        st.on = None;
        return;
    };
    // The part each joint name goes with.
    let chains: Vec<(u8, Vec<usize>)> =
        limb.map(|l| l.chains.iter().map(|(p, _, nodes, _)| (*p, nodes.iter().filter_map(|e| rig.nodes.iter().position(|n| n == e)).collect())).collect()).unwrap_or_default();
    let own = node_parts(&rig.skel.parents, &chains);
    let part_of = |bone: &str| -> Option<u8> {
        let n = rig.skel.by_name.get(bone).copied().or_else(|| rig.skel.names.iter().position(|x| x.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(bone))))?;
        own.get(n).copied().flatten()
    };
    let layer = RenderLayers::layer(MASK_LAYER);
    let mut warned = std::mem::take(&mut st.warned);
    let (mut triangles, mut covered) = (0, 0);
    for (e, r, shape, skin, own_material, drawn) in &shapes {
        if r.0 != actor || shape.cap {
            continue;
        }
        let cover = own_material.and_then(|m| own_materials.get(&m.0)).map_or(Cover::Plain, cover_of);
        debug!("vats highlight: shape {e} on {:?}: {cover:?}", shape.bones.first());
        let Some([black, white]) = st.coats_for(&mut materials, cover) else { continue };
        let put = |commands: &mut Commands, meshes: &mut Assets<Mesh>, warned: &mut std::collections::HashSet<AssetId<Mesh>>, mesh: Handle<Mesh>, material: Handle<StandardMaterial>| {
            put_copy(commands, meshes, warned, Overlay { parent: e, mesh, layout: Some(&*shape.cpu), skin, material, layer: &layer })
        };
        // The shape as it is drawn, in black: the target hides its own parts.
        if let Some(d) = drawn {
            st.overlays.extend(put(&mut commands, &mut meshes, &mut warned, d.0.clone(), black));
        }
        // A shape all of whose bones are the part's (a head, its hair, eyes and hat; any
        // shape of a target without parts) is the part's whole: the mesh it is drawn with
        // is drawn once more in white. That mesh is the one on the screen; the shape's
        // first mesh is not always (a face and its hair are shaped by the face's morphs,
        // and a part made from the first mesh lay inside them: a head lit only round the
        // mouth, hair left dark) [observed: the owner's screenshots and the engine's].
        let lit: Vec<bool> = shape.bones.iter().map(|b| part.as_ref().is_none_or(|p| part_of(b).is_some_and(|b| p.contains(&b)))).collect();
        if let (Some(d), true) = (drawn, !lit.is_empty() && lit.iter().all(|l| *l)) {
            st.overlays.extend(put(&mut commands, &mut meshes, &mut warned, d.0.clone(), white));
            triangles += mesh_indices(&shape.cpu).len() / 3;
            covered += 1;
            continue;
        }
        if !lit.iter().any(|l| *l) {
            continue;
        }
        // A shape only part of which is the part's (a body under several parts): its
        // share, in white, from the mesh as it is drawn now where the main world still
        // holds it, else from its first one.
        let base: Mesh = drawn.and_then(|d| meshes.get(&d.0)).filter(|m| m.try_indices().is_ok()).cloned().unwrap_or_else(|| (*shape.cpu).clone());
        let all = mesh_indices(&base);
        let vertices = base.count_vertices();
        let (kept, share) = match (&part, skin_weights(&base)) {
            // A target without parts is lit whole.
            (None, _) => (all, vec![1.0; vertices]),
            (Some(_), Some((joints, weights))) => {
                let share: Vec<f32> = joints.iter().zip(weights).map(|(j, w)| vertex_share(j, w, &lit)).collect();
                (touched_triangles(&all, &share), share)
            }
            // (Hung from one bone, it was the part's whole or none of it above.)
            (Some(_), None) => (Vec::new(), Vec::new()),
        };
        if kept.is_empty() || share.len() != vertices {
            continue;
        }
        triangles += kept.len() / 3;
        covered += 1;
        let mut mesh = base;
        mesh.insert_indices(Indices::U32(kept));
        // [design, #2659] Ownership selects geometry above; it must not attenuate mask
        // opacity on mixed meshes. Whole-part meshes already use full alpha.
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; vertices]);
        let mesh = meshes.add(mesh);
        st.overlays.extend(put(&mut commands, &mut meshes, &mut warned, mesh, white));
    }
    // The weapon in its hand (the module's notes): rigid shapes under the skeleton's
    // weapon node, drawn once more where they are.
    let weapon_lit = part.as_ref().is_none_or(|p| p.contains(&WEAPON_PART));
    // Copied with the shape's own skin: a weapon shape with a skin is drawn through one
    // (`nvf_assets::actor::skin_in_place`), and its copy without it was the stop of #7627.
    for (e, h, own_material, drawn, on_back, skin) in &held {
        if h.reference != actor {
            continue;
        }
        let cover = own_material.and_then(|m| own_materials.get(&m.0)).map_or(Cover::Plain, cover_of);
        let Some([black, white]) = st.coats_for(&mut materials, cover) else { continue };
        let layers = if weapon_lit && !on_back { vec![black, white] } else { vec![black] };
        covered += usize::from(layers.len() == 2);
        for material in layers {
            let x = put_copy(&mut commands, &mut meshes, &mut warned, Overlay { parent: e, mesh: drawn.0.clone(), layout: None, skin, material, layer: &layer });
            st.overlays.extend(x);
        }
    }
    st.warned = warned;
    st.shown += 1;
    info!("vats highlight: {actor:08X} part {}: {triangles} triangles on {covered} shapes", part.map_or_else(|| "whole".to_string(), |p| p.iter().map(u8::to_string).collect::<Vec<_>>().join("_")));
}

/// Dead Eye's lines are no thinner than this share of the classic style's, nor than these
/// pixels of outline and of the lines' period [design].
pub const THIN_LEAST: f32 = 0.3;
pub const OUTLINE_THINNEST: f32 = 1.0;
pub const SCAN_THINNEST: f32 = 2.0;

/// How thin the lit part's lines are for a target that fills `share` of the view's height,
/// as a share of their full width: full for a target as large as the classic style's zoom
/// frames one (`dialogue_zoom::VATS_TARGET_SHARE`), thinner in proportion for a smaller
/// one. Dead Eye does not zoom onto its target, and lines drawn for a target that fills
/// the view lay as thick bars across one that is small in it [design: the fork owner
/// 2026-11-10, "make the body part highlight outline and inlines thinner in the dead eye
/// mode - as the camera does not zoom in like normal vats and the target is therefore
/// smaller the lines are way too big"].
pub fn thinned(share: f32) -> f32 {
    (share / nvf_play::dialogue_zoom::VATS_TARGET_SHARE).clamp(THIN_LEAST, 1.0)
}

/// The numbers the node is drawn with for a mask `size` pixels, the HUD's colour, how
/// much of the part is drawn now (`pulse`, 0 to 1) and how thin its lines are (`thin`, a
/// share of their full width, [`thinned`]).
pub fn mask_uniform(size: (u32, u32), hud: [u8; 3], pulse: f32, thin: f32) -> MaskUniform {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let [r, g, b] = hud.map(|v| f32::from(v) / 255.0);
    let line = Color::srgb(r, g, b).to_linear();
    let fill = line;
    let thin = thin.clamp(THIN_LEAST, 1.0);
    let (outline, period) = ((h * OUTLINE_SHARE).round().max(OUTLINE_LEAST), (h * SCAN_PERIOD).round().max(SCAN_LEAST));
    // The period in whole pixels, so the lines do not crawl as the target comes nearer.
    let (outline, period) = if thin < 1.0 { ((outline * thin).max(OUTLINE_THINNEST), (period * thin).round().max(SCAN_THINNEST)) } else { (outline, period) };
    MaskUniform {
        fill: Vec4::new(fill.red, fill.green, fill.blue, STRENGTH),
        line: Vec4::new(line.red, line.green, line.blue, 1.0),
        shape: Vec4::new(1.0 / w, 1.0 / h, outline, period),
        more: Vec4::new(SCAN_FAINT, MASK_ON, pulse.clamp(0.0, 1.0), 0.0),
    }
}

/// Dead Eye's thinning factor for `style` on `on`: full width (1.0) in Classic VATS,
/// scaled down for smaller targets in Dead Eye ([`thinned`]).
fn view_thin(
    style: nvf_play::vats_classic::VatsStyle,
    on: Option<&Lit>,
    phys: Option<&nvf_play::phys::PhysState>,
    who: Option<&nvf_play::player::Player>,
    projection: &Projection,
) -> f32 {
    match (style, on, phys, who, projection) {
        (nvf_play::vats_classic::VatsStyle::DeadEye, Some(&(actor, _)), Some(phys), Some(who), Projection::Perspective(p)) => {
            let seen = phys.world.actor_volume(actor).zip(phys.world.actor_aim_point(actor));
            seen.map_or(1.0, |(v, at)| {
                let eye = who.eye();
                let away = ((at[0] - eye[0]).powi(2) + (at[1] - eye[1]).powi(2) + (at[2] - eye[2]).powi(2)).sqrt().max(1.0);
                thinned(v.height / (2.0 * away * (p.fov * 0.5).tan()).max(1e-3))
            })
        }
        _ => 1.0,
    }
}

/// Keep the mask's camera, its picture and the node drawn from it (the module's notes):
/// made the first time a part is lit, the camera at the player's with its field of view,
/// the picture the window's size, both at work only while a part is lit.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn view(
    mut commands: Commands,
    mut st: ResMut<Glow>,
    windows: Query<&Window, With<PrimaryWindow>>,
    player: Query<(Entity, &Projection), With<nvf_play::PlayerCamera>>,
    mut cameras: Query<(&mut Camera, &mut Projection), Without<nvf_play::PlayerCamera>>,
    mut nodes: Query<&mut Visibility, With<MaterialNode<PartMaskMaterial>>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<PartMaskMaterial>>,
    real: Res<Time<Real>>,
    (vats, phys, who): (Option<Res<VatsMode>>, Option<Res<nvf_play::phys::PhysState>>, Option<Res<nvf_play::player::Player>>),
) {
    let on = st.on.is_some();
    let pulse = nvf_play::hud::sight_alpha(real.elapsed_secs());
    let (Ok(window), Ok((eye, projection))) = (windows.single(), player.single()) else { return };
    // Dead Eye: the lines as thin as its target is small in the view ([`thinned`]).
    // Follow the active stay's style (`VatsMode::style`) rather than the live settings
    // resource, matching `glow`.
    let style = vats.as_deref().map(VatsMode::style).unwrap_or_default();
    let thin = view_thin(style, st.on.as_ref(), phys.as_deref(), who.as_deref(), projection);
    let size = (window.physical_width().max(1), window.physical_height().max(1));
    if st.view.is_none() {
        if !on {
            return;
        }
        let extent = Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        let mut image = Image::new_fill(extent, TextureDimension::D2, &[0, 0, 0, 0], TextureFormat::Bgra8UnormSrgb, RenderAssetUsages::default());
        image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
        let image = images.add(image);
        let camera = mask_camera(&mut commands, eye, projection, &image);
        let material = materials.add(PartMaskMaterial { u: mask_uniform(size, nvf_play::interface::hud_rgb(), pulse, thin), mask: image.clone() });
        let whole = Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
        let node = commands.spawn((Name::new("VATS lit part"), whole, MaterialNode(material.clone()), GlobalZIndex(MASK_Z), bevy::picking::Pickable::IGNORE)).id();
        st.view = Some(View { camera: Some(camera), unlit_for: 0.0, node, image, material, size });
        info!("vats highlight: the mask's camera and its picture ({} x {})", size.0, size.1);
        return;
    }
    let Some(v) = st.view.as_mut() else { return };
    // The window's size and the player's field of view, as they are now.
    if v.size != size {
        if let Some(mut image) = images.get_mut(&v.image) {
            image.resize(Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 });
        }
        v.size = size;
    }
    // The camera is there only while a part is lit and a moment after (the module's notes).
    if on {
        v.unlit_for = 0.0;
        if v.camera.is_none() {
            v.camera = Some(mask_camera(&mut commands, eye, projection, &v.image));
        }
    } else if let Some(camera) = v.camera {
        v.unlit_for += real.delta_secs();
        if v.unlit_for >= CAMERA_KEPT {
            commands.entity(camera).despawn();
            v.camera = None;
            info!("vats highlight: the mask's camera is put away");
        }
    }
    if let Some((mut camera, mut own)) = v.camera.and_then(|c| cameras.get_mut(c).ok()) {
        if camera.is_active != on {
            camera.is_active = on;
        }
        if on {
            *own = projection.clone();
        }
    }
    if let Ok(mut shown) = nodes.get_mut(v.node) {
        shown.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
    }
    let u = mask_uniform(size, nvf_play::interface::hud_rgb(), pulse, thin);
    if on && materials.get(&v.material).is_some_and(|m| m.u != u) {
        if let Some(mut m) = materials.get_mut(&v.material) {
            m.u = u;
        }
    }
}

/// The mask's camera: at the player's eye with its field of view, drawing the mask's
/// layer into `image`.
fn mask_camera(commands: &mut Commands, eye: Entity, projection: &Projection, image: &Handle<Image>) -> Entity {
    commands
        .spawn((
            Name::new("VATS part mask camera"),
            Camera3d::default(),
            Camera { order: -6, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
            RenderTarget::Image(ImageRenderTarget::from(image.clone())),
            projection.clone(),
            Tonemapping::None,
            // A mask is not a picture: no dither, which Bevy warns of beside
            // `Tonemapping::None` every frame it sees the camera (#2757).
            DebandDither::Disabled,
            Msaa::Off,
            Transform::IDENTITY,
            RenderLayers::layer(MASK_LAYER),
            ChildOf(eye),
        ))
        .id()
}

fn report(mut exit: MessageReader<AppExit>, st: Res<Glow>) {
    if exit.read().next().is_some() {
        info!("vats highlight summary: {} shown", st.shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_never_pairs_a_skinned_mesh_with_no_skin_or_the_reverse() {
        // #7627: a skinned weapon shape (skin_in_place) copied without its skin.
        assert_eq!(copy_draw(Some(true), Some(3)), CopyDraw::Skinned);
        assert_eq!(copy_draw(Some(true), None), CopyDraw::Unskinned, "joint attributes without a skin");
        assert_eq!(copy_draw(Some(false), Some(3)), CopyDraw::Rigid, "a skin on a rigid mesh is not copied");
        assert_eq!(copy_draw(Some(false), None), CopyDraw::Rigid);
        // A skin Bevy cannot hold.
        assert_eq!(copy_draw(Some(true), Some(COPY_MAX_JOINTS)), CopyDraw::Skinned);
        assert_eq!(copy_draw(Some(true), Some(COPY_MAX_JOINTS + 1)), CopyDraw::Unskinned, "too many joints");
        assert_eq!(copy_draw(Some(true), Some(0)), CopyDraw::Unskinned, "no joints");
        // A mesh the main world no longer holds: as its shape is drawn, or not at all.
        assert_eq!(copy_draw(None, Some(3)), CopyDraw::Skinned);
        assert_eq!(copy_draw(None, None), CopyDraw::Rigid);
        assert_eq!(copy_draw(None, Some(COPY_MAX_JOINTS + 1)), CopyDraw::Skip);
    }

    /// The copies put in the mask: a skinned mesh has its skin, an unskinned one none
    /// (#7627).
    #[test]
    fn every_copy_has_a_skin_exactly_when_its_mesh_is_skinned() {
        use bevy::ecs::system::RunSystemOnce;
        use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
        use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
        let tri = |skinned: bool| {
            let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32; 3]; 3]);
            if skinned {
                m.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 3]));
                m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0_f32, 0.0, 0.0, 0.0]; 3]);
            }
            m
        };
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        let w = app.world_mut();
        let binds = w.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        let (skinned, rigid) = {
            let mut m = w.resource_mut::<Assets<Mesh>>();
            (m.add(tri(true)), m.add(tri(false)))
        };
        // Gone from the main world (RENDER_WORLD only): only the shape's first mesh to read.
        let gone = {
            let mut m = w.resource_mut::<Assets<Mesh>>();
            let h = m.add(tri(true));
            m.remove(&h);
            h
        };
        let joint = w.spawn_empty().id();
        let parent = w.spawn_empty().id();
        let skin = |n: usize| Some(SkinnedMesh { inverse_bindposes: binds.clone(), joints: vec![joint; n] });
        let cpu: &'static Mesh = Box::leak(Box::new(tri(true)));
        let cases: Vec<(Handle<Mesh>, Option<&Mesh>, Option<SkinnedMesh>)> = vec![
            (skinned.clone(), None, skin(1)),                  // a skinned shape
            (skinned.clone(), None, None),                     // the held weapon's copy before #7627
            (skinned.clone(), None, skin(COPY_MAX_JOINTS + 1)), // a skin Bevy cannot hold
            (rigid.clone(), None, skin(1)),                    // a skin on a rigid mesh
            (rigid.clone(), None, None),
            (gone.clone(), Some(cpu), None),                  // read from the shape's first mesh
            (gone.clone(), None, skin(COPY_MAX_JOINTS + 1)),   // nothing to read: left out
        ];
        let spawned = w
            .run_system_once(move |mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>| {
                let mut warned = std::collections::HashSet::new();
                let layer = RenderLayers::layer(MASK_LAYER);
                cases
                    .iter()
                    .map(|(mesh, layout, skin)| put_copy(&mut commands, &mut meshes, &mut warned, Overlay { parent, mesh: mesh.clone(), layout: *layout, skin: skin.as_ref(), material: Handle::default(), layer: &layer }))
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(spawned.iter().filter(|x| x.is_none()).count(), 1, "only the copy with nothing to read is left out");
        let copies: Vec<(bool, bool)> = spawned
            .iter()
            .flatten()
            .map(|&x| {
                let e = w.entity(x);
                let mesh = w.resource::<Assets<Mesh>>().get(&e.get::<Mesh3d>().unwrap().0).is_some_and(mesh_is_skinned);
                (mesh, e.contains::<SkinnedMesh>())
            })
            .collect();
        // The copy of a mesh gone from the main world is unknown here; it has no skin.
        assert_eq!(copies, [(true, true), (false, false), (false, false), (false, false), (false, false), (false, false)]);
        assert_eq!(w.entity(spawned[0].unwrap()).get::<Mesh3d>().unwrap().0, skinned, "a usable skin keeps the drawn mesh");
    }

    /// #7847: a mesh extracted to the render world is still in `Assets<Mesh>` but its
    /// attributes are gone; the copy reads the shape's first mesh and never panics.
    #[test]
    fn a_copy_of_a_mesh_extracted_to_the_render_world_reads_its_layout() {
        use bevy::ecs::system::RunSystemOnce;
        use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
        use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
        let tri = |skinned: bool, usage: RenderAssetUsages| {
            let mut m = Mesh::new(PrimitiveTopology::TriangleList, usage);
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32; 3]; 3]);
            if skinned {
                m.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 3]));
                m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0_f32, 0.0, 0.0, 0.0]; 3]);
            }
            m
        };
        // As extraction leaves a RENDER_WORLD-only mesh: its data taken.
        let mut drained = tri(true, RenderAssetUsages::RENDER_WORLD);
        drained.take_gpu_data().unwrap();
        assert!(drained.try_attribute_option(Mesh::ATTRIBUTE_POSITION).is_err(), "the test mesh is drained");
        assert!(!mesh_is_skinned(&drained), "a drained mesh reads as unskinned, not a panic");
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        let w = app.world_mut();
        let binds = w.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        let gone = w.resource_mut::<Assets<Mesh>>().add(drained);
        let joint = w.spawn_empty().id();
        let parent = w.spawn_empty().id();
        let skin = SkinnedMesh { inverse_bindposes: binds, joints: vec![joint] };
        let skinned: &'static Mesh = Box::leak(Box::new(tri(true, RenderAssetUsages::default())));
        let rigid: &'static Mesh = Box::leak(Box::new(tri(false, RenderAssetUsages::default())));
        let spawned = w
            .run_system_once(move |mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>| {
                let mut warned = std::collections::HashSet::new();
                let layer = RenderLayers::layer(MASK_LAYER);
                [skinned, rigid].map(|layout| put_copy(&mut commands, &mut meshes, &mut warned, Overlay { parent, mesh: gone.clone(), layout: Some(layout), skin: Some(&skin), material: Handle::default(), layer: &layer }))
            })
            .unwrap();
        let has_skin = spawned.map(|x| w.entity(x.expect("a copy is drawn")).contains::<SkinnedMesh>());
        assert_eq!(has_skin, [true, false], "the skin follows the layout's joint attributes");
    }

    #[test]
    fn a_bone_outside_every_chain_goes_with_the_chain_above_it() {
        // 0 root, 1 spine (torso), 2 arm (arm), 3 hand, 4 finger, 5 head (head), 6 tail.
        let parents = [None, Some(0), Some(1), Some(2), Some(3), Some(1), Some(0)];
        let own = node_parts(&parents, &[(0, vec![1]), (3, vec![2]), (1, vec![5])]);
        assert_eq!(own, [None, Some(0), Some(3), Some(3), Some(3), Some(1), None]);
    }

    #[test]
    fn a_vertex_is_the_parts_by_its_weights_on_the_parts_bones() {
        let lit = [true, false, true];
        assert_eq!(vertex_share(&[0, 2, 0, 0], &[0.6, 0.4, 0.0, 0.0], &lit), 1.0);
        assert_eq!(vertex_share(&[1, 1, 0, 0], &[0.6, 0.4, 0.0, 0.0], &lit), 0.0);
        assert!((vertex_share(&[0, 1, 0, 0], &[0.25, 0.75, 0.0, 0.0], &lit) - 0.25).abs() < 1e-6);
        assert_eq!(vertex_share(&[0, 1, 0, 0], &[0.0; 4], &lit), 0.0, "a vertex no joint carries");
    }

    #[test]
    fn a_triangle_is_drawn_when_its_mean_weight_belongs_to_the_part() {
        let indices = [0, 1, 2, 2, 3, 4, 4, 5, 6];
        let share = [1.0, 1.0, 0.3, 0.0, 0.01, 0.0, 0.0];
        assert_eq!(touched_triangles(&indices, &share), [0, 1, 2], "a faint contribution does not select a whole triangle");
        assert!(touched_triangles(&indices, &[0.0; 7]).is_empty());
        assert_eq!(touched_triangles(&[0, 1, 2], &[0.5; 3]), [0, 1, 2]);
        assert!(touched_triangles(&[0, 1, 2], &[0.49; 3]).is_empty());
    }

    #[test]
    fn the_nodes_numbers_follow_the_windows_size_and_the_huds_colour() {
        let u = mask_uniform((1280, 720), [255, 255, 255], 0.4, 1.0);
        assert_eq!(u.more.z, 0.4, "the pulse");
        assert_eq!((u.shape.x, u.shape.y), (1.0 / 1280.0, 1.0 / 720.0));
        assert_eq!((u.shape.z, u.shape.w), (3.0, 6.0), "3 pixels of outline and lines 6 apart at 720 lines");
        assert_eq!((u.line.x, u.line.y, u.line.z), (1.0, 1.0, 1.0), "the outline in the HUD's colour");
        let blue = mask_uniform((1280, 720), [0, 0, 255], 1.0, 1.0);
        assert_eq!((blue.fill.x, blue.fill.y, blue.fill.z), (blue.line.x, blue.line.y, blue.line.z), "and the fill's lines in it too");
        assert_eq!(u.fill.w, STRENGTH);
        // Twice the size: twice the pixels, the same look.
        let big = mask_uniform((2560, 1440), [255, 255, 255], 1.0, 1.0);
        assert_eq!((big.shape.z, big.shape.w), (6.0, 12.0));
        // A tiny window keeps the least.
        let small = mask_uniform((320, 240), [255, 255, 255], 1.0, 1.0);
        assert_eq!((small.shape.z, small.shape.w), (OUTLINE_LEAST, SCAN_LEAST));
    }

    #[test]
    fn a_small_target_gets_thinner_lines() {
        // As large as the classic style's zoom frames it: the full lines.
        assert_eq!(thinned(nvf_play::dialogue_zoom::VATS_TARGET_SHARE), 1.0);
        assert_eq!(thinned(0.9), 1.0, "never thicker");
        // Half as large: half as thick; a far one no thinner than the least.
        assert!((thinned(nvf_play::dialogue_zoom::VATS_TARGET_SHARE / 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(thinned(0.01), THIN_LEAST);
        let half = mask_uniform((2560, 1440), [255, 255, 255], 1.0, 0.5);
        assert_eq!((half.shape.z, half.shape.w), (3.0, 6.0));
        let least = mask_uniform((1280, 720), [255, 255, 255], 1.0, 0.0);
        assert_eq!((least.shape.z, least.shape.w), (OUTLINE_THINNEST, SCAN_THINNEST));
    }

    #[test]
    fn view_follows_vats_mode_style_instead_of_settings_resource() {
        use nvf_play::vats_classic::VatsStyle;

        const ACTOR: u32 = 0x500;
        let mut phys = nvf_play::phys::PhysState::default();
        phys.world.set_actor_volume(ACTOR, fnv_phys::HitVolume { feet: [2000.0, 0.0, 0.0], radius: 20.0, height: 120.0, dead: false });
        let who = nvf_play::player::Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let projection = Projection::Perspective(PerspectiveProjection::default());

        // Helper thins for Dead Eye on a distant actor, and stays 1.0 for Classic.
        let dead_eye_thin = view_thin(VatsStyle::DeadEye, Some(&(ACTOR, None)), Some(&phys), Some(&who), &projection);
        assert!(dead_eye_thin < 0.5, "distant Dead Eye target should thin lines: {dead_eye_thin}");
        assert_eq!(view_thin(VatsStyle::Classic, Some(&(ACTOR, None)), Some(&phys), Some(&who), &projection), 1.0);

        // Even when the settings resource `VatsStyle` is changed to DeadEye mid-stay,
        // `view` reads `VatsMode::style()` (Classic here) and keeps full line thickness.
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<PartMaskMaterial>>()
            .insert_resource(VatsStyle::DeadEye)
            .insert_resource(VatsMode::default())
            .insert_resource(phys)
            .insert_resource(who)
            .insert_resource(Glow { on: Some((ACTOR, None)), ..Default::default() })
            .add_systems(Update, view);
        app.world_mut().spawn((Window { resolution: bevy::window::WindowResolution::new(1280, 720), ..default() }, PrimaryWindow));
        app.world_mut().spawn((projection, nvf_play::PlayerCamera));
        app.update();

        let material = app.world().resource::<Glow>().view.as_ref().expect("view created").material.clone();
        let u = app.world().resource::<Assets<PartMaskMaterial>>().get(&material).unwrap().u;
        let expected = mask_uniform((1280, 720), nvf_play::interface::hud_rgb(), u.more.z, 1.0);
        assert_eq!(u.shape, expected.shape, "view must use VatsMode::style() (Classic), not Res<VatsStyle> (DeadEye)");
    }
}
