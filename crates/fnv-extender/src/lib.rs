//! The script extender functions (xNVSE, JIP LN, JohnnyGuitar and the others; the design
//! is docs/design/extender-compat.md), over the game rules of `fnv-game` (#9648).
//!
//! `fnv-game` cannot name this crate. It calls the functions through a table
//! ([`fnv_game::ext_calls`]) that [`install`] fills. Make every game with [`new_game`] or
//! [`restore`], which see to that; a game made without it stops with a message.

pub(crate) mod install;
pub mod traits;

pub use install::{install, new_game, restore};

pub mod ext_probes;
pub mod nvse;
pub mod nvse_actor;
pub(crate) mod nvse_actor_queries;
pub mod nvse_amata;
pub mod nvse_anh;
pub mod nvse_anim;
pub mod nvse_anim_folders;
pub mod nvse_console;
pub mod nvse_data;
pub mod nvse_debug;
pub mod nvse_dialogue;
pub(crate) mod nvse_faction_modifiers;
pub mod nvse_gaps;
pub mod nvse_handler_lists;
pub mod nvse_hud;
pub mod nvse_items;
pub mod nvse_itr1;
pub mod nvse_itr2;
pub mod nvse_jg1;
pub mod nvse_jg10;
pub mod nvse_jg2;
pub mod nvse_jg3;
pub mod nvse_jg4;
pub mod nvse_jg5;
pub mod nvse_jg6;
pub mod nvse_jg7;
pub mod nvse_jg8;
pub mod nvse_jg9;
pub mod nvse_jg_nif;
pub mod nvse_jip;
pub mod nvse_jip10;
pub mod nvse_jip11;
pub mod nvse_jip12;
pub mod nvse_jip13;
pub mod nvse_jip14;
pub mod nvse_jip2;
pub mod nvse_jip3;
pub mod nvse_jip4;
pub mod nvse_jip5;
pub mod nvse_jip6;
pub mod nvse_jip7;
pub mod nvse_jip8;
pub mod nvse_jip9;
pub mod nvse_jip_ccc;
pub mod nvse_jippp;
pub mod nvse_json;
pub mod nvse_knvse;
pub mod nvse_leveled;
pub mod nvse_lists;
pub mod nvse_lu2;
pub mod nvse_lu3;
pub mod nvse_lutana;
pub mod nvse_misc;
pub mod nvse_notes;
pub mod nvse_nx;
pub mod nvse_one111;
pub mod nvse_other;
pub mod nvse_plugins;
pub mod nvse_pp;
pub mod nvse_pp_devkit;
pub mod nvse_proj;
pub mod nvse_refs;
pub mod nvse_rest;
pub mod nvse_settings;
pub mod nvse_showoff;
pub mod nvse_showoff2;
pub mod nvse_showoff3;
pub mod nvse_showoff4;
pub mod nvse_showoff5;
pub mod nvse_small;
pub mod nvse_sound;
pub mod nvse_sup1;
pub mod nvse_sup3;
pub mod nvse_sup4;
pub mod nvse_sup5;
pub mod nvse_sup6;
pub mod nvse_sup7;
pub mod nvse_tokens;
pub mod nvse_traits;
pub mod nvse_ttw;
pub mod nvse_unlisted;
pub mod nvse_unlisted2;
pub mod nvse_vheyes;
