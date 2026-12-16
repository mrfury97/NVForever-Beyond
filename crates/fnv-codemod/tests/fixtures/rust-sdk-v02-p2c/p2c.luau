-- Phase 2C 2-way (Rust == Luau) parity Luau fixture matching rust-sdk-v02-p2c exactly.
events_v02.subscribe("custom-activate")

local fac = assert(content.define_faction({
    key = "parity_rangers",
    name = "Parity Rangers",
    hidden = false,
    relations = { { other = 0x0001B2A4, disposition = "ally" } },
}))

local rifle = assert(content.define_weapon({
    key = "parity_plasma",
    clone_from = 0x00004344,
    name = "Parity Plasma Carbine",
    model = "assets/beacon.glb",
    damage = 48.0,
    fire_rate = 3.5,
    spread = 0.5,
    clip_size = 24,
    value = 900,
    weight = 6.5,
}))

local npc = assert(content.define_npc({
    key = "parity_companion",
    clone_from = 0x00104C51,
    name = "Scout Vera",
    female = true,
    level = 12,
    health = 260.0,
    factions = { { faction = fac.form_id, rank = 1 } },
    inventory = { { item = rifle.form_id, count = 1, equip = true } },
}))

local beacon = assert(content.define_world_object({
    key = "parity_beacon",
    kind = "activator",
    name = "Camp Supply Beacon",
    model = "assets/beacon.glb",
    light_radius = 320.0,
    light_color = 0xFFAA44,
}))

local spawned_npc = assert(content.spawn_world_ref({
    base = npc.form_id,
    position = { x = 100.0, y = 200.0, z = 10.0 },
    rotation = { x = 0.0, y = 0.0, z = 0.0 },
    scale = 1.0,
}))

local spawned_beacon = assert(content.spawn_world_ref({
    base = beacon.form_id,
    position = { x = 160.0, y = 200.0, z = 10.0 },
    rotation = { x = 0.0, y = 0.0, z = 0.0 },
    scale = 1.0,
}))

assert(content.inject_leveled_item(0x00020001, rifle.form_id, 5, 1))

assert(content.patch_form_layer(
    0x00004344,
    { name = "balance-pass", priority = 10, weight = 1.0, mode = "override" },
    { damage = 55.0, model = "assets/beacon.glb" }
))

assert(ai_patrols.set_companion(spawned_npc.ref_id, true))
assert(ai_patrols.order_patrol(
    spawned_npc.ref_id,
    { { x = 100.0, y = 200.0, z = 10.0 }, { x = 300.0, y = 200.0, z = 10.0 } },
    true,
    "jog",
    2.0
))

assert(dialogue_audio.register_dialogue_root(
    { actor_ref = spawned_npc.ref_id },
    "root",
    "Perimeter is clear, Courier.",
    {
        { id = "speech_join", text = "Join my squad.", check = { kind = "skill", av = 43, threshold = 50 }, goodbye = false },
        { id = "caps_supply", text = "Share your spare cells.", check = { kind = "caps", amount = 200 }, goodbye = false },
        { id = "bye", text = "Stay sharp.", goodbye = true },
    }
))

assert(dialogue_audio.register_activator_prompt(
    { world_ref = spawned_beacon.ref_id },
    "Camp Supply Beacon",
    "Tune Beacon"
))

assert(dialogue_audio.say_line(spawned_npc.ref_id, "Systems online.", "assets/vera_hello.wav", 2.5))

function on_dialogue_choice(ev)
    if ev.choice_id == "speech_join" and ev.check_passed then
        return {
            next_node_id = "joined",
            text = "You've got a deal, Courier.",
            choices = { { id = "bye", text = "Let's move.", goodbye = true } },
            close = false,
            audio_asset = "assets/vera_hello.wav",
            duration_secs = 2.0,
        }
    end
    return {
        next_node_id = "end",
        text = "Not right now.",
        choices = {},
        close = true,
        duration_secs = 1.5,
    }
end
