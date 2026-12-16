function on_init()
    local status = coop_net.get_lobby_status()
    log.info("lobby:connected=" .. tostring(status.connected) .. ":host=" .. tostring(status.is_host))

    events_v03.subscribe("net-message")
    events_v03.subscribe("replicated-state-changed")
    events_v03.subscribe("replicated-entity-updated")
    events_v03.subscribe("peer-joined")
    events_v03.subscribe("peer-left")

    assert(coop_net.send_to_peer(1, "chat", "hello-peer", true))
    assert(coop_net.send_to_host("ping", "hi-host", false))
    assert(coop_net.broadcast("world", "sync-all", true))

    assert(coop_net.set_replicated_state("weather", "preset", "radstorm"))
    assert(coop_net.set_replicated_state("quest", "stage", "20"))
    assert(coop_net.delete_replicated_state("quest", "stage"))

    local handle, err = coop_net.register_replicated_entity({
        entity_key = "buggy-alpha",
        kind = "vehicle",
        pos = { x = 10, y = 20, z = 30 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
        vel = { x = 5, y = 0, z = 0 },
        meta = "mk1",
    })
    assert(handle, err and err.message or "register failed")

    assert(coop_net.update_replicated_entity(
        handle,
        { x = 15, y = 25, z = 30 },
        { x = 0, y = 0, z = 0, w = 1 },
        { x = 6, y = 0, z = 0 },
        "mk2"
    ))
    assert(coop_net.remove_replicated_entity(handle))
end

function on_event_v03(ev)
    if ev.kind == "net-message" then
        log.info("ev3:net:peer=" .. tostring(ev.sender_peer) .. ":ch=" .. ev.channel .. ":len=" .. tostring(#ev.payload) .. ":rel=" .. tostring(ev.reliable))
    elseif ev.kind == "replicated-state-changed" then
        log.info("ev3:state:" .. ev.table_key .. "." .. ev.entry_key .. ":has=" .. tostring(ev.value ~= nil))
    elseif ev.kind == "replicated-entity-updated" then
        log.info("ev3:entity:" .. ev.entity_key .. ":removed=" .. tostring(ev.removed))
    elseif ev.kind == "peer-joined" then
        log.info("ev3:join:" .. tostring(ev.peer.peer_id) .. ":" .. ev.peer.name)
    elseif ev.kind == "peer-left" then
        log.info("ev3:left:" .. tostring(ev.peer_id))
    end
end
