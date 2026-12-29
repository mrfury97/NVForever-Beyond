//! The material of NIF shapes: Bevy's StandardMaterial with changes in the fragment shader
//! (`nif_material.wesl`):
//! - the emissive light is multiplied by the surface colour (diffuse texture × vertex
//!   colour), as NIF emissive light is modulated by the texture [hypothesis,
//!   docs/spec-notes/nif.md §6 "Emissive light"];
//! - the view-angle falloff of BSShaderNoLightingProperty scales the alpha, so light
//!   beams, glows, force fields and dust sheets fade where they turn edge-on to the camera
//!   (docs/spec-notes/nif.md §6, "View-angle falloff");
//! - the colour of a multiply-blended shape (tinted glass, shadow overlays) is a factor on
//!   what lies behind it: its lit colour and emissive light are summed in display values
//!   and held to 0..1, without fog or tonemapping ([`multiply_factor`],
//!   docs/spec-notes/nif.md §6, "Multiply blend");
//! - an additive shape (light beams, glows, flames) adds what it would add to the
//!   display values of the opaque frame behind it, read from Bevy's copy of that frame
//!   (the view transmission texture; [`add_display`], [`TransmissionAnchor`], nif.md §6
//!   "Additive blend"); its emissive multiplier counts in display values;
//! - an unlit alpha-blended shape (smoke, mist, dust, particles) puts about what it would
//!   put on display values: its colour is scaled by √alpha ([`blend_colour_scale`],
//!   nif.md §6 "Alpha blend of unlit shapes").
//!
//! And one change in the pipeline: shapes with a decal shader flag are drawn with a depth
//! offset towards the camera ([`decal_bias`], docs/spec-notes/nif.md §6, "Decal flags").
//!
//! Opaque, alpha-tested and alpha-blended shapes with a black emissive colour, no falloff
//! and no decal flag render exactly as with StandardMaterial.
//!
//! Soft intersections: an unlit effect shape that adds or blends (light beams, glows,
//! smoke and dust sheets, particles; [`soft_intersections`]) fades out over
//! [`SOFT_DISTANCE`], or a quarter of its own largest side (in the shape's own units)
//! when that is less ([`soft_distance`]), towards the opaque surface behind it (the
//! view's depth prepass). Only a billboard glow card (`nif_spawn::billboard_glow_card`:
//! under a billboard node, emitted light over white and up to twice white; the shapes
//! #8385 lets fade) has that side times the reference's scale ([`placed_soft_distance`]),
//! and only for a plain uniform reference scale with no clip scaling it; every other soft
//! shape keeps its distance at every reference scale [design: a fade that follows the
//! placed size for all shapes changed the look of scaled light rays, left for a change of
//! its own]. So
//! a beam's panels end softly where they pass into a road or a wall instead of along a
//! hard line, the way they blend in the game's frames [engineering choice: the game's
//! own rule is not known; docs/spec-notes/nif.md §6 "Soft intersections"]. Where the
//! shape lies along that surface (its facing within about 25° of the surface's, both
//! taken from screen derivatives) it is not faded, so light pools and grime cards laid on
//! a floor or wall stay. One rule for every such shape, not a setting per model. The same
//! shapes fade out near the eye (gone within 8 units, whole from 32: `NEAR_FADE_GONE`,
//! `NEAR_FADE_FULL` in the shader), so a beam the camera runs through is not cut along the
//! near plane [design, #5500].
//!
//! Soft edges: where the view is multisampled, the cut-out edges of alpha-tested shapes
//! (plants, fences, hair) are anti-aliased ([`soft_edges`]), as the game's transparency
//! multisampling does [observed: the owner's `FalloutPrefs.ini` has `iMultiSample=8` and
//! `bTransparencyMultisampling=1`; docs/spec-notes/nif.md §6 "Alpha"].
//!
//! Crossfades: meshes with a crossfading `VisibilityRange` (the streamed cells' fade in
//! and out, nvforever `fade.rs`) are dithered in every pass. Bevy's depth-only prepass
//! skips the dither, so the pixels the main pass discards would still hold depth there and
//! hide what lies behind them; [`fade_prepass`] gives that prepass a fragment that dithers.
//!
//! Vertex alpha: the main pass tests material alpha × texture alpha × vertex alpha, while
//! Bevy's depth-only prepass leaves the vertex alpha out. NIF shapes get a prepass
//! fragment that tests what the main pass tests ([`nif_prepass`], `nif_prepass.wesl`), for
//! the same reason as the dither.
//!
//! Blend and test together: a blended shape can carry the threshold of its alpha test as
//! a cut ([`NifSurface::alpha_cut`]): fragments below it are dropped, the rest blend
//! (docs/spec-notes/nif.md §6 "Alpha", "Vertex alpha and the test").
//!
//! Refraction: a shape with the Refraction shader flag (`nif_spawn::refracts`: explosions'
//! heat-haze shells, Mister Handy's jet) is not drawn as a surface; it shows what lies
//! behind it, shifted on the screen by its normal (normal map applied) in view space times
//! its refraction strength ([`NifSurface::refraction`], which the model's
//! `BSRefractionStrengthController` animates) times [`REFRACTION_SCREEN`], in screen UV
//! [hypothesis, docs/spec-notes/explosion-effects.md §7, refraction.md §6]. It is drawn after the opaque pass from Bevy's copy of it (the
//! view transmission texture, as the water is), writes no depth, so the flames and smoke
//! inside a fireball's shell still show, and draws nothing into the depth-only passes
//! (shadows). Particles and other blended shapes are drawn later and are not bent.
//!
//! Fire refraction: a refracting shape with the Fire Refraction flag as well
//! (`nif_spawn::fire_period`) moves its bend: its normal map is read scrolled up its
//! texture once every [`NifSurface::fire_period`] seconds, and that tilt is added to the
//! tilt of the shape's own (vertex) normal; the unscrolled normal map is not used, so the
//! map counts once [hypothesis, docs/spec-notes/refraction.md §3]. The
//! Stealth Boy's field (nvforever `stealth_field.rs`) uses the same to make an actor's
//! body shimmer. A refracting shape keeps the outline of its alpha cut
//! ([`NifSurface::alpha_cut`]).
//!
//! Holes: a shape can be eaten away by a holes texture (an effect shader's dissolve,
//! nvforever `effect_shaders.rs`, docs/spec-notes/effect-shaders.md §7): where the
//! texture's alpha (0–255, read at the shape's own texture coordinates) is at or above
//! [`NifSurface::holes`]`.x` nothing is drawn, in every pass, and the band of `.y` units
//! below it is drawn in [`NifSurface::holes_edge`]; `.x` negative (every other shape): no
//! holes. With `.z` 1 the test is turned round: alpha below `.x` leaves a hole and there
//! is no band (an effect shader's overlay cut by an alpha-tested mesh's own texture). A shape with holes is drawn alpha-tested, so the depth-only passes run the
//! same test (`nif_prepass.wesl`).
//!
//! Depth of blended hair: hair-shader shapes (hair, beards, brows) are blended
//! ([`NifSurface::depth_write`]). Bevy writes no depth for blended shapes, so a blended
//! shape drawn after the hair (fire, a dust devil, an effect shader's glow) painted over
//! it wherever only the room's depth lay behind it, and the player's head showed bald
//! through flames (owner's playtest, 2026-10-24). Hair writes depth where its alpha
//! reaches [`nif_spawn::HAIR_DEPTH_CUT`](crate::nif_spawn::HAIR_DEPTH_CUT) and drops the
//! fainter fragments [engineering choice; docs/spec-notes/nif.md §6 "Hair"].
//!
//! Shade light: a shape can take the sun's shadows from another light's shadow map
//! instead of the sun's own ([`NifSurface::shade_light`]). That light is a second
//! directional light with shadows, pointing as the sun does, so its shadow map holds the
//! sun's shadows of the things on its own render layers. `apply_shade_light` in the shader
//! computes the wanted shadow (`min(shade, shadow_past_body)`) and passes it into vendored
//! `bevy_pbr`'s `apply_pbr_lighting` (under `@if(SHADE_LIGHT)`), which substitutes it on
//! the sun directly before sun visibility and zeroes the auxiliary shade light in a single
//! lighting pass. For the player's first-person arms, which the unseen body that casts the
//! player's shadow stands in the middle of [engineering choice, nvforever `player_body.rs`].
//! Every other shape is lit by Bevy's lighting alone.
//!
//! FaceGen tint: an NPC's face and skin shapes carry the `.egt` colour offset of its
//! texture coefficients ([`NifSurface::facegen_offset`], made by nvforever `facegen.rs`)
//! and the shader adds it to the diffuse texture as the CPU rule does
//! (`fnv_actor::facegen::add_offset`, docs/spec-notes/actors.md §4): the offset image,
//! upsampled bilinearly over the texture and flipped vertically (its first row is the
//! texture's bottom row), is added to the texel's stored sRGB value (0–255) and held to
//! 0–255, then the sum goes back to linear [hypothesis, as the CPU rule]. It differs from
//! adding to the stored bytes only in that the texture is filtered first: no rounding to
//! whole units, and the hold to 0–255 comes after filtering, not per texel
//! [engineering choice: a small per-NPC offset image in place of a full-size texture per
//! NPC, docs/design/streaming-hitches.md §3]. Every other shape has no offset and the
//! shader is unchanged (the `FACEGEN_TINT` shader def).
//!
//! First-person depth: the player's arms and weapon in view and the flash at their muzzle
//! ([`NifSurface::first_person`], set by nvforever `player_body.rs` and `shot_fx.rs`) are
//! drawn against the same depth buffer as the world, but with their depth squeezed into
//! the nearest [`FIRST_PERSON_DEPTH_SHARE`] of the depth range (the fragment shaders write
//! it, `first_person_depth.wesl`): no wall, door or actor the camera stands against hides
//! them, they still hide each other in their own order, and they keep the one camera's
//! lighting, shadows, fog, multisampling and image space; their nodes stay where they are
//! (muzzle, shell ejection, the weapon-lowering rays). The depth prepass holds the squeezed
//! depth too, so water and blended world shapes are not drawn over them; the passes that
//! read the prepass as distances undo it (soft intersections here, nvforever `ssao.wesl`)
//! [engineering choice, docs/design/first-person-depth.md].
//!
//! Bindless [engineering choice, docs/design/graphics-enhanced.md §5.6]: where the device
//! supports it (Bevy decides; `BINDLESS` in the shaders), every NIF material's values and
//! textures are reached through index tables, so the draws of shapes with different
//! materials share a batch set instead of each binding a bind group of its own: the
//! alpha-tested shapes in every shadow cascade above all. The shaders reach the values,
//! the holes and the FaceGen offset through `nif_surface`, `holes_alpha` and
//! `facegen_texel` (nif_material.wesl, nif_prepass.wesl), which read either binding.
//!
//! Landscape anti-tiling (nvforever `terrain.rs` "Anti-tiling", [design, #2551]): the
//! landscape's own NIF materials (a quadrant's base where its layers are not folded in, and
//! the layers drawn blended over it) carry their texture repeat
//! ([`NifSurface::terrain_repeat`]) and the switch ([`NifSurface::anti_tiling`]). With both,
//! the main pass gets `TERRAIN_ANTI_TILING` and `TERRAIN_SEPARATE`
//! (`terrain_sampling::anti_tiling_defs`), and nif_material.wesl sets the surface up with
//! terrain_pbr.wesl's anti-tiled reads instead of Bevy's `pbr_input_from_standard_material`.
//! Every other shape (repeat 0) keeps the call there always was.
//!
//! Landscape layers (#3789; docs/spec-notes/world.md "Landscape layers"): the main pass of
//! the same materials gets `TERRAIN_LAYER` ([`terrain_layer_def`]), and a layer drawn blended
//! covers by its painted opacity alone: its diffuse texture's alpha, which a ground pack may
//! use for a height map, has no part in it. Road strips and other NIF shapes keep theirs.
//!
//! Blended fragments that draw nothing [design, #6502]: the main pass of a blended, added or
//! multiplied shape that writes no depth gets `NVF_BLENDED` ([`blended_discard`]), and its
//! fragments that would leave the frame exactly as it is are dropped before the lighting,
//! not lit, fogged and blended in as nothing (the corners of particle, mist, smoke and fire
//! quads). Only what is exactly nothing under the pipeline's blend equation (Bevy's blend
//! states, `bevy_pbr` render/mesh.rs): alpha blend (colour × alpha + frame × (1 − alpha))
//! and multiply (frame × colour × alpha + frame × (1 − alpha), the colour premultiplied by
//! the shader) at alpha exactly 0; an added shape (frame + what [`add_display`] adds) where
//! the alpha it adds by is 0 or below (both adds hold it to 0..1), or an unlit one outside a
//! holes edge band whose colour is exactly black (its emitted light is that colour × the
//! emissive colour); again after the lighting, before the read of the frame behind, where
//! the added colour came out exactly black. Never a premultiplied shape (a window pane,
//! whose colour is added whatever its alpha). Not a small threshold: a bright colour (neon
//! × 25, HDR) at alpha 0.001 still adds a visible 0.025 of linear light, and a display-value
//! add of colour 0.0001 adds about 0.015 of display value, some 4 levels over a mid-grey
//! wall. The colour target is the fragment's only output there (no depth, no stencil, no
//! motion vectors: blended shapes are in no prepass; hair's strand shading, whose lighting
//! also marks the hairline, keeps its fragments), so the picture is the same; the added
//! shapes' display sum loses only its round-off (`pow` there and back, about 10⁻⁷ of the
//! frame's value).

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MaterialPlugin, MeshPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType, CompareFunction, DepthBiasState, FragmentState,RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::{ShaderDefVal, ShaderRef};

/// fade_prepass.wesl.
const FADE_PREPASS_SHADER: Handle<Shader> = uuid_handle!("6f0c9b51-2a7e-4f43-9d0e-5b8c1e7a4d21");

/// nif_prepass.wesl.
const NIF_PREPASS_SHADER: Handle<Shader> = uuid_handle!("b1d6a2f4-7c35-4e0a-8f29-3a5d9c0e6b17");

/// nif_surface_bindings.wesl (imported by the two above).
const NIF_SURFACE_BINDINGS_SHADER: Handle<Shader> = uuid_handle!("3c8e1f60-9a4d-4b27-b5e2-7d0f6a91c348");

/// coverage.wesl (imported by the two prepass shaders).
const COVERAGE_SHADER: Handle<Shader> = uuid_handle!("5a1f8e3c-0d72-4b96-8c4e-e17a2b6d9f05");

/// first_person_depth.wesl.
const FIRST_PERSON_DEPTH_SHADER: Handle<Shader> = uuid_handle!("9e4a7c12-58d3-4f6b-a0e1-2c7b5d8f3a64");
/// tone_input.wesl: the tonemapper's input, shared with nvforever's sky and clouds.
const TONE_INPUT_SHADER: Handle<Shader> = uuid_handle!("3c8f1e5a-7b2d-4a96-9e04-d61b8a2f5c37");
/// surface_buffer.wesl: the thin surface buffer's encoding (#6151), written here and read by
/// nvforever's surface buffer passes.
const SURFACE_BUFFER_SHADER: Handle<Shader> = uuid_handle!("476baed9-be27-40f6-8b96-74f27c0dccf2");

/// Make a depth-only prepass pipeline of a crossfading mesh dither as the main pass does
/// (module docs). Call from `MaterialExtension::specialize` of materials whose meshes
/// can fade; other pipelines are left alone.
pub fn fade_prepass(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::VISIBILITY_RANGE_DITHER) {
        return;
    }
    depth_prepass_fragment(descriptor, FADE_PREPASS_SHADER);
}

/// The depth-only prepass fragment of NIF shapes (module docs, "Vertex alpha"): the
/// dither of [`fade_prepass`] and the main pass's alpha test, vertex alpha and
/// [`NifSurface::alpha_cut`] included. Pipelines that neither dither nor discard keep
/// having no fragment stage.
fn nif_prepass(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.intersects(MeshPipelineKey::VISIBILITY_RANGE_DITHER | MeshPipelineKey::MAY_DISCARD) {
        return;
    }
    depth_prepass_fragment(descriptor, NIF_PREPASS_SHADER);
}

/// Give a depth-only or motion-vector prepass pipeline `shader` as its fragment stage.
/// NIF alpha/holes and first-person depth must be identical with and without FSR.
fn depth_prepass_fragment(descriptor: &mut RenderPipelineDescriptor, shader: Handle<Shader>) {
    let defs = &descriptor.vertex.shader_defs;
    let has = |d: &'static str| defs.contains(&ShaderDefVal::from(d));
    // The fade-only shader is depth-only; Bevy already handles its dither with colour
    // targets. NIF's motion variant also preserves its custom alpha and squeezed depth.
    let nif_motion = shader == NIF_PREPASS_SHADER && has("MOTION_VECTOR_PREPASS") && !has("NORMAL_PREPASS") && !has("DEFERRED_PREPASS");
    if !has("PREPASS_PIPELINE") || (has("PREPASS_FRAGMENT") && !nif_motion) {
        return;
    }
    let (shader_defs, targets) = match descriptor.fragment.take() {
        Some(f) => (f.shader_defs, f.targets),
        None => (defs.clone(), Vec::new()),
    };
    descriptor.fragment = Some(FragmentState { shader, shader_defs, targets, ..default() });
}

/// Draw both sides of a shape in the shadow maps only: in every shadow map with
/// `every_map` ([`NifSurface::shadow_both_sides`]), else in the orthographic ones (the
/// sun's cascades, and the arms' shade light's) alone.
/// A shadow view's key says its projection (bevy_pbr light.rs
/// `check_views_lights_need_specialization`: the sun's orthographic, lamps' perspective); a
/// camera's prepass key says none (prepass/mod.rs `check_prepass_views_need_specialization`),
/// and its depth has to hold the same faces as the main pass, so it keeps its culling.
///
/// Every NIF shape is drawn from both sides in the sun's maps (#7153) [design]: a building
/// shell modelled only from the street, with no back or roof for the sun to meet, was culled
/// whole when the sun stood behind it, and only its few faces toward the sun cast: Freeside's
/// stores (`architecture\urban\georgetown\*.nif`, e.g. reference 0x00113508) at 17:40 threw
/// two bars across the street where their bodies should shade it [observed, 2026-12-10, the
/// player report's spot; docs/design/graphics-enhanced.md §3.2]. A closed shape casts as before: its
/// faces toward the sun lie nearer it than those away. Lamps keep their culling (their
/// maps are many and redrawn often; light shadows have their own cost rules).
fn shadow_both_sides(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, every_map: bool) {
    let shadow = descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
        && mesh_key.intersects(MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS);
    let sun = mesh_key & MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS == MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC;
    if shadow && (every_map || sun) {
        descriptor.primitive.cull_mode = None;
    }
}

/// The pipeline of a first-person shape (module notes, "First-person depth"): in the main
/// pass and the view's depth-only prepass of a perspective view, the fragment shader gets
/// `FIRST_PERSON_DEPTH` and writes its depth squeezed; the prepass gets the NIF prepass
/// fragment whatever the shape's alpha, to write it. Orthographic views (the
/// [`NifSurface::shade_light`] light's shadow cascade, which the arms cast into) and
/// normal/deferred prepasses are left alone; the motion-vector prepass is supported.
fn first_person_depth(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    let proj = mesh_key & MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS;
    if proj == MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC {
        return;
    }
    let defs = &descriptor.vertex.shader_defs;
    let prepass = defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"));
    if prepass {
        // Camera prepasses set DEPTH_PREPASS / MOTION_VECTOR_PREPASS and leave
        // VIEW_PROJECTION_RESERVED_BITS at 0 (check_prepass_views_need_specialization);
        // lamp shadow views set VIEW_PROJECTION_PERSPECTIVE without either prepass def.
        let camera_prepass = defs.contains(&ShaderDefVal::from("DEPTH_PREPASS"))
            || defs.contains(&ShaderDefVal::from("MOTION_VECTOR_PREPASS"));
        if !camera_prepass {
            return;
        }
        if defs.contains(&ShaderDefVal::from("PREPASS_FRAGMENT"))
            && (!defs.contains(&ShaderDefVal::from("MOTION_VECTOR_PREPASS"))
                || defs.contains(&ShaderDefVal::from("NORMAL_PREPASS"))
                || defs.contains(&ShaderDefVal::from("DEFERRED_PREPASS")))
        {
            return;
        }
        depth_prepass_fragment(descriptor, NIF_PREPASS_SHADER);
    } else if proj != MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push("FIRST_PERSON_DEPTH".into());
    }
    // The surface buffer (#6151): the entry point that squeezes depth returns its own struct,
    // which has the buffer's outputs under its def and writes zero there ("no data", nif_material
    // .wesl `FirstPersonOutput`), so the arms and weapon mask what the world wrote under them.
}

/// The share of the depth range the depth of first-person shapes is squeezed into
/// (module notes, "First-person depth"; first_person_depth.wesl, the same value). Reverse
/// z puts the near plane at 1, so they lie in [1 − share, 1]: a world surface hides them
/// only nearer than near ÷ (1 − share) (5.08 units at the main camera's near plane of 5,
/// which clips everything nearer than 5), and a share of 1/64 still leaves their own
/// order about 4·10⁻⁵ of depth per 2 units at 60 units away, some 600 steps of a 32-bit
/// float depth buffer near 1 [engineering choice].
pub const FIRST_PERSON_DEPTH_SHARE: f32 = 1.0 / 64.0;

/// The depth a first-person fragment at depth `z` writes (first_person_depth.wesl
/// `squeeze`).
pub fn first_person_squeeze(z: f32) -> f32 {
    1.0 - FIRST_PERSON_DEPTH_SHARE * (1.0 - z)
}

/// Anti-alias the cut-out edges of an alpha-tested material in a multisampled view: where
/// the alpha falls below the cutoff the shape covers a share of the pixel's samples, 1 at
/// and above the cutoff and falling to 0 within one pixel outside it,
/// `(alpha - cutoff) / fwidth(alpha) + 1`. Call from `MaterialExtension::specialize` of a
/// material whose alpha is StandardMaterial's (base colour x texture); pipelines of other
/// materials, and views without multisampling, are left alone (the alpha is tested per
/// pixel there).
///
/// Two ways, by the view ("Prepass coverage", below):
/// - a view with a depth-only prepass: the prepass writes the edge, and the main pass
///   only tests depth for equality ([`prepass_coverage`]);
/// - any other multisampled view: the main pass's fragment shader gets `SOFT_EDGES` and
///   writes the share as its alpha (alpha to coverage), in front of what the prepass, which
///   tests at the cutoff, wrote [chosen: Bevy's own alpha-to-coverage mode centres the edge
///   on the cutoff and drops the prepass's alpha test].
pub fn soft_edges(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !prepass_coverage(descriptor, mesh_key, FADE_PREPASS_SHADER, None) {
        alpha_to_coverage_edges(descriptor, mesh_key);
        // Without multisampling both passes test the alpha at the cutoff, so the main
        // pass can still test depth for equality (not with alpha to coverage: its edge
        // lies outside what the prepass wrote, and `depth_equal` leaves it alone).
        depth_equal(descriptor, mesh_key);
    }
}

/// [`soft_edges`] for grass (nvforever grass.rs), whose share is `alpha / cutoff`
/// (`GRASS_SHARE`, fade_prepass.wesl) in a view where the prepass writes it. False where
/// it does not: the caller then keeps its own main pass.
pub fn grass_edges(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) -> bool {
    prepass_coverage(descriptor, mesh_key, FADE_PREPASS_SHADER, Some("GRASS_SHARE"))
}

/// The alpha-to-coverage way of [`soft_edges`]: main pass only.
fn alpha_to_coverage_edges(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::MAY_DISCARD) || descriptor.multisample.count <= 1 {
        return;
    }
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push("SOFT_EDGES".into());
        descriptor.multisample.alpha_to_coverage_enabled = true;
    }
}

/// Whether [`prepass_coverage`] holds for a pipeline with this key and sample count: the
/// same answer for a view's prepass pipeline and its main-pass pipeline, which must agree.
/// The prepass must be depth-only: with normals or motion vectors Bevy's own prepass
/// fragment runs (TAA and FSR, which turn multisampling off anyway). A shadow pass has no
/// multisampling.
fn prepass_coverage_applies(mesh_key: MeshPipelineKey, samples: u32) -> bool {
    mesh_key.contains(MeshPipelineKey::MAY_DISCARD | MeshPipelineKey::DEPTH_PREPASS)
        && matches!(samples, 2 | 4 | 8)
        && !mesh_key.intersects(MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::MOTION_VECTOR_PREPASS | MeshPipelineKey::DEFERRED_PREPASS)
}

/// Prepass coverage: the soft edge of an alpha-tested shape, written by the depth prepass.
///
/// In a multisampled view with a depth-only prepass, the prepass fragment (`shader`:
/// fade_prepass.wesl or nif_prepass.wesl, with `COVERAGE_MASK`, the sample count as
/// `COVERAGE_SAMPLES_<n>`, and `extra`) returns the share of the pixel the shape covers as
/// a sample mask (coverage.wesl), instead of testing the alpha at the cutoff. The depth
/// buffer then holds the shape on exactly the samples it covers, so the main pass
/// (`PREPASS_COVERAGE`) uses no alpha to coverage: it tests depth for equality and writes
/// none ([`depth_equal`]). Returns whether it applies; a pipeline it does not apply to is
/// left as it was.
///
/// Clear texels on a surface in the same plane (#5823): the main pass also drops a fragment
/// the prepass covered no sample of, by the prepass's own rule (`sample_mask` of
/// `edge_share`, the sample count passed to both passes). The equality alone does not: where
/// another surface lies in the shape's plane, the depth the prepass holds under the shape's
/// clear texels is that surface's, equal to the shape's own, and the clear texels were drawn.
/// The Tops' grime drips (`architecture\strip\nv_thetops-casino01.nif`, shape
/// `NV_TheTops-Casino01:10`: `textures\decals\GrimeDecals256.dds`, DXT5, 59 % of its texels
/// at alpha 0 and near black there; NiAlphaProperty 0x12ED, threshold 70, so alpha-tested;
/// no decal bit) lie in the plane of the plaster wall `:7` [observed: `fnvtool nif decode`].
/// With 4x multisampling and without the offset that draws a shape over an earlier one it
/// lies on (`model::draw_over_earlier`, #5798, which came after 0.9.0) they stood on a black
/// panel, as in player report R-R8YJJG7Z [observed 2026-12-10: the smoke scenario
/// `tops-grime-decal-cutout`'s frame with that offset switched off]; the offset hid it for
/// shapes of one model, the drop covers surfaces of other models too. Where the depths
/// differ the drop changes nothing: those fragments failed the equality already (the
/// Prospector Saloon at noon was the same to the pixel with and without it).
///
/// Why: with alpha to coverage in the main pass, the shader had to run for every layer of
/// overlapping cut-outs nearer than the depth the prepass wrote (the transparent texels
/// of each leaf card and grass blade in front of the visible one, and their soft edges),
/// and depth was written a second time. Now only the visible fragment of each sample is
/// lit [observed 2026-11-10: docs/design/frame-rate-audit.md section 9].
///
/// What changes in the picture: which of a pixel's samples a partly covering edge takes
/// is this module's order (coverage.wesl) instead of the GPU's alpha-to-coverage pattern,
/// and the depth prepass, which ambient occlusion and soft intersections read, now holds
/// the soft edge on the samples it covers.
fn prepass_coverage(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, shader: Handle<Shader>, extra: Option<&'static str>) -> bool {
    let samples = descriptor.multisample.count;
    if !prepass_coverage_applies(mesh_key, samples) {
        return false;
    }
    let samples_def = match samples {
        2 => "COVERAGE_SAMPLES_2",
        4 => "COVERAGE_SAMPLES_4",
        _ => "COVERAGE_SAMPLES_8",
    };
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        depth_prepass_fragment(descriptor, shader);
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("COVERAGE_MASK".into());
            fragment.shader_defs.push(samples_def.into());
            if let Some(extra) = extra {
                fragment.shader_defs.push(extra.into());
            }
        }
    } else {
        // The main pass works out the prepass's samples again only to drop a fragment that
        // has none (see "Clear texels on a surface in the same plane" above).
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("PREPASS_COVERAGE".into());
            fragment.shader_defs.push(samples_def.into());
        }
        depth_equal(descriptor, mesh_key);
    }
    true
}

/// Shade only what the depth prepass left visible: in the main pass of a view with a
/// depth prepass, an opaque shape, or an alpha-tested one without [`soft_edges`], tests
/// its depth for equality with the prepass's and writes none. Call from
/// `MaterialExtension::specialize` after [`soft_edges`]; the shape must be drawn in the
/// view's prepass with the same vertex stage and the same alpha test, so every fragment
/// the prepass kept has the very depth the main pass computes for it.
///
/// Upstream's main pass tests "nearer or equal" and writes depth again. The picture is
/// the same either way: the prepass has already settled which fragment is in front. But
/// with "equal" and no write nothing behind the front fragment can pass, and the test
/// can always run before the fragment shader, so no hidden fragment is lit; and a
/// multisampled depth buffer is not written a second time [observed 2026-11-10,
/// Goodsprings 12:00 at 2560x1440 with 4x multisampling, RTX 3070: the frame
/// 9.32 -> 9.03 ms; docs/design/frame-rate-audit.md section 9, change 1].
///
/// Left alone: prepass and shadow pipelines, blended pipelines, pipelines with alpha to
/// coverage (their soft edge lies outside what the prepass wrote), and views without a
/// depth prepass.
pub fn depth_equal(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS) || descriptor.multisample.alpha_to_coverage_enabled {
        return;
    }
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    let Some(fragment) = descriptor.fragment.as_ref() else { return };
    if fragment.targets.iter().flatten().any(|t| t.blend.is_some()) {
        return;
    }
    if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
        if depth_stencil.depth_write_enabled == Some(true) && depth_stencil.depth_compare == Some(CompareFunction::GreaterEqual) {
            depth_stencil.depth_write_enabled = Some(false);
            depth_stencil.depth_compare = Some(CompareFunction::Equal);
        }
    }
}

/// The shader def under which the lighting takes the ambient occlusion on the ambient light
/// (nvforever ssao_lighting.rs; bevy_pbr pushes it, for pipelines that write depth, on the
/// views that have the occlusion's bindings: engine/vendor/README.md).
pub const AMBIENT_OCCLUSION_DEF: &str = "NVF_AMBIENT_OCCLUSION";

/// The shader def under which the lighting takes Bend screen-space shadows (nvforever
/// `bend_shadows.rs`; bevy_pbr pushes it, for pipelines that write depth, on views carrying
/// `NvfBendShadowsBindings`).
pub const BEND_SHADOWS_DEF: &str = "NVF_BEND_SHADOWS";

/// The main pass's shader def of the alpha-tested parallax switch (crate::authored
/// `parallax_mask`, a development aid, off by default): nif_material.wesl then tests the cut of
/// an alpha-tested shape with a depth map at the unshifted coordinates, where the depth-only
/// passes (nif_prepass.wesl, Bevy's prepass, the shadow passes) test it, instead of at the
/// shifted ones the base colour is read at.
pub const PARALLAX_MASK_DEF: &str = "NVF_PBR_PARALLAX_MASK";

/// The shader def by which an authored material's metallic acts in the main pass where the
/// view has a cube and is held at 0 where it has none, and its base colour takes the metal
/// gain (nif_material.wesl `nvf_view_has_cube`, `nvf_metal_base`; docs/spec-notes/
/// pbr-materials.md "Metal base colour"). The reflections' opt-in
/// (`reflection_cube::REFLECT_DEF`) brings the same; this def is for Physical lighting with
/// reflections off, where authored materials are metallic too (authored.rs
/// `authored_metallic`) and the view's cube is the sky's image-based light, while the
/// reflection weight on legacy materials stays the opt-in's alone, so the sky's light keeps
/// reaching them [design, #5131].
pub const METAL_DEF: &str = "NVF_PBR_METAL";

/// The main pass's metal def ([`METAL_DEF`]): with reflections on (`reflect`, the run's
/// `reflection_cube::enabled`) or Physical lighting (`physical`).
fn metal_defs(reflect: bool, physical: bool) -> &'static [&'static str] {
    if reflect || physical { &[METAL_DEF] } else { &[] }
}

/// A pipeline that must not take the ambient occlusion although bevy_pbr's rule gives it the
/// def: its surface is not the one the depth prepass holds (water, a refracting shape), so
/// the texels under it are another surface's (the bed's, the wall's behind), or a material
/// that chose not to (nvforever grass.rs, tree.rs constants). The view's layout keeps the
/// bindings; the shader just does not read them.
pub fn ambient_occlusion_opt_out(descriptor: &mut RenderPipelineDescriptor) {
    let def = ShaderDefVal::from(AMBIENT_OCCLUSION_DEF);
    descriptor.vertex.shader_defs.retain(|d| *d != def);
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|d| *d != def);
    }
}

/// Opts a pipeline out of Bend screen-space shadows (water, refracting glass) because its
/// surface is not what the depth prepass holds.
pub fn bend_shadows_opt_out(descriptor: &mut RenderPipelineDescriptor) {
    let def = ShaderDefVal::from(BEND_SHADOWS_DEF);
    descriptor.vertex.shader_defs.retain(|d| *d != def);
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|d| *d != def);
    }
}

/// Opts a main-pass pipeline into Bend screen-space shadows (landscape blended layers and
/// surface decals projected onto the prepass surface).
pub fn bend_shadows_opt_in(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::NVF_BEND_SHADOWS) || descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    let def = ShaderDefVal::from(BEND_SHADOWS_DEF);
    if let Some(fragment) = descriptor.fragment.as_mut() {
        if !fragment.shader_defs.contains(&def) {
            fragment.shader_defs.push(def.clone());
        }
    }
    if !descriptor.vertex.shader_defs.contains(&def) {
        descriptor.vertex.shader_defs.push(def);
    }
}

/// A main-pass pipeline that takes the ambient occlusion although bevy_pbr's rule (depth
/// written) leaves it out: a blended surface drawn on the surface the depth prepass holds
/// (the landscape's blended texture layers and surface decals), whose crease would otherwise
/// show the base's occlusion through unoccluded patches. Blended depth-writing shapes
/// (hair, blended cut-outs) stay out because Bevy leaves blended draws out of the depth
/// prepass. Only on a view that has the bindings (the key's bit), never in a prepass.
pub fn ambient_occlusion_opt_in(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !mesh_key.contains(MeshPipelineKey::NVF_AMBIENT_OCCLUSION) || descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    let def = ShaderDefVal::from(AMBIENT_OCCLUSION_DEF);
    if let Some(fragment) = descriptor.fragment.as_mut() {
        if !fragment.shader_defs.contains(&def) {
            fragment.shader_defs.push(def.clone());
        }
    }
    if !descriptor.vertex.shader_defs.contains(&def) {
        descriptor.vertex.shader_defs.push(def);
    }
}

/// Applies the NIF material's ambient occlusion shader-def policy: refracting shapes opt out,
/// while landscape layers and surface decals (which lie on the prepass surface) opt in.
/// Blended `depth_write` shapes (hair, blended cut-outs) stay out because they are not in
/// Bevy's depth prepass. A multiply-blended shape stays out as well: its colour is a factor
/// on the surface behind it, which already took the occlusion, so opting in would darken
/// the crease twice [design].
fn apply_ambient_occlusion_policy(descriptor: &mut RenderPipelineDescriptor, key: &NifSurfaceKey, mesh_key: MeshPipelineKey) {
    let multiply = mesh_key & MeshPipelineKey::BLEND_RESERVED_BITS == MeshPipelineKey::BLEND_MULTIPLY;
    if key.refract {
        ambient_occlusion_opt_out(descriptor);
        bend_shadows_opt_out(descriptor);
    } else if (key.terrain_layer || key.decal) && !multiply {
        ambient_occlusion_opt_in(descriptor, mesh_key);
        bend_shadows_opt_in(descriptor, mesh_key);
    }
}

/// Whether a main-pass pipeline draws skin whose diffuse light the screen-space scattering
/// blurs ([`crate::authored::SKIN_SPLIT_DEF`]; nvforever sss/screen.rs). The skin's mark goes
/// in the picture's alpha, so only where nothing else reads that alpha in the draw: an
/// opaque skin shape (no blending, no alpha to coverage) of a perspective view with a depth
/// prepass, one sample and tone mapping after the main pass (the views that pass runs on;
/// a multisampled view's samples cannot be read back, sss/screen.rs) and the skin's colour
/// buffer bound (bevy_pbr `NvfSkinAlbedoBindings`, binding 51, which the split's fragments
/// write; sss.wesl `nvf_skin_post_scatter`), not the first-person arms (their
/// `SHADE_LIGHT` takes the light apart) nor an eye, and not under an input view
/// (`NVF_PBR_VIEW`), whose colour is no light.
fn skin_split_applies(enabled: bool, descriptor: &RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: &NifSurfaceKey, no_view_defs: bool) -> bool {
    let main_pass = !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"));
    let opaque = descriptor.fragment.as_ref().is_some_and(|f| f.targets.first().is_some_and(|t| t.as_ref().is_some_and(|t| t.blend.is_none())));
    enabled
        && main_pass
        && opaque
        && no_view_defs
        && key.skin
        && !key.eye
        && !key.shade_light
        && !key.first_person
        && !key.refract
        && !descriptor.multisample.alpha_to_coverage_enabled
        && descriptor.multisample.count <= 1
        && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS)
        && mesh_key.contains(MeshPipelineKey::NVF_SKIN_ALBEDO)
        && !mesh_key.contains(MeshPipelineKey::TONEMAP_IN_SHADER)
        && (mesh_key & MeshPipelineKey::VIEW_PROJECTION_RESERVED_BITS) == MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE
}

fn push_shader_def_once(defs: &mut Vec<ShaderDefVal>, def: &ShaderDefVal) {
    if !defs.contains(def) {
        defs.push(def.clone());
    }
}

fn push_canopy_def(descriptor: &mut RenderPipelineDescriptor, name: &'static str) {
    let def = ShaderDefVal::from(name);
    if !descriptor.vertex.shader_defs.contains(&def) {
        descriptor.vertex.shader_defs.push(def.clone());
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        if !fragment.shader_defs.contains(&def) {
            fragment.shader_defs.push(def);
        }
    }
}

/// Canopy shading (part 3b of #3828's split, graphics-enhanced.md §3.25) on the game's own
/// foliage materials (grass, SpeedTree leaf cards and billboards) outside prepass pipelines:
/// `NVF_CANOPY` and `NVF_PHYSICAL_PBR`, under Physical lighting only.
pub fn enable_foliage_canopy(descriptor: &mut RenderPipelineDescriptor) {
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) || !crate::authored::physical_pbr() {
        return;
    }
    push_canopy_def(descriptor, "NVF_CANOPY");
    push_canopy_def(descriptor, "NVF_PHYSICAL_PBR");
}

/// The shader def under which the lighting takes the bounce light of a probe volume
/// (nvforever rtgi_volume.rs, #3009). Nothing in bevy_pbr pushes it: a NIF surface's pipeline
/// takes it by [`reads_rtgi_volume`].
pub const RTGI_VOLUME_DEF: &str = "NVF_RTGI_VOLUME";

// [design] Faithful keeps the original global layout and composed shader.
// The other looks can use wet ground even without the contact-ray pass.
const SURFACE_WEATHER_DEF: &str = "NVF_SURFACE_WEATHER";
static RTGI_WEATHER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Fix the bounce look before specializing NIF or landscape pipelines.
pub fn set_rtgi_surface_weather(enabled: bool) {
    let _ = RTGI_WEATHER.set(enabled);
}

/// Select wet ground independently after the material has chosen its bounce path.
pub fn surface_weather_opt_in(descriptor: &mut RenderPipelineDescriptor) {
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        let defs = &mut fragment.shader_defs;
        if (!defs.contains(&RTGI_VOLUME_DEF.into()) || RTGI_WEATHER.get() == Some(&true))
            && !defs.contains(&SURFACE_WEATHER_DEF.into())
        {
            defs.push(SURFACE_WEATHER_DEF.into());
        }
    }
}

/// Whether the main-pass pipeline of a NIF surface reads the probe volume of a view that has
/// one ([`MeshPipelineKey::NVF_RTGI_VOLUME`]): every opaque or alpha-tested shape of the world,
/// solid decals and actors among them. Told by the material and the blend bits, not by the
/// depth write, which the prepass coverage changes ([`prepass_coverage`]). Not blended, added
/// or multiplied shapes (a cut-out drawn blended, [`NifSurface::depth_write`], among them),
/// refracting ones, the first-person arms, weapon and Pip-Boy, or the landscape. Unlit shapes
/// are in no lighting.
pub fn reads_rtgi_volume(surface: &NifSurfaceKey, mesh_key: MeshPipelineKey) -> bool {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    mesh_key.contains(MeshPipelineKey::NVF_RTGI_VOLUME)
        && (blend == MeshPipelineKey::BLEND_OPAQUE || blend == MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE)
        && !(surface.refract || surface.first_person || surface.pipboy_screen || surface.add_linear || surface.depth_write || surface.terrain_layer)
}

/// Give a pipeline [`RTGI_VOLUME_DEF`] where [`reads_rtgi_volume`] or [`reads_rtgi_ground`];
/// never in a prepass or a shadow pass.
fn rtgi_volume_opt_in(descriptor: &mut RenderPipelineDescriptor, surface: &NifSurfaceKey, mesh_key: MeshPipelineKey) {
    if !(reads_rtgi_volume(surface, mesh_key) || reads_rtgi_ground(surface, mesh_key)) || descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(RTGI_VOLUME_DEF.into());
    }
}

// ---------------------------------------------------------------------------------------
// The ground and the exterior window's volume (nvforever rtgi_volume.rs, #3009 exterior S3,
// docs/design/rtgi-volume.md "The exterior window") [design].

/// Whether the main-pass pipeline of a landscape NIF material (a quadrant's base where its
/// layers are not folded in, and the layers drawn blended over it) reads the probe volume of a
/// view that has one: so the ground beside a porch is treated as the porch is. Opaque, alpha
/// to coverage, or blended (straight alpha, as the layers are drawn); not premultiplied (an
/// added shape is drawn so too) or multiplied, and none of [`reads_rtgi_volume`]'s other exclusions. Only the exterior has a
/// landscape [documented: docs/spec-notes/physics.md, "Interiors have no terrain"], so only the
/// exterior window's volume is ever bound where one is drawn: a room's fit never reaches it.
/// Kept apart from [`reads_rtgi_volume`], whose rule (and its tests) stand.
pub fn reads_rtgi_ground(surface: &NifSurfaceKey, mesh_key: MeshPipelineKey) -> bool {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    mesh_key.contains(MeshPipelineKey::NVF_RTGI_VOLUME)
        && surface.terrain_layer
        && [MeshPipelineKey::BLEND_OPAQUE, MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE, MeshPipelineKey::BLEND_ALPHA].contains(&blend)
        && !(surface.refract || surface.first_person || surface.pipboy_screen || surface.add_linear || surface.depth_write)
}

/// Give the folded landscape's pipeline (nvforever terrain.rs `TerrainLayers`, opaque, lit
/// through the same `apply_pbr_lighting`) [`RTGI_VOLUME_DEF`] in a view with the bindings: its
/// main pass only, never a prepass, a shadow pass or the mesh terrain blend's bake (`bake`).
/// Its reads are moved off the surface along the shading normal (terrain.wesl keeps no face:
/// the light takes the shading normal where it has none).
pub fn rtgi_ground_opt_in(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, bake: bool) {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    if bake || !mesh_key.contains(MeshPipelineKey::NVF_RTGI_VOLUME) || blend != MeshPipelineKey::BLEND_OPAQUE || descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(RTGI_VOLUME_DEF.into());
    }
}

/// The shader def of the RT effects' pipeline-cache spike (nvforever `rt_shadows`, slice S1a of
/// the RT lamp shadows, docs/design/rt-shadows.md): nif_material.wesl then enables ray queries,
/// declares the view's top level structure (group 0, binding 58) and draws, instead of the
/// surface, the colour of a ray's answer against a one-triangle structure: [`RT_SPIKE_HIT`]
/// where the ray is aimed at the triangle, [`RT_SPIKE_MISS`] where away from it, by 64-pixel
/// squares of the screen. Behind the developer aid alone; every RT def begins with bevy_render's
/// `RAY_QUERY_DEF_PREFIX`, so the pipeline list holds such recipes back where rays are off.
pub const RT_SPIKE_DEF: &str = "NVF_RT_SPIKE";
/// The spike's colours, before the frame's post-processing (pure green, pure magenta).
pub const RT_SPIKE_HIT: [f32; 3] = [0.0, 1.0, 0.0];
pub const RT_SPIKE_MISS: [f32; 3] = [1.0, 0.0, 1.0];

/// The run's RT spike switch ([`set_rt_spike`]).
static RT_SPIKE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Fix the run's RT spike switch before the first NIF pipeline is specialized (nvforever
/// `rt_shadows`, from its aid's `spike` arm on a device with ray queries). Once a run.
pub fn set_rt_spike(on: bool) {
    let _ = RT_SPIKE.set(on);
}

/// Whether NIF main-pass pipelines of views with the RT effects' bindings get [`RT_SPIKE_DEF`].
pub fn rt_spike() -> bool {
    *RT_SPIKE.get_or_init(|| false)
}

/// The shader def of the RT lamp shadows (nvforever `rt_shadows`, slice S1b, its aid's `hard`
/// arm): bevy_pbr's lamp loop, under its hook's def `NVF_LIGHTS_RT_SHADOWS` (pbr_functions.wesl), takes the
/// visibility of the view's slotted lamps from the view's RT pass (bindings 59-61).
pub const RT_SHADOWS_DEF: &str = "NVF_RT_SHADOWS";
const RT_BOUNCE_CONTACT_DEF: &str = "NVF_RT_BOUNCE_CONTACT";
const RT_HALF_CONTACT_DEF: &str = "NVF_RT_HALF_CONTACT";
const RT_CONTACT_AO_DEF: &str = "NVF_RT_CONTACT_AO";
const RT_CONTACT_DARKER_DEF: &str = "NVF_RT_CONTACT_DARKER";

/// Screen-space and half-resolution contact occlusion on the indoor probe bounce.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContactAo {
    Replace,
    Darker,
    Stack,
}

impl ContactAo {
    pub fn name(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Darker => "darker",
            Self::Stack => "stack",
        }
    }
}

static RT_BOUNCE_CONTACT: std::sync::OnceLock<(bool, bool, ContactAo)> = std::sync::OnceLock::new();

/// Enable the pronounced-look contact rays in eligible world pipelines for this run.
pub fn set_rt_bounce_contact(on: bool, half: bool, ao: ContactAo) {
    let _ = RT_BOUNCE_CONTACT.set((on, half, ao));
}

/// The run's RT lamp shadows switch ([`set_rt_shadows`]).
static RT_SHADOWS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Fix the run's RT lamp shadows switch before the first NIF pipeline is specialized (nvforever
/// `rt_shadows`, its aid's `hard` arm). Once a run.
pub fn set_rt_shadows(on: bool) {
    let _ = RT_SHADOWS.set(on);
}

/// Whether NIF main-pass pipelines of views with the RT effects' bindings get [`RT_SHADOWS_DEF`].
pub fn rt_shadows() -> bool {
    *RT_SHADOWS.get_or_init(|| false)
}

/// Whether the main-pass pipeline of a NIF surface may trace in a view with the RT effects'
/// bindings ([`MeshPipelineKey::NVF_RT_EFFECTS`]): the surfaces that read the bounce volume
/// ([`reads_rtgi_volume`]'s rule without its bit: opaque or alpha-tested world shapes, not
/// blended, added, refracting, first-person, Pip-Boy or landscape ones).
pub fn traces_rt_effects(surface: &NifSurfaceKey, mesh_key: MeshPipelineKey) -> bool {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    mesh_key.contains(MeshPipelineKey::NVF_RT_EFFECTS)
        && (blend == MeshPipelineKey::BLEND_OPAQUE || blend == MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE)
        && !(surface.refract || surface.first_person || surface.pipboy_screen || surface.add_linear || surface.depth_write || surface.terrain_layer)
}

/// The RT defs a NIF pipeline gets where [`traces_rt_effects`], in the main pass only (never a
/// prepass or a shadow pass, whose views have no such bindings and whose layouts are not the
/// mesh view's): [`RT_SPIKE_DEF`] where `spike`, else [`RT_SHADOWS_DEF`] where `shadows`.
pub fn rt_defs(surface: &NifSurfaceKey, mesh_key: MeshPipelineKey, prepass: bool, spike: bool, shadows: bool) -> &'static [&'static str] {
    if prepass || !traces_rt_effects(surface, mesh_key) {
        &[]
    } else if spike {
        &[RT_SPIKE_DEF]
    } else if shadows {
        &[RT_SHADOWS_DEF]
    } else {
        &[]
    }
}

/// Give a pipeline its RT defs ([`rt_defs`]); none while the spike and the shadows are off
/// ([`rt_spike`], [`rt_shadows`]).
fn rt_effects_opt_in(descriptor: &mut RenderPipelineDescriptor, surface: &NifSurfaceKey, mesh_key: MeshPipelineKey) {
    let prepass = descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"));
    let defs = rt_defs(surface, mesh_key, prepass, rt_spike(), rt_shadows());
    if let (false, Some(fragment)) = (defs.is_empty(), descriptor.fragment.as_mut()) {
        fragment.shader_defs.extend(defs.iter().map(|d| ShaderDefVal::from(*d)));
        // Not under Physical lighting: the contact terms live in the display hook's light
        // (nvforever rtgi_volume.wesl `nvf_rtgi_light`), which the physical light loop does not call.
        if defs.contains(&RT_SHADOWS_DEF) && reads_rtgi_volume(surface, mesh_key) && !crate::authored::physical_pbr() {
            if let Some((true, half, ao)) = RT_BOUNCE_CONTACT.get().copied() {
                fragment.shader_defs.push(RT_BOUNCE_CONTACT_DEF.into());
                if half {
                    fragment.shader_defs.push(RT_HALF_CONTACT_DEF.into());
                    if ao != ContactAo::Stack && fragment.shader_defs.contains(&AMBIENT_OCCLUSION_DEF.into()) {
                        fragment.shader_defs.push(RT_CONTACT_AO_DEF.into());
                        if ao == ContactAo::Darker {
                            fragment.shader_defs.push(RT_CONTACT_DARKER_DEF.into());
                        }
                    }
                }
            }
        }
    }
}

/// Take the RT defs ([`rt_defs`]) from a pipeline again (the mesh terrain blend's, as
/// [`rtgi_volume_opt_out`]).
pub(crate) fn rt_effects_opt_out(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = descriptor.fragment.as_mut() {
        let defs = [RT_SPIKE_DEF, RT_SHADOWS_DEF, RT_BOUNCE_CONTACT_DEF, RT_HALF_CONTACT_DEF, RT_CONTACT_AO_DEF, RT_CONTACT_DARKER_DEF].map(ShaderDefVal::from);
        fragment.shader_defs.retain(|d| !defs.contains(d));
    }
}

/// The main-pass shader def under which nif_material.wesl drops blended fragments that would
/// leave the frame exactly as it is (module notes, "Blended fragments that draw nothing")
/// [design, #6502].
pub const BLENDED_DEF: &str = "NVF_BLENDED";

/// Whether a pipeline takes [`BLENDED_DEF`]: the main pass (not a prepass or shadow pass) of
/// a blended, added or multiplied mesh (the key's blend bits neither opaque nor alpha to
/// coverage), and only where a fragment's colour is all it writes: no depth (a blended
/// [`NifSurface::depth_write`] shape, hair, writes it), no alpha to coverage, no stencil.
/// Told by the key and the pipeline as built, so no key bit or view binding of its own.
fn blended_discard_applies(descriptor: &RenderPipelineDescriptor, mesh_key: MeshPipelineKey) -> bool {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    blend != MeshPipelineKey::BLEND_OPAQUE
        && blend != MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE
        && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
        && !descriptor.multisample.alpha_to_coverage_enabled
        && descriptor.depth_stencil.as_ref().is_none_or(|d| d.depth_write_enabled != Some(true) && !d.stencil.is_enabled())
}

/// The main pass's shader def by which every lit alpha-blended shape that
/// [`lit_blend_display_applies`] admits has its colour scaled as an unlit one's is
/// ([`blend_colour_scale`]), so its blend puts about what the game's display-value blend
/// puts [hypothesis, docs/spec-notes/nif.md §6 "Alpha blend of lit glass", #5910]. Not
/// glass alone: decals, cobwebs and any other lit SRC_ALPHA / INV_SRC_ALPHA shape take it
/// too; only the Prospector Saloon's glasses were looked at in frames. Only with the
/// original's lighting order (not under Physical lighting).
pub const LIT_BLEND_DISPLAY_DEF: &str = "NVF_LIT_BLEND_DISPLAY";

/// Whether a pipeline takes [`LIT_BLEND_DISPLAY_DEF`]: the main pass of a plain alpha blend
/// (SRC_ALPHA / INV_SRC_ALPHA; not premultiplied window glass, additive or multiplied
/// shapes), not under Physical lighting (`physical`), and not hair (its edges keep their
/// look, nif.md §6 "Hair"), a landscape layer (its alpha is the painted opacity of one
/// texture over another, not glass) or the Pip-Boy screen. Whether the shape is lit is
/// read in the shader (an unlit one is scaled there already).
fn lit_blend_display_applies(descriptor: &RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: &NifSurfaceKey, physical: bool) -> bool {
    mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_ALPHA
        && !physical
        && !key.hair
        && !key.terrain_layer
        && !key.pipboy_screen
        && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
}

/// Give a pipeline [`BLENDED_DEF`] where [`blended_discard_applies`]. Call last in
/// `specialize`, after everything that turns on depth writes or alpha to coverage.
fn blended_discard(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey) {
    if !blended_discard_applies(descriptor, mesh_key) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        push_shader_def_once(&mut fragment.shader_defs, &ShaderDefVal::from(BLENDED_DEF));
    }
}

/// Take [`RTGI_VOLUME_DEF`] from a pipeline again (the mesh terrain blend's, whose surface is
/// partly the landscape's: nif_surface_blend.rs).
pub(crate) fn rtgi_volume_opt_out(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|d| *d != ShaderDefVal::from(RTGI_VOLUME_DEF));
    }
}

/// The extension part: the falloff parameters, the alpha cut, the decal switch and the
/// fragment shader.
///
/// Bindless where the device allows it, as `StandardMaterial` is (module docs,
/// "Bindless"): the values go to one array for all NIF materials ([`NifSurfaceUniform`],
/// binding 101, index 50 of the extension's index table at binding 100) and the textures
/// to Bevy's shared texture arrays, so shapes of different materials are drawn in one
/// batch. Without bindless the values are a uniform at binding 50 and the textures at 51
/// to 56, Bevy's numbering for extensions.
///
/// Outside macOS and iOS, a slab holds at most 512 resources (Bevy's default is 2,048): a slab is
/// sent to the GPU whole when any material in it changes, and animated or hour-driven
/// materials change every frame, more of them at night; with the smaller slabs the render
/// graph took 30-40 % less time and the material writes about half, on two-lap tours with
/// the owner's settings (docs/design/streaming-hitches.md §3.1) [observed 2026-10-28].
/// On macOS and iOS, use Bevy's default so the allocator and the base material's
/// shared binding arrays use the same limit.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(50, NifSurfaceUniform, binding_array(101))]
#[cfg_attr(apple_metal, bindless(index_table(range(50..57), binding(100))))]
#[cfg_attr(not(apple_metal), bindless(limit(512), index_table(range(50..57), binding(100))))]
#[bind_group_data(NifSurfaceKey)]
pub struct NifSurface {
    /// Start angle, stop angle (cosines), start opacity, stop opacity; constant opacity 1
    /// when the shape has no falloff ([`Falloff::NONE`]).
    pub falloff: Vec4,
    /// Fragments whose alpha is below this are not drawn: the alpha test of a shape that
    /// is drawn blended (`nif_spawn::blend_cut`); 0 on every other shape, which drops
    /// nothing.
    pub alpha_cut: f32,
    /// 1 for an additive shape whose source factor is ONE (NiAlphaProperty ONE / ONE): its
    /// colour is added whole, whatever its alpha [documented: nif.xml AlphaFlags, source
    /// blend mode 0 ONE]; the view-angle falloff still fades it [hypothesis]. 0 for every
    /// other shape (an additive SRC_ALPHA / ONE shape adds colour × alpha, [`add_display`]).
    pub add_whole: f32,
    /// The refraction strength of a refracting shape as the model stores or keys it (module
    /// notes, "Refraction"): × [`REFRACTION_SCREEN`] the screen shift per unit of its
    /// view-space normal, in screen UV; 0 for every other shape.
    pub refraction: f32,
    /// Seconds for the normal map of a refracting shape to scroll once up its texture,
    /// negative for down (module notes, "Fire refraction"); 0: it does not move.
    pub fire_period: f32,
    /// Unlit emissive rules: x 1 skips the image-space scale; y holds each light channel
    /// to that value on the soft path (0: no hold); z 1: the vertex colours are display
    /// values, made linear per fragment (`nif_spawn::unlit_vertex_colors`); w 1 marks a lit
    /// material shaded from an authored set (`crate::authored::AUTHORED_MARK`, #2981), 0
    /// otherwise.
    /// Zero keeps the default [hypothesis, nif.md §6 "Unlit shapes that are pictures, and
    /// cut-out signs"].
    pub emissive_rule: Vec4,
    /// The shape refracts (module notes, "Refraction").
    pub refract: bool,
    /// The shape lies on another surface (a decal shader flag is set): drawn with
    /// [`decal_bias`].
    pub decal: bool,
    /// An alpha-tested shape whose edges stay hard ([`soft_edges`] is not applied).
    pub hard_edges: bool,
    /// The shape's sun shadows are those of the shade light (module docs, "Shade light"),
    /// where the view has one.
    pub shade_light: bool,
    /// A blended shape that writes depth in the main pass (module notes, "Depth of blended
    /// hair"); its [`alpha_cut`](Self::alpha_cut) keeps faint fragments out of the depth.
    pub depth_write: bool,
    /// A first-person shape (the arms and weapon in view, the flash at their muzzle):
    /// drawn with its depth squeezed in front of the world (module notes, "First-person
    /// depth").
    pub first_person: bool,
    /// An additive shape that adds its colour in linear light, not by [`add_display`]: the
    /// Pip-Boy's glare over the menus (nvforever `pipboy_arm.rs`), which has to stay on the
    /// arms' squeezed depth, so Bevy's own unlit additive material cannot draw it [design].
    pub add_linear: bool,
    /// The Pip-Boy's screen (nvforever `pipboy_arm.rs`): red stops at a ceiling after the
    /// tint, so the scanlines dim green and blue and leave bright red where it is, and its
    /// pixels are marked in alpha so the image-space grade leaves them alone
    /// (`imagespace.wesl`, `SCREEN_MARK`).
    pub pipboy_screen: bool,
    /// The Pip-Boy's screen picture as it is now ([`pipboy_screen`](Self::pipboy_screen)
    /// only; nvf-play `pipboy/transition.rs` `ScreenLook`, put on by nvforever
    /// `pipboy_arm.rs`): x how far the picture is rolled up, as a share of the canvas's
    /// height (it wraps inside the canvas; 0 leaves it in place), y how much of the display
    /// values is washed away (the gain is 1 − y; negative brightens), z display value added
    /// (0–1), w the canvas's share of the texture's height. All zero leaves the picture as
    /// it is.
    pub pipboy_a: Vec4,
    /// The Pip-Boy's screen, the static part: x the softening's reach in the view's pixels
    /// (0 none), y the noise's reach in display values (0–1, triangular, new every frame; 0
    /// none), z the canvas's share of the texture's width (the taps are read inside the
    /// canvas, `pipboy_a`'s w its height); w unused.
    pub pipboy_b: Vec4,
    /// A blended shape that draws the same as a cut-out (`nif_spawn::blended_cutout`): its
    /// alpha is a texture's cut-out mask and nothing else. Where [`BlendedCutouts`] is on
    /// (FSR's temporal upscaling) it is drawn alpha-tested at this cut, so it has depth
    /// and motion and is not translucent to the upscaler; otherwise blended. CPU only.
    pub blended_cutout: Option<f32>,
    /// A blended shape whose solid texels may be drawn again as a cut-out, into the depth
    /// prepass (`nif_spawn::solid_core`, nvforever `solid_cores.rs`); `None` on every other
    /// shape. CPU only: nothing is drawn differently for it unless a core is made.
    pub solid_core: Option<SolidCoreSource>,
    /// Holes (module notes, "Holes"): x the value in alpha units (0–255) at and above
    /// which the holes texture's alpha leaves a hole, negative for none; y the width of
    /// the edge band below it; z 1 turns the test round (a hole where the alpha is
    /// below x, no band: an effect shader's overlay on an alpha-tested mesh, cut by the
    /// mesh's own texture), 0 otherwise; w unused.
    pub holes: Vec4,
    /// The colour of the holes' edge band (linear, alpha unused).
    pub holes_edge: Vec4,
    /// Soft intersections (module notes, "Soft intersections"): x the distance in game
    /// units over which the shape fades out towards the opaque surface behind it, 0 for
    /// none; y the shape's largest side in its own units ([`soft_distance`]'s extent),
    /// stored only for a billboard glow card whose scale no clip animates
    /// (`nif_spawn::billboard_glow_card`), 0 for every other shape; z the scale its model
    /// gives the shape, from the model's root, stored by the model loader where y is (0
    /// otherwise). With y and z the shader scales the fade by the reference's scale
    /// ([`placed_soft_distance`]); without them x is used as it is. w unused.
    pub soft: Vec4,
    /// The holes texture; `None` with no holes.
    #[texture(51)]
    #[sampler(52)]
    pub holes_texture: Option<Handle<Image>>,
    /// FaceGen tint (module notes, "FaceGen tint"): the colour offset in colour units
    /// (0–255 scale), one texel per `.egt` image texel, in the file's row order (first row
    /// at the texture's bottom); read with `textureLoad`, so it is not filtered. `None` on
    /// every shape but an NPC's face and skin.
    /// Read with `textureLoad` only, but declared filterable: Bevy's bindless texture
    /// arrays hold filterable textures, and the offsets are Rgba16Float, which is.
    #[texture(53)]
    pub facegen_offset: Option<Handle<Image>>,
    /// Drawn from both sides in every shadow map, lamps' included, whatever its culling
    /// elsewhere (every shape is in the sun's, [`shadow_both_sides`]): an actor's head, whose mesh is open at the eyes and the mouth
    /// and whose parts behind those openings cast no shadow (#5423). CPU only.
    pub shadow_both_sides: bool,
    /// World units per texture repeat of a landscape material (module notes, "Landscape
    /// anti-tiling"; set by nvforever `terrain.rs` only); 0 on every other shape.
    pub terrain_repeat: f32,
    /// Landscape anti-tiling on (a landscape material only, with a repeat above 0).
    pub anti_tiling: bool,
    /// Distant LOD terrain chunk material (`lod.rs`): enables world-space macro variation and
    /// biplanar cliff strata breakup under Physical lighting (`NVF_TERRAIN_MACRO`, #6176). CPU only.
    pub lod_terrain: bool,
    /// An authored set's metal gain (#2981, `crate::authored::AuthoredSet::metal_gain`; set by
    /// `crate::authored::apply`, 0 on every other material): in a view with a reflection
    /// cube the base colour a metal is lit with is lifted by it (nif_material.wesl
    /// `nvf_metal_base`). Reaches the shaders in the uniform's spare `terrain.y` lane.
    pub metal_gain: f32,
    /// The shape's material without an authored set (#2981, `crate::authored::LegacyLook`),
    /// kept for shapes that may take one, so a change of diffuse can apply the new one's set
    /// or go back; `None` for every other material. CPU only.
    pub legacy: Option<crate::authored::LegacyLook>,
    /// Path only until an external emissive track drives this actor shape.
    pub actor_clip_glow_path: Option<std::sync::Arc<str>>,
    /// The active track owns the emissive binding and clears it when the track ends.
    pub actor_clip_glow_image: Option<AssetId<Image>>,
    /// An authored height map (#2981 stage 4) is on the material: `crate::authored` put its
    /// depth map and parallax settings over the legacy look's (`apply_height`), and takes
    /// them off only while this is set. Tracked explicitly, not by comparing handles, so a
    /// baseline depth map of the game's own (#2979) would never be mistaken for one. CPU only.
    pub height_overlay: bool,
    /// Environment map (`nif_spawn::shape_env`, `env_map::env_uniforms`;
    /// docs/spec-notes/nif.md §6 "Window glass and environment maps", "Environment maps on
    /// other shapes"): x the scale of the reflection (0: none), y how the mask is read
    /// (`env_map::MaskMode`: 0 none, 1 [`env_mask`](Self::env_mask)'s red channel, 2 the
    /// alpha of [`env_mask`](Self::env_mask), which then holds the game's own normal map),
    /// z and w the camera distances over which it fades out (both 0:
    /// no fade). The reflection, the cube read in the reflected view direction × the scale
    /// × the mask × the fade, is added to the lit colour; on a premultiplied shape (a
    /// blended window shape that reflects) after the colour is multiplied by its alpha, on
    /// a blended one it is weighted by the alpha like the rest of the colour
    /// [hypothesis, the notes above].
    pub env: Vec4,
    /// How the environment map is read (`env_map::env_uniforms`): x the cube orientation
    /// (`env_map::Axes`, 0 #2669's lookup), y 1 when the reflection is scaled by the light
    /// the fragment receives (a debug switch's stand-in), 2 by the scene light, z 1 for a
    /// window shape (the Window_Environment_Mapping flag), w 1 on a shape with an
    /// environment map read at the shading normal, 2 at the vertex normal (`env_map::EnvNormal`; a premultiplied one is premultiplied by it even where the
    /// reflection has faded out). All zero without an environment map.
    pub env_how: Vec4,
    /// The environment cube (texture-set slot 4), loaded as a cube map
    /// (`texture::dds_cube_image`); `None` without an environment map.
    #[texture(54, dimension = "cube")]
    #[sampler(55)]
    pub env_cube: Option<Handle<Image>>,
    /// The environment mask (texture-set slot 5); `None` when the set has none.
    #[texture(56)]
    pub env_mask: Option<Handle<Image>>,
    /// The shape uses the game's skin shader (`fnv_pbr::shape::SHADER_SKIN`). CPU only; enables
    /// `NVF_SKIN_SSS` when `NVF_SSS=1`.
    pub skin: bool,
    /// The shape is placed NIF foliage (`nif_spawn::is_foliage_shape`). CPU only;
    /// enables `NVF_FOLIAGE_SSS` when `NVF_SSS=1` and foliage shadow thickening.
    pub foliage: bool,
    /// The shape is an eye (`nif_spawn::is_eye_shape`). CPU only; enables `NVF_EYE` (iris
    /// depth and limbal ring, nif_material.wesl) when `NVF_SSS=1`.
    pub eye: bool,
    /// The shape uses the hair shader (BSShaderFlags bit 18: hair, beards, brows). CPU
    /// only; enables `NVF_HAIR` (the strand BSDF, nvforever sss.wesl) when `NVF_SSS=1`
    /// with physical PBR.
    pub hair: bool,
    /// Un-authored vanilla outfit material class (`nif_spawn::classify_outfit_shape`: 0 none,
    /// 1 leather, 2 cloth, 3 metal), packed into `NifSurfaceUniform.terrain.z` and enabling
    /// `NVF_OUTFIT` under physical PBR.
    pub outfit_kind: f32,
    /// True for body/hand skin shapes (`nif_spawn::is_body_skin_shape`), packed into
    /// `NifSurfaceUniform.terrain.w` so body skin keeps anatomical muscle relief and grain.
    pub skin_body: bool,
    /// Coarse world/weapon procedural PBR material class (`nif_spawn::classify_world_material`:
    /// 0 default, 1 bare metal/weapons/robots, 2 painted/weathered metal & vehicles, 3 wood,
    /// 4 stone/brick/concrete/asphalt/plaster, 5 ceramic/plastic/rubber), packed into the
    /// unused `NifSurfaceUniform.soft.w` lane (never colliding with `terrain.z` / `outfit_kind`
    /// or `soft.y` billboard extent).
    pub world_mat_class: f32,
}

/// What a blended shape's solid core ([`NifSurface::solid_core`]) is made from: its base
/// texture as the shape names it (its alpha decides whether there is a core) and the image it
/// loaded as. A copy of the material that draws another image (a texture swap) keeps these and
/// so is told apart from a material the texture path describes.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct SolidCoreSource {
    pub texture: String,
    pub image: AssetId<Image>,
    /// The material's alpha outline was seen changing (nvforever solid_cores.rs, which marks it when
    /// it stops following).
    pub animated: bool,
}

/// The values of a [`NifSurface`] the shaders read (`nif_surface_bindings.wesl`, shared
/// by nif_material.wesl and nif_prepass.wesl: the same fields in the same order).
#[derive(Clone, Default, ShaderType)]
pub struct NifSurfaceUniform {
    pub falloff: Vec4,
    pub alpha_cut: f32,
    pub add_whole: f32,
    pub refraction: f32,
    pub fire_period: f32,
    /// The image-space bypass and plain path of [`NifSurface::emissive_rule`].
    pub emissive_rule: Vec4,
    pub holes: Vec4,
    pub holes_edge: Vec4,
    pub soft: Vec4,
    /// [`NifSurface::pipboy_a`], [`NifSurface::pipboy_b`].
    pub pipboy_a: Vec4,
    pub pipboy_b: Vec4,
    /// x [`NifSurface::terrain_repeat`] (0 when it cannot place anti-tiled reads); y
    /// [`NifSurface::metal_gain`] (#2981; read only by the opted-in main pass of a view with
    /// a reflection cube, on authored materials); z [`NifSurface::outfit_kind`]; w
    /// [`NifSurface::skin_body`] (1 body skin, 0 head/other).
    pub terrain: Vec4,
    /// [`NifSurface::env`], [`NifSurface::env_how`].
    pub env: Vec4,
    pub env_how: Vec4,
}

/// Screen UV of shift per unit of refraction strength and of view-space tilt
/// [hypothesis, docs/spec-notes/refraction.md §6]. The models store strengths from 0.015
/// (the Ghoul body glow) to 1.0 (the HELIOS One beam, the displacer impact); read as screen
/// UV whole, 1.0 would move the picture by a screen width and the Incinerator's burst (keyed
/// to 0.156) drew a plain lens-like dome over the flames (owner, 2026-10-25).
pub const REFRACTION_SCREEN: f32 = 0.1;

impl From<&NifSurface> for NifSurfaceUniform {
    fn from(s: &NifSurface) -> Self {
        NifSurfaceUniform { falloff: s.falloff, alpha_cut: s.alpha_cut, add_whole: s.add_whole, refraction: s.refraction * REFRACTION_SCREEN, fire_period: s.fire_period, emissive_rule: s.emissive_rule, holes: s.holes, holes_edge: s.holes_edge, soft: s.soft.with_w(s.world_mat_class), pipboy_a: s.pipboy_a, pipboy_b: s.pipboy_b, terrain: Vec4::new(if crate::terrain_sampling::repeat_valid(s.terrain_repeat) { s.terrain_repeat } else { 0.0 }, s.metal_gain, s.outfit_kind, if s.skin_body { 1.0 } else { 0.0 }), env: s.env, env_how: s.env_how }
    }
}

/// Game units over which a soft-intersecting shape fades out towards the surface behind
/// it (module notes, "Soft intersections") [engineering choice, judged on the Strip's
/// lamp beams against the owner's game frame].
pub const SOFT_DISTANCE: f32 = 160.0;

/// Share of a shape's size (the largest side of its box) that its soft intersection may
/// span: a glow card a few dozen units across around a lantern's glass (Dead Money's
/// `nvdlc01_sconceon.nif`, 58 units) faded over 160 units was a dim card with a visible
/// seam where it meets the glass, while the original's glow is seamless [engineering
/// choice, owner's frame of the lantern; nif.md §6 "Soft intersections"].
pub const SOFT_SIZE_SHARE: f32 = 0.25;

/// The fade distance of a soft-intersecting shape whose largest side is `extent` units:
/// [`SOFT_DISTANCE`], or [`SOFT_SIZE_SHARE`] of the shape when that is less. A shape of
/// unknown size (extent 0) keeps [`SOFT_DISTANCE`].
pub fn soft_distance(extent: f32) -> f32 {
    if extent <= 0.0 {
        return SOFT_DISTANCE;
    }
    (extent * SOFT_SIZE_SHARE).clamp(1.0, SOFT_DISTANCE)
}

/// How far the scale a shape is drawn at may be from the scale its model gives it and
/// still count as the same: within it the stored distance is used as it is, so a world
/// reference placed at scale 1 keeps its fade distance exactly, whatever the rounding of
/// its transforms on the way to the shader.
pub const SOFT_SCALE_SAME: f32 = 1e-3;

/// How far a drawn shape's shortest axis may fall short of its longest and the drawn
/// scale still count as uniform: a shape stretched along one axis (a beam, scaled to its
/// length by nvforever shot_fx.rs) keeps its model-size fade distance [design, #8385].
pub const SOFT_SCALE_UNIFORM: f32 = 0.01;

/// The fade distance of a soft shape drawn with the upper 3x3 `m` of its world transform
/// (the reference's scale times what its model gives it): [`soft_distance`] of its own
/// largest side (`soft.y`, in the shape's own units) times the largest axis over the
/// model's own scale of the shape (`soft.z`), that is its own side times the reference's
/// scale. Node scales inside the model stay out (a 64-unit card under a node of scale 0.5,
/// placed at scale 1, fades over 16, not 8). A card placed at 0.2 fades over a fifth of
/// the distance it has at scale 1 (#8385: the model's own size gave a lantern's halo a
/// fade longer than the halo is tall as placed).
///
/// Only a billboard glow card stores a side (`nif_spawn::billboard_glow_card`: a shape
/// under a billboard node, whether or not the path that draws it turns the node), and the
/// model loader stores `soft.z` only beside it; every other soft shape keeps `soft.x` at
/// every scale [design: following the placed size for all shapes changed the look of
/// scaled light rays, left for a change of its own]. A card keeps `soft.x` too, the
/// model-size distance dimmer effect cards (up to white) already have, when the shader
/// cannot take its drawn scale for a reference's [design]:
/// - no side is stored when the model's own clips or free-running controllers scale the
///   shape, a node above it or the root (any scale channel on the root, a pose equal to
///   the stored scale included: the pose replaces the reference's transform), or when the
///   shape is skinned (its joints move it; model.rs `clip_scales_node`,
///   `Props::scale_animated`, `Props::skinned`);
/// - drawn with axes that differ by more than [`SOFT_SCALE_UNIFORM`] (stretched: a beam),
///   or with a volume (|det m|) short of the longest axis cubed by more than three times
///   that (sheared: a turned card under a node stretched along one axis can have three
///   equal axes);
/// - drawn within [`SOFT_SCALE_SAME`] of its model's scale (a world reference at scale 1).
///
/// A mirrored uniform scale (a negative determinant) counts as uniform: the volume test
/// takes its size.
///
/// What the check does not see acts like a reference's scale, so the fade follows the
/// drawn size, held to 1..[`SOFT_DISTANCE`]: a scale applied from outside the model's own
/// clips, to the whole drawn model or to a node of it. That is an animation from a separate file played on the
/// model, a script's node scale (nvforever nif_mirror.rs), the root node's own transform
/// where a path draws `model.root * s.transform` with a depth prepass (object LOD,
/// lod.rs; the debris and gore pieces, dismember.rs), and attachment and holder paths
/// that place the model under a scaled node or bone (anim_objects.rs, a creature's parts
/// on a bone in actors.rs, codemod_anim.rs, nif_attachments.rs, the grass-fire holder
/// that grows its flames in grass_fire_fx.rs). No placed fade there: weapons
/// (weapons.rs) and other actor parts, whose materials (actor.rs) never mark a billboard;
/// the dialogue Pip-Boy (dialogue_pipboy.rs) clears `soft`; the terminal, roulette and
/// scope overlay cameras have no depth prepass, so only the near fade runs there (the
/// scope's lens camera has one, but draws the world's references).
///
/// The shader's `placed_soft_distance` (nif_material.wesl) is this rule, computed in the
/// same order (the axes, the volume, the uniform test, the model scale's floor, the clamp,
/// then the choice), so the two agree at every scale, 0 included.
pub fn placed_soft_distance(soft: Vec4, m: Mat3) -> f32 {
    let axes = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    let scale = axes.x.max(axes.y.max(axes.z));
    let volume = m.determinant().abs();
    let uniform = axes.x.min(axes.y.min(axes.z)) >= scale * (1.0 - SOFT_SCALE_UNIFORM) && volume >= scale * scale * scale * (1.0 - 3.0 * SOFT_SCALE_UNIFORM);
    let ratio = scale / soft.z.max(1e-6);
    let placed = (soft.y * ratio * SOFT_SIZE_SHARE).clamp(1.0, SOFT_DISTANCE);
    if soft.x > 0.0 && soft.y > 0.0 && soft.z > 0.0 && uniform && (ratio - 1.0).abs() > SOFT_SCALE_SAME {
        placed
    } else {
        soft.x
    }
}

/// The largest scale of a transform's axes: the shader's measure of a drawn shape's scale
/// (`placed_soft_distance` in nif_material.wesl), and so the model's own scale of a shape
/// that [`NifSurface::soft`]'s z stores.
pub fn largest_axis_scale(t: &bevy::math::Affine3A) -> f32 {
    t.matrix3.x_axis.length().max(t.matrix3.y_axis.length()).max(t.matrix3.z_axis.length())
}

/// Whether a shape of this alpha mode fades out where it meets the surface behind it
/// (module notes, "Soft intersections"): unlit, added or blended (not multiplied: those
/// darken what they lie on), and not refracting. Shapes with the decal flags are
/// included: a decal laid on a surface lies along it and is not faded, while Dead Money's
/// lantern glow (three crossed discs through the glass, decal flags set) must fade where
/// it comes out of a pane, or the pane shows a hard seam (nif.md §6 "Soft intersections
/// of small shapes"). Not burning shapes either (`nif_spawn::burns`: emissive colour ×
/// multiplier over 1 in its brightest channel: neon tubes and glowing signs mounted on a
/// building): Gomorrah's porch tube (`OverHangGlow`, × 15) is tilted 45° a few units off
/// the fascia and faded almost to nothing, where the original burns it bright with a halo
/// (owner's frames 2026-10-25, nif.md §6 "Soft intersections"). A billboard glow card (a
/// card under a billboard node, over white and up to twice white,
/// `nif_spawn::billboard_glow_card`) is not burning and fades (#8385).
pub fn soft_intersections(alpha_mode: AlphaMode, unlit: bool, refracts: bool, burning: bool) -> bool {
    unlit && !refracts && !burning && matches!(alpha_mode, AlphaMode::Add | AlphaMode::Blend | AlphaMode::Premultiplied)
}

/// [`NifSurface::holes`] of a shape with no holes.
pub const NO_HOLES: Vec4 = Vec4::new(-1.0, 0.0, 0.0, 0.0);

impl Default for NifSurface {
    fn default() -> Self {
        NifSurface {
            falloff: Falloff::NONE.params,
            alpha_cut: 0.0,
            add_whole: 0.0,
            refraction: 0.0,
            fire_period: 0.0,
            emissive_rule: Vec4::ZERO,
            refract: false,
            decal: false,
            hard_edges: false,
            shade_light: false,
            depth_write: false,
            first_person: false,
            add_linear: false,
            pipboy_screen: false,
            pipboy_a: Vec4::ZERO,
            pipboy_b: Vec4::ZERO,
            blended_cutout: None,
            solid_core: None,
            holes: NO_HOLES,
            holes_edge: Vec4::ONE,
            soft: Vec4::ZERO,
            holes_texture: None,
            facegen_offset: None,
            shadow_both_sides: false,
            terrain_repeat: 0.0,
            anti_tiling: false,
            lod_terrain: false,
            metal_gain: 0.0,
            legacy: None,
            actor_clip_glow_path: None,
            actor_clip_glow_image: None,
            height_overlay: false,
            env: Vec4::ZERO,
            env_how: Vec4::ZERO,
            env_cube: None,
            env_mask: None,
            skin: false,
            foliage: false,
            eye: false,
            hair: false,
            outfit_kind: 0.0,
            skin_body: false,
            world_mat_class: 0.0,
        }
    }
}

/// The part of [`NifSurface`] that selects the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NifSurfaceKey {
    pub decal: bool,
    pub refract: bool,
    pub hard_edges: bool,
    pub shade_light: bool,
    /// The shape has a FaceGen offset ([`NifSurface::facegen_offset`]).
    pub facegen: bool,
    pub depth_write: bool,
    pub first_person: bool,
    pub add_linear: bool,
    pub pipboy_screen: bool,
    /// A landscape material with anti-tiling on and a repeat to place it with.
    pub anti_tiling: bool,
    /// A landscape material (a repeat to place it with): its blended texture layers lie on
    /// the surface the depth prepass holds and take the ambient occlusion
    /// ([`ambient_occlusion_opt_in`]).
    pub terrain_layer: bool,
    /// Distant LOD terrain chunk (`NifSurface::lod_terrain`, #6176).
    pub lod_terrain: bool,
    /// Skin surface (`NifSurface::skin` or `facegen_offset`).
    pub skin: bool,
    /// Foliage surface (`NifSurface::foliage`).
    pub foliage: bool,
    /// Eye surface (`NifSurface::eye`).
    pub eye: bool,
    /// Hair-shader surface (`NifSurface::hair`).
    pub hair: bool,
    /// Un-authored outfit material (`NifSurface::outfit_kind > 0.5`).
    pub outfit: bool,
    /// The shape fades where it meets the surface behind it ([`NifSurface::soft`] x above 0):
    /// `specialize` adds `NVF_SOFT_FADE` to its main pass, the only pipelines that read the
    /// prepass depth for it (#2868: every other opaque and cut-out pixel paid for the read).
    pub soft: bool,
    /// The window shows HDR output ([`hdr_output`]) when the material was prepared: `specialize`
    /// adds `NVF_HDR`. A live switch makes [`respecialize_on_hdr_switch`] prepare every material again.
    pub hdr: bool,
    /// Not culled in the shadow maps ([`NifSurface::shadow_both_sides`]).
    pub shadow_both_sides: bool,
}

impl From<&NifSurface> for NifSurfaceKey {
    fn from(surface: &NifSurface) -> Self {
        Self::with_hdr(surface, hdr_output())
    }
}

impl NifSurfaceKey {
    /// The key for `surface` with the output's HDR state given.
    fn with_hdr(surface: &NifSurface, hdr: bool) -> Self {
        NifSurfaceKey {
            decal: surface.decal,
            refract: surface.refract,
            hard_edges: surface.hard_edges,
            shade_light: surface.shade_light,
            facegen: surface.facegen_offset.is_some(),
            depth_write: surface.depth_write,
            first_person: surface.first_person,
            add_linear: surface.add_linear,
            pipboy_screen: surface.pipboy_screen,
            anti_tiling: surface.anti_tiling && crate::terrain_sampling::repeat_valid(surface.terrain_repeat),
            terrain_layer: crate::terrain_sampling::repeat_valid(surface.terrain_repeat),
            lod_terrain: surface.lod_terrain,
            skin: surface.skin || surface.facegen_offset.is_some(),
            foliage: surface.foliage,
            eye: surface.eye,
            hair: surface.hair,
            outfit: surface.outfit_kind > 0.5,
            soft: surface.soft.x > 0.0,
            hdr,
            shadow_both_sides: surface.shadow_both_sides,
        }
    }
}

/// The main-pass fragment definition of a landscape material (module notes, "Landscape
/// layers"). The blended layers are in no prepass and cast no shadows; an opaque base is
/// opaque in both whatever its texture's alpha.
fn terrain_layer_def(descriptor: &mut RenderPipelineDescriptor) {
    if descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push("TERRAIN_LAYER".into());
    }
}

impl MaterialExtension for NifSurface {
    fn fragment_shader() -> ShaderRef {
        "embedded://nvf_assets/nif_material.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://nvf_assets/nif_material.wesl".into()
    }

    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        nif_prepass(descriptor, key.mesh_key);
        shadow_both_sides(descriptor, key.mesh_key, key.bind_group_data.shadow_both_sides);
        // HDR output (nvforever hdr.rs): hot light keeps the strength it emits above white.
        if key.bind_group_data.hdr {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("NVF_HDR".into());
            }
        }
        if key.bind_group_data.soft && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("NVF_SOFT_FADE".into());
            }
        }
        if key.bind_group_data.first_person {
            first_person_depth(descriptor, key.mesh_key);
        }
        if !key.bind_group_data.hard_edges {
            // A first-person shape writes its own depth in both passes (below), a
            // refracting one is in no prepass: the edge stays the main pass's.
            if key.bind_group_data.first_person || key.bind_group_data.refract || !prepass_coverage(descriptor, key.mesh_key, NIF_PREPASS_SHADER, None) {
                alpha_to_coverage_edges(descriptor, key.mesh_key);
            }
        }
        if key.bind_group_data.shade_light && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("SHADE_LIGHT".into());
            }
        }
        if key.bind_group_data.facegen && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("FACEGEN_TINT".into());
            }
        }
        if key.bind_group_data.add_linear && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("ADD_LINEAR".into());
            }
        }
        add_display_aid_def(descriptor, key.mesh_key, add_display_aid());
        if key.bind_group_data.pipboy_screen && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("PIPBOY_SCREEN".into());
            }
        }
        if key.bind_group_data.anti_tiling {
            crate::terrain_sampling::anti_tiling_defs(descriptor, true);
        }
        if key.bind_group_data.terrain_layer {
            terrain_layer_def(descriptor);
        }
        // The ambient occlusion in the lighting (module notes of nvforever ssao_lighting.rs):
        // a refracting shape is in no prepass, so the texels under it are the surface behind;
        // the landscape's blended layers and surface decals lie on the prepass's surface.
        // Blended depth-writing shapes (hair, cut-outs) stay out because Bevy leaves blended
        // draws out of the depth prepass.
        apply_ambient_occlusion_policy(descriptor, &key.bind_group_data, key.mesh_key);
        rtgi_volume_opt_in(descriptor, &key.bind_group_data, key.mesh_key);
        surface_weather_opt_in(descriptor);
        rt_effects_opt_in(descriptor, &key.bind_group_data, key.mesh_key);
        if key.bind_group_data.refract {
            refraction_pipeline(descriptor);
        } else if key.bind_group_data.depth_write && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
                depth_stencil.depth_write_enabled = Some(true);
            }
        }
        // A first-person shape writes its own depth, a refracting one is in no prepass.
        if !key.bind_group_data.first_person && !key.bind_group_data.refract {
            depth_equal(descriptor, key.mesh_key);
        }
        // A channel view of the authored materials' inputs (crate::authored::PbrView; off
        // unless NVF_PBR_VIEW is set at the start): the main pass's colour only.
        // The metallic debug switch (crate::authored::metallic_debug; off unless
        // NVF_PBR_METALLIC=1 at the start) likewise, except with reflections on, which retire
        // its "keep the metal share" rule, and the alpha-tested parallax switch
        // (crate::authored::parallax_mask; off unless NVF_PBR_PARALLAX_MASK=1): its main pass
        // tests an alpha-tested height-mapped shape's cut at the unshifted coordinates, as the
        // depth-only passes do, which need no def for it.
        // Reflections (crate::reflection_cube; the run's Reflections on authored materials,
        // fixed at the start): the opt-in to the view's environment map light, main pass only (bevy_pbr's
        // pbr_functions.wesl compiles its environment blocks under it with NVF_LIGHTS_DISPLAY), and the
        // view-dependent metallic in nif_material.wesl.
        let reflect = crate::reflection_cube::enabled();
        let metallic_def: &[&str] = if crate::authored::metallic_debug() && !reflect { &["NVF_PBR_METALLIC"] } else { &[] };
        let mask_def: &[&str] = if crate::authored::parallax_mask() { &[PARALLAX_MASK_DEF] } else { &[] };
        let reflect_def: &[&str] = if reflect { &[crate::reflection_cube::REFLECT_DEF] } else { &[] };
        // The metallic hold and the metal base lift, also under Physical lighting with
        // reflections off (METAL_DEF).
        let metal_def = metal_defs(reflect, crate::authored::physical_pbr());
        // Physical lighting (graphics-enhanced.md §3.25): the shade-light mix, the hot light,
        // the ambient highlight and the environment map's weight take their physical forms.
        let physical_def: &[&str] = if crate::authored::physical_pbr() { &["NVF_PHYSICAL_PBR"] } else { &[] };
        // Subsurface scattering (part 6 of #3828's split, graphics-enhanced.md §3.26): an eye
        // before skin (an eye may carry a FaceGen offset, which keys it as skin); hair's strand
        // shading only under Physical lighting too.
        let sss_def: &[&str] = if crate::authored::sss_enabled() {
            if key.bind_group_data.eye {
                &["NVF_EYE"]
            } else if key.bind_group_data.skin {
                &["NVF_SKIN_SSS"]
            } else if key.bind_group_data.hair && crate::authored::physical_pbr() {
                &["NVF_HAIR"]
            } else {
                &[]
            }
        } else {
            &[]
        };
        // G-buffer material classification (Phase G4a): when the surface buffer is active on this
        // view, always tag skin/hair/eye in `nvf_surface_1.a` (`FLAG_SKIN`/`FLAG_HAIR`/`FLAG_EYE`)
        // even if Physical lighting or legacy `NVF_SKIN_SSS` is off, keeping off-path shaders
        // byte-identical.
        let gbuf_class_def: &[&str] = if key.mesh_key.contains(MeshPipelineKey::NVF_SURFACE_BUFFER) {
            if key.bind_group_data.eye {
                &["NVF_GBUF_EYE"]
            } else if key.bind_group_data.skin {
                &["NVF_GBUF_SKIN"]
            } else if key.bind_group_data.hair {
                &["NVF_GBUF_HAIR"]
            } else {
                &[]
            }
        } else {
            &[]
        };
        // Outfits and armour without an authored set, by material class, under Physical lighting.
        let outfit_def: &[&str] = if crate::authored::physical_pbr()
            && key.bind_group_data.outfit
            && !key.bind_group_data.eye
            && !key.bind_group_data.skin
            && !key.bind_group_data.foliage
            && !key.bind_group_data.hair
        {
            &["NVF_OUTFIT"]
        } else {
            &[]
        };
        // World-space macro variation and biplanar cliff strata on loaded single-layer terrain
        // and distant LOD terrain chunks under Physical lighting (#6176).
        let terrain_macro_def: &[&str] = if crate::authored::physical_pbr()
            && (key.bind_group_data.terrain_layer || key.bind_group_data.lod_terrain)
        {
            &[crate::terrain_macro::TERRAIN_MACRO_DEF]
        } else {
            &[]
        };
        let view_defs = crate::authored::view().shader_defs();
        if !(view_defs.is_empty() && metallic_def.is_empty() && mask_def.is_empty() && reflect_def.is_empty() && metal_def.is_empty() && physical_def.is_empty() && sss_def.is_empty() && gbuf_class_def.is_empty() && outfit_def.is_empty() && terrain_macro_def.is_empty()) && !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE")) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.extend(view_defs.iter().chain(metallic_def).chain(mask_def).chain(reflect_def).chain(metal_def).chain(physical_def).chain(sss_def).chain(gbuf_class_def).chain(outfit_def).chain(terrain_macro_def).map(|d| ShaderDefVal::from(*d)));
            }
        }
        if skin_split_applies(crate::authored::screen_sss_enabled(), descriptor, key.mesh_key, &key.bind_group_data, view_defs.is_empty()) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                push_shader_def_once(&mut fragment.shader_defs, &ShaderDefVal::from(crate::authored::SKIN_SPLIT_DEF));
            }
        }
        // StandardMaterial has set the rasteriser's bias from the material's depth bias.
        if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
            depth_stencil.bias.constant = raster_bias(depth_stencil.bias.constant);
            if key.bind_group_data.decal {
                depth_stencil.bias = decal_bias(depth_stencil.bias);
            }
        }
        if lit_blend_display_applies(descriptor, key.mesh_key, &key.bind_group_data, crate::authored::physical_pbr()) {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                push_shader_def_once(&mut fragment.shader_defs, &ShaderDefVal::from(LIT_BLEND_DISPLAY_DEF));
                static NOTED: std::sync::Once = std::sync::Once::new();
                NOTED.call_once(|| info!("nif material: every lit alpha blend (glass and any other; not hair, landscape layers or the Pip-Boy screen) takes the display-value blend factor ({LIT_BLEND_DISPLAY_DEF}, #5910)"));
            }
        }
        // Last: it reads the depth write and alpha to coverage set above.
        blended_discard(descriptor, key.mesh_key);
        Ok(())
    }
}

/// The pipeline of a refracting shape (module notes, "Refraction"): in the main pass the
/// shader gets `REFRACT` and no depth is written; a depth-only pass (the shadow maps; Bevy
/// leaves such materials out of the view's prepass) passes no fragment.
fn refraction_pipeline(descriptor: &mut RenderPipelineDescriptor) {
    let prepass = descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"));
    if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
        depth_stencil.depth_write_enabled = Some(false);
        if prepass {
            depth_stencil.depth_compare = Some(CompareFunction::Never);
        }
    }
    if !prepass {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("REFRACT".into());
        }
    }
}

/// Sort-only part of the depth bias of blended meshes that are drawn before every other
/// blended mesh of the world ([`sort_first`]). Bevy sorts blended meshes by view distance
/// plus the material's depth bias, ascending, and draws them in that order
/// [documented: bevy_core_pipeline 0.19 Transparent3d]; the sky uses −1e6 (nvforever
/// `sky.rs`), so these come after the sky and before the rest.
pub const SORT_FIRST_BIAS: f32 = -5.0e5;

/// The material depth bias of a blended mesh that lies on an opaque surface and is drawn
/// before every other blended mesh, with `bias` as its bias in the depth buffer (terrain
/// texture layers). Blended meshes write no depth: one drawn before such a layer would be
/// painted over by it wherever the layer sorts as the nearer of the two.
pub fn sort_first(bias: f32) -> f32 {
    SORT_FIRST_BIAS + bias
}

/// Whether a blended mesh's transparent sort key (view distance plus material depth bias,
/// as Bevy sorts them) lies in the [`sort_first`] band: after the sky's −1e6 and before
/// every other blended mesh. Half the bias on either side leaves room for every view
/// distance in the loaded world; the same half marks the band in [`raster_bias`].
pub fn sorts_first(sort_key: f32) -> bool {
    sort_key > SORT_FIRST_BIAS * 1.5 && sort_key <= SORT_FIRST_BIAS / 2.0
}

/// The rasteriser's depth bias for a material depth bias: Bevy uses one number for the
/// draw order and for the depth buffer, so the sort-only part of [`sort_first`] is taken
/// out again.
pub fn raster_bias(constant: i32) -> i32 {
    if constant <= (SORT_FIRST_BIAS / 2.0) as i32 {
        constant - SORT_FIRST_BIAS as i32
    } else {
        constant
    }
}

/// Constant part of [`decal_bias`], in steps of the depth buffer at the shape's depth
/// (2⁻²³ of the depth value for the 32-bit float buffer). With depth = near / distance
/// that is at most 64 · 2⁻²³ ≈ 7.6e-6 of the distance to the camera: 0.008 units at
/// 1,000 units, far less than the 0.05 to 1 unit the decals are lifted off their surface.
pub const DECAL_BIAS: i32 = 64;

/// Slope part of [`decal_bias`]: one pixel's change of depth across the triangle, which
/// covers the difference between a decal and a surface triangulated differently.
pub const DECAL_SLOPE_BIAS: f32 = 1.0;

/// The rasteriser's depth bias for a shape with a decal shader flag, added to `bias`: a
/// small offset towards the camera (depth is reversed, so a positive bias is nearer), so
/// that the decal wins the depth test against the surface it lies on whichever is drawn
/// first [hypothesis, docs/spec-notes/nif.md §6 "Decal flags"]. Only the depth buffer is
/// concerned: the draw order of blended decals stays with their distance.
pub fn decal_bias(bias: DepthBiasState) -> DepthBiasState {
    DepthBiasState { constant: bias.constant + DECAL_BIAS, slope_scale: bias.slope_scale + DECAL_SLOPE_BIAS, clamp: bias.clamp }
}

pub type NifMaterial = ExtendedMaterial<StandardMaterial, NifSurface>;

/// [design, #2557] A mesh's temporary drawing override and its underlying material.
/// All material consumers resolve the plain source before reading, cloning or saving
/// a restoration handle; only the owner derives and disposes of the cloak copy.
#[derive(Component)]
pub struct MaterialOverride {
    pub source: Handle<NifMaterial>,
    pub copy: Handle<NifMaterial>,
}

/// [design, #2557] Resolve the underlying plain material only while the override is
/// worn. A replacement handle already belongs to the next plain material owner.
pub fn plain_material<'a>(current: &'a Handle<NifMaterial>, drawing: Option<&'a MaterialOverride>) -> &'a Handle<NifMaterial> {
    drawing.filter(|d| d.copy == *current).map_or(current, |d| &d.source)
}

/// On a mesh wearing an effect shader's holed copy of its material (nvforever
/// `effect_shaders.rs`, "Holes"): the material the copy was made from, and the copy. The copy
/// lives only while the play does (its holes animate, its height map is off) and `source` is
/// given back at the end; a swap, a script's material edit or a projected screen that changes
/// the mesh's own material meanwhile reads and replaces `source` ([`unholed`]), never the
/// copy, and the play then copies the new material [design, #5134]. Not a
/// [`MaterialOverride`]: a holed mesh is not cloaked.
#[derive(Component, Debug, Clone)]
pub struct HoledCopy {
    pub source: Handle<NifMaterial>,
    pub copy: Handle<NifMaterial>,
}

/// [design, #5134] The material beneath an effect shader's holed copy: `resolved` (a mesh's
/// plain or persistent material), or, when it is `holed`'s copy, the material it was made from.
pub fn unholed<'a>(resolved: &'a Handle<NifMaterial>, holed: Option<&'a HoledCopy>) -> &'a Handle<NifMaterial> {
    holed.filter(|h| h.copy == *resolved).map_or(resolved, |h| &h.source)
}

/// On a screen an extra camera projects onto (nvforever `extra_camera.rs`): the material the
/// unlit projected copy was made from, and the copy. A swap or a script's material edit
/// meanwhile replaces `source` ([`unprojected`]), and the camera projects the new one; the
/// screen gets `source` back when the camera lets go [design, #5134].
#[derive(Component, Debug, Clone)]
pub struct ProjectedCopy {
    pub source: Handle<NifMaterial>,
    pub copy: Handle<NifMaterial>,
}

/// [design, #5134] The material beneath an extra camera's projected copy, as [`unholed`].
pub fn unprojected<'a>(resolved: &'a Handle<NifMaterial>, projected: Option<&'a ProjectedCopy>) -> &'a Handle<NifMaterial> {
    projected.filter(|p| p.copy == *resolved).map_or(resolved, |p| &p.source)
}

/// A NIF material from its StandardMaterial part.
pub fn nif_material(base: StandardMaterial) -> NifMaterial {
    NifMaterial { base, extension: NifSurface::default() }
}

/// View-angle falloff as stored in BSShaderNoLightingProperty: start angle and stop
/// angle (cosines), start opacity and stop opacity [documented: nif.xml].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Falloff {
    pub params: Vec4,
}

impl Falloff {
    /// No falloff: opacity 1 at every angle.
    pub const NONE: Falloff = Falloff { params: Vec4::new(1.0, 0.0, 1.0, 1.0) };

    /// The falloff to draw for the stored fields, or `None` when it changes nothing or
    /// is degenerate. A start angle equal to the stop angle gives no range to interpolate
    /// over; 166 shapes store all four fields as 0 (e.g. the vertex-coloured quads of
    /// `offpitwall01.nif`), which read literally would hide them entirely [hypothesis: the
    /// game skips the falloff for an empty range]. Constant opacity 1 is no falloff.
    pub fn from_fields(start_angle: f32, stop_angle: f32, start_opacity: f32, stop_opacity: f32) -> Option<Falloff> {
        let p = Vec4::new(start_angle, stop_angle, start_opacity, stop_opacity);
        if !p.is_finite() || (start_angle - stop_angle).abs() < 1e-4 || (start_opacity == 1.0 && stop_opacity == 1.0) {
            return None;
        }
        Some(Falloff { params: p })
    }

    /// Opacity at the cosine `c` of the view angle: linear in the cosine between the
    /// start and stop angles, held beyond them (CPU mirror of nif_material.wesl).
    pub fn opacity(&self, c: f32) -> f32 {
        let p = self.params;
        let t = ((c - p.y) / (p.x - p.y)).clamp(0.0, 1.0);
        p.w + (p.z - p.w) * t
    }
}

/// Display gamma of [`multiply_factor`], [`display_emissive`] and [`add_display`]: a plain power law, so a
/// product of display values is the product of the linear values.
pub const MULTIPLY_GAMMA: f32 = 2.2;

/// The factor a multiply-blended shape (NiAlphaProperty source factor ZERO, destination
/// factor SRC_COLOR: result = destination × source colour [documented: nif.xml
/// AlphaFlags]) puts on what lies behind it, for the shape's lit colour and emissive
/// light, both linear (CPU mirror of nif_material.wesl).
///
/// The game's shader output is taken as texture × (light + emissive colour × emissive
/// multiplier) in display values, held to 0..1 when written to the frame [hypothesis,
/// docs/spec-notes/nif.md §6 "Multiply blend"]. So both parts are summed as display
/// values and the sum is limited: a multiply can only darken.
pub fn multiply_factor(lit: Vec3, emissive: Vec3) -> Vec3 {
    let display = lit.max(Vec3::ZERO).powf(1.0 / MULTIPLY_GAMMA) + emissive.max(Vec3::ZERO).powf(1.0 / MULTIPLY_GAMMA);
    display.clamp(Vec3::ZERO, Vec3::ONE).powf(MULTIPLY_GAMMA)
}

/// Whether a shape of this alpha mode forms its emissive light in display values, so
/// its stored emissive colour × multiplier is raised to the display gamma
/// ([`display_emissive`]): multiply-blended shapes (nif.md §6 "Multiply blend") and
/// additive ones (nif.md §6 "Additive blend").
pub fn emissive_in_display(alpha_mode: AlphaMode) -> bool {
    matches!(alpha_mode, AlphaMode::Multiply | AlphaMode::Add)
}

/// The linear emissive light of a shape whose light is formed in display values
/// ([`emissive_in_display`]), for a NiMaterialProperty emissive colour × multiplier
/// `value`: `value` raised to the display gamma. The shader multiplies it by the linear
/// texture colour, and [`multiply_factor`] or [`add_display`] take the product back to
/// display values, which gives texture (display) × `value`, the game's term
/// [hypothesis].
pub fn display_emissive(value: f32) -> f32 {
    value.max(0.0).powf(MULTIPLY_GAMMA)
}

/// The largest display value the sum of a frame and an additive shape reaches in
/// [`add_display`] [engineering choice: it keeps a shape of a very large emissive
/// multiplier (the Securitron's screen flash, 0.99 × 30) from adding thousands of times
/// white in the HDR view, while the Big MT's sky beams (display 1.5 at the core) pass
/// whole].
pub const ADD_DISPLAY_MAX: f32 = 2.0;

/// Whether the window shows HDR output (nvforever hdr.rs): its surface is fp16 scRGB.
/// It changes live (the row switches HDR with no restart: the surface is reconfigured on the
/// next frame), so it goes into [`NifSurfaceKey`] when a material is prepared, and
/// [`respecialize_on_hdr_switch`] prepares every material again when it changes.
pub(crate) fn hdr_output() -> bool {
    bevy::render::view::window::NVF_HDR_SURFACE_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// After a live HDR switch, marks every [`NifMaterial`] and blended-landscape material changed: Bevy prepares each again, its
/// key takes the new [`hdr_output`], and the pipelines are specialized with or without `NVF_HDR`.
fn respecialize_on_hdr_switch(mut seen: Local<bool>, mut materials: ResMut<Assets<NifMaterial>>, blends: Option<ResMut<Assets<crate::nif_surface_blend::NifBlendMaterial>>>) {
    let now = hdr_output();
    if now == *seen {
        return;
    }
    *seen = now;
    for _ in materials.iter_mut() {}
    if let Some(mut blends) = blends {
        for _ in blends.iter_mut() {}
    }
}

/// The linear light an additive shape (NiAlphaProperty destination factor ONE, drawn as
/// `AlphaMode::Add`) adds to a pixel whose opaque frame is `behind` (linear), for its
/// linear colour `colour` and its alpha `alpha` (1 for a ONE / ONE shape; CPU mirror of
/// nif_material.wesl).
///
/// The game adds colour × alpha to the frame's display values [hypothesis,
/// docs/spec-notes/nif.md §6 "Additive blend"]. Bevy adds linear light, so the shader
/// reads the frame behind the shape (Bevy's copy of the opaque frame, which
/// [`TransmissionAnchor`] keeps in every view), adds in display values and returns the
/// difference in linear light. The sum is held to [`ADD_DISPLAY_MAX`] (or the frame's
/// own value, if brighter).
///
/// Values that are no numbers (NaN, ±infinity) add nothing [design, #6248]: a channel of the
/// frame behind that is not finite gets nothing, and a colour channel or an alpha that is
/// not finite counts as 0. Unguarded, an infinite frame value gave `inf - inf` (NaN) and a
/// NaN one a result that depends on how the GPU's `max` treats NaN; a NaN pixel in the HDR
/// frame then spreads through the bloom's downsampled levels as screen-aligned blocks.
/// Finite inputs give exactly what they gave before.
pub fn add_display(colour: Vec3, alpha: f32, behind: Vec3) -> Vec3 {
    let finite = behind.is_finite_mask();
    let colour = Vec3::select(colour.is_finite_mask(), colour, Vec3::ZERO);
    let alpha = if alpha.is_finite() { alpha } else { 0.0 };
    let behind = Vec3::select(finite, behind, Vec3::ZERO).max(Vec3::ZERO);
    let shown = behind.powf(1.0 / MULTIPLY_GAMMA);
    let added = colour.max(Vec3::ZERO).powf(1.0 / MULTIPLY_GAMMA) * alpha.clamp(0.0, 1.0);
    let sum = (shown + added).min(shown.max(Vec3::splat(ADD_DISPLAY_MAX)));
    Vec3::select(finite, (sum.powf(MULTIPLY_GAMMA) - behind).max(Vec3::ZERO), Vec3::ZERO)
}

/// The developer aid that checks what additive shapes read of the frame behind them (#6248;
/// nvforever reads it through its `dev_aids::var`, so only in a build with the aids).
///
/// The display-value sum ([`add_display`]) is right only where the frame it reads (Bevy's
/// copy of the opaque frame, [`TransmissionAnchor`]) is the frame the shape is drawn over:
/// read from a copy that differs, a white beam adds per channel what that copy's values call
/// for, and over a copy brighter in red than the picture it draws as a red cone. `copy`
/// draws, where an additive shape would add, the copy itself in place of the frame: a copy
/// that matches leaves the shape invisible, and one that does not shows what it holds there.
/// `linear` adds every additive shape's colour in linear light without reading the copy (as
/// [`NifSurface::add_linear`] does for one shape), so a picture that comes right with it puts
/// the fault in the copy and not in the shape's own colour, alpha or soft fade.
pub const ADD_DISPLAY_ENV: &str = "NVF_ADD_DISPLAY";

/// What [`ADD_DISPLAY_ENV`] asks of additive shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddDisplayAid {
    /// The display-value sum over the copy ([`add_display`]): the game's look.
    #[default]
    Off,
    /// The colour added in linear light, the copy not read (`ADD_LINEAR`).
    Linear,
    /// The copy drawn in place of the frame (`NVF_ADD_SHOW_COPY`).
    Copy,
}

impl AddDisplayAid {
    /// The aid of the variable's text (`linear` or `copy`, any case; anything else: off).
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("linear") => Self::Linear,
            Some("copy") => Self::Copy,
            _ => Self::Off,
        }
    }

    /// The main-pass shader def it gives a premultiplied pipeline (the additive shapes'
    /// and the window panes'; the shader tells them apart by the material's flags).
    pub fn def(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Linear => Some("ADD_LINEAR"),
            Self::Copy => Some("NVF_ADD_SHOW_COPY"),
        }
    }
}

static ADD_DISPLAY_AID: std::sync::OnceLock<AddDisplayAid> = std::sync::OnceLock::new();

/// Fix the run's [`ADD_DISPLAY_ENV`] aid before the first NIF pipeline is specialized. Once
/// a run.
pub fn set_add_display_aid(aid: AddDisplayAid) {
    let _ = ADD_DISPLAY_AID.set(aid);
}

/// The run's [`ADD_DISPLAY_ENV`] aid ([`set_add_display_aid`]; off where nothing set it).
pub fn add_display_aid() -> AddDisplayAid {
    *ADD_DISPLAY_AID.get_or_init(AddDisplayAid::default)
}

/// Give a main-pass premultiplied pipeline the def of the run's [`AddDisplayAid`].
fn add_display_aid_def(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, aid: AddDisplayAid) {
    let Some(def) = aid.def() else { return };
    if mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) != MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA
        || descriptor.vertex.shader_defs.contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
    {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        push_shader_def_once(&mut fragment.shader_defs, &ShaderDefVal::from(def));
    }
}

/// The light an additive shape adds once fogged, from its colour through the view's fog
/// (`fogged`) and black through the same fog (`fogged_black`): their difference, never
/// below 0 (CPU mirror of nif_material.wesl).
///
/// Bevy's fogs are colour × k + a fog term that does not depend on the colour, so the
/// difference is colour × k: fog dims the added light and adds no fog colour of its own,
/// which the frame behind the shape already holds [hypothesis, docs/spec-notes/nif.md §6
/// "Fog on added light"]. Fogged as a surface, a texel of black (which adds nothing)
/// still added the fog colour: the Gomorrah Suites' wall sconces
/// (`clutter\neoclassical\neoclassicalsconce.nif`, `NeoclassicalSconce:9`, ONE / ONE,
/// no texture, vertex colour 0.34 at the bowl to black at the rim) were flat boards of
/// fog colour with hard edges on the wall (#2435).
pub fn fogged_addition(fogged: Vec3, fogged_black: Vec3) -> Vec3 {
    (fogged - fogged_black).max(Vec3::ZERO)
}

/// Power on the alpha in the colour term of unlit alpha-blended shapes
/// ([`blend_colour_scale`]; nif_material.wesl has the same number) [hypothesis, fitted:
/// docs/spec-notes/nif.md §6 "Alpha blend of unlit shapes"].
pub const BLEND_ALPHA_POWER: f32 = 1.5;

/// The factor on the colour of an unlit alpha-blended shape (smoke, mist, dust, every
/// particle system; NiAlphaProperty SRC_ALPHA / INV_SRC_ALPHA) of alpha `a` (CPU mirror
/// of nif_material.wesl).
///
/// The game blends colour × alpha + behind × (1 − alpha) in display values
/// [hypothesis, docs/spec-notes/nif.md §6 "Alpha blend of unlit shapes"]; Bevy does it
/// in linear light, where light smoke over a dark room shows about twice as bright
/// (owner's Bison Steve lobby screenshots, 2026-10-23). Scaled by √alpha, the colour
/// term becomes colour × alpha^[`BLEND_ALPHA_POWER`], fitted against the display-value
/// blend; the share of what lies behind is kept.
pub fn blend_colour_scale(a: f32) -> f32 {
    a.clamp(0.0, 1.0).sqrt()
}

pub struct NifMaterialPlugin;

impl Plugin for NifMaterialPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "nif_material.wesl");
        // WESL modules named by their embedded path, so the other shaders import them as
        // `nvf_assets::<file>` (Bevy 0.20 takes the import path from it).
        load_internal_asset!(app, FADE_PREPASS_SHADER, "fade_prepass.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/fade_prepass.wesl"));
        load_internal_asset!(app, NIF_SURFACE_BINDINGS_SHADER, "nif_surface_bindings.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/nif_surface_bindings.wesl"));
        load_internal_asset!(app, NIF_PREPASS_SHADER, "nif_prepass.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/nif_prepass.wesl"));
        load_internal_asset!(app, COVERAGE_SHADER, "coverage.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/coverage.wesl"));
        load_internal_asset!(app, FIRST_PERSON_DEPTH_SHADER, "first_person_depth.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/first_person_depth.wesl"));
        load_internal_asset!(app, TONE_INPUT_SHADER, "tone_input.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/tone_input.wesl"));
        load_internal_asset!(app, SURFACE_BUFFER_SHADER, "surface_buffer.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/surface_buffer.wesl"));
        // Landscape anti-tiling (terrain_sampling.rs), imported by nvforever's terrain.wesl
        // and by this crate's nif_material.wesl only with TERRAIN_ANTI_TILING.
        load_internal_asset!(app, crate::terrain_sampling::SAMPLING_SHADER, "terrain_sampling.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/terrain_sampling.wesl"));
        load_internal_asset!(app, crate::terrain_sampling::PBR_SHADER, "terrain_pbr.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/terrain_pbr.wesl"));
        load_internal_asset!(app, crate::terrain_macro::MACRO_SHADER, "terrain_macro.wesl", |s, _| Shader::from_wesl(s, "embedded://nvf_assets/terrain_macro.wesl"));
        // Every 3D camera gets the view transmission texture, as each one had before Bevy
        // 0.20 made `ScreenSpaceTransmission` opt-in: the refraction here and the water
        // (nvforever water.rs) read it, and their shaders bind it unconditionally.
        app.register_required_components::<Camera3d, bevy::pbr::ScreenSpaceTransmission>();
        app.add_plugins(MaterialPlugin::<NifMaterial>::default())
            .init_resource::<BlendedCutouts>()
            .add_systems(Startup, spawn_transmission_anchor)
            .add_systems(Update, respecialize_on_hdr_switch)
            .add_systems(PostUpdate, (apply_blended_cutouts.in_set(BlendedCutoutSystems), see_through_casts_no_shadow.in_set(SeeThroughShadowSystems)));
        // The authored materials' debug switches are read once, at the start, and the run's
        // reflections state is fixed with them (nvforever main.rs sets it before this; off
        // where nothing did, as in the viewer).
        crate::authored::view();
        crate::authored::metallic_debug();
        crate::authored::sss_enabled();
        crate::authored::parallax_layers();
        crate::authored::parallax_method();
        crate::authored::parallax_mask();
        crate::authored::metal_gain_override();
        crate::reflection_cube::enabled();
        app.add_plugins(crate::reflection_cube::ReflectionCubePlugin);
        app.add_systems(Last, crate::authored::report);
        crate::bc5_field::install(app);
        crate::pbr_field::install(app);
        crate::pbr_field::reflect::install(app);
    }
}

/// The blended cut-outs' alpha-mode edits ([`BlendedCutouts`]), which change materials in
/// place under the same handle: systems that copy a material's state run after it
/// (nvforever mesh_terrain_blend.rs, aid only).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlendedCutoutSystems;

/// The shadow bookkeeping of see-through shapes ([`SeeThroughNoShadow`]): systems that
/// replace a mesh's [`NifMaterial`] component run after it, so it has seen the material.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SeeThroughShadowSystems;

/// [`apply_blended_cutouts`] in its set, for tests of other crates' material consumers.
pub fn blended_cutout_system() -> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
    apply_blended_cutouts.in_set(BlendedCutoutSystems)
}

/// [`see_through_casts_no_shadow`] in its set, for tests of other crates' material producers.
pub fn see_through_shadow_system() -> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
    see_through_casts_no_shadow.in_set(SeeThroughShadowSystems)
}

/// Keeps Bevy's copy of the opaque frame (the view transmission texture) in every 3D
/// view, for additive shapes to read what lies behind them ([`add_display`]). Bevy makes
/// the copy only for a view with something in its transmissive phase (an opaque material
/// that reads the texture: water, refracting shapes); without it the shader reads a white
/// stand-in. This is such a material on a triangle of no area, in every render layer and
/// never culled, so it draws nothing [engineering choice; cost: one copy of the frame per
/// view and frame, which a view with water in sight made already].
#[derive(Component)]
pub struct TransmissionAnchor;

/// Render layers the anchor is in: every layer a view of the game uses, up to the seamless
/// doors places' slot C layers (32, 33; nvforever `place_layers.rs`) [design, #5771].
const ANCHOR_LAYERS: usize = 34;

fn spawn_transmission_anchor(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<NifMaterial>>) {
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::PrimitiveTopology;
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3]);
    // Opaque and reading the texture (specular transmission), so in the transmissive
    // phase; the refraction pipeline writes no depth, and every fragment would fall below
    // the cut.
    let material = NifMaterial {
        base: StandardMaterial { base_color: Color::NONE, unlit: true, specular_transmission: 1.0, ..default() },
        extension: NifSurface { refract: true, alpha_cut: 1.0, ..default() },
    };
    commands.spawn((
        Name::new("Transmission anchor"),
        TransmissionAnchor,
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(material)),
        Transform::IDENTITY,
        Visibility::Visible,
        bevy::camera::visibility::NoFrustumCulling,
        bevy::camera::visibility::RenderLayers::from_layers(&(0..ANCHOR_LAYERS).collect::<Vec<_>>()),
        bevy::light::NotShadowCaster,
        bevy::light::NotShadowReceiver,
    ));
}

/// Whether a material is see-through: blended, added or multiplied onto what lies behind
/// it (glass, light rays, glows, smoke, hair), and not an alpha-tested cut-out with soft
/// edges (`NifSurface::alpha_cut`), which is solid where it is drawn. Hair's cut only
/// keeps faint fragments out of its depth ([`NifSurface::depth_write`]); it stays
/// see-through, as before that cut. A blended cut-out ([`NifSurface::blended_cutout`])
/// stays see-through while [`BlendedCutouts`] draws it alpha-tested, so its shadows do
/// not change with the upscaler.
pub fn see_through(m: &NifMaterial) -> bool {
    m.extension.blended_cutout.is_some()
        || matches!(m.base.alpha_mode, AlphaMode::Blend | AlphaMode::Add | AlphaMode::Multiply | AlphaMode::Premultiplied)
            && (m.extension.alpha_cut <= 0.0 || m.extension.depth_write)
}

/// Whether blended cut-outs ([`NifSurface::blended_cutout`]) are drawn alpha-tested: set by
/// the renderer while FSR upscales the main view (nvforever `graphics.rs`). Temporal
/// upscaling needs the depth and motion of what it accumulates; a blended mesh has
/// neither and its whole area counts as translucent, so FSR kept almost no history of the
/// corn rows and redrew them from each jittered frame: they flickered (owner, 2026-11-05;
/// docs/design/fsr-upscaling.md "Blended cut-outs").
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlendedCutouts(pub bool);

/// The alpha mode of a blended cut-out material while [`BlendedCutouts`] is `on`, or
/// `None` when the material is not one in its own state: copies whose alpha a fade, an
/// effect or a clip drives (their alpha cut or opacity set) are left as they are.
fn blended_cutout_mode(m: &NifMaterial, on: bool) -> Option<AlphaMode> {
    let cut = m.extension.blended_cutout?;
    let own = m.base.base_color.alpha() >= 1.0
        && match m.base.alpha_mode {
            AlphaMode::Blend => m.extension.alpha_cut <= 0.0,
            AlphaMode::Mask(c) => c == cut,
            _ => false,
        };
    own.then_some(if on { AlphaMode::Mask(cut) } else { AlphaMode::Blend })
}

/// Draw the blended cut-outs as [`BlendedCutouts`] says: all of them when it changes, and
/// each material as it is added (models prepared on worker threads come in later).
fn apply_blended_cutouts(
    state: Res<BlendedCutouts>,
    mut added: MessageReader<AssetEvent<NifMaterial>>,
    mut materials: ResMut<Assets<NifMaterial>>,
    mut applied: Local<bool>,
    mut flipped: Local<usize>,
) {
    let on = state.0;
    let toggled = *applied != on;
    let ids: Vec<AssetId<NifMaterial>> = if toggled {
        *applied = on;
        added.clear();
        materials.iter().filter(|(_, m)| m.extension.blended_cutout.is_some()).map(|(id, _)| id).collect()
    } else {
        added.read().filter_map(|e| match e {
            AssetEvent::Added { id } => Some(*id),
            _ => None,
        }).collect()
    };
    let mut changed = 0;
    for id in ids {
        // Read first: taking the asset mutably marks it changed.
        let Some(mode) = materials.get(id).and_then(|m| blended_cutout_mode(m, on)) else { continue };
        if materials.get(id).is_some_and(|m| m.base.alpha_mode != mode) {
            if let Some(mut m) = materials.get_mut(id) {
                m.base.alpha_mode = mode;
                changed += 1;
            }
        }
    }
    if toggled {
        *flipped = 0;
        info!("blended cut-outs: {} ({changed} materials changed)", if on { "drawn alpha-tested for FSR" } else { "drawn blended" });
    }
    if on && *flipped == 0 && changed > 0 && !toggled {
        info!("blended cut-outs: models loaded since are drawn alpha-tested for FSR (first {changed})");
    }
    *flipped += changed;
}

/// Marks a mesh [`see_through_casts_no_shadow`] took the shadow from.
#[derive(Component)]
pub struct SeeThroughNoShadow;

/// See-through shapes cast no shadows, from the sun, the flashlight or any other light
/// (owner, playtest 2026-10-11: "anything see-through should not be generating a
/// shadow"; the Prospector Saloon's window rays and lit lanterns threw the flashlight's
/// shadows). Their depth-only shadow pass drew every fragment with alpha above 0.05
/// (`nif_prepass.wesl`), so a light ray stood in the light like a wall. Checked whenever
/// a mesh gets its material (docs/spec-notes/nif.md §6 "Shadows of see-through shapes").
#[allow(clippy::type_complexity)]
fn see_through_casts_no_shadow(
    mut commands: Commands,
    materials: Res<Assets<NifMaterial>>,
    changed: Query<(Entity, &MeshMaterial3d<NifMaterial>, Has<bevy::light::NotShadowCaster>, Has<SeeThroughNoShadow>), Changed<MeshMaterial3d<NifMaterial>>>,
) {
    for (e, m, no_shadow, ours) in &changed {
        let Some(m) = materials.get(&m.0) else { continue };
        match (see_through(m), no_shadow, ours) {
            (true, false, _) => {
                commands.entity(e).try_insert((bevy::light::NotShadowCaster, SeeThroughNoShadow));
            }
            (false, true, true) => {
                commands.entity(e).try_remove::<(bevy::light::NotShadowCaster, SeeThroughNoShadow)>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nif_motion_prepass_preserves_targets_alpha_and_first_person_depth() {
        let mut descriptor = RenderPipelineDescriptor {
            vertex: bevy::render::render_resource::VertexState {
                shader_defs: vec!["PREPASS_PIPELINE".into(), "PREPASS_FRAGMENT".into(), "MOTION_VECTOR_PREPASS".into(), "MAY_DISCARD".into()],
                ..default()
            },
            ..default()
        };
        let targets = vec![None, Some(bevy::render::render_resource::ColorTargetState {
            format: bevy::render::render_resource::TextureFormat::Rg16Float,
            blend: None,
            write_mask: bevy::render::render_resource::ColorWrites::ALL,
        })];
        descriptor.fragment = Some(FragmentState { shader_defs: descriptor.vertex.shader_defs.clone(), targets: targets.clone(), ..default() });
        nif_prepass(&mut descriptor, MeshPipelineKey::MAY_DISCARD);
        let fragment = descriptor.fragment.as_ref().unwrap();
        assert_eq!(fragment.shader, NIF_PREPASS_SHADER);
        assert_eq!(fragment.targets, targets);
        first_person_depth(&mut descriptor, MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE);
        let fragment = descriptor.fragment.as_ref().unwrap();
        assert!(fragment.shader_defs.contains(&"FIRST_PERSON_DEPTH".into()));
        assert_eq!(fragment.targets, targets);
        // A shadow cascade remains unsqueezed, even for the same first-person mesh.
        let mut shadow = RenderPipelineDescriptor {
            vertex: bevy::render::render_resource::VertexState { shader_defs: vec!["PREPASS_PIPELINE".into()], ..default() },
            ..default()
        };
        first_person_depth(&mut shadow, MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC);
        assert!(shadow.fragment.is_none());
    }

    #[test]
    fn first_person_depth_handles_camera_prepass_and_shadows() {
        // Camera depth-only prepass leaves VIEW_PROJECTION_RESERVED_BITS == 0 while setting DEPTH_PREPASS.
        let mut cam_prepass = RenderPipelineDescriptor {
            vertex: bevy::render::render_resource::VertexState {
                shader_defs: vec!["PREPASS_PIPELINE".into(), "DEPTH_PREPASS".into()],
                ..default()
            },
            ..default()
        };
        first_person_depth(&mut cam_prepass, MeshPipelineKey::DEPTH_PREPASS);
        let fragment = cam_prepass.fragment.as_ref().unwrap();
        assert_eq!(fragment.shader, NIF_PREPASS_SHADER);
        assert!(fragment.shader_defs.contains(&"FIRST_PERSON_DEPTH".into()));

        // Perspective lamp shadow view sets PREPASS_PIPELINE + VIEW_PROJECTION_PERSPECTIVE without camera prepass defs.
        let mut lamp_shadow = RenderPipelineDescriptor {
            vertex: bevy::render::render_resource::VertexState {
                shader_defs: vec!["PREPASS_PIPELINE".into()],
                ..default()
            },
            ..default()
        };
        first_person_depth(&mut lamp_shadow, MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE);
        assert!(lamp_shadow.fragment.is_none());

        // Main perspective pass sets FIRST_PERSON_DEPTH on the fragment shader.
        let mut main_pass = RenderPipelineDescriptor {
            fragment: Some(FragmentState { ..default() }),
            ..default()
        };
        first_person_depth(&mut main_pass, MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE);
        assert!(main_pass
            .fragment
            .as_ref()
            .unwrap()
            .shader_defs
            .contains(&"FIRST_PERSON_DEPTH".into()));
    }

    /// [design] The ordinary interface (with #2551's `terrain` row and #2462's window
    /// environment map: the `env` row after it, then #2841's `env_how` row, the cube, its
    /// sampler and the mask at 54-56): 50..57, table 100, data 101, and eleven 16-byte rows
    /// (176 bytes). No
    /// enabled-only resource may enter this type.
    #[test]
    fn ordinary_surface_gpu_interface_matches_main() {
        use bevy::render::render_resource::BindlessResourceType as R;
        let slab_limit = NifMaterial::bindless_slot_count().unwrap().resolve();
        #[cfg(apple_metal)]
        assert_eq!(slab_limit, StandardMaterial::bindless_slot_count().unwrap().resolve());
        #[cfg(not(apple_metal))]
        assert_eq!(slab_limit, 512);
        assert_eq!(NifSurfaceUniform::min_size().get(), 176);
        assert_eq!(NifSurfaceUniform::from(&NifSurface::default()).size().get(), 176);
        let descriptor = NifSurface::bindless_descriptor().unwrap();
        assert_eq!(descriptor.index_tables.len(), 1);
        let table = &descriptor.index_tables[0];
        assert_eq!((table.indices.start.0, table.indices.end.0, table.binding_number.0), (50, 57, 100));
        assert_eq!(&descriptor.resources[50..], &[R::DataBuffer, R::Texture2d, R::SamplerFiltering, R::Texture2d, R::TextureCube, R::SamplerFiltering, R::Texture2d]);
        assert_eq!(descriptor.buffers.len(), 1);
        assert_eq!((descriptor.buffers[0].binding_number.0, descriptor.buffers[0].bindless_index.0, descriptor.buffers[0].size), (101, 50, Some(176)));
        // Non-bindless declarations are from this exact derived production type.
        let source = include_str!("nif_material.rs");
        let extension = source.split("pub struct NifSurface {").nth(1).unwrap().split("\n}").next().unwrap();
        assert!(extension.contains("#[texture(51)]") && extension.contains("#[sampler(52)]") && extension.contains("#[texture(53)]"));
        assert!(extension.contains("#[texture(54, dimension = \"cube\")]") && extension.contains("#[sampler(55)]") && extension.contains("#[texture(56)]"));
        assert!(!extension.contains("#[texture(57") && !extension.contains("mesh_terrain"));
    }

    /// A main-pass pipeline as Bevy hands it to `specialize`: one colour target, depth
    /// written and tested "nearer or equal", `samples` samples.
    fn main_pipeline(samples: u32, blend: Option<bevy::render::render_resource::BlendState>) -> RenderPipelineDescriptor {
        use bevy::render::render_resource::{ColorTargetState, ColorWrites, DepthStencilState, MultisampleState, TextureFormat};
        RenderPipelineDescriptor {
            fragment: Some(FragmentState {
                targets: vec![Some(ColorTargetState { format: TextureFormat::Rgba16Float, blend, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: default(),
            }),
            multisample: MultisampleState { count: samples, ..default() },
            ..default()
        }
    }

    /// A depth-only prepass pipeline of a view with `samples` samples (1: a shadow pass).
    fn prepass_pipeline(samples: u32) -> RenderPipelineDescriptor {
        let mut d = main_pipeline(samples, None);
        d.fragment = None;
        d.vertex.shader_defs = vec!["PREPASS_PIPELINE".into(), "MAY_DISCARD".into()];
        d
    }

    fn depth_state(d: &RenderPipelineDescriptor) -> (Option<bool>, Option<CompareFunction>) {
        let s = d.depth_stencil.as_ref().unwrap();
        (s.depth_write_enabled, s.depth_compare)
    }

    const UPSTREAM_DEPTH: (Option<bool>, Option<CompareFunction>) = (Some(true), Some(CompareFunction::GreaterEqual));
    const EQUAL_DEPTH: (Option<bool>, Option<CompareFunction>) = (Some(false), Some(CompareFunction::Equal));

    /// #3009 RT look: the RT effects' defs go to the fragment of a main-pass pipeline of a view
    /// with their bindings, on the surfaces that trace, the spike's before the shadows'; the
    /// blend's opt-out takes them away again.
    #[test]
    fn the_rt_spike_def_is_the_main_pass_fragments_alone_and_only_with_the_spike() {
        let key = NifSurfaceKey::with_hdr(&NifSurface::default(), false);
        let bound = MeshPipelineKey::NVF_RT_EFFECTS;
        let opaque = bound | MeshPipelineKey::BLEND_OPAQUE;
        assert_eq!(rt_defs(&key, opaque, false, true, false), &[RT_SPIKE_DEF]);
        assert!(rt_defs(&key, opaque, false, false, false).is_empty(), "the spike off: no def, the shader text as before");
        assert!(rt_defs(&key, opaque, true, true, false).is_empty(), "never a prepass or a shadow pass");
        assert!(rt_defs(&key, MeshPipelineKey::BLEND_OPAQUE, false, true, false).is_empty(), "a view without the bindings");
        assert!(rt_defs(&key, MeshPipelineKey::NVF_RTGI_VOLUME, false, true, false).is_empty(), "the bounce volume's bit is not the RT bit");
        assert!(rt_defs(&key, bound | MeshPipelineKey::BLEND_ALPHA, false, true, false).is_empty(), "a blended shape");
        assert_eq!(rt_defs(&key, bound | MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE, false, true, false), &[RT_SPIKE_DEF], "an alpha-tested one");
        for odd in [
            NifSurfaceKey { refract: true, ..key },
            NifSurfaceKey { first_person: true, ..key },
            NifSurfaceKey { pipboy_screen: true, ..key },
            NifSurfaceKey { terrain_layer: true, ..key },
            NifSurfaceKey { depth_write: true, ..key },
        ] {
            assert!(rt_defs(&odd, opaque, false, true, false).is_empty(), "{odd:?}");
        }
        // Every RT def is held back by the pipeline list where rays are off.
        assert!(RT_SPIKE_DEF.starts_with(bevy::render::render_resource::RAY_QUERY_DEF_PREFIX));
        assert!(RT_SHADOWS_DEF.starts_with(bevy::render::render_resource::RAY_QUERY_DEF_PREFIX));
        // The shadows' def: the same surfaces and passes; the spike wins where both are asked.
        assert_eq!(rt_defs(&key, opaque, false, false, true), &[RT_SHADOWS_DEF]);
        assert_eq!(rt_defs(&key, opaque, false, true, true), &[RT_SPIKE_DEF]);
        assert!(rt_defs(&key, opaque, true, false, true).is_empty(), "never a prepass or a shadow pass");
        assert!(rt_defs(&key, MeshPipelineKey::BLEND_OPAQUE, false, false, true).is_empty(), "a view without the bindings");
        assert!(rt_defs(&NifSurfaceKey { first_person: true, ..key }, opaque, false, false, true).is_empty());
        // The opt-out takes it away again.
        let mut d = main_pipeline(1, None);
        let main = d.clone();
        d.fragment.as_mut().unwrap().shader_defs.push(RT_SPIKE_DEF.into());
        d.fragment.as_mut().unwrap().shader_defs.push(RT_SHADOWS_DEF.into());
        rt_effects_opt_out(&mut d);
        assert_eq!(d, main);
    }

    /// #3009: the bounce light's def goes to the fragment of a main-pass pipeline that reads the
    /// volume, once, and to nothing else; the blend's opt-out leaves the descriptor as it was.
    #[test]
    fn wet_ground_tracks_the_final_bounce_path() {
        let mut d = main_pipeline(1, None);
        d.fragment.as_mut().unwrap().shader_defs.push(RTGI_VOLUME_DEF.into());
        surface_weather_opt_in(&mut d);
        assert_eq!(d.fragment.as_ref().unwrap().shader_defs, vec![ShaderDefVal::from(RTGI_VOLUME_DEF)]);
        rtgi_volume_opt_out(&mut d);
        surface_weather_opt_in(&mut d);
        surface_weather_opt_in(&mut d);
        assert_eq!(d.fragment.unwrap().shader_defs, vec![ShaderDefVal::from(SURFACE_WEATHER_DEF)]);
        let mut prepass = prepass_pipeline(1);
        prepass.fragment = main_pipeline(1, None).fragment;
        let before = prepass.clone();
        surface_weather_opt_in(&mut prepass);
        assert_eq!(prepass, before);
    }

    #[test]
    fn the_rtgi_def_is_the_main_pass_fragments_alone() {
        let key = NifSurfaceKey::with_hdr(&NifSurface::default(), false);
        let bound = MeshPipelineKey::NVF_RTGI_VOLUME;
        let opted = |d: &RenderPipelineDescriptor, key: &NifSurfaceKey, mesh_key| {
            let mut d = d.clone();
            rtgi_volume_opt_in(&mut d, key, mesh_key);
            d
        };
        let main = main_pipeline(1, None);
        let d = opted(&main, &key, bound);
        assert_eq!(d.fragment.as_ref().unwrap().shader_defs, vec![ShaderDefVal::from(RTGI_VOLUME_DEF)]);
        assert!(d.vertex.shader_defs.is_empty());
        let mut back = d;
        rtgi_volume_opt_out(&mut back);
        assert_eq!(back, main);
        assert_eq!(opted(&main, &key, MeshPipelineKey::NONE), main, "a view without the bindings");
        assert_eq!(opted(&main, &NifSurfaceKey { refract: true, ..key }, bound), main);
        // A prepass or a shadow pass, whatever the key, with a fragment or without.
        let mut prepass = prepass_pipeline(1);
        assert_eq!(opted(&prepass, &key, bound), prepass);
        prepass.fragment = main.fragment.clone();
        assert_eq!(opted(&prepass, &key, bound), prepass);
    }

    /// #3009 exterior S3: the landscape's NIF materials read in a view with the bindings, opaque,
    /// alpha-tested or blended as the layers are, never added or multiplied; the folded landscape's
    /// main pass alone takes the def, not its prepass or the blend's bake.
    #[test]
    fn the_ground_reads_the_exterior_window() {
        let key = NifSurfaceKey::with_hdr(&NifSurface::default(), false);
        let ground = NifSurfaceKey { terrain_layer: true, ..key };
        let bound = MeshPipelineKey::NVF_RTGI_VOLUME;
        for blend in [MeshPipelineKey::BLEND_OPAQUE, MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE, MeshPipelineKey::BLEND_ALPHA] {
            assert!(reads_rtgi_ground(&ground, bound | blend), "{blend:?}");
            assert!(!reads_rtgi_ground(&ground, blend), "{blend:?}: a view without the bindings");
            assert!(!reads_rtgi_ground(&key, bound | blend), "{blend:?}: not the landscape");
            assert!(!reads_rtgi_volume(&ground, bound | blend), "{blend:?}: the rule of the other surfaces stands");
        }
        for blend in [MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, MeshPipelineKey::BLEND_MULTIPLY] {
            assert!(!reads_rtgi_ground(&ground, bound | blend), "{blend:?}");
        }
        for odd in [NifSurfaceKey { refract: true, ..ground }, NifSurfaceKey { first_person: true, ..ground }, NifSurfaceKey { add_linear: true, ..ground }, NifSurfaceKey { depth_write: true, ..ground }] {
            assert!(!reads_rtgi_ground(&odd, bound), "{odd:?}");
        }
        let main = main_pipeline(1, None);
        let mut d = main.clone();
        rtgi_volume_opt_in(&mut d, &ground, bound | MeshPipelineKey::BLEND_ALPHA);
        assert_eq!(d.fragment.as_ref().unwrap().shader_defs, vec![ShaderDefVal::from(RTGI_VOLUME_DEF)], "a blended layer");
        let folded = |d: &RenderPipelineDescriptor, key, bake| {
            let mut d = d.clone();
            rtgi_ground_opt_in(&mut d, key, bake);
            d
        };
        assert_eq!(folded(&main, bound, false).fragment.unwrap().shader_defs, vec![ShaderDefVal::from(RTGI_VOLUME_DEF)]);
        assert_eq!(folded(&main, MeshPipelineKey::NONE, false), main, "a view without the bindings");
        assert_eq!(folded(&main, bound, true), main, "the mesh terrain blend's bake");
        assert_eq!(folded(&main, bound | MeshPipelineKey::BLEND_ALPHA, false), main, "the folded landscape is opaque");
        let mut prepass = prepass_pipeline(1);
        assert_eq!(folded(&prepass, bound, false), prepass);
        prepass.fragment = main.fragment.clone();
        assert_eq!(folded(&prepass, bound, false), prepass);
    }

    /// #6502: the blended def goes to the fragment of a main-pass pipeline whose blend bits
    /// are alpha, premultiplied (added) or multiply and that writes nothing but its colour,
    /// once; never to an opaque or alpha-to-coverage pipeline, a prepass or shadow pass, a
    /// blended pipeline that writes depth (hair) or uses alpha to coverage or the stencil.
    #[test]
    fn the_blended_def_is_the_main_pass_of_colour_only_blended_pipelines() {
        use bevy::render::render_resource::{BlendState, StencilFaceState, StencilOperation, StencilState};
        let def = ShaderDefVal::from(BLENDED_DEF);
        let count = |d: &RenderPipelineDescriptor| d.fragment.as_ref().map_or(0, |f| f.shader_defs.iter().filter(|x| **x == def).count());
        // A blended main pass as Bevy builds it: blended target, depth tested, not written.
        let blended = || {
            let mut d = main_pipeline(4, Some(BlendState::ALPHA_BLENDING));
            d.depth_stencil.as_mut().unwrap().depth_write_enabled = Some(false);
            d
        };
        let run = |mut d: RenderPipelineDescriptor, key: MeshPipelineKey| {
            blended_discard(&mut d, key);
            d
        };
        let view = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE;
        for blend in [MeshPipelineKey::BLEND_ALPHA, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, MeshPipelineKey::BLEND_MULTIPLY] {
            let key = view | blend;
            let d = run(blended(), key);
            assert_eq!(count(&d), 1, "{blend:?}: the main pass");
            assert!(d.vertex.shader_defs.is_empty(), "{blend:?}: the fragment's def alone");
            assert_eq!(count(&run(d, key)), 1, "{blend:?}: once");
            assert_eq!(count(&run(blended(), blend)), 1, "{blend:?}: a view without a depth prepass too");
            let mut writes_depth = blended();
            writes_depth.depth_stencil.as_mut().unwrap().depth_write_enabled = Some(true);
            assert_eq!(count(&run(writes_depth, key)), 0, "{blend:?}: a blended shape that writes depth (hair)");
            let mut coverage = blended();
            coverage.multisample.alpha_to_coverage_enabled = true;
            assert_eq!(count(&run(coverage, key)), 0, "{blend:?}: alpha to coverage (soft edges)");
            let mut stencil = blended();
            let replace = StencilFaceState { pass_op: StencilOperation::Replace, ..StencilFaceState::IGNORE };
            stencil.depth_stencil.as_mut().unwrap().stencil = StencilState { front: replace, back: replace, read_mask: 0xff, write_mask: 0xff };
            assert_eq!(count(&run(stencil, key)), 0, "{blend:?}: a stencil write");
            let mut prepass = prepass_pipeline(1);
            prepass.fragment = blended().fragment;
            prepass.depth_stencil.as_mut().unwrap().depth_write_enabled = Some(false);
            assert_eq!(count(&run(prepass, key)), 0, "{blend:?}: a prepass or shadow pass");
            let mut no_fragment = blended();
            no_fragment.fragment = None;
            assert_eq!(run(no_fragment.clone(), key), no_fragment, "{blend:?}: no fragment stage, nothing to give");
        }
        for blend in [MeshPipelineKey::BLEND_OPAQUE, MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE] {
            assert_eq!(count(&run(main_pipeline(4, None), view | blend)), 0, "{blend:?}");
            assert_eq!(count(&run(blended(), view | blend)), 0, "{blend:?}: told by the key, whatever the target");
        }
    }

    #[test]
    fn only_opaque_single_sampled_world_skin_takes_the_skin_split() {
        use bevy::render::render_resource::BlendState;
        let skin = NifSurfaceKey { decal: false, refract: false, hard_edges: false, shade_light: false, facegen: true, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: true, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false };
        let view = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NVF_SKIN_ALBEDO | MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE;
        let main = main_pipeline(1, None);
        assert!(skin_split_applies(true, &main, view, &skin, true), "a face in the world view");
        assert!(!skin_split_applies(false, &main, view, &skin, true), "the switch off");
        assert!(!skin_split_applies(true, &main_pipeline(4, None), view, &skin, true), "multisampled");
        assert!(!skin_split_applies(true, &main_pipeline(1, Some(BlendState::ALPHA_BLENDING)), view, &skin, true), "blended");
        let mut coverage = main_pipeline(1, None);
        coverage.multisample.alpha_to_coverage_enabled = true;
        assert!(!skin_split_applies(true, &coverage, view, &skin, true), "alpha to coverage");
        assert!(!skin_split_applies(true, &prepass_pipeline(1), view, &skin, true), "a prepass");
        assert!(!skin_split_applies(true, &main, MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE | MeshPipelineKey::NVF_SKIN_ALBEDO, &skin, true), "no depth prepass");
        assert!(!skin_split_applies(true, &main, view - MeshPipelineKey::NVF_SKIN_ALBEDO, &skin, true), "no skin colour buffer");
        assert!(!skin_split_applies(true, &main, view | MeshPipelineKey::TONEMAP_IN_SHADER, &skin, true), "tone mapped in the shader");
        assert!(!skin_split_applies(true, &main, MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NVF_SKIN_ALBEDO | MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC, &skin, true), "orthographic");
        assert!(!skin_split_applies(true, &main, view, &skin, false), "an input view");
        for (what, key) in [
            ("not skin", NifSurfaceKey { skin: false, facegen: false, ..skin }),
            ("an eye", NifSurfaceKey { eye: true, ..skin }),
            ("the arms", NifSurfaceKey { shade_light: true, ..skin }),
            ("first person", NifSurfaceKey { first_person: true, ..skin }),
            ("refracting", NifSurfaceKey { refract: true, ..skin }),
        ] {
            assert!(!skin_split_applies(true, &main, view, &key, true), "{what}");
        }
    }

    #[test]
    fn both_sides_are_drawn_in_the_shadow_maps_only() {
        use bevy::render::render_resource::Face;
        let culled_with = |mut d: RenderPipelineDescriptor, key, every_map| {
            d.primitive.cull_mode = Some(Face::Back);
            shadow_both_sides(&mut d, key, every_map);
            d.primitive.cull_mode == Some(Face::Back)
        };
        let culled = |d, key| culled_with(d, key, true);
        let prepass = MeshPipelineKey::DEPTH_PREPASS;
        let sun = prepass | MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC | MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO;
        let lamp = prepass | MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE;
        assert!(!culled(prepass_pipeline(1), lamp), "a lamp's map");
        assert!(!culled(prepass_pipeline(1), sun), "the sun's map");
        assert!(culled(prepass_pipeline(1), prepass), "the camera's depth prepass");
        assert!(culled(prepass_pipeline(1), prepass | MeshPipelineKey::MOTION_VECTOR_PREPASS), "with motion vectors");
        assert!(culled(main_pipeline(1, None), lamp), "the main pass");
        // Every other shape (#7153): both sides in the sun's maps only; a lamp's map, the
        // camera's prepass and the main pass (also an orthographic camera's) keep culling.
        assert!(!culled_with(prepass_pipeline(1), sun, false), "the sun's map, any shape");
        assert!(culled_with(prepass_pipeline(1), lamp, false), "a lamp's map keeps its culling");
        assert!(culled_with(prepass_pipeline(1), prepass, false), "the camera's depth prepass keeps its culling");
        assert!(culled_with(main_pipeline(1, None), prepass | MeshPipelineKey::VIEW_PROJECTION_ORTHOGRAPHIC, false), "an orthographic camera's main pass keeps its culling");
        let mut surface = NifSurface::default();
        assert!(!NifSurfaceKey::from(&surface).shadow_both_sides);
        surface.shadow_both_sides = true;
        assert!(NifSurfaceKey::from(&surface).shadow_both_sides);
    }

    #[test]
    fn depth_equal_only_in_the_main_pass_of_a_view_with_a_prepass() {
        // An opaque shape in a view with a depth prepass.
        let mut d = main_pipeline(4, None);
        depth_equal(&mut d, MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(depth_state(&d), EQUAL_DEPTH);
        // No prepass in the view: nothing wrote the depth to be equal to.
        let mut d = main_pipeline(4, None);
        depth_equal(&mut d, MeshPipelineKey::NONE);
        assert_eq!(depth_state(&d), UPSTREAM_DEPTH);
        // A blended pipeline, an alpha-to-coverage one, and a prepass or shadow pipeline.
        let mut d = main_pipeline(4, Some(bevy::render::render_resource::BlendState::ALPHA_BLENDING));
        depth_equal(&mut d, MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(depth_state(&d), UPSTREAM_DEPTH);
        let mut d = main_pipeline(4, None);
        d.multisample.alpha_to_coverage_enabled = true;
        depth_equal(&mut d, MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(depth_state(&d), UPSTREAM_DEPTH);
        let mut d = prepass_pipeline(4);
        depth_equal(&mut d, MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(depth_state(&d), UPSTREAM_DEPTH);
        // A pipeline that already writes no depth keeps its test.
        let mut d = main_pipeline(4, None);
        d.depth_stencil.as_mut().unwrap().depth_write_enabled = Some(false);
        depth_equal(&mut d, MeshPipelineKey::DEPTH_PREPASS);
        assert_eq!(depth_state(&d), (Some(false), Some(CompareFunction::GreaterEqual)));
    }

    #[test]
    fn soft_edges_are_written_by_the_prepass_in_a_multisampled_view_with_a_depth_only_prepass() {
        let key = MeshPipelineKey::MAY_DISCARD | MeshPipelineKey::DEPTH_PREPASS;
        let has = |d: &RenderPipelineDescriptor, def: &'static str| d.fragment.as_ref().is_some_and(|f| f.shader_defs.contains(&def.into()));
        // The two pipelines of one view agree: the prepass writes the edge as a sample
        // mask, the main pass tests depth for equality and has no alpha to coverage.
        let mut prepass = prepass_pipeline(4);
        soft_edges(&mut prepass, key);
        assert_eq!(prepass.fragment.as_ref().unwrap().shader, FADE_PREPASS_SHADER);
        assert!(has(&prepass, "COVERAGE_MASK") && has(&prepass, "COVERAGE_SAMPLES_4") && !has(&prepass, "GRASS_SHARE"));
        assert_eq!(depth_state(&prepass), UPSTREAM_DEPTH);
        let mut main = main_pipeline(4, None);
        soft_edges(&mut main, key);
        assert!(has(&main, "PREPASS_COVERAGE") && !has(&main, "SOFT_EDGES"));
        assert!(!main.multisample.alpha_to_coverage_enabled);
        assert_eq!(depth_state(&main), EQUAL_DEPTH);
        // The main pass knows the prepass's sample count, to drop what it covered none of (#5823).
        for samples in [2, 4, 8] {
            let mut prepass = prepass_pipeline(samples);
            soft_edges(&mut prepass, key);
            let mut main = main_pipeline(samples, None);
            soft_edges(&mut main, key);
            let def = ShaderDefVal::Bool(format!("COVERAGE_SAMPLES_{samples}").into(), true);
            let defs = |d: &RenderPipelineDescriptor| d.fragment.as_ref().unwrap().shader_defs.clone();
            assert!(defs(&prepass).contains(&def) && defs(&main).contains(&def), "{samples} samples");
        }
        // Grass: the same, with its own share.
        let mut prepass = prepass_pipeline(8);
        assert!(grass_edges(&mut prepass, key));
        assert!(has(&prepass, "COVERAGE_SAMPLES_8") && has(&prepass, "GRASS_SHARE"));
        // A shadow pass (no multisampling) keeps the alpha test at the cutoff.
        let mut shadow = prepass_pipeline(1);
        soft_edges(&mut shadow, key);
        assert!(shadow.fragment.is_none());
        assert!(!grass_edges(&mut prepass_pipeline(1), key));
        // A view whose prepass also writes motion vectors or normals (TAA, FSR), and a view
        // without a prepass: the main pass draws the edge with alpha to coverage, as before.
        for key in [key | MeshPipelineKey::MOTION_VECTOR_PREPASS, key | MeshPipelineKey::NORMAL_PREPASS, MeshPipelineKey::MAY_DISCARD] {
            let mut prepass = prepass_pipeline(4);
            soft_edges(&mut prepass, key);
            assert!(prepass.fragment.is_none(), "{key:?}");
            let mut main = main_pipeline(4, None);
            soft_edges(&mut main, key);
            assert!(has(&main, "SOFT_EDGES") && !has(&main, "PREPASS_COVERAGE"), "{key:?}");
            assert!(main.multisample.alpha_to_coverage_enabled, "{key:?}");
            assert_eq!(depth_state(&main), UPSTREAM_DEPTH, "{key:?}");
        }
        // Without multisampling and without a prepass nothing here changes the pipeline.
        let mut main = main_pipeline(1, None);
        soft_edges(&mut main, MeshPipelineKey::MAY_DISCARD);
        assert!(!has(&main, "SOFT_EDGES") && !has(&main, "PREPASS_COVERAGE"));
        assert_eq!(depth_state(&main), UPSTREAM_DEPTH);
        // An opaque shape has no edge.
        let mut main = main_pipeline(4, None);
        soft_edges(&mut main, MeshPipelineKey::DEPTH_PREPASS);
        assert!(!has(&main, "SOFT_EDGES") && !has(&main, "PREPASS_COVERAGE"));
        // Without multisampling but with a prepass, both passes test at the cutoff and the
        // main pass tests depth for equality (FXAA, SMAA, TAA, no anti-aliasing).
        for key in [key, key | MeshPipelineKey::MOTION_VECTOR_PREPASS] {
            let mut main = main_pipeline(1, None);
            soft_edges(&mut main, key);
            assert!(!has(&main, "SOFT_EDGES") && !has(&main, "PREPASS_COVERAGE"), "{key:?}");
            assert_eq!(depth_state(&main), EQUAL_DEPTH, "{key:?}");
        }
    }

    /// coverage.wesl `sample_mask`, in Rust.
    fn sample_mask(share: f32, frag: (u32, u32), count: u32) -> u32 {
        let order: u32 = match count {
            2 => 0x10,
            4 => 0x2130,
            _ => 0x5261_4370,
        };
        let n = (share * count as f32 + 0.5).clamp(0.0, count as f32) as u32;
        let start = (frag.0 + 2 * frag.1) % count;
        (0..n).fold(0, |mask, i| mask | 1 << ((order >> (4 * ((start + i) % count))) & 15))
    }

    /// coverage.wesl `edge_share`, in Rust (`width`: the alpha's change across a pixel).
    fn edge_share(alpha: f32, cutoff: f32, width: f32) -> f32 {
        ((alpha - cutoff) / width.max(0.0001) + 1.0).clamp(0.0, 1.0)
    }

    /// #5823: the main pass under prepass coverage drops a fragment the prepass covered no
    /// sample of, by the prepass's own rule, so a clear texel never reaches a surface lying in
    /// the shape's plane. The Tops' grime drips: NiAlphaProperty 0x12ED, threshold 70 (blend
    /// and test GREATER, alpha-tested at 70.5/255), texels at alpha 0 and near black.
    #[test]
    fn prepass_coverage_main_pass_drops_what_the_prepass_left_uncovered() {
        let cutoff = match crate::nif_spawn::alpha_mode(0x12ED, 70) {
            AlphaMode::Mask(c) => c,
            other => panic!("the grime drips are alpha-tested, not {other:?}"),
        };
        assert!((cutoff - 70.5 / 255.0).abs() < 1e-6);
        let shader = include_str!("nif_material.wesl");
        let drop = "if sample_mask(edge_share(prepass_alpha, pbr_input.material.alpha_cutoff), in.position.xy) == 0u";
        assert!(shader.contains(drop), "the main pass tests the prepass's samples");
        // On the alpha before the view-angle falloff, which the prepass leaves out
        // (nif_prepass.wesl), so the two agree on the samples.
        let before = shader.find("let prepass_alpha = pbr_input.material.base_color.a;").expect("the alpha is kept before the falloff");
        let falloff = shader.find("pbr_input.material.base_color.a *= falloff;").expect("the falloff");
        assert!(before < falloff, "the alpha the drop tests is taken before the falloff");
        for count in [2u32, 4, 8] {
            for frag in [(0, 0), (3, 1), (640, 400)] {
                for width in [0.0, 0.01, 0.1] {
                    // A clear texel, and one well below the cut: no sample, dropped.
                    assert_eq!(sample_mask(edge_share(0.0, cutoff, width), frag, count), 0);
                    assert_eq!(sample_mask(edge_share(cutoff - 0.2, cutoff, width), frag, count), 0);
                    // At or above the cut: every sample, kept and shaded as before.
                    assert_eq!(sample_mask(edge_share(cutoff, cutoff, width), frag, count), (1 << count) - 1);
                    assert_eq!(sample_mask(edge_share(1.0, cutoff, width), frag, count), (1 << count) - 1);
                }
            }
        }
    }

    #[test]
    fn sample_masks_cover_the_share_and_grow_with_it() {
        for count in [2u32, 4, 8] {
            for frag in [(0, 0), (1, 0), (0, 1), (5, 3), (1919, 1079)] {
                assert_eq!(sample_mask(0.0, frag, count), 0);
                assert_eq!(sample_mask(1.0, frag, count), (1 << count) - 1, "full cover is every sample");
                let mut before = 0;
                for step in 0..=count * 4 {
                    let share = step as f32 / (count * 4) as f32;
                    let mask = sample_mask(share, frag, count);
                    assert_eq!(mask.count_ones(), (share * count as f32 + 0.5) as u32, "{count} samples, share {share}");
                    assert_eq!(mask & before, before, "a larger share keeps the samples of a smaller one");
                    assert!(mask < 1 << count);
                    before = mask;
                }
            }
        }
        // Neighbouring pixels at the same share start at different samples.
        assert_ne!(sample_mask(0.25, (0, 0), 4), sample_mask(0.25, (1, 0), 4));
        assert_ne!(sample_mask(0.25, (0, 0), 4), sample_mask(0.25, (0, 1), 4));
    }

    #[test]
    fn see_through_shapes_are_the_blended_ones_without_a_cut() {
        let with = |alpha_mode: AlphaMode, cut: f32| {
            let mut m = nif_material(StandardMaterial { alpha_mode, ..default() });
            m.extension.alpha_cut = cut;
            see_through(&m)
        };
        assert!(with(AlphaMode::Blend, 0.0));
        assert!(with(AlphaMode::Add, 0.0));
        assert!(with(AlphaMode::Multiply, 0.0));
        assert!(!with(AlphaMode::Blend, 0.5));
        assert!(!with(AlphaMode::Mask(0.5), 0.0));
        assert!(!with(AlphaMode::Opaque, 0.0));
    }

    #[test]
    fn falloff_fields() {
        // fxlightbeambrtw02.nif: opaque facing the camera (within 10°), gone past 80°.
        let beam = Falloff::from_fields(0.985, 0.174, 1.0, 0.0).unwrap();
        assert_eq!(beam.opacity(1.0), 1.0);
        assert_eq!(beam.opacity(0.0), 0.0);
        assert!((beam.opacity((0.985 + 0.174) / 2.0) - 0.5).abs() < 1e-5);
        // Reversed ranges fade in towards the edges (rim glows).
        let rim = Falloff::from_fields(0.866, 0.174, 0.0, 1.0).unwrap();
        assert_eq!(rim.opacity(1.0), 0.0);
        assert_eq!(rim.opacity(0.1), 1.0);
        // The nif.xml defaults are a real falloff: opacity equals the cosine.
        assert!((Falloff::from_fields(1.0, 0.0, 1.0, 0.0).unwrap().opacity(0.3) - 0.3).abs() < 1e-6);
        // Empty ranges and constant full opacity draw without falloff.
        assert_eq!(Falloff::from_fields(0.0, 0.0, 0.0, 0.0), None);
        assert_eq!(Falloff::from_fields(1.0, 0.0, 1.0, 1.0), None);
        assert_eq!(Falloff::from_fields(f32::NAN, 0.0, 1.0, 0.0), None);
        // The default parameters keep full opacity at every angle.
        for c in [0.0, 0.5, 1.0] {
            assert_eq!(Falloff::NONE.opacity(c), 1.0);
        }
    }

    #[test]
    fn blended_cutouts_flip_only_in_their_own_state_and_keep_their_shadows() {
        let mut corn = nif_material(StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() });
        corn.extension.blended_cutout = Some(0.5);
        assert_eq!(blended_cutout_mode(&corn, true), Some(AlphaMode::Mask(0.5)));
        assert_eq!(blended_cutout_mode(&corn, false), Some(AlphaMode::Blend));
        assert!(see_through(&corn), "casts no shadow, as before");
        corn.base.alpha_mode = AlphaMode::Mask(0.5);
        assert_eq!(blended_cutout_mode(&corn, false), Some(AlphaMode::Blend));
        assert!(see_through(&corn), "nor while drawn alpha-tested");
        // Copies a fade or an effect drives: left alone.
        let mut fading = corn.clone();
        fading.base.alpha_mode = AlphaMode::Blend;
        fading.extension.alpha_cut = 0.25;
        assert_eq!(blended_cutout_mode(&fading, true), None);
        let mut faded = nif_material(StandardMaterial { alpha_mode: AlphaMode::Blend, base_color: Color::srgba(1.0, 1.0, 1.0, 0.4), ..default() });
        faded.extension.blended_cutout = Some(0.5);
        assert_eq!(blended_cutout_mode(&faded, true), None);
        let mut other_cut = corn.clone();
        other_cut.base.alpha_mode = AlphaMode::Mask(0.3);
        assert_eq!(blended_cutout_mode(&other_cut, false), None);
        // Unmarked materials are never touched.
        assert_eq!(blended_cutout_mode(&nif_material(StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() }), true), None);
    }

    #[test]
    fn sort_first_bias() {
        // Terrain layers: drawn before a blended mesh thousands of units farther away
        // (Bevy sorts by distance + bias, ascending), in rank order among themselves, and
        // with their plain bias in the depth buffer.
        for rank in 0..8 {
            let bias = 2.0 * (rank as f32 + 1.0);
            let m = sort_first(bias);
            assert!(m + 400_000.0 < 0.0);
            assert!(m > -1.0e6 + 100.0, "after the sky");
            assert!(sort_first(bias + 2.0) > m);
            assert_eq!(raster_bias(m as i32), bias as i32);
            // Seen from anywhere in the loaded cells, nearer or farther than the mesh's centre.
            for distance in [-60_000.0, -4_096.0, 0.0, 4_096.0, 60_000.0] {
                assert!(sorts_first(m + distance));
            }
        }
        // The sky (sky.rs SKY_SORT_BIAS and its layers) and ordinary blended meshes are not
        // in the band.
        for key in [-1.0e6 - 30.0, -1.0e6, -1.0e6 + 60_000.0, -60_000.0, 0.0, 16.0, 60_000.0] {
            assert!(!sorts_first(key), "{key}");
        }
        // Other materials keep their bias (LOD meshes use −50).
        for b in [0, 2, 16, -50, -1000] {
            assert_eq!(raster_bias(b), b);
        }
    }

    #[test]
    fn decal_depth_bias() {
        // A decal is nearer in the depth buffer than a plain shape (reversed depth:
        // positive is nearer), by a constant and by the slope of its triangle.
        let plain = DepthBiasState::default();
        let decal = decal_bias(plain);
        assert!(decal.constant > plain.constant && decal.slope_scale > plain.slope_scale);
        assert_eq!(decal.clamp, plain.clamp);
        // The constant part stays far below the 0.05 units the nearest decals are lifted
        // off their surface: its share of the distance to the camera, at 5,000 units.
        let share = DECAL_BIAS as f32 / (1u32 << 23) as f32;
        assert!(share * 5000.0 < 0.05);
        // It adds to a bias the material already has, and is not a sort-first bias.
        let lod = decal_bias(DepthBiasState { constant: -50, ..default() });
        assert_eq!(lod.constant, DECAL_BIAS - 50);
        assert_eq!(raster_bias(decal.constant), decal.constant);
        // Only the switches in `NifSurfaceKey` select the pipeline; the falloff and the
        // alpha cut are uniforms.
        let mut surface = NifSurface::default();
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: false, refract: false, hard_edges: false, shade_light: false, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        assert_eq!(surface.alpha_cut, 0.0);
        assert_eq!(surface.emissive_rule, Vec4::ZERO);
        assert_eq!(NifSurfaceUniform::from(&surface).emissive_rule, Vec4::ZERO);
        surface.falloff = Vec4::new(0.9, 0.2, 1.0, 0.0);
        surface.alpha_cut = 0.5;
        surface.emissive_rule = Vec4::new(1.0, 1.5, 0.0, 0.0);
        assert_eq!(NifSurfaceUniform::from(&surface).emissive_rule, surface.emissive_rule);
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey::from(&NifSurface::default()));
        surface.decal = true;
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: false, hard_edges: false, shade_light: false, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        surface.hard_edges = true;
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: false, hard_edges: true, shade_light: false, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        surface.shade_light = true;
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: false, hard_edges: true, shade_light: true, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        // The refraction strength is a uniform; whether the shape refracts is the pipeline's.
        surface.refraction = 0.1;
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: false, hard_edges: true, shade_light: true, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        surface.refract = true;
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: true, hard_edges: true, shade_light: true, facegen: false, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: false, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        // A FaceGen offset selects the tinting shader and also enables the skin key bit.
        surface.facegen_offset = Some(Handle::default());
        assert_eq!(NifSurfaceKey::from(&surface), NifSurfaceKey { decal: true, refract: true, hard_edges: true, shade_light: true, facegen: true, depth_write: false, first_person: false, add_linear: false, pipboy_screen: false, anti_tiling: false, terrain_layer: false, lod_terrain: false, skin: true, foliage: false, eye: false, hair: false, outfit: false, soft: false, hdr: false, shadow_both_sides: false });
        assert!(NifSurfaceKey::from(&NifSurface { lod_terrain: true, ..default() }).lod_terrain);
        assert!(!NifSurfaceKey::from(&NifSurface::default()).lod_terrain);
        assert!(NifSurfaceKey::from(&NifSurface { skin: true, ..default() }).skin);
        assert!(NifSurfaceKey::from(&NifSurface { foliage: true, ..default() }).foliage);
        assert!(NifSurfaceKey::from(&NifSurface { eye: true, ..default() }).eye);
        assert!(NifSurfaceKey::from(&NifSurface { outfit_kind: 1.0, ..default() }).outfit);
        assert_eq!(NifSurfaceUniform::min_size().get(), 176);
    }

    #[test]
    fn shade_light_applies_shadow_override_in_single_lighting_pass() {
        // First-person `SHADE_LIGHT` shapes must apply their shade-light / past-body shadow
        // directly inside a single `apply_pbr_lighting` call rather than extrapolating from
        // two lighting passes (which broke across `GAME_CLIP` channel clamping and amplified
        // non-linear differences by `1 / ARMS_SHADE_SHARE = 1024`).
        let shader = include_str!("nif_material.wesl").replace("\r\n", "\n");
        let apply = shader.find("@if(!PREPASS_PIPELINE && SHADE_LIGHT) pbr_input = apply_shade_light(pbr_input);").expect("apply_shade_light call");
        let light = shader.find("out.color = apply_pbr_lighting(pbr_input);").expect("single lighting call");
        assert!(apply < light, "shade-light override must be populated before apply_pbr_lighting");
        assert_eq!(shader.matches("apply_pbr_lighting(").count(), 1, "nif_material.wesl must call apply_pbr_lighting once");
        assert!(!shader.contains("with_shade_light"));

        // Vendored bevy_pbr reads the override strictly under `@if(SHADE_LIGHT)` inside the
        // directional light loop, before the cascade fetch and sun-visibility hook, and
        // never touches point or spot lights.
        let pbr = include_str!("../../vendor/bevy_pbr/src/render/pbr_functions.wesl").replace("\r\n", "\n");
        let directional = pbr.find("    // directional lights (direct)\n").expect("directional loop");
        let end = directional + pbr[directional..].find("    // Ambient light (indirect)").expect("after the loop");
        let override_at = pbr.find("@if(SHADE_LIGHT)\n        if in.nvf_shade_shadow >= 0.0").expect("SHADE_LIGHT override in pbr_functions");
        let fetch_at = directional + pbr[directional..].find("shadows::fetch_directional_shadow(").expect("directional shadow fetch");
        assert!(directional < override_at && override_at < fetch_at && fetch_at < end);

        let types = include_str!("../../vendor/bevy_pbr/src/render/pbr_types.wesl").replace("\r\n", "\n");
        assert!(types.contains("@if(SHADE_LIGHT)\n    nvf_shade_shadow: f32,"));
        assert!(types.contains("@if(SHADE_LIGHT)\n    pbr_input.nvf_shade_shadow = -1.0;"));
    }

    /// First-person depth (module notes): the squeeze keeps the near plane at 1, puts the
    /// far end at 1 − share, keeps the order, and is the shader's (same share).
    #[test]
    fn first_person_squeeze_keeps_order_in_front() {
        assert_eq!(first_person_squeeze(1.0), 1.0);
        assert_eq!(first_person_squeeze(0.0), 1.0 - FIRST_PERSON_DEPTH_SHARE);
        // The main camera's near plane is 5: a hand at 15 units, a barrel at 60, a wall
        // at 20 between them. Both stay in front of the wall and in their order.
        let z = |d: f32| 5.0 / d;
        let (hand, barrel, wall) = (first_person_squeeze(z(15.0)), first_person_squeeze(z(60.0)), z(20.0));
        assert!(hand > barrel && barrel > wall);
        // Two units apart at 60 units still differ by many steps of an f32 near 1.
        assert!(first_person_squeeze(z(60.0)) - first_person_squeeze(z(62.0)) > 100.0 * f32::EPSILON);
        assert!(include_str!("first_person_depth.wesl").contains("const FIRST_PERSON_DEPTH_SHARE: f32 = 0.015625;"));
        // The linear add is a pipeline of its own, on the shader's own switch.
        assert!(NifSurfaceKey::from(&NifSurface { add_linear: true, ..default() }).add_linear);
        assert!(!NifSurfaceKey::from(&NifSurface::default()).add_linear);
        assert!(include_str!("nif_material.wesl").contains("@if(ADD_LINEAR)"));
        assert!(NifSurfaceKey::from(&NifSurface { pipboy_screen: true, ..default() }).pipboy_screen);
        // HDR output is in the key, so a live switch selects another pipeline.
        let sdr = NifSurfaceKey::with_hdr(&NifSurface::default(), false);
        let hdr = NifSurfaceKey::with_hdr(&NifSurface::default(), true);
        assert!(!sdr.hdr);
        assert!(hdr.hdr);
        assert_ne!(sdr, hdr);
        // Landscape anti-tiling (#2551): only a landscape material (a repeat above 0) with the
        // switch on; the repeat reaches the shader, 0 for every other shape.
        assert!(!NifSurfaceKey::from(&NifSurface::default()).anti_tiling);
        assert!(!NifSurfaceKey::from(&NifSurface { anti_tiling: true, ..default() }).anti_tiling, "not a landscape material");
        assert!(!NifSurfaceKey::from(&NifSurface { terrain_repeat: 256.0, ..default() }).anti_tiling, "switch off");
        assert!(NifSurfaceKey::from(&NifSurface { terrain_repeat: 256.0, anti_tiling: true, ..default() }).anti_tiling);
        // A landscape material is a terrain layer (its blended layers take the ambient
        // occlusion), with anti-tiling or without; a repeat it cannot place with is not.
        assert!(NifSurfaceKey::from(&NifSurface { terrain_repeat: 256.0, ..default() }).terrain_layer);
        assert!(!NifSurfaceKey::from(&NifSurface::default()).terrain_layer);
        assert!(!NifSurfaceKey::from(&NifSurface { terrain_repeat: -1.0, ..default() }).terrain_layer);
        // #3789: its main pass, and no other, leaves the diffuse texture's alpha out.
        let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
        terrain_layer_def(&mut d);
        assert_eq!(d.fragment.unwrap().shader_defs, vec![ShaderDefVal::from("TERRAIN_LAYER")]);
        let mut prepass = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
        prepass.vertex.shader_defs.push("PREPASS_PIPELINE".into());
        terrain_layer_def(&mut prepass);
        assert!(prepass.fragment.unwrap().shader_defs.is_empty());
        for line in [
            "    @if(TERRAIN_LAYER && !TERRAIN_ANTI_TILING) pbr_input.material.base_color.a = standard_material(in.instance_index).base_color.a;",
            "    @if(TERRAIN_LAYER && !TERRAIN_ANTI_TILING && VERTEX_COLORS) pbr_input.material.base_color.a *= vin.color.a;",
        ] {
            assert!(include_str!("nif_material.wesl").contains(line), "{line}");
        }
        assert!(crate::terrain_sampling::PBR_SOURCE.contains("p.material.base_color = vec4(p.material.base_color.rgb * terrain_base_diffuse(in.instance_index, standard.flags, taps, fp).rgb, p.material.base_color.a);"), "anti-tiled too");
        assert_eq!(NifSurfaceUniform::from(&NifSurface { terrain_repeat: 300.0, ..default() }).terrain, Vec4::new(300.0, 0.0, 0.0, 0.0));
        assert_eq!(NifSurfaceUniform::from(&NifSurface::default()).terrain, Vec4::ZERO);
        assert_eq!(NifSurfaceUniform::from(&NifSurface { terrain_repeat: -1.0, anti_tiling: true, ..default() }).terrain, Vec4::ZERO);
        // An authored set's metal gain rides in the spare y lane (#2981), beside the repeat.
        assert_eq!(NifSurfaceUniform::from(&NifSurface { terrain_repeat: 300.0, metal_gain: 12.0, ..default() }).terrain, Vec4::new(300.0, 12.0, 0.0, 0.0));
        assert_eq!(NifSurfaceUniform::from(&NifSurface { metal_gain: 1.0, ..default() }).terrain, Vec4::new(0.0, 1.0, 0.0, 0.0));
        assert!(!NifSurfaceKey::from(&NifSurface { metal_gain: 12.0, ..default() }).terrain_layer, "a metal gain makes no landscape material");
        assert!(!NifSurfaceKey::from(&NifSurface::default()).pipboy_screen);
        assert!(include_str!("nif_material.wesl").contains("@if(PIPBOY_SCREEN)"));
        assert_eq!(FIRST_PERSON_DEPTH_SHARE, 0.015625);
    }

    /// The Pip-Boy screen's values reach the shaders: the last two fields of the uniform,
    /// in the same order in the shaders' struct, read by the screen's picture; all zero
    /// on every other shape.
    #[test]
    fn the_pipboy_screen_values_are_the_uniforms_last_fields() {
        let a = Vec4::new(0.25, 0.9, 0.06, 0.8);
        let b = Vec4::new(0.75, 0.005, 0.0, 0.0);
        let u = NifSurfaceUniform::from(&NifSurface { pipboy_a: a, pipboy_b: b, ..default() });
        assert_eq!((u.pipboy_a, u.pipboy_b), (a, b));
        let d = NifSurface::default();
        assert_eq!((d.pipboy_a, d.pipboy_b), (Vec4::ZERO, Vec4::ZERO));
        let bindings = include_str!("nif_surface_bindings.wesl");
        let (soft, pa, pb) = (bindings.find("    soft: vec4<f32>,").unwrap(), bindings.find("    pipboy_a: vec4<f32>,").unwrap(), bindings.find("    pipboy_b: vec4<f32>,").unwrap());
        assert!(soft < pa && pa < pb, "after soft, in order");
        assert_eq!(bindings[pb..].find('}'), bindings[pb..].find("\n}").map(|i| i + 1), "pipboy_b is the struct's last field");
        let shader = include_str!("nif_material.wesl");
        assert!(shader.contains("surface.pipboy_a, surface.pipboy_b, in.position.xy"));
    }

    /// The metal gain lane (#2981): the uniform's `terrain.y` is read by the main pass's lift
    /// only, under the reflections' opt-in in a view with a cube, on authored materials; the
    /// prepass and anti-tiling read `terrain.x` alone, so the lane was spare.
    #[test]
    fn the_metal_gain_is_read_from_terrain_y_by_the_opted_in_lift_only() {
        let shader = include_str!("nif_material.wesl");
        let prepass = include_str!("nif_prepass.wesl");
        let bindings = include_str!("nif_surface_bindings.wesl");
        let lift: Vec<&str> = shader.lines().filter(|l| !l.trim_start().starts_with("//") && l.contains("terrain.y")).collect();
        assert_eq!(lift.len(), 1, "one reader: {lift:?}");
        assert!(lift[0].trim_start().starts_with("@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) if surface.emissive_rule.w > 0.5 && nvf_view_has_cube() {"), "{}", lift[0]);
        assert!(lift[0].contains("nvf_metal_base(pbr_input.material.base_color.rgb, surface.terrain.y, pbr_input.material.metallic)"));
        assert!(!prepass.contains("terrain.y") && !bindings.contains(".terrain.y"));
        assert!(!shader.contains("NVF_PBR_METAL_LIFT"), "the experiment's defs are retired");
        assert!(shader.contains("@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) fn nvf_metal_base("));
    }

    /// #5131: under Physical lighting with reflections off authored materials are metallic
    /// (authored.rs `authored_metallic`), so the main pass gets the metal def: the hold in views
    /// without a cube and the metal gain's lift compile in (nif_material.wesl), while the
    /// reflection weight stays under the reflections' opt-in. Without either, no def.
    #[test]
    fn the_metal_def_follows_reflections_or_physical_lighting() {
        assert_eq!(metal_defs(false, false), &[] as &[&str]);
        assert_eq!(metal_defs(true, false), &[METAL_DEF]);
        assert_eq!(metal_defs(false, true), &[METAL_DEF]);
        assert_eq!(metal_defs(true, true), &[METAL_DEF]);
        let shader = include_str!("nif_material.wesl");
        for needle in [
            "@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) fn nvf_view_has_cube()",
            "@if((NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP && !PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::light_probes;",
            "@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && !ENVIRONMENT_MAP) if surface.emissive_rule.w > 0.5 {",
            "@if(!PREPASS_PIPELINE && (NVF_PBR_REFLECT || NVF_PBR_METAL) && ENVIRONMENT_MAP) if surface.emissive_rule.w > 0.5 && !nvf_view_has_cube() {",
        ] {
            assert_eq!(shader.matches(needle).count(), 1, "{needle}");
        }
        // The reflection weight (the legacy materials' zero) is the opt-in's alone.
        let weight = shader.lines().find(|l| l.contains("let reflect_weight = ")).expect("the reflection weight");
        let block = shader[..shader.find(weight).unwrap()].lines().last().unwrap();
        assert_eq!(block.trim(), "@if(!PREPASS_PIPELINE && NVF_PBR_REFLECT && ENVIRONMENT_MAP) {");
    }

    /// CPU mirror of the shaders' edge formula (nif_material.wesl, tree.wesl).
    fn edge(alpha: f32, cutoff: f32, width: f32) -> f32 {
        ((alpha - cutoff) / width.max(0.0001) + 1.0).clamp(0.0, 1.0)
    }

    #[test]
    fn soft_distance_follows_small_shapes() {
        assert_eq!(soft_distance(0.0), SOFT_DISTANCE);
        assert_eq!(soft_distance(2_000.0), SOFT_DISTANCE);
        assert!((soft_distance(58.5) - 14.625).abs() < 1e-4);
        assert_eq!(soft_distance(1.0), 1.0);
    }

    #[test]
    fn a_card_placed_at_a_fifth_fades_over_a_fifth() {
        // A glow card 64 units across in its model, the model's own scale of it 1.
        let soft = Vec4::new(soft_distance(64.0), 64.0, 1.0, 0.0);
        assert_eq!(soft.x, 16.0);
        // Placed at scale 1: the stored distance, exactly.
        assert_eq!(placed_soft_distance(soft, Mat3::from_diagonal(Vec3::splat(1.0))), soft.x);
        // Rounding on the way to the shader changes nothing.
        assert_eq!(placed_soft_distance(soft, Mat3::from_diagonal(Vec3::splat(1.0 + SOFT_SCALE_SAME / 2.0))), soft.x);
        // Placed at 0.2 the card is 12.8 units across and fades over a quarter of that.
        assert!((placed_soft_distance(soft, Mat3::from_diagonal(Vec3::splat(0.2))) - 3.2).abs() < 1e-4);
        // Placed at 2 it is 128 across.
        assert!((placed_soft_distance(soft, Mat3::from_diagonal(Vec3::splat(2.0))) - 32.0).abs() < 1e-4);
        // The same card scaled by its model (0.5) and placed at scale 1 keeps the stored
        // distance; placed at 0.2 it is drawn at a fifth of its model's size.
        let in_model = Vec4::new(soft_distance(64.0), 64.0, 0.5, 0.0);
        assert_eq!(placed_soft_distance(in_model, Mat3::from_diagonal(Vec3::splat(0.5))), in_model.x);
        assert!((placed_soft_distance(in_model, Mat3::from_diagonal(Vec3::splat(0.1))) - 3.2).abs() < 1e-4);
        // The limits hold as drawn: a large sheet placed small is not held at the most,
        // a tiny one placed large is not held at the least.
        let sheet = Vec4::new(soft_distance(1_000.0), 1_000.0, 1.0, 0.0);
        assert_eq!(sheet.x, SOFT_DISTANCE);
        assert!((placed_soft_distance(sheet, Mat3::from_diagonal(Vec3::splat(0.5))) - 125.0).abs() < 1e-3);
        assert_eq!(placed_soft_distance(sheet, Mat3::from_diagonal(Vec3::splat(2.0))), SOFT_DISTANCE);
        let speck = Vec4::new(soft_distance(2.0), 2.0, 1.0, 0.0);
        assert_eq!(placed_soft_distance(speck, Mat3::from_diagonal(Vec3::splat(0.5))), 1.0);
        assert!((placed_soft_distance(speck, Mat3::from_diagonal(Vec3::splat(10.0))) - 5.0).abs() < 1e-4);
        // Drawn at scale 0 (a node animated to nothing): the shader's clamp gives the
        // least distance, 1 unit, and so does the mirror (not the most, as a side of 0
        // would give through `soft_distance`).
        assert_eq!(placed_soft_distance(soft, Mat3::from_diagonal(Vec3::splat(0.0))), 1.0);
        assert_eq!(placed_soft_distance(sheet, Mat3::from_diagonal(Vec3::splat(0.0))), 1.0);
    }

    #[test]
    fn a_stretched_card_keeps_its_model_size_distance() {
        let soft = Vec4::new(soft_distance(64.0), 64.0, 1.0, 0.0);
        // Stretched along one axis (a beam drawn to its length): the stored distance.
        assert_eq!(placed_soft_distance(soft, Mat3::from_diagonal(Vec3::new(0.5, 40.0, 0.5))), soft.x);
        assert_eq!(placed_soft_distance(soft, Mat3::from_diagonal(Vec3::new(0.2, 0.2, 0.3))), soft.x);
        // Axes within SOFT_SCALE_UNIFORM of each other (rounding of a uniform scale) still
        // count as uniform.
        let nearly = Vec3::new(0.2, 0.2 * (1.0 - SOFT_SCALE_UNIFORM / 2.0), 0.2);
        assert!((placed_soft_distance(soft, Mat3::from_diagonal(nearly)) - 3.2).abs() < 1e-4);
    }

    #[test]
    fn a_sheared_card_keeps_its_model_size_distance() {
        let soft = Vec4::new(soft_distance(64.0), 64.0, 1.0, 0.0);
        // A card turned so that each of its axes leans equally on y, under a node stretched
        // (1, 10, 1): the stretch times the turn, whose three columns are all sqrt(34) long.
        let turn = Mat3::from_cols(
            Vec3::new(1.0, -1.0, 0.0) / 2.0f32.sqrt(),
            Vec3::new(1.0, 1.0, 1.0) / 3.0f32.sqrt(),
            Vec3::new(1.0, 1.0, -2.0) / 6.0f32.sqrt(),
        )
        .transpose();
        let sheared = Mat3::from_diagonal(Vec3::new(1.0, 10.0, 1.0)) * turn;
        let axes = [sheared.x_axis.length(), sheared.y_axis.length(), sheared.z_axis.length()];
        for a in axes {
            assert!((a - 34.0f32.sqrt()).abs() < 1e-4, "{axes:?}");
        }
        // The axis test alone takes it for uniform; the volume (10, not 34^1.5) does not.
        assert!((sheared.determinant().abs() - 10.0).abs() < 1e-3);
        assert_eq!(placed_soft_distance(soft, sheared), soft.x);
        // A mirrored uniform scale counts as uniform: placed at a fifth, a fifth.
        let mirrored = Mat3::from_diagonal(Vec3::new(-0.2, 0.2, 0.2));
        assert!(mirrored.determinant() < 0.0);
        assert!((placed_soft_distance(soft, mirrored) - 3.2).abs() < 1e-4);
        // And a turned uniform scale.
        let turned = Mat3::from_quat(Quat::from_rotation_z(1.0)) * 0.2;
        assert!((placed_soft_distance(soft, turned) - 3.2).abs() < 1e-4);
    }

    #[test]
    fn a_soft_shape_without_its_size_or_model_scale_keeps_its_distance() {
        // Every soft shape but a billboard glow card, particles and shapes built outside a
        // model (actor parts, the viewer) store no side, or no model scale.
        assert_eq!(placed_soft_distance(Vec4::new(30.0, 0.0, 0.0, 0.0), Mat3::from_diagonal(Vec3::splat(0.2))), 30.0);
        assert_eq!(placed_soft_distance(Vec4::new(16.0, 64.0, 0.0, 0.0), Mat3::from_diagonal(Vec3::splat(0.2))), 16.0);
        // A shape that faded before #8385, with its model scale stored but no side.
        for scale in [0.2, 0.4, 3.0] {
            assert_eq!(placed_soft_distance(Vec4::new(16.0, 0.0, 1.0, 0.0), Mat3::from_diagonal(Vec3::splat(scale))), 16.0);
        }
        // Not soft: stays 0.
        assert_eq!(placed_soft_distance(Vec4::ZERO, Mat3::from_diagonal(Vec3::splat(0.2))), 0.0);
    }

    #[test]
    fn largest_axis_scale_reads_a_placed_scale() {
        use bevy::math::Affine3A;
        let t = Affine3A::from_scale_rotation_translation(Vec3::splat(0.2), Quat::from_rotation_z(1.0), Vec3::new(10.0, 64.0, 0.0));
        assert!((largest_axis_scale(&t) - 0.2).abs() < 1e-6);
        assert_eq!(largest_axis_scale(&Affine3A::IDENTITY), 1.0);
    }

    #[test]
    fn the_shader_places_the_soft_distance_by_the_same_numbers() {
        let wesl = include_str!("nif_material.wesl");
        for line in [
            format!("const SOFT_DISTANCE: f32 = {SOFT_DISTANCE:?};"),
            format!("const SOFT_SIZE_SHARE: f32 = {SOFT_SIZE_SHARE:?};"),
            format!("const SOFT_SCALE_SAME: f32 = {SOFT_SCALE_SAME:?};"),
            format!("const SOFT_SCALE_UNIFORM: f32 = {SOFT_SCALE_UNIFORM:?};"),
        ] {
            assert!(wesl.contains(&line), "nif_material.wesl lacks `{line}`");
        }
        // The formula, line by line (trimmed, so CRLF and LF checkouts read alike).
        let lines: Vec<&str> = wesl.lines().map(str::trim).collect();
        for line in [
            "let axes = vec3(length(m[0].xyz), length(m[1].xyz), length(m[2].xyz));",
            "let scale = max(axes.x, max(axes.y, axes.z));",
            "let volume = abs(determinant(mat3x3(m[0].xyz, m[1].xyz, m[2].xyz)));",
            "let uniform = min(axes.x, min(axes.y, axes.z)) >= scale * (1.0 - SOFT_SCALE_UNIFORM) && volume >= scale * scale * scale * (1.0 - 3.0 * SOFT_SCALE_UNIFORM);",
            "let ratio = scale / max(soft.z, 1e-6);",
            "let placed = clamp(soft.y * ratio * SOFT_SIZE_SHARE, 1.0, SOFT_DISTANCE);",
            "return select(soft.x, placed, soft.x > 0.0 && soft.y > 0.0 && soft.z > 0.0 && uniform && abs(ratio - 1.0) > SOFT_SCALE_SAME);",
            "@if(!PREPASS_PIPELINE && NVF_SOFT_FADE) let distance = placed_soft_distance(soft, ii);",
        ] {
            assert!(lines.contains(&line), "nif_material.wesl lacks the line `{line}`");
        }
    }

    #[test]
    fn soft_intersections_for_unlit_added_and_blended_shapes_only() {
        // Beams and glows (added), smoke and particles (blended), premultiplied.
        for mode in [AlphaMode::Add, AlphaMode::Blend, AlphaMode::Premultiplied] {
            assert!(soft_intersections(mode, true, false, false));
        }
        // Not lit shapes (glass), multiply cards, solid or cut-out shapes, decals or
        // refracting shells.
        assert!(!soft_intersections(AlphaMode::Blend, false, false, false));
        assert!(!soft_intersections(AlphaMode::Multiply, true, false, false));
        assert!(!soft_intersections(AlphaMode::Opaque, true, false, false));
        assert!(!soft_intersections(AlphaMode::Mask(0.5), true, false, false));
        // Decal-flagged shapes are included (the along-the-surface rule keeps decals).
        assert!(!soft_intersections(AlphaMode::Add, true, true, false));
        // Burning neon keeps its full strength against the wall it is mounted on.
        assert!(!soft_intersections(AlphaMode::Blend, true, false, true));
    }

    #[test]
    fn soft_edge_covers_what_the_alpha_test_keeps() {
        // `width` is how much the alpha changes across one pixel.
        for (cutoff, width) in [(0.5, 0.25), (0.36, 0.05), (128.5 / 255.0, 1.0)] {
            // At and above the cutoff (where the depth prepass writes depth): all samples.
            assert_eq!(edge(cutoff, cutoff, width), 1.0);
            assert_eq!(edge(1.0, cutoff, width), 1.0);
            // One pixel's change below the cutoff: nothing; half way: half the samples.
            assert_eq!(edge(cutoff - width, cutoff, width), 0.0);
            assert!((edge(cutoff - width / 2.0, cutoff, width) - 0.5).abs() < 1e-5);
        }
        // Constant alpha (no change across the pixel): the plain alpha test.
        assert_eq!(edge(0.49, 0.5, 0.0), 0.0);
        assert_eq!(edge(0.5, 0.5, 0.0), 1.0);
    }

    #[test]
    fn multiply_blend_factor() {
        let display = |v: Vec3| v.powf(1.0 / MULTIPLY_GAMMA);
        let close = |a: Vec3, b: [f32; 3]| (a - Vec3::from_array(b)).abs().max_element() < 0.005;
        // Rex's skull cap (rex_skullcap.nif `##SkullCap:0`): a flat texture of sRGB
        // (49, 87, 117), emissive colour 0.19 × multiplier 12. In the dark it leaves what
        // lies behind at texture × 2.28 in display values, blue held at 1: a light blue
        // glass, not black.
        let texture = Vec3::new(49.0, 87.0, 117.0) / 255.0;
        let emissive = texture.powf(MULTIPLY_GAMMA) * display_emissive(0.190_283_18 * 12.0);
        assert!(close(display(multiply_factor(Vec3::ZERO, emissive)), [0.439, 0.779, 1.0]));
        // Light on the cap adds in display values and cannot pass 1.
        let lit = Vec3::splat(0.25f32.powf(MULTIPLY_GAMMA));
        assert!(close(display(multiply_factor(lit, emissive)), [0.689, 1.0, 1.0]));
        // Without emissive light the factor is the shape's colour: an unlit shadow overlay
        // darkens by its vertex colour, white changes nothing and black hides.
        assert!(close(multiply_factor(Vec3::splat(0.5), Vec3::ZERO), [0.5; 3]));
        assert!(close(multiply_factor(Vec3::ONE, Vec3::ZERO), [1.0; 3]));
        assert!(close(multiply_factor(Vec3::splat(4.0), Vec3::ZERO), [1.0; 3]));
        assert!(close(multiply_factor(Vec3::ZERO, Vec3::ZERO), [0.0; 3]));
        // An emissive value of 1 is 1 in both spaces; larger ones grow by the gamma.
        assert_eq!(display_emissive(1.0), 1.0);
        assert!((display_emissive(2.0) - 2f32.powf(2.2)).abs() < 1e-6);
        assert_eq!(display_emissive(-1.0), 0.0);
    }

    #[test]
    fn additive_blend_in_display_values() {
        let display = |v: Vec3| v.powf(1.0 / MULTIPLY_GAMMA);
        let linear = |v: Vec3| v.powf(MULTIPLY_GAMMA);
        // The display value of a frame `behind` (display) once a shape of display colour
        // `colour` and alpha `a` is added.
        let shown = |colour: Vec3, a: f32, behind: Vec3| display(linear(behind) + add_display(linear(colour), a, linear(behind)));
        let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 0.002;
        let grey = Vec3::splat;
        // The Saloon's window rays (indfxlightrays01.nif): white, vertex alpha 0.1 at
        // most. The game adds 0.1 to the display value whatever lies behind; alpha^1.5
        // (the rule before) added 0.21 on black and 0.05 on a wall of 0.3.
        assert!(close(shown(Vec3::ONE, 0.1, Vec3::ZERO), grey(0.1)));
        assert!(close(shown(Vec3::ONE, 0.1, grey(0.3)), grey(0.4)));
        // The Strip's lamp beams (fxlightbeamnvstrip.nif): white, vertex alpha 0.25 at
        // most, on the night sky: 0.25, not the 0.39 of alpha^1.5.
        assert!(close(shown(Vec3::ONE, 0.25, Vec3::ZERO), grey(0.25)));
        // The Big MT's sky beams (nvdlc03imposterbeamblue.nif): texture (0, 207, 255),
        // emissive white × 10, vertex alpha 0.15 at the core, over a night sky of
        // (17, 17, 33): 1.5 × the texture is added, past white in green and blue.
        let texture = Vec3::new(0.0, 207.0, 255.0) / 255.0;
        let sky = Vec3::new(17.0, 17.0, 33.0) / 255.0;
        let beam = linear(texture) * display_emissive(10.0);
        assert!(close(shown(display(beam), 0.15, sky), sky + texture * 1.5));
        // A ONE / ONE shape (alpha 1) on black adds its colour as it is.
        let c = Vec3::new(0.2, 0.5, 0.9);
        assert!(close(add_display(c, 1.0, Vec3::ZERO), c));
        // The sum is held to ADD_DISPLAY_MAX; a frame brighter than that gets nothing and
        // loses nothing.
        let flash = Vec3::splat(display_emissive(0.99 * 30.0));
        assert!(close(shown(display(flash), 1.0, Vec3::ZERO), grey(ADD_DISPLAY_MAX)));
        assert_eq!(add_display(flash, 1.0, grey(9.0)), Vec3::ZERO);
        // No alpha adds nothing.
        assert!(close(add_display(Vec3::ONE, 0.0, grey(0.2)), Vec3::ZERO));
    }

    #[test]
    fn additive_values_that_are_no_numbers_add_nothing() {
        // #6248: the frame copy behind an additive shape, or its colour or alpha, holding NaN
        // or infinity. Each such channel adds nothing; the finite channels are as before.
        let white = Vec3::ONE;
        let wall = Vec3::new(0.3, 0.2, 0.08);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let behind = Vec3::new(bad, 0.2, 0.08);
            let added = add_display(white, 0.25, behind);
            assert!(added.is_finite(), "{bad}: {added}");
            assert_eq!(added.x, 0.0, "{bad}: a channel the copy does not hold gets nothing");
            assert_eq!(added.yz(), add_display(white, 0.25, wall).yz(), "{bad}: the others as before");
            // As a colour or alpha of 0 adds: nothing, to the rounding of the 2.2 power's round trip.
            assert!(add_display(Vec3::new(1.0, bad, 1.0), 0.25, wall).y.abs() < 1e-6, "{bad}: a colour channel counts as 0");
            assert!(add_display(white, bad, wall).abs().max_element() < 1e-6, "{bad}: an alpha counts as 0");
        }
        // Finite inputs: the same numbers as the rule without the guard.
        let unguarded = |colour: Vec3, alpha: f32, behind: Vec3| {
            let behind = behind.max(Vec3::ZERO);
            let shown = behind.powf(1.0 / MULTIPLY_GAMMA);
            let added = colour.max(Vec3::ZERO).powf(1.0 / MULTIPLY_GAMMA) * alpha.clamp(0.0, 1.0);
            let sum = (shown + added).min(shown.max(Vec3::splat(ADD_DISPLAY_MAX)));
            (sum.powf(MULTIPLY_GAMMA) - behind).max(Vec3::ZERO)
        };
        for (colour, alpha, behind) in [(white, 0.25, wall), (white, 0.1, Vec3::ZERO), (Vec3::new(0.2, 0.5, 0.9), 1.0, Vec3::splat(9.0)), (Vec3::splat(-1.0), 2.0, Vec3::splat(-0.5))] {
            assert_eq!(add_display(colour, alpha, behind), unguarded(colour, alpha, behind));
        }
    }

    #[test]
    fn the_shader_guards_additive_values_as_the_cpu_does() {
        let shader = include_str!("nif_material.wesl").replace("\r\n", "\n");
        assert!(shader.contains("return (bitcast<vec3<u32>>(v) & vec3(0x7f800000u)) != vec3(0x7f800000u);"));
        let body = &shader[shader.find("fn add_display(").expect("add_display")..];
        let body = &body[..body.find("\n}\n").expect("its end")];
        for line in [
            "let finite = finite3(behind);",
            "let b = max(select(vec3(0.0), behind, finite), vec3(0.0));",
            "let c = select(vec3(0.0), colour, finite3(colour));",
            "let alpha = select(0.0, a, finite3(vec3(a)).x);",
            "return select(vec3(0.0), max(pow(sum, vec3(2.2)) - b, vec3(0.0)), finite);",
        ] {
            assert!(body.contains(line), "{line}");
        }
    }

    #[test]
    fn the_add_display_aid_reads_its_words() {
        assert_eq!(AddDisplayAid::parse(None), AddDisplayAid::Off);
        assert_eq!(AddDisplayAid::parse(Some("")), AddDisplayAid::Off);
        assert_eq!(AddDisplayAid::parse(Some("0")), AddDisplayAid::Off);
        assert_eq!(AddDisplayAid::parse(Some(" Copy ")), AddDisplayAid::Copy);
        assert_eq!(AddDisplayAid::parse(Some("LINEAR")), AddDisplayAid::Linear);
        assert_eq!(AddDisplayAid::Off.def(), None);
        assert_eq!(AddDisplayAid::Linear.def(), Some("ADD_LINEAR"));
        assert_eq!(AddDisplayAid::Copy.def(), Some("NVF_ADD_SHOW_COPY"));
        // Off where nothing set it (the viewer, the tests).
        assert_eq!(add_display_aid(), AddDisplayAid::Off);
        let shader = include_str!("nif_material.wesl");
        assert!(shader.contains("@if(!ADD_LINEAR && !NVF_ADD_SHOW_COPY) out.color = vec4(add_display(fogged, add_a, behind), 0.0);"));
        assert!(shader.contains("@if(!ADD_LINEAR && NVF_ADD_SHOW_COPY) out.color = vec4(behind, 1.0);"));
    }

    #[test]
    fn the_add_display_aid_goes_to_premultiplied_main_passes_only() {
        let fragment_defs = |d: &RenderPipelineDescriptor| d.fragment.as_ref().map(|f| f.shader_defs.clone()).unwrap_or_default();
        for aid in [AddDisplayAid::Linear, AddDisplayAid::Copy] {
            let def = ShaderDefVal::from(aid.def().unwrap());
            let mut added = main_pipeline(1, None);
            add_display_aid_def(&mut added, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, aid);
            assert_eq!(fragment_defs(&added), vec![def.clone()], "{aid:?}: premultiplied main pass");
            // Once, also where the shape's own `add_linear` gave the def already.
            add_display_aid_def(&mut added, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, aid);
            assert_eq!(fragment_defs(&added).len(), 1, "{aid:?}: once");
            for blend in [MeshPipelineKey::BLEND_OPAQUE, MeshPipelineKey::BLEND_ALPHA, MeshPipelineKey::BLEND_MULTIPLY, MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE] {
                let mut other = main_pipeline(1, None);
                add_display_aid_def(&mut other, blend, aid);
                assert!(fragment_defs(&other).is_empty(), "{aid:?}: {blend:?}");
            }
            let mut prepass = main_pipeline(1, None);
            prepass.vertex.shader_defs.push("PREPASS_PIPELINE".into());
            add_display_aid_def(&mut prepass, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, aid);
            assert!(fragment_defs(&prepass).is_empty(), "{aid:?}: prepass");
        }
        let mut off = main_pipeline(1, None);
        add_display_aid_def(&mut off, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, AddDisplayAid::Off);
        assert!(fragment_defs(&off).is_empty(), "off");
    }

    #[test]
    fn fog_dims_added_light_and_adds_no_fog_colour() {
        // Bevy's linear fog: mix(colour, fog colour, k) (bevy_pbr render/fog.wesl).
        let fog = Vec3::new(0.30, 0.18, 0.05);
        let fogged = |c: Vec3, k: f32| c.lerp(fog, k);
        let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-6;
        // The Gomorrah sconce's glow card (neoclassicalsconce.nif, NeoclassicalSconce:9):
        // ONE / ONE, no texture, unlit vertex colour 0.34 (display) at the bowl, black at
        // the rim. Its black rim adds nothing at any fog; fogged as a surface it added the
        // fog colour (#2435).
        for k in [0.0, 0.3, 1.0] {
            assert!(close(fogged_addition(fogged(Vec3::ZERO, k), fogged(Vec3::ZERO, k)), Vec3::ZERO));
        }
        assert!(fogged(Vec3::ZERO, 0.3).max_element() > 0.05);
        // The bowl's edge: the colour dimmed by the fog, without its colour.
        let bowl = Vec3::new(0.34, 0.32, 0.27).powf(MULTIPLY_GAMMA);
        assert!(close(fogged_addition(fogged(bowl, 0.3), fogged(Vec3::ZERO, 0.3)), bowl * 0.7));
        // No fog: the colour whole. Thick fog: nothing.
        assert!(close(fogged_addition(fogged(bowl, 0.0), fogged(Vec3::ZERO, 0.0)), bowl));
        assert!(close(fogged_addition(fogged(bowl, 1.0), fogged(Vec3::ZERO, 1.0)), Vec3::ZERO));
        // Bevy's atmospheric fog (colour × (1 − e) + fog × i) as well.
        let atmospheric = |c: Vec3| c * 0.6 + fog * 0.5;
        assert!(close(fogged_addition(atmospheric(bowl), atmospheric(Vec3::ZERO)), bowl * 0.6));
    }

    #[test]
    fn emissive_in_display_values_for_multiply_and_additive_shapes() {
        assert!(emissive_in_display(AlphaMode::Multiply));
        assert!(emissive_in_display(AlphaMode::Add));
        assert!(!emissive_in_display(AlphaMode::Blend));
        assert!(!emissive_in_display(AlphaMode::Opaque));
    }

    #[test]
    fn unlit_blend_colour() {
        let display = |v: f32| v.powf(1.0 / MULTIPLY_GAMMA);
        let linear = |v: f32| v.powf(MULTIPLY_GAMMA);
        // Bevy's blend of a colour (display) with the factor on it, over `behind`.
        let blend = |colour: f32, a: f32, behind: f32| display(linear(colour) * blend_colour_scale(a) * a + linear(behind) * (1.0 - a));
        // Grey 0.5 smoke at alpha 0.3 over black: 0.15 in display values, 0.29 as
        // blended before; now 0.22.
        assert!((blend(0.5, 0.3, 0.0) - 0.220).abs() < 0.002, "{}", blend(0.5, 0.3, 0.0));
        assert!((display(linear(0.5) * 0.3) - 0.290).abs() < 0.002);
        // The colour term is colour × alpha^BLEND_ALPHA_POWER.
        assert!((blend_colour_scale(0.3) * 0.3 - 0.3f32.powf(BLEND_ALPHA_POWER)).abs() < 1e-6);
        // Over a backdrop of its own colour it stays near it (display 0.5).
        assert!((blend(0.5, 0.3, 0.5) - 0.5).abs() < 0.04);
        // Full and no alpha are unchanged.
        assert_eq!(blend_colour_scale(1.0), 1.0);
        assert_eq!(blend_colour_scale(0.0), 0.0);
        assert_eq!(blend_colour_scale(2.0), 1.0);
    }

    #[test]
    fn lit_glass_blends_about_as_in_display_values() {
        let display = |v: f32| v.powf(1.0 / MULTIPLY_GAMMA);
        let linear = |v: f32| v.powf(MULTIPLY_GAMMA);
        // The drinking glass of #5910 (drinkingglass01.nif, KitchenUtensils01.dds: alpha
        // about 0.58 on the glass), lit to display 0.35 over a dark bar wall (display 0.1).
        let (lit, a, behind) = (0.35, 0.58, 0.1);
        let game = lit * a + behind * (1.0 - a);
        let bevy = display(linear(lit) * a + linear(behind) * (1.0 - a));
        let ours = display(linear(lit) * blend_colour_scale(a) * a + linear(behind) * (1.0 - a));
        // Linear light made a film 0.03 brighter than the display-value blend; the factor
        // brings it within 0.005.
        assert!(bevy - game > 0.03, "{bevy} {game}");
        assert!((ours - game).abs() < 0.005, "{ours} {game}");
    }

    #[test]
    fn lit_blend_display_def_on_plain_blends_of_the_main_pass_only() {
        let main = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
        let mut prepass = main.clone();
        prepass.vertex.shader_defs.push("PREPASS_PIPELINE".into());
        let glass = NifSurfaceKey::from(&NifSurface::default());
        let blend = MeshPipelineKey::BLEND_ALPHA;
        assert!(lit_blend_display_applies(&main, blend, &glass, false));
        // Not glass alone: any other lit plain blend, a decal among them, takes it too
        // (nif.md §6 "Alpha blend of lit glass").
        assert!(lit_blend_display_applies(&main, blend, &NifSurfaceKey::from(&NifSurface { decal: true, ..default() }), false));
        // Not in a prepass, nor under Physical lighting.
        assert!(!lit_blend_display_applies(&prepass, blend, &glass, false));
        assert!(!lit_blend_display_applies(&main, blend, &glass, true));
        // Not on opaque, premultiplied (window panes), additive or multiplied draws.
        for other in [MeshPipelineKey::BLEND_OPAQUE, MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, MeshPipelineKey::BLEND_MULTIPLY] {
            assert!(!lit_blend_display_applies(&main, other, &glass, false), "{other:?}");
        }
        // Not on hair, landscape layers or the Pip-Boy screen.
        for surface in [
            NifSurface { hair: true, ..default() },
            NifSurface { terrain_repeat: 256.0, ..default() },
            NifSurface { pipboy_screen: true, ..default() },
        ] {
            assert!(!lit_blend_display_applies(&main, blend, &NifSurfaceKey::from(&surface), false), "{surface:?}");
        }
    }

    #[test]
    fn ambient_occlusion_policy_opts_in_decals_and_terrain_leaves_hair_out_and_opts_out_refract() {
        let ao_def = ShaderDefVal::from(AMBIENT_OCCLUSION_DEF);
        let ao_key = MeshPipelineKey::NVF_AMBIENT_OCCLUSION;
        let has_ao = |d: &RenderPipelineDescriptor| {
            d.vertex.shader_defs.contains(&ao_def) && d.fragment.as_ref().is_some_and(|f| f.shader_defs.contains(&ao_def))
        };

        for surface in [
            NifSurface { decal: true, ..default() },
            NifSurface { terrain_repeat: 256.0, ..default() },
        ] {
            let key = NifSurfaceKey::from(&surface);
            // Main pass on a view with AO bindings opts in (and never duplicates).
            let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            apply_ambient_occlusion_policy(&mut d, &key, ao_key);
            assert!(has_ao(&d), "{key:?} should opt in to {AMBIENT_OCCLUSION_DEF}");
            apply_ambient_occlusion_policy(&mut d, &key, ao_key);
            assert_eq!(d.vertex.shader_defs.iter().filter(|s| **s == ao_def).count(), 1);
            assert_eq!(d.fragment.as_ref().unwrap().shader_defs.iter().filter(|s| **s == ao_def).count(), 1);

            // Without the view key bit, nothing is added.
            let mut no_key = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            apply_ambient_occlusion_policy(&mut no_key, &key, MeshPipelineKey::NONE);
            assert!(!has_ao(&no_key), "{key:?} without view bit");

            // Prepasses never get NVF_AMBIENT_OCCLUSION.
            let mut prepass = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            prepass.vertex.shader_defs.push("PREPASS_PIPELINE".into());
            apply_ambient_occlusion_policy(&mut prepass, &key, ao_key);
            assert!(!has_ao(&prepass), "{key:?} in prepass");
        }

        // Refracting shapes always opt out, even if already tagged or combined with decal.
        for surface in [
            NifSurface { refract: true, ..default() },
            NifSurface { refract: true, decal: true, ..default() },
        ] {
            let key = NifSurfaceKey::from(&surface);
            let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            d.vertex.shader_defs.push(ao_def.clone());
            d.fragment.as_mut().unwrap().shader_defs.push(ao_def.clone());
            apply_ambient_occlusion_policy(&mut d, &key, ao_key);
            assert!(!d.vertex.shader_defs.contains(&ao_def), "{key:?} vertex opt-out");
            assert!(!d.fragment.as_ref().unwrap().shader_defs.contains(&ao_def), "{key:?} fragment opt-out");
        }

        // A multiply-blended decal or layer scales the surface behind it, which already took
        // the occlusion: it stays out. An alpha-blended decal still opts in.
        for surface in [NifSurface { decal: true, ..default() }, NifSurface { terrain_repeat: 256.0, ..default() }] {
            let key = NifSurfaceKey::from(&surface);
            let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            apply_ambient_occlusion_policy(&mut d, &key, ao_key | MeshPipelineKey::BLEND_MULTIPLY);
            assert!(!has_ao(&d), "{key:?} multiply-blended must stay without AO");
            let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            apply_ambient_occlusion_policy(&mut d, &key, ao_key | MeshPipelineKey::BLEND_ALPHA);
            assert!(has_ao(&d), "{key:?} alpha-blended still opts in");
        }

        // Plain blended shapes and blended depth-writing shapes (hair, blended cut-outs)
        // are not in the depth prepass and stay without AO.
        for surface in [NifSurface::default(), NifSurface { depth_write: true, ..default() }] {
            let key = NifSurfaceKey::from(&surface);
            let mut d = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..default() };
            apply_ambient_occlusion_policy(&mut d, &key, ao_key);
            assert!(!has_ao(&d), "{key:?} must stay without AO");
        }
    }

    /// An `@if` condition of nif_material.wesl (`!`, `&&`, `||`, brackets, def names) under
    /// the defs in `on`.
    fn gate_holds(gate: &str, on: &[&str]) -> bool {
        fn or(t: &mut std::iter::Peekable<std::vec::IntoIter<String>>, on: &[&str]) -> bool {
            let mut v = and(t, on);
            while t.peek().is_some_and(|x| x == "||") {
                t.next();
                v |= and(t, on);
            }
            v
        }
        fn and(t: &mut std::iter::Peekable<std::vec::IntoIter<String>>, on: &[&str]) -> bool {
            let mut v = not(t, on);
            while t.peek().is_some_and(|x| x == "&&") {
                t.next();
                v &= not(t, on);
            }
            v
        }
        fn not(t: &mut std::iter::Peekable<std::vec::IntoIter<String>>, on: &[&str]) -> bool {
            match t.next().expect("a term").as_str() {
                "!" => !not(t, on),
                "(" => {
                    let v = or(t, on);
                    assert_eq!(t.next().as_deref(), Some(")"));
                    v
                }
                name => on.contains(&name),
            }
        }
        let spaced = gate.replace('(', " ( ").replace(')', " ) ").replace('!', " ! ");
        let mut tokens = spaced.split_whitespace().map(str::to_owned).collect::<Vec<_>>().into_iter().peekable();
        let v = or(&mut tokens, on);
        assert!(tokens.next().is_none(), "{gate}: read to its end");
        v
    }

    /// #8261's siblings: the screen derivatives of the fragment's position that nif_material.wesl
    /// takes are taken of the camera-relative rebuild (bevy_pbr pbr_fragment.wesl
    /// `parallax_camera_relative_position`), not of the absolute f32 `in.world_position`, whose
    /// steps (0.0078 units at x ~ 70,000) are a large share of a close-up pixel's footprint:
    /// the hair strand direction, the iris shift, the mesh-to-terrain blend's steepness fade and
    /// gradients, the skin, leather and weave micro normal, the skin curvature's fallback, the
    /// anti-tiled landscape's coordinate change and the soft fade's two facings. The rebuild is
    /// taken once at nif_fragment's top, before any discard (the soft fade's two in soft_fade,
    /// where its derivatives are), and only in the variants that take one of these derivatives
    /// and have no ray-traced lighting compiled in (#8437: `NVF_RT_SHADOWS`, `NVF_RTGI_VOLUME`;
    /// a Radeon 780M lost the device with the rebuild beside the ray queries). There `camera_p`
    /// is the absolute position and the soft fade keeps its absolute facings, as on main; the
    /// bounce volume's face (only in such shaders) is of the absolute position. Every gate is
    /// tried over every def combination, so every variant without a site composes the text it did.
    ///
    /// What it can catch: a `dpdx`/`dpdy`/`fwidth` of `in.world_position` or `world_pos` written
    /// in nif_material.wesl outside a ray-traced shader, a fed site put back, a use of `camera_p`
    /// beyond the sites, a gate out of step, the rebuild let into a ray-traced shader. What it
    /// cannot: a derivative taken inside another module's function of a value made from the
    /// absolute position (a coordinate, say) that the NIF path calls. The two such callees are
    /// checked by name here (`nvf_rtgi_face`, ray-traced shaders only, is given the absolute
    /// position; the landscape footprint, `terrain_footprint_from_derivatives`, takes none); a new
    /// one is not.
    #[test]
    fn position_derivatives_are_camera_relative() {
        let shader = include_str!("nif_material.wesl").replace("\r\n", "\n");
        // A gated line's condition (inside its `@if(...)`, to the matching bracket) and the rest.
        let split_gate = |line: &str| -> Option<(String, String)> {
            let inner = line.trim().strip_prefix("@if(")?;
            let mut depth = 1;
            let end = inner
                .char_indices()
                .find(|&(_, c)| {
                    depth += match c { '(' => 1, ')' => -1, _ => 0 };
                    depth == 0
                })?
                .0;
            Some((inner[..end].to_owned(), inner[end + 1..].to_owned()))
        };
        // The condition of the `@if(...)` the statement's line starts with.
        let gate_of = |statement: &str| -> String {
            let line = shader.lines().map(str::trim).find(|l| l.contains(statement)).unwrap_or_else(|| panic!("{statement}"));
            let (gate, rest) = split_gate(line).unwrap_or_else(|| panic!("{statement}: no gate"));
            assert!(rest.contains(statement), "{statement}: on the gate's line");
            gate
        };
        let defs = ["PREPASS_PIPELINE", "TERRAIN_ANTI_TILING", "MESH_TERRAIN_BLEND", "NVF_RTGI_VOLUME", "NVF_RT_SHADOWS", "NVF_SKIN_SSS", "NVF_EYE", "NVF_HAIR", "NVF_OUTFIT", "VERTEX_UVS_A", "VERTEX_UVS_B", "NVF_SOFT_FADE", "DEPTH_PREPASS"];
        let combinations = || {
            (0u32..1 << defs.len()).map(|bits| defs.iter().enumerate().filter(|&(i, _)| bits & (1u32 << i) != 0).map(|(_, d)| *d).collect::<Vec<&str>>())
        };
        let ray_traced = |on: &[&str]| on.contains(&"NVF_RT_SHADOWS") || on.contains(&"NVF_RTGI_VOLUME");
        // An absolute position's derivative only in a shader with the ray-traced lighting (#8437):
        // its gate holds in no combination without either def.
        let mut absolute_lines = 0;
        for line in shader.lines().filter(|l| !l.trim_start().starts_with("//")) {
            if ["dpdx(in.world_position", "dpdy(in.world_position", "fwidth(in.world_position", "dpdx(world_pos", "dpdy(world_pos", "fwidth(world_pos", "position_ndc_to_world("].iter().any(|a| line.contains(a)) {
                let (gate, _) = split_gate(line).unwrap_or_else(|| panic!("#8261: ungated: {line}"));
                assert!(combinations().all(|on| ray_traced(&on) || !gate_holds(&gate, &on)), "#8261: outside a ray-traced shader: {line}");
                absolute_lines += 1;
            }
        }
        assert_eq!(absolute_lines, 2, "the soft fade's two absolute facings, in ray-traced shaders only");
        let rebuild = "let camera_p = parallax_camera_relative_position(in.position);";
        let absolute = "let camera_p = in.world_position.xyz;";
        assert_eq!(shader.matches(rebuild).count(), 1);
        assert_eq!(shader.matches(absolute).count(), 1);
        let face = "nvf_rtgi_face(in.world_position.xyz);";
        assert_eq!(shader.matches(face).count(), 1);
        assert_eq!(gate_of(face), "NVF_RTGI_VOLUME && !PREPASS_PIPELINE");
        let sites = [
            "let terrain_wdx = dpdx(camera_p);",
            "let terrain_wdy = dpdy(camera_p);",
            "let skin_curv_raw = length(fwidth(skin_n_unit)) / max(length(fwidth(camera_p)), 1e-4);",
            "let eye_shift = eye_iris_shift(in.uv, dpdx(camera_p), dpdy(camera_p), dpdx(in.uv), dpdy(in.uv), select(-eye_n, eye_n, is_front), eye_v);",
            "let hair_dp_dx = dpdx(camera_p);",
            "let hair_dp_dy = dpdy(camera_p);",
            "let detail_dp_dx = dpdx(camera_p);",
            "let detail_dp_dy = dpdy(camera_p);",
            "let terrain_fp = terrain_footprint_from_derivatives(in.world_position, dpdx(camera_p), dpdy(camera_p), nif_surface(in.instance_index).terrain.x, standard_material(in.instance_index).uv_transform);",
        ];
        // Taken where the other derivatives are: nif_fragment's top level, before the
        // visibility dither, every discard and every block; each site after it.
        let fragment = shader.find("\nfn nif_fragment(").expect("nif_fragment");
        let opening = ") -> FragmentOutput {";
        let body = &shader[fragment + shader[fragment..].find(opening).unwrap() + opening.len()..];
        let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("nif_fragment: {needle}"));
        for taken in [at(rebuild), at(absolute)] {
            for later in ["visibility_range_dither(in.position", "discard;", "{"] {
                assert!(taken < at(later), "camera_p before {later}");
            }
            for site in sites {
                assert!(taken < at(site) && at(site) < at("discard;"), "{site}: after camera_p, before any discard");
            }
        }
        for site in sites {
            assert_eq!(shader.matches(site).count(), 1, "{site}");
        }
        let code_uses: usize = shader.lines().filter(|l| !l.trim_start().starts_with("//")).map(|l| l.matches("camera_p").count()).sum();
        assert_eq!(code_uses, 2 + 9 + 2, "camera_p: its two statements and the sites' uses (the iris shift's and the footprint's two each), no other");
        // The soft fade's facings: the surface behind at the prepass depth, the shape's own at
        // its frag coord, both camera-relative outside a ray-traced shader; inside one, the
        // absolute facings as on main.
        let soft = &shader[shader.find("fn soft_fade(").expect("soft_fade")..];
        let soft = &soft[..soft.find("\n}\n").expect("its end")];
        let soft_on = "!PREPASS_PIPELINE && NVF_SOFT_FADE && DEPTH_PREPASS";
        for (statement, gate) in [
            ("let scene = parallax_camera_relative_position(vec4(frag_coord.xy, max(depth, 1e-7), 1.0));", format!("{soft_on} && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME")),
            ("let own = parallax_camera_relative_position(frag_coord);", format!("{soft_on} && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME")),
            ("let own_n = cross(dpdx(own), dpdy(own));", format!("{soft_on} && !NVF_RT_SHADOWS && !NVF_RTGI_VOLUME")),
            ("let scene = position_ndc_to_world(frag_coord_to_ndc(vec4(frag_coord.xy, max(depth, 1e-7), 1.0)));", format!("{soft_on} && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)")),
            ("let own_n = cross(dpdx(world_pos), dpdy(world_pos));", format!("{soft_on} && (NVF_RT_SHADOWS || NVF_RTGI_VOLUME)")),
            ("let scene_n = cross(dpdx(scene), dpdy(scene));", soft_on.to_owned()),
        ] {
            assert!(soft.contains(statement), "{statement}");
            assert_eq!(gate_of(statement), gate, "{statement}");
        }
        // The gates: the rebuild exists exactly where a site uses it outside a ray-traced shader,
        // the absolute `camera_p` exactly where one does inside one, and the import exactly where
        // the rebuild or the soft fade's camera-relative facings do.
        let import = gate_of("import bevy_pbr::render::pbr_fragment::parallax_camera_relative_position;");
        let own_gate = gate_of(rebuild);
        let absolute_gate = gate_of(absolute);
        let site_gates: Vec<String> = sites.iter().map(|&s| gate_of(s)).collect();
        let soft_gate = gate_of("let own = parallax_camera_relative_position(frag_coord);");
        for on in combinations() {
            let rt = ray_traced(&on);
            let used = site_gates.iter().any(|g| gate_holds(g, &on));
            assert_eq!(gate_holds(&own_gate, &on), used && !rt, "{on:?}: the rebuild where a site uses it, outside a ray-traced shader");
            assert_eq!(gate_holds(&absolute_gate, &on), used && rt, "{on:?}: the absolute camera_p where a site uses it, inside one (#8437)");
            assert_eq!(gate_holds(&import, &on), (used && !rt) || gate_holds(&soft_gate, &on), "{on:?}: the import");
            assert!(!(rt && gate_holds(&import, &on)), "{on:?}: #8437: no rebuild in a ray-traced shader");
        }
        // None of the defs: no rebuild, no import (the default variants' text is unchanged;
        // nvf-shader-tests camera_relative_derivatives.rs composes it).
        assert!(!gate_holds(&import, &["VERTEX_UVS_A", "VERTEX_UVS_B", "DEPTH_PREPASS"]));
        // The anti-tiled landscape: no coordinate made of the absolute position is
        // differentiated on the NIF path. Its footprint's change is the linear part of the
        // coordinate's affine map (no offset in `terrain_world_uv`; the transform at w = 0) applied
        // to `camera_p`'s derivatives, and the function takes no derivative of its own;
        // terrain.wesl keeps `terrain_footprint`.
        assert!(shader.contains("@if(TERRAIN_ANTI_TILING) import nvf_assets::terrain_pbr::{terrain_footprint_from_derivatives, terrain_pbr_standard};"));
        assert!(!shader.contains("terrain_footprint("), "the NIF path does not call the footprint that differentiates its coordinate");
        let terrain_pbr = include_str!("terrain_pbr.wesl").replace("\r\n", "\n");
        let from = terrain_pbr.split("fn terrain_footprint_from_derivatives(").nth(1).expect("the footprint from derivatives").split("\n}\n").next().unwrap();
        for derivative in ["dpdx", "dpdy", "fwidth"] {
            assert!(!from.contains(derivative), "{derivative}");
        }
        for line in [
            "let uv = (uv_transform * vec3(terrain_world_uv(world.xyz, repeat), 1.0)).xy;",
            "let mip_scale = exp2(view.mip_bias);",
            "let duv_dx = (uv_transform * vec3(terrain_world_uv(dp_dx, repeat), 0.0)).xy;",
            "let duv_dy = (uv_transform * vec3(terrain_world_uv(dp_dy, repeat), 0.0)).xy;",
            "return TerrainFootprint(uv, duv_dx * mip_scale, duv_dy * mip_scale);",
        ] {
            assert!(from.contains(line), "{line}");
        }
        let plain = terrain_pbr.split("fn terrain_footprint(").nth(1).expect("terrain.wesl's footprint").split("\n}\n").next().unwrap();
        assert!(plain.contains("let uv = (uv_transform * vec3(terrain_world_uv(world.xyz, repeat), 1.0)).xy;") && plain.contains("let mip_scale = exp2(view.mip_bias);"), "the same coordinate and bias as the plain footprint");
        let sampling = include_str!("terrain_sampling.wesl").replace("\r\n", "\n");
        assert!(sampling.contains("fn terrain_world_uv(world: vec3<f32>, repeat: f32) -> vec2<f32> {\n    return vec2<f32>(world.x, -world.z) / repeat;\n}"), "linear in the position: no offset");
        assert!(gate_holds("!A && (B || (C && !D))", &["B"]) && !gate_holds("!A && (B || (C && !D))", &["A", "B"]) && !gate_holds("(C && !D)", &["C", "D"]));
    }
}
