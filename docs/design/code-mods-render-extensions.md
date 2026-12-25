# Code Mods • Wave 1 gameplay API

Use `api = "0.3.1"` and `runtime = "luau"`. The Rust SDK exposes `v031::render_ext` and `v031::actor_query`. All new calls run on the gameplay tier. Request only the grants used by your mod.

The signatures below use `Status` for `(boolean?, HostError?)` and `HandleResult` for `(OwnedHandle?, HostError?)`. On success a mutation returns true or its new handle. A host refusal returns nil and an error. Luau type conversion errors can throw. Keep the original opaque handles. Release effects with `mod_scope.release_handle(handle)`. Removing or reloading an owner removes that generation's state.

## Wrist screen and menus

```luau
render_fx.bind_render_camera_to_mesh(cam_handle: RenderFxOwnedHandle, mesh_handle: OwnedHandle | "pipboy-screen", part_name: string?) -> Status
render_fx.bind_render_camera_to_pipboy(camera: RenderFxOwnedHandle) -> Status
render_fx.unbind_pipboy_camera() -> Status
pipboy.capture_input(captured: boolean) -> Status
render_fx.set_camera_post_shader(camera: RenderFxOwnedHandle, shader: RenderFxOwnedHandle) -> Status
render_fx.set_suppress_vanilla_scope(suppress: boolean) -> Status
```

- `render.rtt` controls the display and scope. Use a handle returned by `render_fx.create_render_camera({camera_key, pos, rot, fov_deg, width, height, update_hz})` with named fields. Dimensions are 64–512 pixels, vertical FOV 15–120 degrees, rate 1–60 Hz. The camera must be enabled. The last binding wins, and removing it reveals the previous live binding. The model maps the whole camera image onto its screen without applying the menu tint. The flat menu and HUD are separate. The Luau mesh target `"pipboy-screen"` aliases the dedicated binding.
- For a display on the first-person rig, use `render_fx.bind_render_camera_to_mesh(cam, mesh, "viewmodel:ScopeLens")` with the exact node name after `viewmodel:`. The prefix alone selects the whole mesh. Only the selected surface uses first-person depth, with no fog, lighting or world shadows. Position the mesh with the normal mesh transform API. Plain names and nil keep world depth. Unbinding or retiring restores the previous material, layers and shadow state.
- `"viewmodel:ScopeLens"` has an additional ADS mode. When the same owner calls `render_fx.set_suppress_vanilla_scope(true)` on a measured scoped model, the engine uses the owned camera feed on a disc parented to the actual eyepiece, sized to its aperture. The supplied mesh is hidden for that interval. The fallback mesh must contain a part named `ScopeLens`. Keep updating the camera, and use the authored mesh as a fallback on unmeasured models. Normal mesh visibility resumes on release. The built-in 3D lens retains priority when enabled.
- `render.shader` plus `render.rtt` moves a registered pass to just one owned RTT. Register and assign in the same callback. Destroying the camera leaves the pass dormant until reassigned or removed with `render_fx.remove_post_shader(shader)`. Scope suppression hides the 2D picture and keeps the arms visible. The main view uses the reduced 3D zoom share and skips fullscreen night vision and scope sway. An enabled native 3D lens retains its behavior.
- `events` delivers `on_event(kind, data)` after `events.subscribe("menu-open")` and `events.subscribe("menu-close")`. The payload is `{code: number, name: string}`. Items is InventoryMenu (1002), Stats is StatsMenu (1003), Data is MapMenu (1023), repair is 1035 and item mods is 1061. A page switch closes the old code and opens the new one.
- With `events` and `render.rtt`, bind the camera first, then call `pipboy.capture_input(true)`. Capture itself subscribes the active device owner to `on_event("pipboy-input", {action = ...})`. Rust receives `on_pipboy_input(action: String)`. Actions are `up`, `down`, `left`, `right`, `accept`, `back`, `scroll-up`, `scroll-down`, `prev-tab`, `next-tab`. Use arrows/WASD, Enter/Space/E, Backspace, the wheel, PageUp/Q and PageDown/R. Tab and Escape stay with the engine. Capture is limited to the full wrist menu. It ends on close, unbind or owner retirement.

## Camera, actors and picking

```luau
input_camera.player_view() -> (PlayerView?, HostError?)
spatial.aim_target() -> (AimTarget?, HostError?)
actors.get_position(actor: FormId) -> (Vec3?, HostError?)
actors.get_heading(actor: FormId) -> (number?, HostError?)
actors.get_equipped_weapon(actor: FormId) -> (FormId?, HostError?)

type FormId = number
type Vec3 = {x: number, y: number, z: number}
type NodePose = {pos: Vec3, forward: Vec3, right: Vec3, up: Vec3}
type AimTarget = {crosshair_ref: FormId, crosshair_dist: number, crosshair_point: Vec3}
type PlayerView = {
    eye: Vec3, forward: Vec3, right: Vec3, up: Vec3, fov_deg: number,
    is_aiming: boolean, aim_blend: number, weapon_drawn: boolean,
    weapon_form: FormId?, weapon_editor_id: string?, has_scope: boolean,
    scope_fov_deg: number?, sighting_node: NodePose?,
    crosshair_ref: FormId?, crosshair_dist: number?, crosshair_point: Vec3?,
}
```

Use `game.read`. `camera` and `input_camera` are aliases. The snapshot uses the last propagated first-person camera in game units, Z up. Camera FOV is vertical in degrees. Scope FOV is the effective weapon Sight FOV setting in degrees. ADS progress is the eased zoom share in [0, 1]. The named sight node uses local +X forward and +Z up. During scope suppression, a measured eyepiece takes precedence over an iron sight on the same model. This live mount also supplies the fallback pose on scoped models without a node. Its local −Z is forward and +Y is up. Without either, the pose is nil. The crosshair result prefers the activation target and falls back to the longer reticle collision ray, including distant actors and objects. The snapshot and pick can be nil. Actor heading is degrees modulo 360. The weapon result is the equipped base form or nil.

## First-person viewmodel and ADS

API `0.3.1`, gameplay tier, `input.bind`. Both functions are available through `camera` and `input_camera`. The Rust SDK exposes `v031::render_ext::{set_viewmodel_offset_layer, clear_viewmodel_offset_layer, ViewmodelOffset}`.

```luau
input_camera.set_viewmodel_offset_layer(key: string, spec: { offset: Vec3, rotation_deg: Vec3?, blend: number? }) -> (boolean?, HostError?)
input_camera.clear_viewmodel_offset_layer(key: string) -> (boolean?, HostError?)
```

- `offset` is required. X moves the rendered arms right, Y forward and Z up, in game units. Maximum vector length is 128.
- `rotation_deg` defaults to zero. Components are local XYZ Euler angles in degrees about the eye, each from −180 to 180. Y gives a cant about the view direction.
- `blend` is the layer's weight, from 0 to 1, default 1. The pose eases toward the weighted target with a 40 ms time constant. Updating the same key replaces its target. For a smooth exit, set blend to zero before clearing.
- The set call returns true. Clear returns true if it removed your layer and false if the key was absent. Both return nil and a host error on refusal. Keys use the usual mod layer names and quotas. Each owner can independently use the same key. Translation adds up to 128 units in total and rotations compose in stable owner and key order. Retirement removes that owner's layers immediately.
- The engine applies the offset after sight alignment, before publishing the next view snapshot. The world camera, third-person body and Pip-Boy keep their own transforms. A suppressed scoped view uses the measured lens first, then the named node, even with True Iron Sights off. Positive Y increases the viewing distance and reduces the visible aperture. Size custom reticles to the displayed glass. Native 3D lenses retain their own anchor.

For example, fade a visual offset with ADS using the existing `game.read` query.

```luau
local view = input_camera.player_view()
if view and view.weapon_drawn then
    input_camera.set_viewmodel_offset_layer("stance", {
        offset = {x = 0, y = 1, z = 0},
        rotation_deg = {x = 0, y = 0, z = 0},
        blend = view.aim_blend,
    })
else
    input_camera.clear_viewmodel_offset_layer("stance")
end
```

## Gameplay script calls

```luau
script.call(name: string, on_ref: FormId?, args: { ScriptValue }?) -> ScriptValue
```

Luau APIs `0.2`, `0.3` and `0.3.1` expose the call. It requires `game.write`. The separate `script.functions` grant is for registering functions. Calls retain the 16-argument limit and gameplay command restrictions. Use `pcall` to catch a refusal. For example, `pcall(script.call, "TogglePipBoy", nil, {1003})` requests Stats when closed and lowers an open Pip-Boy. Trigger it once per input edge.

## Input and game feel

```luau
input.set_input_consumed(name: string, consumed: boolean) -> Status
input.set_bind_consumed(name: string, consumed: boolean) -> Status
input_camera.add_camera_trauma(intensity: number, duration_secs: number) -> Status
input_camera.set_time_scale_layer(key: string, scale: number, blend_secs: number) -> Status
```

Use `input.bind` for actions and trauma. Register a named action first, e.g. `input.register_action("zoom_in", "MouseWheelUp")`. Pass the action name `"zoom_in"` to either consumption alias. Enable before the input frame and clear when leaving the mode. The mod still sees its input. Supported additions are MouseWheelUp, MouseWheelDown, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, PageUp, PageDown. Wheel pulses can repeat on consecutive frames. Trauma intensity is 0–1 and duration 0.01–10 seconds. Time scaling requires `physics.write`, affects both clocks and multiplies across layers. Use 0.05–2 for scale and 0–10 real seconds for blending. Return to 1 or use `mod_scope.clear_layer(key)` for immediate removal.

## Props and HUD

```luau
anim.attach_prop_to_bone(r: FormId, bone_name: string, mesh_asset: string, local_transform: Transform, first_person: boolean?) -> HandleResult
hud_overlay.set_vanilla_hud_hidden(element: "crosshair" | "compass" | "hp" | "ap" | "ammo" | "sneak", hidden: boolean) -> Status
hud_overlay.draw_image(spec: HudIconSpec) -> HandleResult
hud_overlay.draw_line(spec: HudStroke & {x2: number, y2: number}) -> HandleResult
hud_overlay.draw_circle(spec: HudStroke & {radius: number}) -> HandleResult

type Transform = {translation: Vec3, rotation: {x: number, y: number, z: number, w: number}?, scale: number?}
type Rgba = {r: number, g: number, b: number, a: number?}
type HudStroke = {x: number, y: number, color: Rgba, width: number?, z_order: number?, ttl_secs: number?}
type HudIconSpec = {asset: string, x: number, y: number, w: number, h: number, tint: Rgba?, z_order: number?, ttl_secs: number?}
```

Use `anim.play` for props. `animations` aliases `anim`. Pass true only for the player (0x14). The default is the existing third-person path. Use `ui.overlay` for HUD calls. A part stays hidden while any owner requests it. Coordinates are normalized from the top left. For circles x/y is the center, for lines the first endpoint. Stroke width defaults to 2 logical pixels (maximum 32). Radius is 0.5–4096 pixels. Images use normalized width/height and mod-relative PNG or DDS paths. The HUD budget is 128 elements per mod. Supply a positive lifetime up to 3600 seconds or release the handle.

## Weather, decals and lights

```luau
render_fx.set_material_override_layer(layer: string, spec: MaterialOverrideSpec) -> Status
vfx.update_decal(handle: OwnedHandle, patch: {alpha: number?, scale: number?, position: Vec3?, rotation: number?}) -> Status
vfx.spawn_dynamic_light(spec: LightSpec) -> HandleResult
vfx.update_dynamic_light(handle: OwnedHandle, spec: LightSpec) -> Status
vfx.update_light(handle: OwnedHandle, spec: LightSpec) -> Status
```

Use `render.material` and set `{target = {kind = "global-wetness"}, wetness = w}`. Animate w from 0 to 1. The strongest layer sets the outdoor ground water level. Above 0.25 the wet area grows on upward-facing surfaces. Rain drives ripples outdoors. Sky reflections use the view's environment lighting. Without a cube, the shader estimates reflected sky color from fog and ambient lighting. Fade w back toward zero before clearing the layer.

Use `vfx.draw` for decals and lights. Decal patches need at least one field. Alpha is absolute 0–1. Scale is 0–100 times spawn size, capped at 100,000 units. Zero hides the decal. Rotation is radians about its original normal. Lifetime continues through updates.

Light updates take a complete LightSpec. Supply `position: Vec3` or `anchor: VfxAnchor`, `intensity: number` and `radius: number`. Optional fields are `kind: "point" | "spot"`, `direction: Vec3`, `color: Rgb`, `inner_angle: number`, `outer_angle: number`, `flicker_amplitude: number`, `flicker_hz: number`, and `cast_shadows: boolean` (default false, legacy spelling `casts_shadows`). A maximum of two lights per mod and four across mods receive shadows. Excess requests keep illuminating without shadows. The two update names are aliases.
