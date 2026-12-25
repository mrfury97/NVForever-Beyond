//! Gives the game rules the extender functions they call.

use crate::traits::*;
use fnv_game::data::GameData;
use fnv_game::ext_calls::ExtenderCalls;
use fnv_game::game::{Game, GameConfig, GameSnapshot};

use fnv_sim::World;

/// Installs the extender functions for every game of this process. [`new_game`] and
/// [`restore`] do it too.
pub fn install() {
    fnv_game::ext_calls::install(&CALLS);
}

/// [`Game::new`] with the extender functions installed.
pub fn new_game<'a>(data: &'a GameData, world: World<'a>, cfg: GameConfig) -> Game<'a> {
    install();
    Game::new(data, world, cfg)
}

/// [`Game::restore`] with the extender functions installed.
pub fn restore<'a>(data: &'a GameData, world: World<'a>, cfg: GameConfig, s: &GameSnapshot) -> Result<Game<'a>, String> {
    install();
    Game::restore(data, world, cfg, s)
}

pub(crate) static CALLS: ExtenderCalls = ExtenderCalls {
    call: crate::nvse::call,
    gameplay_call: crate::nvse::gameplay_call,
    keeps_actor_sources: crate::nvse_leveled::keeps_actor_sources,
    legacy_world_to_screen: crate::nvse_jg_nif::legacy_world_to_screen,
    note_set_av: crate::nvse_jg6::note_set_av,
    record_runtime_node: crate::nvse_jippp::record,
    combat_style_snapshot: crate::nvse_jip4::combat_style_raw_snapshot,
    ini_get: crate::nvse_console::ini_get,
    ini_set: crate::nvse_console::ini_set,
    mark_launch: crate::nvse_jg5::mark_launch,
    load_devkit: crate::nvse_pp_devkit::load_devkit_from_data,
    run_query_step: crate::ext_probes::run_step,
    perk_event: |g, perk, gained, before, after| g.perk_event(perk, gained, before, after),
    av_event: |g, actor, code, old, new| g.av_event(actor, code, old, new),
    queue_corner_message: |g, text, icon, seconds| g.queue_corner_message(text, icon, seconds),
    itr_key_gestures: |g| g.itr_key_gestures(),
    itr_queue_casino_ban: |g, casino| g.itr_queue_casino_ban(casino),
    itr_menu: |g, actor, choices| g.itr_menu(actor, choices),
    jg8_fire: |g, ev, keys, args| g.jg8_fire(ev, keys, args),
    jg8_actor_value: |g, actor, code, old, new| g.jg8_actor_value(actor, code, old, new),
    jg8_npc_response: |g, speaker, info, index, response| g.jg8_npc_response(speaker, info, index, response),
    jg8_crosshair: |g, r| g.jg8_crosshair(r),
    jg8_keyboard_selection: |g, menu| g.jg8_keyboard_selection(menu),
    jg_event: |g, ev, subject| g.jg_event(ev, subject),
    pre_activate_inventory_item_alt: |g, actor, item, key, flag| g.pre_activate_inventory_item_alt(actor, item, key, flag),
    showoff_on_pov_change: |g, first_person| g.showoff_on_pov_change(first_person),
    showoff_begin_unholster: |g, actor| g.showoff_begin_unholster(actor),
    run_box_callback: |g| g.run_box_callback(),
    anim_folders_tick: |g| g.anim_folders_tick(),
    quest_event: |g, quest, started| g.quest_event(quest, started),
    hud_tick: |g| g.hud_tick(),
    itr_tick: |g| g.itr_tick(),
    jg8_loaded: |g, first_seen, before| g.jg8_loaded(first_seen, before),
    expire_aux_timers: |g| g.expire_aux_timers(),
    knvse_tick: |g| g.knvse_tick(),
    lu3_tick: |g| g.lu3_tick(),
    pp_put_session: |g, session| g.pp_put_session(session),
    run_pp_loops: |g| g.run_pp_loops(),
    showoff_on_weapon_unholster: |g, actor| g.showoff_on_weapon_unholster(actor),
    showoff_on_fire_weapon: |g, actor, weapon, dedup| g.showoff_on_fire_weapon(actor, weapon, dedup),
    showoff_on_display_objective: |g, quest, index| g.showoff_on_display_objective(quest, index),
    showoff_on_complete_objective: |g, quest, index| g.showoff_on_complete_objective(quest, index),
    pre_scripted_activation_allows: |g, actor, target, run_block| g.pre_scripted_activation_allows(actor, target, run_block),
    showoff_on_add: |g, to, item, world_ref| g.showoff_on_add(to, item, world_ref),
    small_tick: |g| g.small_tick(),
    sup7_tick: |g| g.sup7_tick(),
    vheyes_tick: |g| g.vheyes_tick(),
};
