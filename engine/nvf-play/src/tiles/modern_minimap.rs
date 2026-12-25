//! What Modern Minimap's map window asks of its plugin (ModernMinimap.dll) and what the
//! plugin writes back (docs/spec-notes/menu-xml.md §11). The renderer
//! (`nvforever::minimap_render`) draws the picture; this reads and writes the tiles.
//!
//! The mod's menu file names the contract in its comments [observed:
//! menus\prefabs\stentorious\modernminimap\main.xml, "ModernMinimap.dll Traits"]: while
//! `_Render` reads true (the picture's centre has left the window, the mod's scripts reset
//! `_MapOriginX` to -999999, or `_ForceUpdate`), the plugin renders the place from straight
//! above, `_FrustumSize` game units each way round the player (`_PlrX`/`_PlrY`/`_PlrZ`,
//! which the mod's render-update handler writes, OnRender.gek) from `_CameraOffset` over the
//! player's height, into the `MapRender` image, and writes the render's centre to
//! `_MapOriginX`/`_MapOriginY`; the file places the picture and every icon from those.

use fnv_ui::Ui;

/// The mod's map window in HUDMainMenu.
pub const ROOT: &str = "HUDMainMenu/ModernMinimap";

/// Turn the map window's `clipwindow` on, the way its file asks: it crops only the tiles
/// with a true `clips` (the map pictures, compass lines, scan and icons), not the padded
/// background, frame lines and labels around it (`fnv_ui::input::CLIP_WINDOW_BY_CLIPS`).
/// Without this the turned map pictures, twice and fourteen times the window's width
/// [documented: Modern Minimap - ESPless, `main.xml`, `MapRender` and `WorldMap` widths; no
/// DLL or plugin source consulted], drew across the whole screen.
/// The mark is written once a tree (a UI reload makes a new one); later template copies
/// and injections under the window need none. The window's live `clipwindow` still decides:
/// Realtime Pip-Boy Map's override turns it off [design].
pub fn mark_window(ui: &mut Ui) {
    let Some(root) = ui.find_tile(ROOT) else { return };
    let mark = fnv_ui::input::CLIP_WINDOW_BY_CLIPS;
    if !ui.tile(root).get(mark).is_some_and(fnv_ui::Value::truthy) {
        ui.set_trait(root, mark, fnv_ui::Value::Num(1.0));
    }
}

/// A render the map's tiles ask for: where (game units) and how wide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    /// The player's position, game x, y, z.
    pub centre: [f32; 3],
    /// Half the picture's width, game units (`_FrustumSize`).
    pub half: f32,
    /// The camera's height over the player, game units (`_CameraOffset`).
    pub offset: f32,
}

/// The render the tiles ask for this frame, if any: `_Render` true, local map mode active
/// (`_MapMode` absent or non-zero), updates enabled (`_ToggleUpdate` absent or non-zero),
/// with the player's position and a positive, finite frustum [observed:
/// menus\prefabs\stentorious\modernminimap\main.xml, `_MapMode` gates `MapRender`/`WorldMap`
/// `visible` and `_IconScaleMul` (`0` = world-map mode, `MapRender` hidden);
/// `_ToggleUpdate` copies `visible` and gates `_Render` via an outermost `and` as well as
/// `MapRender`/`WorldMap` `visible`, so `_ToggleUpdate = 0` suppresses `_Render` even when
/// `_ForceUpdate` is set or `_MapOriginX = -999999`; design: keeping absent `_MapMode` and
/// `_ToggleUpdate` traits defaulting to enabled preserves existing minimal XML and tests].
pub fn request(ui: &Ui) -> Option<Request> {
    let get = |t: &str| ui.get_float(&format!("{ROOT}/{t}")).filter(|v| v.is_finite());
    if get("_Render").unwrap_or(0.0) == 0.0
        || get("_MapMode").is_some_and(|m| m == 0.0)
        || get("_ToggleUpdate").is_some_and(|t| t == 0.0)
    {
        return None;
    }
    let half = get("_FrustumSize").filter(|h| *h > 0.0)? as f32;
    let centre = [get("_PlrX")? as f32, get("_PlrY")? as f32, get("_PlrZ").unwrap_or(0.0) as f32];
    Some(Request { centre, half, offset: get("_CameraOffset").unwrap_or(10000.0) as f32 })
}

/// After a render: the picture's centre for the file's placement, and the picture's name
/// (a runtime picture, `super::runtime_images`) in place of the file's placeholder.
pub fn rendered(ui: &mut Ui, r: &Request, filename: &str) {
    ui.set_float(&format!("{ROOT}/_MapOriginX"), f64::from(r.centre[0]));
    ui.set_float(&format!("{ROOT}/_MapOriginY"), f64::from(r.centre[1]));
    ui.set_string(&format!("{ROOT}/MapRender/filename"), filename);
}

/// Where the map window is drawn: its box in the HUD's interface units, as the HUD's mod
/// tiles are laid out (`layout_hud_overlay`), and in the window's logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub units: super::layout::Rect,
    pub pixels: super::layout::Rect,
    /// Whether the window and every tile above it show.
    pub visible: bool,
}

/// The map window's [`Placement`] in a window `window_width` x `window_height` logical
/// pixels with the HUD at `hud_scale` (`crate::interface::ui_scale`): a unit is
/// `window_height / 960 × hud_scale` pixels, as `draw::hud` draws the HUD's mod tiles
/// [design: #5767, the log line the issue asks for]. None without the mod's window.
pub fn placement(ui: &Ui, window_height: f32, hud_scale: f32) -> Option<Placement> {
    let root = ui.find_tile(ROOT)?;
    let measure = |_: f64, _: &str, _: Option<f64>| (0.0, 0.0);
    let b = super::layout::hud_overlay_box(ui, root, &measure)?;
    let s = if hud_scale.is_finite() && hud_scale > 0.0 { f64::from(hud_scale) } else { 1.0 };
    let px = f64::from(window_height) / 960.0 * s;
    let r = b.rect;
    let pixels = super::layout::Rect { left: r.left * px, top: r.top * px, width: r.width * px, height: r.height * px };
    Some(Placement { units: r, pixels, visible: b.visible })
}

impl std::fmt::Display for Placement {
    /// The log line: where the window is drawn and at what size, both ways.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (u, p) = (self.units, self.pixels);
        write!(
            f,
            "modern minimap: window at ({:.0}, {:.0}), {:.0} x {:.0} interface units; ({:.0}, {:.0}), {:.0} x {:.0} pixels{}",
            u.left,
            u.top,
            u.width,
            u.height,
            p.left,
            p.top,
            p.width,
            p.height,
            if self.visible { "" } else { " (hidden)" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    /// The mod's window as its file lays the traits out (the formulas cut down to the
    /// ones read here: `_Render` from `_ForceUpdate` and the picture's offset), settled
    /// once as the HUD's tree is every frame before the renderer reads it.
    fn ui(render: &str, plr: [f64; 2]) -> Ui {
        let path = r"menus\main\hud_main_menu.xml";
        let file = format!(
            r#"<menu name="HUDMainMenu"> <rect name="ModernMinimap">
            <_ForceUpdate> 0 </_ForceUpdate> <_MapOriginX> -999999 </_MapOriginX> <_MapOriginY> 0 </_MapOriginY>
            <_PlrX> {} </_PlrX> <_PlrY> {} </_PlrY> <_PlrZ> 300 </_PlrZ>
            <_Frustum> 2048 </_Frustum> <_FrustumSize> <copy src="me()" trait="_Frustum" /> </_FrustumSize>
            <_CameraOffset> 10000 </_CameraOffset>
            <_Render> {render} </_Render>
            <image name="MapRender"> <filename> Interface\Shared\solid.dds </filename> </image>
            </rect> </menu>"#,
            plr[0], plr[1]
        );
        let src = MemSource::default().with(path, &file);
        let mut ui = Ui::new();
        ui.load_menu(&src, path).unwrap();
        ui.update();
        ui
    }

    #[test]
    fn a_render_is_asked_only_while_render_reads_true() {
        assert_eq!(request(&ui("0", [1000.0, -500.0])), None);
        let r = request(&ui("1", [1000.0, -500.0])).unwrap();
        assert_eq!(r, Request { centre: [1000.0, -500.0, 300.0], half: 2048.0, offset: 10000.0 });
    }

    #[test]
    fn world_map_mode_and_disabled_updates_do_not_request_local_render() {
        let path = r"menus\main\hud_main_menu.xml";
        let build = |mode: &str, toggle: &str| {
            let file = format!(
                r#"<menu name="HUDMainMenu"> <rect name="ModernMinimap">
                <_MapMode> {mode} </_MapMode> <_ToggleUpdate> {toggle} </_ToggleUpdate>
                <_PlrX> 1000 </_PlrX> <_PlrY> -500 </_PlrY> <_PlrZ> 300 </_PlrZ>
                <_FrustumSize> 2731 </_FrustumSize> <_CameraOffset> 10000 </_CameraOffset>
                <_Render> 1 </_Render>
                </rect> </menu>"#
            );
            let src = MemSource::default().with(path, &file);
            let mut ui = Ui::new();
            ui.load_menu(&src, path).unwrap();
            ui.update();
            ui
        };
        assert_eq!(request(&build("0", "1")), None, "world map mode must not trigger a local camera render");
        assert_eq!(request(&build("1", "0")), None, "disabled updates must not trigger a local camera render");
        assert!(request(&build("1", "1")).is_some(), "local map mode with updates enabled renders");
    }

    #[test]
    fn a_render_writes_its_centre_and_the_picture_name_for_the_file() {
        let mut u = ui("1", [1000.0, -500.0]);
        let r = request(&u).unwrap();
        rendered(&mut u, &r, "nvf:modern_minimap");
        assert_eq!(u.get_float(&format!("{ROOT}/_MapOriginX")), Some(1000.0));
        assert_eq!(u.get_float(&format!("{ROOT}/_MapOriginY")), Some(-500.0));
        assert_eq!(u.get_string(&format!("{ROOT}/MapRender/filename")).as_deref(), Some("nvf:modern_minimap"));
    }

    use super::super::layout::{layout_hud_overlay, Rect};

    /// The window as the installed file builds it, cut down to what places and crops it
    /// [documented: Modern Minimap - ESPless, `menus\prefabs\stentorious\modernminimap\main.xml`
    /// lines 459-650 and the `Minimap_Icon_Rect` / `Minimap_Icon_Local_Template` templates]:
    /// a square `clipwindow` of `w`, the local picture twice its width and the world picture
    /// fourteen times, both turned with `clips`; the background padded past the window
    /// without `clips`; a frame line on its edge; an icon rect holding a cropped icon.
    fn window(w: f64, clipwindow: &str) -> Ui {
        let path = r"menus\main\hud_main_menu.xml";
        let (pad, world) = (8.0, 14.0 * w);
        let file = format!(
            r#"<menu name="HUDMainMenu"> <rect name="ModernMinimap">
            <x> 1000 </x> <y> 40 </y> <locus> 1 </locus> <clipwindow> {clipwindow} </clipwindow>
            <width> {w} </width> <height> {w} </height>
            <image name="MapRender"> <x> {lx} </x> <y> {lx} </y> <width> {lw} </width> <height> {lw} </height>
              <clips> 1 </clips> <rotateaxisx> {half} </rotateaxisx> <rotateaxisy> {half} </rotateaxisy> <rotateangle> 0.7 </rotateangle>
              <filename> nvf:modern_minimap </filename> </image>
            <image name="WorldMap"> <x> {wx} </x> <y> {wx} </y> <width> {world} </width> <height> {world} </height>
              <clips> 1 </clips> <rotateangle> 2.1 </rotateangle> <filename> Interface\worldmap\wasteland_nv_1024_no_map.dds </filename> </image>
            <image name="Background"> <depth> -1 </depth> <x> -{pad} </x> <y> -{pad} </y> <width> {bw} </width> <height> {bw} </height>
              <filename> Interface\Shared\solid.dds </filename> </image>
            <image name="Headline_VL"> <x> -2 </x> <width> 2 </width> <height> {w} </height> <filename> Interface\Shared\solid.dds </filename> </image>
            <rect name="Doors"> <width> {w} </width> <height> {w} </height>
              <image name="Icon"> <x> {edge} </x> <y> 10 </y> <width> 32 </width> <height> 32 </height> <clips> 1 </clips>
                <filename> Interface\Stentorious\ModernMinimap\Door.dds </filename> </image> </rect>
            </rect> </menu>"#,
            lx = -w / 2.0,
            lw = 2.0 * w,
            half = w,
            wx = w / 2.0 - world * 0.4,
            bw = w + 2.0 * pad,
            edge = w - 16.0,
        );
        let src = MemSource::default().with(path, &file);
        let mut ui = Ui::new();
        ui.load_menu(&src, path).unwrap();
        ui.update();
        ui
    }

    fn no_text(_: f64, _: &str, _: Option<f64>) -> (f64, f64) {
        (0.0, 0.0)
    }

    /// Each drawn tile's name and crop, as the HUD overlay lays the window out.
    fn crops(ui: &Ui) -> Vec<(String, Option<Rect>)> {
        let root = ui.find_tile(ROOT).unwrap();
        layout_hud_overlay(ui, root, &no_text, false).into_iter().map(|i| (ui.tile(i.tile).name.clone(), i.clip)).collect()
    }

    fn crop_of(ui: &Ui, name: &str) -> Option<Rect> {
        crops(ui).into_iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name} is drawn")).1
    }

    #[test]
    fn the_map_pictures_and_icons_stop_at_the_window_and_its_frame_does_not() {
        // A 16:9 window (1920 x 0.15) and an ultrawide one (3440 x 0.15).
        for w in [288.0, 516.0] {
            let mut ui = window(w, "1");
            let square = Rect { left: 1000.0, top: 40.0, width: w, height: w };
            // Before: nothing crops the turned pictures, so they cover the screen.
            assert_eq!(crop_of(&ui, "MapRender"), None);
            assert_eq!(crop_of(&ui, "WorldMap"), None);
            mark_window(&mut ui);
            ui.update();
            for name in ["MapRender", "WorldMap", "Icon"] {
                assert_eq!(crop_of(&ui, name), Some(square), "{name} at {w}");
            }
            for name in ["Background", "Headline_VL", "Doors"] {
                assert_eq!(crop_of(&ui, name), None, "{name} at {w} stands past the window");
            }
            // The pictures keep their own box, turn and texture: only the crop is new.
            let root = ui.find_tile(ROOT).unwrap();
            let items = layout_hud_overlay(&ui, root, &no_text, false);
            let map = items.iter().find(|i| ui.tile(i.tile).name == "MapRender").unwrap();
            assert_eq!(map.rect, Rect { left: 1000.0 - w / 2.0, top: 40.0 - w / 2.0, width: 2.0 * w, height: 2.0 * w });
            assert!(map.turn.is_some());
        }
    }

    #[test]
    fn an_override_turning_the_window_off_keeps_it_off() {
        // Realtime Pip-Boy Map's override writes `clipwindow` 0 and moves the window away to
        // render it elsewhere [documented: its `ModernMinimap.xml`]: no crop.
        let mut ui = window(288.0, "0");
        mark_window(&mut ui);
        ui.update();
        assert_eq!(crop_of(&ui, "MapRender"), None);
        assert_eq!(crop_of(&ui, "WorldMap"), None);
    }

    #[test]
    fn the_mark_is_written_once_a_tree_and_reaches_tiles_added_later() {
        let mut ui = window(288.0, "1");
        mark_window(&mut ui);
        ui.update();
        let shape = ui.shape();
        // Every frame asks again: no write, so no change of shape.
        mark_window(&mut ui);
        assert_eq!(ui.shape(), shape);
        // A tile injected later, as the mod's scripts add icon rects, is cropped at once.
        let src = MemSource::default();
        assert!(ui.inject_text(
            &src,
            ROOT,
            r#"<rect name="Actors"> <image name="Icon"> <x> -40 </x> <width> 32 </width> <height> 32 </height> <clips> 1 </clips> </image> </rect>"#,
        ));
        ui.update();
        let square = Some(Rect { left: 1000.0, top: 40.0, width: 288.0, height: 288.0 });
        assert!(crops(&ui).iter().filter(|(n, _)| n == "Icon").all(|(_, c)| *c == square));
        // A reload builds a new tree: marked again.
        let mut reloaded = window(288.0, "1");
        mark_window(&mut reloaded);
        reloaded.update();
        assert_eq!(crop_of(&reloaded, "MapRender"), square);
    }

    #[test]
    fn a_hud_without_the_mod_is_left_alone() {
        let path = r"menus\main\hud_main_menu.xml";
        let src = MemSource::default().with(path, r#"<menu name="HUDMainMenu"> <rect name="Other"> <clipwindow> 1 </clipwindow> </rect> </menu>"#);
        let mut ui = Ui::new();
        ui.load_menu(&src, path).unwrap();
        ui.update();
        let shape = ui.shape();
        mark_window(&mut ui);
        assert_eq!(ui.shape(), shape);
        let other = ui.find_tile("HUDMainMenu/Other").unwrap();
        assert!(ui.tile(other).get(fnv_ui::input::CLIP_WINDOW_BY_CLIPS).is_none());
    }

    /// A synthetic HUD window placed by `screen()` the two ways a corner window can be
    /// [design: #5767; not the mod's file]: `Fixed`, 300 units square, its right edge 24
    /// units in from the view's and its top 30 down; `Share`, as wide as 0.15 of the view's
    /// width, square, in the same corner. Both clip a map picture twice their size.
    fn corner_windows() -> Ui {
        let path = r"menus\main\hud_main_menu.xml";
        let file = r#"<menu name="HUDMainMenu"> <locus> 1 </locus>
            <rect name="ModernMinimap"> <locus> 1 </locus> <clipwindow> 1 </clipwindow>
              <width> 300 </width> <height> 300 </height>
              <x> <copy src="screen()" trait="width"/> <sub src="me()" trait="width"/> <sub> 24 </sub> </x>
              <y> 30 </y>
              <image name="MapRender"> <x> -150 </x> <y> -150 </y> <width> 600 </width> <height> 600 </height>
                <clips> 1 </clips> <filename> nvf:modern_minimap </filename> </image>
            </rect>
            <rect name="Share"> <locus> 1 </locus>
              <width> <copy src="screen()" trait="width"/> <mul> 0.15 </mul> </width>
              <height> <copy src="me()" trait="width"/> </height>
              <x> <copy src="screen()" trait="width"/> <sub src="me()" trait="width"/> <sub> 24 </sub> </x>
              <y> 30 </y>
            </rect> </menu>"#;
        let src = MemSource::default().with(path, file);
        let mut ui = Ui::new();
        ui.load_menu(&src, path).unwrap();
        ui
    }

    /// The view as the HUD draws it, in pixels: `screen()` written as play writes it.
    fn drawn_at(window: (f32, f32), hud_scale: f32, write: impl Fn(&mut Ui)) -> (Ui, Placement, Rect) {
        let mut ui = corner_windows();
        write(&mut ui);
        ui.update();
        mark_window(&mut ui);
        ui.update();
        let p = placement(&ui, window.1, hud_scale).unwrap();
        let share = ui.find_tile("HUDMainMenu/Share").unwrap();
        let b = super::super::layout::hud_overlay_box(&ui, share, &no_text).unwrap().rect;
        let px = f64::from(window.1) / 960.0 * f64::from(hud_scale);
        let share = Rect { left: b.left * px, top: b.top * px, width: b.width * px, height: b.height * px };
        (ui, p, share)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_corner_window_stays_in_its_corner_at_its_size_on_any_aspect() {
        for (w, h) in [(1920.0_f32, 1080.0_f32), (2560.0, 1080.0), (3440.0, 1440.0), (5120.0, 1440.0), (1280.0, 1024.0)] {
            for scale in [1.0_f32, 0.75, 1.5] {
                let (ui, p, share) = drawn_at((w, h), scale, |ui| super::super::write_hud_screen(ui, w, h, scale));
                let px = f64::from(h) / 960.0 * f64::from(scale);
                let (ww, wh) = (f64::from(w), f64::from(h));
                let at = format!("{w} x {h} at {scale}");
                // Its size: 300 units, whatever the window's width.
                assert!(close(p.units.width, 300.0) && close(p.pixels.width, 300.0 * px), "{at}: {p:?}");
                // Its corner: the right edge 24 units in, the top 30 down, on the screen.
                assert!(close(p.pixels.left + p.pixels.width, ww - 24.0 * px), "{at}: {p:?}");
                assert!(close(p.pixels.top, 30.0 * px), "{at}: {p:?}");
                assert!(p.pixels.left >= 0.0 && p.pixels.top + p.pixels.height <= wh, "{at}: {p:?}");
                assert!(p.visible);
                // A share of the view's width is that share of the window's pixels.
                assert!(close(share.width, 0.15 * ww) && close(share.left + share.width, ww - 24.0 * px), "{at}: {share:?}");
                // The clipped map picture stops at the window.
                assert_eq!(crop_of(&ui, "MapRender"), Some(p.units), "{at}");
            }
        }
    }

    #[test]
    fn the_windows_pixels_put_it_off_its_corner_and_too_large() {
        // What play wrote before #5767 (`write_screen` with the window's pixels): at
        // 3440 x 1440 the view is 2293 units wide but `screen()` read 3440, so the window
        // stood past the right edge and a share of the width came out half as large again.
        let (w, h) = (3440.0_f32, 1440.0_f32);
        let (_, p, share) = drawn_at((w, h), 1.0, |ui| super::super::write_screen(ui, w, h, false));
        assert!(p.pixels.left > f64::from(w), "off the screen: {p:?}");
        assert!(close(share.width, 1.5 * 0.15 * f64::from(w)), "{share:?}");
        // At 16:9 1920 x 1080 too, by an eighth.
        let (_, p, _) = drawn_at((1920.0, 1080.0), 1.0, |ui| super::super::write_screen(ui, 1920.0, 1080.0, false));
        assert!(p.pixels.left + p.pixels.width > 1920.0, "{p:?}");
    }

    #[test]
    fn the_placement_line_names_the_place_and_size_both_ways() {
        let (_, p, _) = drawn_at((3440.0, 1440.0), 1.0, |ui| super::super::write_hud_screen(ui, 3440.0, 1440.0, 1.0));
        assert_eq!(
            p.to_string(),
            "modern minimap: window at (1969, 30), 300 x 300 interface units; (2954, 45), 450 x 450 pixels"
        );
        assert_eq!(placement(&Ui::new(), 1440.0, 1.0), None);
    }
}
