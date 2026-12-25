//! Shared launcher models and platform front ends. Android does not link the desktop UI or updater.

#[cfg(feature = "desktop")]
mod app;
#[cfg(feature = "desktop")]
pub mod protocol;
pub mod bench;
pub mod catalog;
#[cfg(feature = "desktop")]
mod channel;
#[cfg(feature = "desktop")]
mod codemods;
pub mod display;
#[cfg(feature = "desktop")]
mod custom_theme;
#[cfg(feature = "desktop")]
mod dlss;
#[cfg(feature = "desktop")]
mod fomod;
#[cfg(feature = "desktop")]
mod fonts;
#[cfg(feature = "desktop")]
mod gpu;
#[cfg(feature = "desktop")]
mod wine;
#[cfg(feature = "desktop")]
mod home_folder;
#[cfg(feature = "desktop")]
mod intro;
pub mod launch;
#[cfg(any(feature = "desktop", feature = "mobile"))]
mod mod_archive;
#[cfg(feature = "desktop")]
mod mod_select;
#[cfg(feature = "desktop")]
mod modlist;
#[cfg(all(test, feature = "desktop"))]
mod mods_bench;
#[cfg(any(feature = "mobile", test))]
pub mod mobile;
pub mod news;
#[cfg(feature = "desktop")]
mod path_box;
#[cfg(feature = "desktop")]
mod readable;
#[cfg(feature = "desktop")]
mod picture_loader;
#[cfg(feature = "desktop")]
mod reports;
pub mod start;
#[cfg(feature = "desktop")]
mod system_dialog;
mod theme;
#[cfg(feature = "desktop")]
mod theme_picture;
#[cfg(feature = "desktop")]
mod tools;
#[cfg(feature = "desktop")]
mod update;
pub mod watch;

#[cfg(feature = "desktop")]
pub use app::App;
#[cfg(feature = "desktop")]
pub use app::hand_over_to_wanted_channel;
