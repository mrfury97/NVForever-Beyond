//! Layer 5 game rules over the Layer 4 world (docs/design/layer5.md §3.1): script
//! instances and their variables, event dispatch, the quest model, condition (`CTDA`)
//! evaluation, the base-game function implementations, and the headless script runner
//! with its trace (`fnv.script.trace/1`). The interpreter itself is
//! `fnv_script::vm`; this crate is the `Host` it runs against.
//!
//! - [`aid`]: aid items (ingestibles) and what magic effects do to actor values
//! - [`data`]: compiled scripts, quests, dialogue/package results, messages, form lists
//! - [`quest`]: quest definitions and run-time state
//! - [`cond`]: the conditions of `CTDA` records
//! - [`package`]: AI packages as typed data (docs/spec-notes/packages.md)
//! - [`ai`]: which package an actor runs and when it chooses again
//! - [`game`]: the game state, instances, dispatch, SetStage, activation, snapshots
//! - [`functions`]: function implementations by opcode
//! - [`trace`]: trace events
//! - [`terminal`]: whether a terminal opens, must be hacked or is locked out; its menu items
//! - [`detection`]: how well one actor perceives another (hidden, noticed, detected)
//! - [`dialogue`]: conversations between the player and an actor (Layer 6, step D2)
//! - [`hacking`]: the terminal hacking game (words, likeness, bracket pairs, lockout)
//! - [`lockpick`]: the lockpicking game (sweet spot, torque, bobby pins, Force Lock)
//! - [`combat_lines`]: Combat-tab lines (Hit, Attack, PowerAttack, Death …) and effort sounds
//! - [`crime`]: karma, ownership, theft, trespass, assault and murder
//! - [`pickpocket`]: pickpocketing, its chance, being caught, planted explosives
//! - [`idles`]: the idle animations scripts, packages and dialogue lines ask for
//! - [`chargen`]: the character-creation menus' rules (name, S.P.E.C.I.A.L., tag skills, traits)
//! - [`intro`]: the intro chain's units (coverage)
//! - [`runner`]: `fnv.script.actions/1` → `fnv.script.trace/1`
//! - [`respawn`]: cell resets: respawning actors back alive after `iHoursToRespawnCell`
//! - [`zones`]: encounter zones' levels and each placed actor's leveled level
//! - [`voice`]: the hook that gives a dialogue response the length of its voice file
//! - [`weather`]: the weather scripts ask for and the one the sky shows
//!
//! Behaviour notes with confidence tags: docs/spec-notes/scripts.md §4 and later.

// Shared test fixtures use the same crate name in library and integration tests.
#[cfg(test)]
extern crate self as fnv_game;

pub mod abilities;
pub mod activate_choices;
pub mod actor_values;
pub mod aggro;
pub mod armor_overrides;
pub mod ash_piles;
pub mod aid;
pub mod area_effects;
pub mod appearance;
pub mod ai;
pub mod anim_state;
pub mod anims;
pub mod awareness;
pub mod blackjack;
pub mod borders;
pub mod breath;
pub mod camera_paths;
pub mod books;
pub mod bounded_queue;
pub mod caravan;
pub mod challenges;
pub mod casino;
pub mod chargen;
pub mod code_mod;
pub mod combat;
pub mod combat_group;
pub mod combat_lines;
pub mod combat_style;
pub mod combat_style_session;
#[cfg(test)]
mod combat_style_session_tests;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
#[cfg(test)]
mod faction_modifier_tests;
#[cfg(test)]
mod settings_change_tests;
#[cfg(test)]
mod extender_ctda_tests;
#[cfg(test)]
mod base_functions_tests;
pub mod companion_wheel;
pub mod campfire;
pub mod coop;
pub mod coop_companions;
pub mod coop_disguises;
pub mod coop_joint;
pub mod coop_prereqs;
pub mod coop_questlines;
pub mod coop_uniques;
pub mod coop_perks;
pub mod coop_party;
pub mod coop_party_menu;
pub mod coop_story;
pub mod coop_rewards;
pub mod coop_kills;
pub mod coop_services;
pub mod coop_standing;
pub mod cond;
pub mod drivables;
pub mod coverage;
pub mod connections;
pub mod crafting;
pub mod creature_weapons;
pub mod ghost_people;
pub mod crime;
pub mod armwrestle;
pub mod armwrestle_table;
pub mod drink_contest;
pub mod drink_table;
pub mod door_pursuit;
pub mod data;
pub mod yui_ini;
pub mod ysi_filename;
mod ysi_predicates;
pub mod source_compile;
pub mod script_misses;
pub mod softlock;
pub mod split_premade;
pub mod start_frames;
pub mod plugin_questions;
pub mod sweep;
pub mod death_items;
pub mod debugger;
pub mod detection;
pub mod drivables_encounters;
pub mod fast_travel;
pub mod itr_contacts;
pub mod followers;
pub mod dialogue;
pub mod dialogue_edits;
pub mod difficulty;
pub mod experience;
pub mod ext_save;
pub mod observe_job;
pub mod fos_convert;
pub mod functions;
pub mod hacking;
pub mod holotapes;
pub mod game;
pub mod idles;
pub mod intro;
pub mod jip_ccc;
pub mod joining;
pub mod jip_events;
pub mod knvse_ini;
mod crosshair_events;
mod jip_provenance;
#[cfg(test)]
mod handler_diagnostics_tests;
pub mod ext_state;
pub mod ext_calls;
pub mod live_reads;
pub mod command_opcodes;
pub mod npc_weapon_mods;
pub mod player_weapon_mods;
pub mod delayed;
pub mod itr_cover;
pub mod nav_ask;
pub mod phys_ask;
pub mod script_profile;
pub mod script_runner;
pub mod image_files;
pub mod turret_death;
pub mod tweaks;
pub mod stewie_inis;
mod stewie_stat_profile;
pub mod xls;
pub mod one111_combat_effects;
pub mod karma_titles;
pub mod item_text;
pub mod ray;
pub mod mcm_driver;
pub mod mcm_json;
pub mod mcm_shim;
pub mod mod_files;
pub mod nif_blocks;
mod stewie_inventory_settings;
pub mod xnvse_sell_event;
mod xnvse_runtime_error;
pub mod local_time;
pub mod text_codes;
pub mod script_input;
pub mod levelup;
pub mod lockpick;
pub mod magic_archetypes;
pub mod man_on_fire;
pub mod misc_stats;
pub mod needs;
pub mod npc_doors;
pub mod npc_stimpaks;
pub mod rearm;
pub mod package;
mod package_talk;
pub mod perks;
pub mod pickpocket;
pub mod poker;
pub mod darts;
pub mod fillet;
pub mod pool;
pub mod provocation;
pub mod revision;
mod retired_scene;
pub mod quest;
pub mod quest_targets;
pub mod radiation;
pub mod radio;
pub mod repair;
pub mod respawn;
pub mod rewear;
pub mod script_probe;
pub mod resurrect;
pub mod rest;
pub mod roulette;
pub mod slots;
pub mod sound;
pub mod sound_extender;
pub mod story_guards;
pub mod style_weapon;
pub mod talking_activators;
pub mod runner;
pub mod save_repairs;
pub mod services;
pub mod sight;
pub mod templates;
pub mod terminal;
pub mod trace;
pub mod swing_traps;
pub mod traps;
pub mod ui_cache;
pub mod ui_functions;
pub mod ui_gradients;
pub mod ui_hudbar;
pub mod ui_loading;
pub mod ui_hud;
pub mod ui_more;
pub mod ui_projection;
pub mod ui_search_bar;
pub mod ui_text_input;
pub mod ui_ysi;
pub mod ui_input;
pub mod unconscious;
pub mod under_fire;
pub mod use_weapon;
pub mod weapon_poison;
pub mod vats;
pub mod voice;
pub mod weather;
mod itr_weapon_events;
pub mod zones;

pub use data::GameData;
pub use game::{CoopVitals, Game, GameConfig, InstKey};

pub mod texture_filter;
#[cfg(test)]
mod ui_ysi_duplicate_row_tests;

/// The extender's files, built into this crate's unit tests: many tests of the rules run
/// scripts that call extender functions, and a unit test cannot use `fnv-extender` itself,
/// which has its own copy of this crate. So the extender's unit tests run here too, once
/// (`test = false` in its Cargo.toml).
#[cfg(test)]
#[path = "../../fnv-extender/src/lib.rs"]
#[allow(unused_imports, dead_code)] // what only the engine uses
mod extender_files;
// Under the names they have in their own crate.
#[cfg(test)]
pub(crate) use extender_files::*;
