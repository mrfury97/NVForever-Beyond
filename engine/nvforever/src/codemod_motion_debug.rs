//! Mods' `motion-debug` drawings (docs/design/code-mods-0.4-animation.md §6.8).
//!
//! A motion mod draws lines and labels over the world from its prepare and
//! finalize calls; they last the frame. They are shown only in development
//! mode (`--codemod-dev`), while the F9 DevTools' Gizmos tab has "Mod
//! drawings" ticked (on at the start); otherwise the host drops them as they
//! come and nothing here runs.
//!
//! - Lines: gizmos, after the finalize call (both calls' shapes are in the
//!   frame by then).
//! - Labels: the world point projected through the world camera, then Bevy UI
//!   text (a pool of nodes, hidden when unused; none until the first label),
//!   centred over the point. The nodes move a frame late: UI layout may run
//!   before this system.
//!
//! Not egui: its context exists only while a tool panel is open
//! (`crate::tool_panel`), and opening one for labels would cost every frame.

use crate::codemod_devtools::{CodemodDevToolsConfig, CodemodDevToolsState};
use bevy::prelude::*;
use nvf_assets::bone_overrides::BoneOverrideSystems;
use nvf_play::codemod_p4a::fnv_codemod::phase4a::DebugShape;
use nvf_play::codemod_p4a::{MotionFrame, Phase4aBridge};

/// Labels on screen at most (every mod's together); more are not shown.
const MOST_LABELS: usize = 256;
/// A label's box, a share of the view's width, centred on its point.
const LABEL_WIDTH: f32 = 40.0;
const LABEL_SIZE: f32 = 13.0;

/// The label nodes: their root and the pool, in use first.
#[derive(Resource, Default)]
struct ModLabels {
    root: Option<Entity>,
    nodes: Vec<Entity>,
    used: usize,
}

pub struct MotionDebugPlugin;

impl Plugin for MotionDebugPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModLabels>()
            .add_systems(PostUpdate, draw.after(BoneOverrideSystems::Visual));
    }
}

fn color(c: [f32; 4]) -> Color {
    Color::srgba(c[0], c[1], c[2], c[3])
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    config: Res<CodemodDevToolsConfig>,
    state: Res<CodemodDevToolsState>,
    bridge: Option<Res<Phase4aBridge>>,
    frame: Option<Res<MotionFrame>>,
    camera: Query<(&Camera, &GlobalTransform), crate::fly::WorldCamera>,
    mut gizmos: Gizmos,
    mut labels: ResMut<ModLabels>,
    mut nodes: Query<(&mut Node, &mut Text, &mut TextColor, &mut Visibility)>,
    mut told: Local<bool>,
) {
    let shown = config.dev_mode && state.gizmos.mod_drawings;
    if let Some(bridge) = bridge.as_deref() {
        bridge.set_debug_shown(shown);
    }
    let was_used = std::mem::take(&mut labels.used);
    let frame = frame.filter(|f| shown && !f.debug.is_empty());
    if let Some(frame) = frame.as_deref() {
        let lines = frame
            .debug
            .iter()
            .filter(|(_, s)| matches!(s, DebugShape::Line { .. }))
            .count();
        // The first frame with both: the first ones can hold only a label
        // (before anyone is posed).
        if !*told && lines > 0 && lines < frame.debug.len() {
            *told = true;
            info!(
                "codemod motion-debug: first drawing: {lines} lines and {} labels from {}",
                frame.debug.len() - lines,
                frame.debug[0].0
            );
        }
        let camera = camera.single().ok();
        let view = camera.and_then(|(cam, _)| cam.logical_viewport_size());
        for (_, shape) in &frame.debug {
            match shape {
                DebugShape::Line { from, to, color: c } => {
                    gizmos.line(
                        nvf_play::space::to_bevy(*from),
                        nvf_play::space::to_bevy(*to),
                        color(*c),
                    );
                }
                DebugShape::Label { at, text, color: c } => {
                    let (Some((cam, gt)), Some(view)) = (camera, view) else {
                        continue;
                    };
                    if labels.used >= MOST_LABELS || view.x <= 0.0 || view.y <= 0.0 {
                        continue;
                    }
                    let Ok(p) = cam.world_to_viewport(gt, nvf_play::space::to_bevy(*at)) else {
                        continue;
                    };
                    let left = Val::Percent(p.x / view.x * 100.0 - LABEL_WIDTH / 2.0);
                    let top = Val::Percent(p.y / view.y * 100.0 - 2.0);
                    place(&mut commands, &mut labels, &mut nodes, left, top, text, color(*c));
                }
            }
        }
    }
    let used = labels.used;
    for &e in labels.nodes.iter().take(was_used).skip(used) {
        if let Ok((_, _, _, mut v)) = nodes.get_mut(e) {
            *v = Visibility::Hidden;
        }
    }
}

/// Put the next pooled label (made when the pool is short) at `left`, `top`.
fn place(
    commands: &mut Commands,
    labels: &mut ModLabels,
    nodes: &mut Query<(&mut Node, &mut Text, &mut TextColor, &mut Visibility)>,
    left: Val,
    top: Val,
    text: &str,
    c: Color,
) {
    let i = labels.used;
    labels.used += 1;
    if let Some(&e) = labels.nodes.get(i) {
        if let Ok((mut node, mut t, mut tc, mut v)) = nodes.get_mut(e) {
            node.left = left;
            node.top = top;
            if t.0 != text {
                t.0 = text.to_owned();
            }
            tc.0 = c;
            *v = Visibility::Inherited;
        }
        return;
    }
    let root = *labels.root.get_or_insert_with(|| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                GlobalZIndex(190),
                Pickable::IGNORE,
            ))
            .id()
    });
    let e = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left,
                top,
                width: Val::Percent(LABEL_WIDTH),
                ..default()
            },
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(LABEL_SIZE),
                ..default()
            },
            TextColor(c),
            TextLayout::new(Justify::Center, LineBreak::WordBoundary),
            TextShadow::default(),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    labels.nodes.push(e);
}
