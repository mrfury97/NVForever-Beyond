//! The panel for live in-game tools (#5831): `bevy_egui`, registered only with `--play`.
//! It puts an egui context on the player's camera while a tool is open (the visual preset
//! editor, `crate::preset_editor`), installs the tool kit's fonts and look
//! (`nvf_play::tool_kit`) and takes it all away again on close, so it costs nothing while
//! closed. A test aid opens it with a placeholder window.
//!
//! - **Closed, next to nothing runs** [design]: no camera carries an egui context until a
//!   tool opens (`auto_create_primary_context` is off), so no egui pass runs and the render
//!   pass has no view to draw. bevy_egui's own systems (about 20 in the main world, a few
//!   in the render world) still run each frame and find nothing to do; the VM runs measured
//!   no difference in frame time (#6181). Opening puts the context on the player's camera;
//!   closing takes it off again.
//! - **The close is finished by hand** [observed: this spike's first run; bevy_egui 0.43.1
//!   source]: bevy_egui leaves two things behind when a context is taken off a camera.
//!   (1) Its `EguiCameraView` on the render world's camera, pointing at a view that is
//!   gone, and its `prepare_egui_transforms_system` then fails every frame:
//!   `drop_stale_view` removes it, from that camera only. (2) The textures egui painted
//!   for that camera (the font atlas) in `EguiManagedTextures` and `Assets<Image>`, which
//!   its render systems would keep binding every frame: `release_textures` frees them.
//! - **The camera can change under an open panel** [design]: if the camera the panel is on
//!   is gone, the panel lets go of it and attaches to the player's camera again.
//! - **No egui font is shipped** [design]: bevy_egui is built without `default_fonts`
//!   (egui's Ubuntu-Light and Hack). The panel uses the font the vector HUD already
//!   bundles (`nvf_play::vector_font::FONT_BYTES`, Roboto Condensed, Apache-2.0), through
//!   the tool kit's fonts.
//! - **The look** [design]: the tool kit (`nvf_play::tool_kit`) gives egui Photo Mode's
//!   look in the HUD colour and makes one egui point one interface unit (the view's
//!   height over 960, times the menu scale), so a tool takes the same share of the screen
//!   at every resolution. Its fonts, style and scale are put on the context in the first
//!   pass, before anything is drawn; the style again only when the HUD colour changes
//!   (`tool_kit::keep`, which logs `tool kit: look for HUD colour <r>,<g>,<b> at <ppu> px
//!   per unit` on any change of colour, menu scale or view height), the scale on every
//!   pass (the desktop scale under it may arrive late or change).
//! - **Above the interface** [design]: egui draws after Bevy UI on the same camera
//!   (`UiRenderOrder::EguiAboveBevyUi`, bevy_egui's default).
//! - **Tools draw after it** [design]: a tool's own egui pass runs after [`draw`] and
//!   only once [`ToolPanel::ready`] (the visual preset editor, `crate::preset_editor`).
//! - Test aid `NVF_PLAY_TEST_TOOL_PANEL=<open>,<close>`: seconds on the aids' clock at
//!   which the panel opens and closes, with a placeholder window. Logs `tool panel: open`, `tool panel: drawn` (the
//!   first frame egui laid the panel out) and `tool panel: closed`.

use bevy::prelude::*;
use bevy::render::sync_world::RenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy_egui::render::EguiCameraView;
use bevy_egui::{EguiContexts, EguiGlobalSettings, EguiManagedTextures, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext};

/// Whether a tool's panel is open. Tools set `open` (or their dedicated owner flag);
/// the plugin attaches `PrimaryEguiContext` iff any tool is open and removes it on close.
#[derive(Resource, Default)]
pub struct ToolPanel {
    pub open: bool,
    /// Spike aid (`NVF_PLAY_TEST_TOOL_PANEL`) open flag.
    spike_open: bool,
    /// Pillar 7 Code Mod DevTools open flag.
    devtools_open: bool,
    /// The camera carrying the egui context while open.
    on: Option<Entity>,
    /// egui passes drawn since it opened, not frames: a frame can have two when a pass is
    /// discarded (a tool window opening). The first only installs the font and the look.
    passes: u32,
    /// The tool kit's look last put on the context, until it opens again.
    look: Option<nvf_play::tool_kit::Look>,
    /// The render world's camera the panel was last on, until it opens again: where
    /// `drop_stale_view` looks for bevy_egui's leftover view.
    stale: Option<Entity>,
    /// "No camera" has been logged since the last open.
    warned: bool,
}

impl ToolPanel {
    /// The panel is on a camera and its font is in: a tool may lay out text.
    pub fn ready(&self) -> bool {
        self.on.is_some() && self.passes >= 2
    }
}

impl ToolPanel {
    /// True if any tool owner (`open`, spike aid, or Code Mod DevTools) wants the panel open.
    pub fn any_open(&self) -> bool {
        self.open || self.spike_open || self.devtools_open
    }

    /// Open or close the Code Mod DevTools owner without clobbering other tool owners.
    pub fn set_devtools_open(&mut self, open: bool) {
        self.devtools_open = open;
    }

    pub fn is_devtools_open(&self) -> bool {
        self.devtools_open
    }

    /// True once a panel is open and pass-1 `"nvf"` font installation has completed.
    pub fn is_ready(&self) -> bool {
        self.any_open() && self.passes >= 2
    }
}

/// `NVF_PLAY_TEST_TOOL_PANEL`: when to open and close, in seconds.
#[derive(Resource)]
pub(crate) struct PanelAid {
    open: f32,
    close: f32,
}

fn parse_aid(v: &str) -> Result<PanelAid, String> {
    let (open, close) = v.split_once(',').ok_or("want <open>,<close> in seconds")?;
    let num = |s: &str| s.trim().parse::<f32>().map_err(|e| format!("{s:?}: {e}"));
    let (open, close) = (num(open)?, num(close)?);
    if !(open >= 0.0 && close > open) {
        return Err("want 0 <= open < close".into());
    }
    Ok(PanelAid { open, close })
}

pub struct ToolPanelPlugin;

impl Plugin for ToolPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .insert_resource(EguiGlobalSettings { auto_create_primary_context: false, ..default() })
            .init_resource::<ToolPanel>()
            .add_systems(Update, attach)
            .add_systems(EguiPrimaryContextPass, draw);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(ExtractSchedule, drop_stale_view);
        }
        if let Ok(v) = std::env::var("NVF_PLAY_TEST_TOOL_PANEL") {
            match parse_aid(&v) {
                Ok(aid) => {
                    app.insert_resource(aid).add_systems(Update, run_aid.before(attach));
                }
                Err(why) => warn!("NVF_PLAY_TEST_TOOL_PANEL={v:?} ignored: {why}"),
            }
        }
    }
}

fn run_aid(aid: Res<PanelAid>, time: nvf_play::pause::AidTime, mut panel: ResMut<ToolPanel>) {
    let now = time.elapsed_secs();
    let want = now >= aid.open && now < aid.close;
    if panel.spike_open != want {
        panel.spike_open = want;
    }
}

/// Puts the egui context on the player's camera while a panel is open and takes it off
/// when it closes, so a game with no tool open runs no egui pass at all.
pub(crate) fn attach(
    mut commands: Commands,
    mut panel: ResMut<ToolPanel>,
    cams: Query<(Entity, RenderEntity), With<nvf_play::PlayerCamera>>,
    mut textures: ResMut<EguiManagedTextures>,
    mut images: ResMut<Assets<Image>>,
) {
    // The camera the panel is on is gone (despawned or replaced): let go of it.
    if let Some(cam) = panel.on.filter(|cam| cams.get(*cam).is_err()) {
        let freed = release_textures(cam, &mut textures, &mut images);
        panel.on = None;
        info!("tool panel: its camera is gone ({freed} egui textures released)");
    }
    match (panel.any_open(), panel.on) {
        (true, None) => {
            let Ok((cam, _)) = cams.single() else {
                if !panel.warned {
                    warn!("tool panel: no single player camera to draw on; waiting");
                    panel.warned = true;
                }
                return;
            };
            commands.entity(cam).insert(PrimaryEguiContext);
            (panel.on, panel.stale, panel.passes, panel.warned, panel.look) = (Some(cam), None, 0, false, None);
            info!("tool panel: open");
        }
        (false, Some(cam)) => {
            if let Ok(mut e) = commands.get_entity(cam) {
                e.remove_with_requires::<PrimaryEguiContext>();
            }
            let freed = release_textures(cam, &mut textures, &mut images);
            panel.stale = cams.get(cam).ok().map(|(_, render)| render);
            panel.on = None;
            info!("tool panel: closed ({freed} egui textures released)");
        }
        _ => {}
    }
}

/// Frees the textures egui painted for `cam` (module notes); the number freed.
fn release_textures(cam: Entity, textures: &mut EguiManagedTextures, images: &mut Assets<Image>) -> usize {
    let before = textures.len();
    textures.retain(|(owner, _), texture| {
        if *owner != cam {
            return true;
        }
        images.remove(&texture.handle);
        false
    });
    before - textures.len()
}

/// With no panel open, takes bevy_egui's view link off the render world's camera the
/// panel was last on (it would point at a view that no longer exists; module notes).
/// Other cameras' egui views are left alone.
fn drop_stale_view(mut commands: Commands, panel: Extract<Res<ToolPanel>>, linked: Query<(), With<EguiCameraView>>) {
    if panel.on.is_some() {
        return;
    }
    if let Some(render) = panel.stale.filter(|r| linked.get(*r).is_ok()) {
        commands.entity(render).remove::<EguiCameraView>();
    }
}

pub(crate) fn draw(mut contexts: EguiContexts, mut panel: ResMut<ToolPanel>, cams: Query<&Camera>, aid: Option<Res<PanelAid>>) -> Result {
    let ctx = contexts.ctx_mut()?;
    panel.passes += 1;
    // The view's height in pixels from the camera the panel is on: egui's own view size is
    // in last pass's points, which on the first pass are not yet the kit's.
    let height = panel.on.and_then(|cam| cams.get(cam).ok()).and_then(Camera::physical_viewport_size).map_or_else(|| ctx.input(|i| i.viewport_rect().height()) * ctx.pixels_per_point(), |size| size.y as f32);
    let panel = &mut *panel;
    if panel.passes == 1 {
        // The fonts first: the style names their bold family.
        ctx.set_fonts(nvf_play::tool_kit::fonts());
    }
    // Every pass: the scale is asked for each time (the desktop scale may arrive late or
    // change), the style only when the look changed.
    nvf_play::tool_kit::keep(ctx, height, &mut panel.look);
    if panel.passes == 1 {
        // New fonts, the style and the scale take effect at the start of the next pass;
        // nothing with text is laid out before then.
        return Ok(());
    }
    // The placeholder only for the aid's own opening; a tool draws its own window.
    if aid.is_some() && panel.spike_open {
        nvf_play::tool_kit::ToolWindow::new("nvf-tool-panel-aid", "NVForever tools").show(ctx, |s| {
            s.rows(|r| r.line("bevy_egui spike (#5831)", nvf_play::tool_kit::Tone::Normal));
        });
    }
    if panel.passes == 2 {
        info!("tool panel: drawn");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aid_reads_open_and_close() {
        let a = parse_aid("3, 6.5").unwrap();
        assert_eq!((a.open, a.close), (3.0, 6.5));
        assert!(parse_aid("3").is_err());
        assert!(parse_aid("6,3").is_err());
        assert!(parse_aid("-1,3").is_err());
        assert!(parse_aid("a,3").is_err());
    }

    #[test]
    fn closing_frees_only_that_cameras_textures() {
        let mut images = Assets::<Image>::default();
        let mut textures = EguiManagedTextures::default();
        let (a, b) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
        let mut put = |owner: Entity, id: u64| {
            let handle = images.add(Image::default());
            textures.insert((owner, id), bevy_egui::EguiManagedTexture { handle, color_image: bevy_egui::egui::ColorImage::filled([1, 1], bevy_egui::egui::Color32::BLACK) });
        };
        put(a, 0);
        put(a, 1);
        put(b, 0);
        assert_eq!(release_textures(a, &mut textures, &mut images), 2);
        assert_eq!(textures.keys().copied().collect::<Vec<_>>(), vec![(b, 0)]);
        assert_eq!(images.len(), 1);
        assert_eq!(release_textures(a, &mut textures, &mut images), 0);
    }

    #[test]
    fn the_panel_font_is_the_bundled_one_only() {
        use bevy_egui::egui::FontFamily;

        let f = nvf_play::tool_kit::fonts();
        assert_eq!(f.font_data.len(), 2);
        assert!(f.font_data.contains_key("nvf-bold"));
        assert_eq!(f.families[&FontFamily::Proportional], vec!["nvf".to_string()]);
        assert_eq!(f.families[&FontFamily::Monospace], vec!["nvf".to_string()]);
    }

    #[test]
    fn multi_owner_coordination_opens_and_closes_cleanly() {
        let mut p = ToolPanel::default();
        assert!(!p.any_open());
        assert!(!p.is_ready());

        p.set_devtools_open(true);
        assert!(p.any_open());
        assert!(!p.open, "devtools owner does not clobber preset-editor open flag");
        assert!(p.is_devtools_open());
        p.passes = 1;
        assert!(!p.is_ready(), "pass 1 only installs fonts");
        p.passes = 2;
        assert!(p.is_ready());

        // Visual Preset Editor (panel.open) opens alongside DevTools; closing DevTools keeps panel open.
        p.open = true;
        p.set_devtools_open(false);
        assert!(p.any_open());
        assert!(p.open);
        assert!(!p.is_devtools_open());

        // Closing Visual Preset Editor while spike_open is active keeps panel open.
        p.spike_open = true;
        p.open = false;
        assert!(p.any_open());

        // Closing spike owner closes panel completely.
        p.spike_open = false;
        assert!(!p.any_open());
        assert!(!p.is_ready());
    }
}
