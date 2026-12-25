# Code Mods 0.4.1 — Camera feeds and world presentation

[design] The version in this title identifies the proposal. Use `api = "0.3.1"`
for this implementation. The extensions use the existing gameplay tier and
grants. See [the API reference](code-mods-render-extensions.md) for signatures,
coordinate systems, limits and examples.

## Wave 1

[design] A camera feed needs a destination, an input route and a way to give
control back. Keep those lifetimes tied to the mod that owns the feed.
For example, a remote viewer can bind a camera to the wrist display, then
request input capture while the menu is open. Closing the menu ends capture.
Unbinding the camera can reveal another owner's live binding.

| Area | Interface and behavior |
| --- | --- |
| Wrist display (1, 14) | Bind an enabled camera with `bind_render_camera_to_pipboy`. Subscribe to `menu-open` and `menu-close`. Capture with `pipboy.capture_input` for `pipboy-input`. Tab and Escape remain available to leave. |
| First person (2) | `player_view` reports camera axes, aim blend and optional sight pose. Combine viewmodel offset layers with scope suppression and a `viewmodel:ScopeLens` surface. Keep a fallback mesh for models without a measured mount. |
| Wet surfaces (3) | Layer `global-wetness` for outdoor pooling and rain ripples. Use `vfx.update_decal` for local changes without resetting lifetime. |
| Camera effects (4) | `set_camera_post_shader` assigns a pass to a single owned camera. Camera feeds share world depth and terrain rendering. |
| Bindings (5) | Register wheel, arrow or page actions. Use `set_bind_consumed` while the interaction needs the action and release it afterwards. |
| Picking (6) | Query actor position, heading and equipped form directly. Treat a missing `aim_target` as an empty pick. |
| Props and HUD (7, 8) | Opt into first-person attachments for the player. Hide selected HUD elements and draw images, lines or circles within the overlay budget. |
| Motion (9) | Add short camera impulses or blend keyed time scales. Time scaling requires `physics.write`. |
| Lights (15) | Request shadows with `cast_shadows`. Up to two lights per owner and four overall receive shadows. Excess lights still illuminate. |

## Wave 2 proposals

[design] These are future directions. No manifest grant or new API is
promised by this list.

- **10. Projectile simulation.** Explore bounded trajectory queries and
  material-aware impact events with a fixed simulation budget.
- **11. Stealth.** Expose lighting and detection queries and rate-limit sound stimuli.
- **12. Container interaction.** Explore cancellable activation, inventory previews
  and permission-checked transfers that preserve quest hooks.
- **13. Camera layers.** Compose bounded offsets, roll and focus across owners.
- **Weather and lighting.** Blend regional weather schedules with sky, fog,
  ambient light and short flashes. A shared environment query could expose
  wind, gusts, shelter, surface water, dust and snow to rendering and simulation.

## Longer-term proposals

[design] Wave 3 covers vehicle suspension and shared seats (16), persistent
building and power networks with navigation updates (17), linked camera
portals and interior windows (18), physical interactions and climbing (19),
cooperative trading, revival and tabletop games (20), procedural cells and
encounter scheduling (21), and audio filters, Doppler and adaptive music (22).

## Compatibility checks

[design] Test unbound cameras, inactive layers, missing targets and competing
owners. Check that release and retirement restore the previous presentation.
Compare ordinary play with mods disabled before claiming visual parity.
