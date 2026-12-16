-- Wasteland Companion — Code Mods 0.2 Phase 2C Zero-ESP Showcase
-- Demonstrates:
--   1. Runtime forms: faction, custom energy rifle, custom companion NPC, .glb camp beacon
--   2. Non-destructive layered form patch + .glb model swap on a vanilla Goodsprings world prop
--   3. Additive leveled-list injection
--   4. Live AI companion + 3-NPC patrol squad
--   5. Voiced skill-check dialogue tree ([Speech 50], [Science 65], [Caps 200])
--   6. Custom [E] world activator prompt on the camp beacon

local fn_spawn_camp = nil
local fn_open_dialogue = nil

local scouts_fac = nil
local carbine = nil
local vera_base = nil
local beacon_base = nil

local spawned_vera = nil
local spawned_beacon = nil
local patrol_refs = {}

function on_init()
    events_v02.subscribe("custom-activate")
    fn_spawn_camp = script.register_function("Wc_SpawnCamp", {}, "int")
    fn_open_dialogue = script.register_function("Wc_OpenDialogue", {}, "int")

    -- 1. Custom Faction
    scouts_fac = assert(content.define_faction({
        key = "mojave_scouts",
        name = "Mojave Outpost Scouts",
        hidden = false,
        relations = {
            { other = 0x0001B2A4, disposition = "ally" }, -- PlayerFaction
        },
    }))

    -- 2. Custom Energy Rifle
    carbine = assert(content.define_weapon({
        key = "vera_plasma_carbine",
        clone_from = 0x00004344, -- PlasmaRifle
        name = "Vera's Scout Carbine",
        damage = 52.0,
        fire_rate = 3.6,
        spread = 0.45,
        clip_size = 24,
        value = 1150,
        weight = 6.5,
    }))

    -- Additive leveled-list injection (auto-reverts on unload)
    content.inject_leveled_item(0x00020001, carbine.form_id, 4, 1)

    -- 3. Layered vanilla balance patch (non-destructive, auto-reverts on unload)
    content.patch_form_layer(
        0x00004344,
        { name = "wc-balance", priority = 10, weight = 1.0, mode = "override" },
        { damage = 54.0, weight = 6.0 }
    )

    -- 4. Custom Companion NPC + Patrol Squad Base (resolved by vanilla EditorID)
    local sunny_tpl = forms.by_editor_id("GSSunnySmiles") or 0x00104E83
    vera_base = assert(content.define_npc({
        key = "scout_vera",
        clone_from = sunny_tpl,
        name = "Scout Vera",
        female = true,
        level = 12,
        health = 280.0,
        factions = { { faction = scouts_fac.form_id, rank = 1 } },
        inventory = { { item = carbine.form_id, count = 1, equip = true } },
    }))

    -- 5. Custom Upright Multi-Node PBR .glb Camp Supply Beacon
    beacon_base = assert(content.define_world_object({
        key = "camp_supply_beacon",
        kind = "activator",
        name = "Mojave Supply Beacon",
        model = "assets/camp_beacon.glb",
        light_radius = 420.0,
        light_color = 0x44DDFF,
    }))

    log.info("wasteland-companion: initialized (Zero-ESP runtime forms ready)")
end

local function ground_at(x, y, fallback_z)
    local h = spatial.sample_terrain_height(x, y)
    if h ~= nil then
        return h
    end
    return fallback_z
end

local function apply_vanilla_glb_swap()
    -- Non-destructively swap clearly visible vanilla Goodsprings world props
    -- (tumbleweed / wooden crate / barrel) to our upright multi-node PBR .glb
    -- via patch_form_layer; auto-reverts cleanly on clear_form_layer / reload!
    local candidates = {
        "YuccaPickable",
        "YuccaANV",
        "YuccaBNV",
        "YuccaCNV",
        "Trailer01",
        "Trailer02",
        "Trailer03",
        "Trailer04",
    }
    local swapped = 0
    for _, edid in ipairs(candidates) do
        local fid = forms.by_editor_id(edid)
        if fid ~= nil and fid > 0 then
            local ok = content.patch_form_layer(
                fid,
                { name = "wc-glb-swap-" .. edid, priority = 10, weight = 1.0, mode = "override" },
                { model = "assets/camp_beacon.glb" }
            )
            if ok then
                log.info(string.format(
                    "wasteland-companion: swapped vanilla %s (0x%08X) -> assets/camp_beacon.glb",
                    edid, fid
                ))
                swapped = swapped + 1
            end
        end
    end
    -- Also swap Goodsprings wooden fence post / crate base if present in FalloutNV.esm
    if swapped == 0 then
        content.patch_form_layer(
            0x00037C23,
            { name = "wc-glb-swap", priority = 10, weight = 1.0, mode = "override" },
            { model = "assets/camp_beacon.glb" }
        )
    end
end

local function spawn_camp_near_player()
    if spawned_vera ~= nil then
        return
    end
    -- Goodsprings showcase origin & heading (~35 deg: forward=(0.574, 0.819), right=(0.819, -0.574))
    local base_x, base_y, fallback_z = -68250.0, 5020.0, 8560.0
    local fx, fy = 0.574, 0.819
    local rx, ry = 0.819, -0.574

    -- Apply BOS-style layered .glb model swap to visible vanilla Goodsprings props
    apply_vanilla_glb_swap()

    -- Spawn upright 12-node PBR .glb Mojave Supply Beacon ahead-left of camera
    local bx = base_x + fx * 220.0 - rx * 70.0
    local by = base_y + fy * 220.0 - ry * 70.0
    local bz = ground_at(bx, by, fallback_z)
    local b = assert(content.spawn_world_ref({
        base = beacon_base.form_id,
        position = { x = bx, y = by, z = bz },
        rotation = { x = 0.0, y = 0.0, z = 0.55 },
        scale = 1.0,
    }))
    spawned_beacon = b.ref_id

    -- Custom [E] Activator Prompt on the Mojave Supply Beacon
    dialogue_audio.register_activator_prompt(
        { world_ref = spawned_beacon },
        "Mojave Supply Beacon",
        "Tune Beacon"
    )

    -- Spawn Scout Vera (custom Zero-ESP companion) ahead-center of camera
    local vx = base_x + fx * 250.0 + rx * 45.0
    local vy = base_y + fy * 250.0 + ry * 45.0
    local vz = ground_at(vx, vy, fallback_z)
    local v = assert(content.spawn_world_ref({
        base = vera_base.form_id,
        position = { x = vx, y = vy, z = vz },
        rotation = { x = 0.0, y = 0.0, z = 3.7 },
        scale = 1.0,
    }))
    spawned_vera = v.ref_id
    ai_patrols.set_companion(spawned_vera, true)
    ai_patrols.order_follow(spawned_vera, 0x14, 240.0)

    -- Spawn 3-NPC Patrol Squad fanning across the Goodsprings clearing ahead
    for i = 1, 3 do
        local lateral = (i - 2) * 125.0
        local px = base_x + fx * 420.0 + rx * lateral
        local py = base_y + fy * 420.0 + ry * lateral
        local pz = ground_at(px, py, fallback_z)
        local p = assert(content.spawn_world_ref({
            base = vera_base.form_id,
            position = { x = px, y = py, z = pz },
            rotation = { x = 0.0, y = 0.0, z = 3.5 },
            scale = 1.0,
        }))
        table.insert(patrol_refs, p.ref_id)
        local wp2x, wp2y = px + rx * 140.0, py + ry * 140.0
        local wp3x, wp3y = px - rx * 110.0, py - ry * 110.0
        ai_patrols.order_patrol(
            p.ref_id,
            {
                { x = px, y = py, z = pz },
                { x = wp2x, y = wp2y, z = ground_at(wp2x, wp2y, pz) },
                { x = wp3x, y = wp3y, z = ground_at(wp3x, wp3y, pz) },
            },
            true,
            "jog",
            1.5
        )
    end

    -- Voiced Skill-Check Dialogue Tree on Scout Vera
    dialogue_audio.register_dialogue_root(
        { actor_ref = spawned_vera },
        "root",
        "Goodsprings perimeter is quiet, Courier. Ready to move out?",
        {
            {
                id = "speech_recruit",
                text = "I could use a sharp shooter on my flank. Join up.",
                check = { kind = "skill", av = 43, threshold = 50 },
                goodbye = false,
            },
            {
                id = "science_beacon",
                text = "Your supply beacon is running on a 40 Hz harmonic. Let me tune it.",
                check = { kind = "skill", av = 40, threshold = 65 },
                goodbye = false,
            },
            {
                id = "caps_ammo",
                text = "Here's 200 caps for your spare energy cells.",
                check = { kind = "caps", amount = 200 },
                goodbye = false,
            },
            {
                id = "goodbye",
                text = "Keep watching the ridge, Vera.",
                goodbye = true,
            },
        }
    )

    dialogue_audio.say_line(
        spawned_vera,
        "Scout Vera online. Mojave Supply Beacon active.",
        "assets/vera_hello.wav",
        3.0
    )
    log.info(string.format(
        "wasteland-companion: spawned beacon=0x%08X at (%.0f,%.0f,%.0f), vera=0x%08X + 3-NPC patrol squad",
        spawned_beacon, bx, by, bz, spawned_vera
    ))
end

function on_call(id, args, ctx)
    if id == fn_spawn_camp then
        spawn_camp_near_player()
        return 1
    elseif id == fn_open_dialogue then
        if spawned_vera == nil then
            spawn_camp_near_player()
        end
        dialogue_audio.open_dialogue(spawned_vera, "root")
        dialogue_audio.say_line(
            spawned_vera,
            "Goodsprings perimeter is quiet, Courier. Ready to move out?",
            "assets/vera_hello.wav",
            3.5
        )
        return 1
    end
    return 0
end

function on_event_v02(kind, data)
    if kind == "custom-activate" and spawned_vera ~= nil then
        dialogue_audio.say_line(
            spawned_vera,
            "Supply beacon tuned. Opening comms.",
            "assets/vera_hello.wav",
            2.2
        )
        dialogue_audio.open_dialogue(spawned_vera, "root")
    end
end

function on_dialogue_choice(ev)
    if ev.choice_id == "speech_recruit" then
        if ev.check_passed then
            ai_patrols.order_follow(ev.npc, 0x14, 160.0)
            return {
                next_node_id = "recruited",
                text = "You drive a hard bargain, Courier. I've got your six.",
                choices = { { id = "goodbye", text = "Let's roll out.", goodbye = true } },
                close = false,
                audio_asset = "assets/vera_hello.wav",
                duration_secs = 2.2,
            }
        else
            return {
                next_node_id = "root",
                text = "Gonna take more than smooth talk to pull me off watch.",
                choices = { { id = "goodbye", text = "Fair enough.", goodbye = true } },
                close = false,
                duration_secs = 1.8,
            }
        end
    elseif ev.choice_id == "science_beacon" then
        if ev.check_passed then
            return {
                next_node_id = "tuned",
                text = "Impressive. Signal lock jumped forty percent.",
                choices = { { id = "goodbye", text = "Anytime.", goodbye = true } },
                close = false,
                audio_asset = "assets/vera_hello.wav",
                duration_secs = 2.0,
            }
        else
            return {
                next_node_id = "root",
                text = "Better leave the modulator alone before it shorts out.",
                choices = { { id = "goodbye", text = "Good call.", goodbye = true } },
                close = false,
                duration_secs = 1.8,
            }
        end
    elseif ev.choice_id == "caps_ammo" then
        if ev.check_passed then
            return {
                next_node_id = "traded",
                text = "Pleasure doing business. Fresh cells are yours.",
                choices = { { id = "goodbye", text = "Thanks, Vera.", goodbye = true } },
                close = false,
                audio_asset = "assets/vera_hello.wav",
                duration_secs = 2.0,
            }
        else
            return {
                next_node_id = "root",
                text = "Looks like you're a bit short on caps, Courier.",
                choices = { { id = "goodbye", text = "I'll come back later.", goodbye = true } },
                close = false,
                duration_secs = 1.8,
            }
        end
    end
    return { next_node_id = "end", text = "", choices = {}, close = true, duration_secs = 0.0 }
end
