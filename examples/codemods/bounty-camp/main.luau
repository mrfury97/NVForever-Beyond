-- Mojave Bounty Camp — Code Mods 0.2 Phase 2C.1 Zero-ESP Mini-DLC Showcase
-- Demonstrates:
--   1. Zero-ESP discoverable fast-travel map marker (`quests_world.register_map_marker`)
--   2. Upright multi-node PNG-textured PBR `.glb` Bounty Contract Terminal & Supply Kiosk
--   3. Custom [E] activator prompt -> interactive multi-page terminal (`rpg_economy.open_terminal`)
--   4. Workbench crafting recipe (`rpg_economy.define_recipe`)
--   5. Traveling Bounty Quartermaster vendor (`rpg_economy.register_vendor` + `open_barter`)
--   6. Voiced holotape note (`rpg_economy.define_note`)
--   7. Pip-Boy tracked Zero-ESP Bounty Quest + HUD compass marker (`quests_world.register_quest`)
--   8. Custom timed "Mojave Overdrive" buff in Pip-Boy STAT -> EFF (`status_effects.define_effect`)

local WORLD_MOJAVE = 0x000DA726
local PLAYER_REF = 0x00000014
local ITEM_STIMPAK = 0x00015169
local ITEM_EMPTY_SYRINGE = 0x00031944
local ITEM_BROC_FLOWER = 0x000253B5

local fn_spawn_camp = nil
local fn_open_terminal = nil
local fn_close_terminal = nil

local kiosk_base = nil
local quartermaster_base = nil
local spawned_kiosk = nil
local spawned_qm = nil
local active_terminal_handle = nil
local camp_spawned = false

local function ground_at(x, y, fallback_z)
    local h = spatial.sample_terrain_height(x, y)
    if h ~= nil then
        return h
    end
    return fallback_z
end

local function open_bounty_root_page()
    local h, err = rpg_economy.open_terminal({
        page_id = "root",
        title = "FRONTIER RELAY TERMINAL OS",
        header = "MOJAVE BOUNTY CONTRACT NETWORK // GOODSPRINGS OUTPOST",
        body = "Welcome, Courier. Select a bounty service below to review active contracts, trade with the Camp Quartermaster, or engage Mojave Overdrive combat stims.",
        entries = {
            { id = "contracts", label = "View Active Bounty Contracts [1 Active]", enabled = true },
            { id = "overdrive", label = "Engage Mojave Overdrive (+15 AP / +2 LCK / +10% Speed)", enabled = true },
            { id = "barter", label = "Open Quartermaster Supply Barter", enabled = true },
            { id = "classified", label = "NCR Ranger Clearance Terminal", locked_label = "REQUIRES SCIENCE 75", enabled = false },
            { id = "exit", label = "Log Off Terminal", enabled = true },
        },
    })
    if h ~= nil then
        active_terminal_handle = h
        return true
    end
    log.warn("bounty-camp: open_terminal failed: " .. tostring(err and err.message or err))
    return false
end

local function open_contracts_page()
    local h, _ = rpg_economy.open_terminal({
        page_id = "contracts",
        title = "MOJAVE BOUNTY BOARD // ACTIVE CONTRACTS",
        header = "CONTRACT #01: GOODSPRINGS PERIMETER RECON",
        body = "Target: Perimeter Outpost Marker.\nReward: 250 Caps + Mojave Overdrive Stims.\nStatus: TRACKED ON PIP-BOY & HUD COMPASS.",
        entries = {
            { id = "accept", label = "Confirm Contract Tracking (Update Quest Log)", enabled = true },
            { id = "back", label = "Return to Main Menu", enabled = true },
        },
    })
    if h ~= nil then
        active_terminal_handle = h
    end
end

local function spawn_camp_near_player()
    if camp_spawned then
        return 1
    end
    camp_spawned = true

    -- Goodsprings showcase origin & heading (~35 deg: forward=(0.574, 0.819), right=(0.819, -0.574))
    local base_x, base_y, fallback_z = -68250.0, 5020.0, 8560.0
    local fx, fy = 0.574, 0.819
    local rx, ry = 0.819, -0.574

    -- Place the upright .glb Bounty Kiosk cleanly in front-center of the camera
    local kx = base_x + fx * 225.0 - rx * 35.0
    local ky = base_y + fy * 225.0 - ry * 35.0
    local kz = ground_at(kx, ky, fallback_z)

    local kiosk = assert(content.spawn_world_ref({
        base = kiosk_base.form_id,
        position = { x = kx, y = ky, z = kz },
        rotation = { x = 0.0, y = 0.0, z = -0.55 },
        scale = 1.0,
    }))
    spawned_kiosk = kiosk.ref_id

    -- Custom [E] activator prompt on the Bounty Kiosk
    dialogue_audio.register_activator_prompt(
        { world_ref = spawned_kiosk },
        "Mojave Bounty Terminal",
        "Access"
    )

    -- Discoverable fast-travel map marker at the Bounty Camp
    quests_world.register_map_marker({
        marker_key = "mojave_bounty_camp",
        worldspace = WORLD_MOJAVE,
        position = { x = kx, y = ky, z = kz },
        name = "Mojave Bounty Camp",
        icon_kind = 4,
        discovered = true,
        fast_travel_enabled = true,
    })

    -- Traveling Bounty Quartermaster NPC beside the kiosk
    local qx = base_x + fx * 265.0 + rx * 95.0
    local qy = base_y + fy * 265.0 + ry * 95.0
    local qz = ground_at(qx, qy, kz)
    local qm = assert(content.spawn_world_ref({
        base = quartermaster_base.form_id,
        position = { x = qx, y = qy, z = qz },
        rotation = { x = 0.0, y = 0.0, z = 2.6 },
        scale = 1.0,
    }))
    spawned_qm = qm.ref_id

    rpg_economy.register_vendor({
        npc = spawned_qm,
        stock = {
            { item = ITEM_STIMPAK, count = 8 },
            { item = ITEM_BROC_FLOWER, count = 6 },
        },
        caps = 750,
        restock_hours = 48.0,
    })

    -- Update Zero-ESP Quest objective to point directly at the Bounty Kiosk (HUD compass + World Map!)
    quests_world.set_quest_objective(
        "mojave_bounty_01",
        10,
        "Inspect the Mojave Bounty Contract Terminal in Goodsprings",
        { worldspace = WORLD_MOJAVE, position = { x = kx, y = ky, z = kz + 90.0 } },
        "active"
    )

    -- Apply timed "Mojave Overdrive" buff so it appears live in Pip-Boy STAT -> EFF
    status_effects.apply_effect(PLAYER_REF, "mojave_overdrive", 180.0, 1.0)

    log.info("bounty-camp: camp spawned, quest active, Mojave Overdrive engaged")
    return 1
end

function on_init()
    events_v02.subscribe("custom-activate")
    events_v02.subscribe("terminal-choice")
    events_v02.subscribe("effect-tick")
    events_v02.subscribe("effect-end")

    fn_spawn_camp = script.register_function("Bc_SpawnCamp", {}, "int")
    fn_open_terminal = script.register_function("Bc_OpenTerminal", {}, "int")
    fn_close_terminal = script.register_function("Bc_CloseTerminal", {}, "int")

    -- 1. Upright multi-node PNG-textured PBR .glb Bounty Contract Terminal & Supply Kiosk
    kiosk_base = assert(content.define_world_object({
        key = "bounty_contract_kiosk",
        kind = "activator",
        name = "Mojave Bounty Terminal",
        model = "assets/bounty_kiosk.glb",
        light_radius = 360.0,
        light_color = 0x55FF88,
    }))

    -- 2. Bounty Quartermaster NPC
    local sunny_tpl = forms.by_editor_id("GSSunnySmiles") or 0x00104E83
    quartermaster_base = assert(content.define_npc({
        key = "bounty_quartermaster",
        clone_from = sunny_tpl,
        name = "Bounty Quartermaster",
        female = true,
        level = 10,
        health = 240.0,
        factions = {},
        inventory = {},
    }))

    -- 3. Custom Workbench Crafting Recipe (zero .esp edits)
    rpg_economy.define_recipe({
        recipe_key = "bounty_stimpak_kit",
        name = "Bounty Hunter Stimpak Kit",
        station = "workbench",
        ingredients = {
            { item = ITEM_EMPTY_SYRINGE, count = 1 },
            { item = ITEM_BROC_FLOWER, count = 2 },
        },
        output = { item = ITEM_STIMPAK, count = 2 },
        required_skill = { av = 37, level = 20 }, -- Medicine 20
    })

    -- 4. Voiced Holotape Note (sandboxed .wav under assets/audio/)
    rpg_economy.define_note({
        note_key = "bounty_briefing_tape",
        title = "Mojave Bounty Briefing",
        text = "COURIER BRIEFING:\nReport to the Mojave Bounty Camp outside Goodsprings. Use the RobCo Bounty Terminal to claim active contracts and engage Mojave Overdrive stims.",
        audio_asset = "assets/audio/bounty_briefing.wav",
    })

    -- 5. Zero-ESP Pip-Boy Tracked Quest
    quests_world.register_quest({
        quest_key = "mojave_bounty_01",
        title = "Mojave Bounty: Goodsprings Outpost",
        description = "Check in at the Mojave Bounty Camp terminal and claim your first wasteland contract.",
        priority = 60,
        active = true,
    })
    quests_world.set_quest_stage(
        "mojave_bounty_01",
        10,
        "A Mojave Bounty Camp terminal has been set up in Goodsprings. Inspect the board to accept contracts."
    )

    -- 6. Custom Timed Status Effect ("Mojave Overdrive": +15 AP, +2 Luck, +10% SpeedMult)
    status_effects.define_effect({
        effect_key = "mojave_overdrive",
        name = "Mojave Overdrive",
        category = "buff",
        tint = 0x44FF88FF,
        modifiers = {
            { av = 12, delta = 15.0 }, -- ActionPoints +15
            { av = 11, delta = 2.0 },  -- Luck +2
            { av = 21, delta = 10.0 }, -- SpeedMult +10%
        },
        tick_interval_secs = 10.0,
    })

    log.info("bounty-camp: initialized (Zero-ESP Phase 2C.1 mini-DLC ready)")
end

function on_event_v02(kind, data)
    if kind == "custom-activate" then
        if spawned_kiosk ~= nil and data.target == spawned_kiosk then
            open_bounty_root_page()
        end
    elseif kind == "terminal-choice" then
        if data.page_id == "root" then
            if data.choice_id == "contracts" then
                open_contracts_page()
            elseif data.choice_id == "overdrive" then
                status_effects.apply_effect(PLAYER_REF, "mojave_overdrive", 180.0, 1.0)
                if active_terminal_handle ~= nil then
                    rpg_economy.close_terminal(active_terminal_handle)
                    active_terminal_handle = nil
                end
            elseif data.choice_id == "barter" then
                if active_terminal_handle ~= nil then
                    rpg_economy.close_terminal(active_terminal_handle)
                    active_terminal_handle = nil
                end
                if spawned_qm ~= nil then
                    rpg_economy.open_barter(spawned_qm)
                end
            elseif data.choice_id == "exit" then
                if active_terminal_handle ~= nil then
                    rpg_economy.close_terminal(active_terminal_handle)
                    active_terminal_handle = nil
                end
            end
        elseif data.page_id == "contracts" then
            if data.choice_id == "accept" then
                quests_world.set_quest_stage(
                    "mojave_bounty_01",
                    20,
                    "Contract confirmed at the Mojave Bounty Board. Quartermaster supplies unlocked."
                )
                open_bounty_root_page()
            elseif data.choice_id == "back" then
                open_bounty_root_page()
            end
        end
    elseif kind == "effect-tick" then
        log.debug("bounty-camp: effect tick " .. tostring(data.effect_key))
    elseif kind == "effect-end" then
        log.info("bounty-camp: effect ended " .. tostring(data.effect_key) .. " (" .. tostring(data.reason) .. ")")
    end
end

function on_call(id, _args, _ctx)
    if id == fn_spawn_camp then
        return spawn_camp_near_player()
    elseif id == fn_open_terminal then
        return open_bounty_root_page() and 1 or 0
    elseif id == fn_close_terminal then
        if active_terminal_handle ~= nil then
            rpg_economy.close_terminal(active_terminal_handle)
            active_terminal_handle = nil
        end
        return 1
    end
    return 0
end
