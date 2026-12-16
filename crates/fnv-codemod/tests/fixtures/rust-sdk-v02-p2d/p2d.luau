local veh = nil

function on_init()
    events_v02.subscribe("vehicle-impact")
    events_v02.subscribe("vehicle-ai-arrived")
    events_v02.subscribe("vehicle-joint-broken")
    local function mk_wheel(x, y, steerable, driven)
        return {
            mount = { x = x, y = y, z = -20 },
            radius = 22,
            travel = 24,
            stiffness = 24000,
            damping = 3200,
            steerable = steerable,
            driven = driven,
            max_steer_rad = 0.55,
            grip = 1.6,
        }
    end
    assert(vehicles.define_vehicle({
        vehicle_key = "desert-buggy",
        name = "Mojave Buggy",
        asset = "assets/buggy.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 52, y = 96, z = 28 },
        com_offset = { x = 0, y = 0, z = -8 },
        wheels = {
            mk_wheel(-46, 72, true, false),
            mk_wheel(46, 72, true, false),
            mk_wheel(-46, -68, false, true),
            mk_wheel(46, -68, false, true),
        },
        seats = {
            { role = "driver", local_pos = { x = -16, y = -4, z = 18 }, exit_offset = { x = -96, y = 0, z = 24 } },
            { role = "passenger", local_pos = { x = 16, y = -4, z = 18 }, exit_offset = { x = 96, y = 0, z = 24 } },
        },
        trunk_capacity = 250,
    }))
    veh = assert(vehicles.spawn_vehicle("desert-buggy", { x = 100, y = 200, z = 50 }, { x = 0, y = 0, z = 0, w = 1 }))
    local trailer = assert(vehicles.spawn_vehicle("desert-buggy", { x = 100, y = 0, z = 50 }, { x = 0, y = 0, z = 0, w = 1 }))
    assert(vehicles.set_controls(veh, { throttle = 0.8, steer = -0.25, brake = 0, handbrake = false }))
    assert(vehicles.apply_force(veh, { x = 0, y = 5000, z = 0 }, { x = 0, y = 0, z = 0 }))
    assert(vehicles.apply_torque(veh, { x = 0, y = 0, z = 200 }))
    assert(vehicles.set_part_transform(veh, "wheel_fl", { x = 0, y = 0, z = 2 }, { x = 0, y = 0, z = 0, w = 1 }, { x = 1, y = 1, z = 1 }))
    assert(vehicles.mount_actor(veh, 0, 0x14))
    assert(vehicles.open_vehicle_trunk(veh))
    local st = assert(vehicles.get_vehicle_state(veh))
    if st.rpm >= 0 then
        log.info("state-ok")
    end
    assert(vehicles.dismount_actor(veh, 0x14))

    -- Phase 2D.1: AI driving + hitch/winch joints.
    assert(vehicles.ai_drive_to(veh, {
        waypoints = {
            { x = 100, y = 500, z = 50 },
            { x = 300, y = 800, z = 50 },
        },
        max_speed = 36,
        loop_route = false,
        arrival_radius = 90,
    }))
    local joint = assert(vehicles.attach_vehicle_joint({
        kind = "winch",
        vehicle_a = veh,
        vehicle_b = trailer,
        anchor_a = { x = 0, y = -96, z = 0 },
        anchor_b = { x = 0, y = 96, z = 0 },
        rest_length = 140,
        break_force = 45000,
        winch_speed = 64,
    }))
    local ok1 = vehicles.set_controls(joint, { throttle = 0.1 })
    assert(ok1 == nil, "VehicleJoint handle must be rejected by set_controls")
    local ok2 = vehicles.set_winch_length(veh, 80)
    assert(ok2 == nil, "Vehicle handle must be rejected by set_winch_length")
    local ok3 = vehicles.detach_vehicle_joint(veh)
    assert(ok3 == nil, "Vehicle handle must be rejected by detach_vehicle_joint")
    assert(vehicles.set_winch_length(joint, 80))
    assert(vehicles.detach_vehicle_joint(joint))
    assert(vehicles.clear_ai_drive(veh))
end

function on_event_v02(kind, data)
    if kind == "vehicle-impact" then
        log.info("impact:" .. tostring(math.floor(data.impulse)))
        if veh ~= nil then
            vehicles.set_controls(veh, { throttle = 0, steer = 0, brake = 1, handbrake = true })
        end
    elseif kind == "vehicle-ai-arrived" then
        if data.completed and veh ~= nil then
            vehicles.clear_ai_drive(veh)
        end
    elseif kind == "vehicle-joint-broken" then
        if veh ~= nil then
            vehicles.set_controls(veh, { throttle = 0, steer = 0, brake = 0.5, handbrake = false })
        end
    end
end
