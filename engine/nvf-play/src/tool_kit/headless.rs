//! A headless egui frame driver for the kit's tests and the tools' own (nvforever's editor):
//! an egui context with the kit's fonts and style on a 1280 x 960 view at one pixel per
//! unit, passes with chosen input events, and a click as egui sees one (pressed in one
//! pass, released in the next). No window and no GPU.

use super::look::Look;
use super::theme;
use crate::interface;
use bevy_egui::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Theme};

/// The view's size in units.
pub const VIEW: egui::Vec2 = egui::Vec2::new(1280.0, 960.0);

/// An egui context driven by hand.
pub struct Headless {
    pub ctx: egui::Context,
}

impl Default for Headless {
    fn default() -> Self {
        Self::new()
    }
}

impl Headless {
    /// A context with the kit's fonts and the style for the HUD colour of now, after one
    /// empty pass (the fonts take effect at the start of a pass).
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        theme::prepare(&ctx);
        ctx.set_fonts(theme::fonts());
        let style = std::sync::Arc::new(theme::style(&Look { rgb: interface::hud_rgb(), ppu: 1.0 }));
        ctx.set_style_of(Theme::Dark, style.clone());
        ctx.set_style_of(Theme::Light, style);
        let h = Headless { ctx };
        h.pass(Vec::new(), |_| ());
        h
    }

    /// One frame with `events`; `ui` draws it. egui may run more passes in a frame when one
    /// asks to be discarded (a tool window that opened; up to three, as the kit's
    /// `theme::prepare` allows): the result returned is the first pass's that is kept, the
    /// one egui would show. The input reaches the first pass only.
    pub fn pass<R>(&self, events: Vec<Event>, mut ui: impl FnMut(&egui::Context) -> R) -> R {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, VIEW)), events, ..Default::default() };
        let mut kept = None;
        let _ = self.ctx.run_ui(raw, |root| {
            let r = ui(root.ctx());
            if kept.is_none() && !root.ctx().will_discard() {
                kept = Some(r);
            }
        });
        kept.expect("egui kept no pass")
    }

    /// The texts one frame drew (each laid-out text's string), for checking what a row
    /// shows.
    pub fn texts(&self, mut ui: impl FnMut(&egui::Context)) -> Vec<String> {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, VIEW)), ..Default::default() };
        let output = self.ctx.run_ui(raw, |root| ui(root.ctx()));
        let mut out = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut out);
        }
        out
    }

    /// A few frames with no input, so windows are sized and placed; the last one's result.
    pub fn settle<R>(&self, mut ui: impl FnMut(&egui::Context) -> R) -> R {
        for _ in 0..4 {
            self.pass(Vec::new(), &mut ui);
        }
        self.pass(Vec::new(), &mut ui)
    }

    /// A click at `at`: moved there and pressed in one frame, released in the next; the
    /// second frame's result (where egui reports the click).
    pub fn click<R>(&self, at: Pos2, mut ui: impl FnMut(&egui::Context) -> R) -> R {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.pass(vec![Event::PointerMoved(at), button(true)], &mut ui);
        self.pass(vec![button(false)], &mut ui)
    }

    /// Types `text` into whatever has the keys.
    pub fn type_text<R>(&self, text: &str, ui: impl FnMut(&egui::Context) -> R) -> R {
        self.pass(vec![Event::Text(text.to_string())], ui)
    }
}
