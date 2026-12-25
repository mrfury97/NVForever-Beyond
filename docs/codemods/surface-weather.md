# Surface weather for Luau mods

[design] Gameplay scripts on API `0.3` and `0.3.1` can contribute named surface layers. Add both grants to the existing manifest. Declare the script requirements too so package checks catch missing grants.

```toml
api = "0.3.1"
runtime = "luau"
permissions = ["weather.write", "interop.call"]
script-permissions = ["weather.write", "interop.call"]
```

```luau
function on_init()
    if not surface_weather or not surface_weather.available() then return end
    local ok, err = surface_weather.set_layer("front", {
        rain = 0.8, wetness = 0.4, pooling = 0.25, height_influence = 0.5,
        center = {x = 1200, y = 3200}, radius = 4096,
        velocity = {x = 10, y = -4}, wind = {x = 1, y = 0},
    })
    assert(ok, err and err.message)
end

-- Call from a later gameplay callback with a world-space {x, y, z}.
function splash(pos)
    if not surface_weather then return end
    local s, err = surface_weather.sample(pos)
    if s and s.pool > 0.1 then
        return surface_weather.impulse(pos, 32, 0.25)
    end
    return nil, err
end
```

## Ownership and bounds

`set_layer(name, patch)` replaces the entire named contribution. Distinct names and owners coexist. The engine combines the contributions at each position. Replacing a moving layer resets its center. `clear_layer(name)` is idempotent and only clears the caller's entry. Both writes and impulses return true on success or nil and a host error. Malformed Luau types and invalid identifiers can raise script errors.

Writes become visible on successful guest transaction commit. Rollback discards staged changes. Unload, reload and session retirement remove the owner's layers and undrained impulses. Each owner can hold 16 layers and queue 64 impulses between drains. Names and material selectors contain 1–64 ASCII letters, digits, dots, underscores or hyphens.

All patch fields are optional, subject to these constraints.

- `wetness`, `rain` (intensity), `height_influence`, `diffuse_influence` (default zero), `pooling`, `accumulation`, `evaporation`, `absorption`, `drainage`, `snow`, `dust`, and `mask_influence` (authored zones) take finite numbers from 0 to 1.
- `flood` is a boolean. `material` selects an engine-defined category. The renderer determines support for individual selectors and masks.
- Supply `center` and `radius` together for a regional layer. Only regional layers accept `velocity`. Center, wind and velocity use `{x, y}` tables. World coordinates are bounded to ±10 million game units, radii to (0, 1 million], and velocity and wind components to ±10,000. Velocity uses game units per second.
- `impulse({x, y, z}, radius, strength)` uses the same position and radius limits and a strength from 0 to 1.

## Cached samples and transport

`sample({x, y})` reads the nearest cell of the last engine snapshot. It returns nil without an error for a missing grid or outside position. A host failure returns nil and an error. Samples contain numeric `wetness`, `pool`, `rain`, `exposure`, `mud`, `snow`, `dust`, `runoff`, `flood`, `track` and a `wind` XY vector. Queries never force simulation or read back GPU state.

The host loads a Luau helper before granted scripts. It uses the existing 0.3 `mod_interop.call_mod` byte transport with the reserved non-mod target `:surface-weather`. Both grants are checked on the host, including for direct calls. Calls share the interop rate budget (128 calls per second and 262,144 bytes per second per caller), with a 2,048-byte request payload cap. Use gameplay callbacks outside hooks and shutdown. No WIT signature or bundled WASM change is needed. The current bundled Luau interpreter only installs the interop transport for 0.3 and 0.3.1. Its component lacks the 0.4 lifecycle export `on-event-v04`.

## Engine integration

Attach a cloned `nvf_play::codemods::SurfaceWeatherBridge` to `Launch::set_surface_weather_bridge` before starting the session. Each tick call `advance(dt)` once in seconds, read `layers()` in owner/name order, and consume `drain_impulses()` once. Publish `set_samples(origin, spacing, width, samples)` with the first cell center as origin and X varying fastest. Positive spacing, complete rows, finite samples and at most 65,536 cells are required. Invalid updates return false and keep the old grid. Publish an empty vector to clear stale samples on transitions.

## Rendering and authoring

The [Surface Weather Field Trip](../../examples/codemods/surface-weather-demo/) demonstrates moving rain, a painted drain, snow, dust and optional flooding. The example starts disabled. The older global material override still works by itself.

[design] The renderer samples the existing material height on supported NIF and parallax terrain paths. Terrain height blending can supply reference-relative diffuse relief when a height texture is missing. Surfaces without a usable height or luminance signal retain procedural basin placement. The default diffuse influence is zero. A dark painted stripe is unreliable evidence of a low spot. Height and diffuse influences are view-wide material controls, blended at the camera for regional layers without a material selector. They do not move the collision mesh. Scripts receive cached water and exposure values, with no texture handle or pixel readback. The Faithful bounce path retains its existing shading.

[design] A regional layer can supply a `mask` string of 64 hexadecimal digits. Each group of eight runs west to east, starting with the southern row. Values run from `0` (block) to `f` (admit). The square spans the diameter and follows the center. The host interpolates between values and fades the effect at the circle's edge. This is independent of any texture filename. There is no automatic `_w.dds` lookup.

[design] The engine recognizes `sand`, `grass`, `dirt`, `wood`, `snow`, `water`, `metal` and `concrete` through the same ground families as footsteps. A specific family such as `MetalSheet` also works. A road with concrete collision uses `concrete`. Unmatched selectors have no effect. The material selector applies to cell properties. Wind and the distant storm curtain use unfiltered layers.

[design] Wetness sets a minimum film. Rain accumulates on top, fills the surface, then feeds pools. A layer can replenish rain at a point or add snow or dust. Overlapping layers take the strongest contribution for each of those inputs. Controls such as absorption and drainage blend in stable owner and layer-name order. Rates use seconds. To watch a dry-down, replace the layer with an empty patch. Clearing the last layer stops new input. Existing water and deposits fade before the field retires. Flooding is a cosmetic high-water state in saturated cells and does not move actors or change swimming physics.

## Resolution and limits

[design] The 16 by 16 field uses 96 game units per cell and updates at approximately 10 Hz. It tracks one ground height per column. Thin awnings, bridges and overlapping floors can therefore disagree with the visible geometry. Static collision determines shelter. A limited history holds up to 256 displaced cells in addition to the active cells. It freezes while out of view and can be evicted. The engine save hook stores that history for the current exterior worldspace and garment moisture. Scripts must recreate their own active layers after loading. Changing exterior worldspace discards the previous grid.

[design] Foot contacts use wet or snowy step families where available. Tracks represent disturbed cells, without individual tread geometry. Clothing uses a shared moisture value with local sampling where the field is available. Up to four distant fronts, eight concurrent impulse rings, eight sprays and sixteen drips can be visible. Impulse radii clamp to 1–512 game units for rendering. Impacts must be near a wet ground sample. Rain curtains are cosmetic and do not change volumetric cloud formation.
