function on_init()
    events_v02.subscribe("terminal-choice")
    events_v02.subscribe("effect-tick")
    events_v02.subscribe("effect-end")

    quests_world.register_quest({
        quest_key = "q_bounty",
        title = "Goodsprings Bounty",
        description = "Inspect the bounty board.",
        priority = 60,
        active = true,
    })
    quests_world.set_quest_stage("q_bounty", 10, "Started bounty.")
    quests_world.set_quest_objective(
        "q_bounty",
        1,
        "Check the terminal",
        { worldspace = 0xDA726, position = { x = -94500.0, y = 22400.0, z = 7300.0 } },
        "active"
    )
    quests_world.register_map_marker({
        marker_key = "m_camp",
        worldspace = 0xDA726,
        position = { x = -94500.0, y = 22400.0, z = 7300.0 },
        name = "Mojave Bounty Camp",
        icon_kind = 4,
        discovered = true,
        fast_travel_enabled = true,
    })

    rpg_economy.define_recipe({
        recipe_key = "r_stim",
        name = "Bounty Stimpak",
        station = "workbench",
        ingredients = { { item = 0x253B5, count = 2 } },
        output = { item = 0x15169, count = 1 },
        required_skill = { av = 39, level = 20 },
    })
    rpg_economy.register_vendor({
        npc = 0x104E83,
        stock = { { item = 0x15169, count = 5 } },
        caps = 500,
        restock_hours = 48.0,
    })
    rpg_economy.open_barter(0x104E83)
    rpg_economy.define_note({
        note_key = "n_brief",
        title = "Bounty Briefing",
        text = "Eliminate the target.",
        audio_asset = "assets/audio/brief.wav",
    })
    local term = rpg_economy.open_terminal({
        page_id = "root",
        title = "BOUNTY BOARD",
        header = "GOODSPRINGS",
        body = "Choose an option.",
        entries = { { id = "accept", label = "Accept Contract", enabled = true } },
    })
    if term ~= nil then
        rpg_economy.close_terminal(term)
    end

    status_effects.define_effect({
        effect_key = "e_overdrive",
        name = "Mojave Overdrive",
        category = "buff",
        tint = 0x44FF88FF,
        modifiers = { { av = 17, delta = 15.0 } },
        tick_interval_secs = 5.0,
    })
    status_effects.apply_effect(0x14, "e_overdrive", 60.0, 1.0)
    status_effects.clear_effect(0x14, "e_overdrive")
end

function on_event_v02(kind, data)
    if kind == "terminal-choice" then
        log.info("term:" .. data.page_id .. ":" .. data.choice_id)
    elseif kind == "effect-tick" then
        log.info("tick:" .. tostring(data.actor) .. ":" .. data.effect_key)
    elseif kind == "effect-end" then
        log.info("end:" .. tostring(data.actor) .. ":" .. data.effect_key)
    end
end
