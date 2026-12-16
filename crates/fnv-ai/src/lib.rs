//! Carrying AI packages out (Layer 6): the step between the package an actor chose
//! (`fnv_game::ai`) and the actor being where that package wants it, over the navmesh
//! (`fnv_nav`). Headless; no Bevy. Design: docs/design/actor-behaviour.md §5; facts and
//! confidence tags: docs/spec-notes/packages.md.
//!
//! - [`alert`]: actors in a combat state search, or stand facing their target
//! - [`arrive`]: actors put at their package's place as the player arrives (a fast
//!   travel, a load door)
//! - [`furniture`]: which furniture an actor may be given
//! - [`goal`]: where a package sends its actor
//! - [`carry`]: the actors the AI moves: reachability, the walk, arrival
//! - [`errand`]: Escort, Find, Use Item At, Ambush and Flee Not Combat packages
//! - [`progress`]: what of an actor's package progress a save keeps
//! - [`process`]: process levels: full updates in the loaded area, a cheap one now and
//!   then outside it
//! - [`sandbox`]: what a sandboxing actor does in its area
//! - [`social`]: actors who talk on their own: hellos to the player, random
//!   conversations

pub mod alert;
pub mod apart;
pub mod arrive;
pub mod carry;
pub mod errand;
pub mod furniture;
pub mod goal;
pub mod process;
pub mod rearm;
pub mod progress;
pub mod sandbox;
pub mod social;

pub use arrive::Arrival;
pub use carry::{
    Activity, ActorSpeeds, Agent, Ai, AiConfig, AiEvent, CodemodDirective, CodemodDirectiveKind,
    CodemodMoveSpeed, Logged, Mover, NavBody, Speeds, Talking, NAV_RADIUS_MAX, NAV_RADIUS_MIN, NPC_RUN, NPC_WALK,
};
pub use goal::{Ambush, Escort, Find, Flee, Follow, Goal, Route, Talk, Trigger, UseAt, Wanted};
pub use process::{LoadedArea, ProcessLevel, ProcessStats, FAR_PROCESS_SECONDS, LOW_PROCESS_SECONDS};
pub use sandbox::{Allowed, Doing, Sandbox};
pub use social::Chat;

#[cfg(test)]
mod nav_presence_fast_path_tests;
