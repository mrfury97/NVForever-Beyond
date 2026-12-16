//! The tool kit (#6016, slice 1): one egui toolkit for the live in-game tools
//! (`crate::live_tool`; the first is nvforever's visual preset editor). A tool asks for a
//! [`ToolWindow`] (on [`Surface::Soft`] or [`Surface::Framed`]) and fills it with rows
//! ([`Rows`]); the kit draws them in the HUD colour and egui does the interaction. Design
//! notes: docs/design/live-tools.md.
//!
//! - **Two surfaces, one language** [design]: [`Surface::Soft`] keeps Photo Mode's
//!   borderless, wide-feathered dark sheet (`crate::photo_mode`'s panel, whose sizes
//!   [`look`] takes) [observed: photo_mode.rs]; [`Surface::Framed`] gives utilitarian
//!   editors a crisp bounded dark panel with a 1-unit HUD hairline border, four corner
//!   ticks, a tinted header strip, framed inputs and bordered buttons that leave the scene
//!   beside it un-vignetted. Both share the HUD colour at four brightnesses ([`Tone`]),
//!   Roboto Condensed and the same focus/row model.
//! - **The HUD colour, always** [design]: every colour is the live HUD colour
//!   ([`crate::interface::hud_rgb`]) at a brightness or under an alpha, or black; egui's
//!   own greys and blues are replaced ([`theme::style`]).
//! - **One egui point is one interface unit** [design]: [`theme::keep`] sets egui's pixels
//!   per point to the view's height over 960 times the menu scale, the scale Photo Mode
//!   draws at, so a tool window takes the same share of the screen at every resolution as
//!   the interface does, and the kit's lengths are Photo Mode's constants as they are.
//! - **The style on a change only** [design]: the style is set again only when the HUD
//!   colour changed; the pixels per point is asked for on every pass (a no-op when egui
//!   has it), as the desktop scale under it may arrive late or change, and a pass drawn at
//!   another scale is laid out again.
//! - **Mouse only in slice 1, the focus model in place** [design]: every row registers in
//!   order with its kind, rectangle and whether it can be used ([`Nav`], [`RowInfo`]);
//!   slice 2 moves the focus with the keys and the pad and builds the help lines from the
//!   row kinds. Slice 3 moves the tool panel (bevy_egui's plugin, the camera) here, slice 4
//!   puts Photo Mode on the kit, slice 5 documents how to write a tool.
//! - **No text of its own** [design]: the kit draws the words the tool gives it; a toggle
//!   row's "On" and "Off" are words the language files already translate.

pub mod headless;
pub mod look;
mod rows;
pub mod theme;
mod window;

pub use look::{Look, Tone};
pub use rows::{Nav, RowInfo, RowKind, Rows};
pub use theme::{fonts, keep};
pub use window::{modal, Density, Shell, Shown, Surface, ToolModal, ToolWindow};
