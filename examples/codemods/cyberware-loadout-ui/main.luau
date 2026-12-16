-- SPDX-License-Identifier: GPL-3.0-or-later
-- API 0.3 Pillar 6 (ui-menus) Showcase: Cyberware Loadout & Garage

local panel = nil
local current_voltage = 72
local reflex_boost = true
local profile_name = "UNIT-06"
local selected_implant = "synaptic_accel"

local function build_ui()
    if panel ~= nil then
        ui_menus.destroy_panel(panel)
        panel = nil
    end

    local p, err = ui_menus.create_panel({
        panel_key = "cyberware_garage",
        title = "CYBERWARE LOADOUT & GARAGE  //  API 0.3 UI-MENUS",
        x = 0.08,
        y = 0.08,
        w = 0.84,
        h = 0.84,
        modal = true,
        layout = "grid",
        grid_columns = 2,
        bg_color = { r = 0.05, g = 0.06, b = 0.09, a = 0.93 },
        border_color = { r = 0.96, g = 0.68, b = 0.20, a = 0.96 },
        accent_color = { r = 0.22, g = 0.86, b = 0.96, a = 1.0 },
        visible = true,
    })
    if not p then
        log.error("cyberware-loadout-ui: create_panel failed: " .. tostring(err and err.message))
        return
    end
    panel = p

    -- Top tab bar (spans both columns)
    ui_menus.upsert_widget(panel, {
        widget_id = "main_tabs",
        kind = "tabs",
        order = 0,
        grid_span = 2,
        labels = { "Loadout", "Implants", "Diagnostics" },
        active_index = 0,
    })

    -- TAB 0: LOADOUT (left: 3D preview + buttons; right: controls + list; bottom: 4x2 grid)
    ui_menus.upsert_widget(panel, {
        widget_id = "core_preview",
        kind = "preview-3d",
        parent_tab = 0,
        order = 10,
        grid_span = 1,
        asset_path = "assets/cyberware_core.glb",
        width_px = 360,
        height_px = 230,
        yaw_deg = 28.0,
        pitch_deg = 14.0,
        zoom = 1.15,
        auto_spin_deg_per_sec = 26.0,
        bg_color = { r = 0.03, g = 0.05, b = 0.08, a = 1.0 },
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "implant_list",
        kind = "scroll-list",
        parent_tab = 0,
        order = 11,
        grid_span = 1,
        max_height_px = 230.0,
        selected_id = selected_implant,
        items = {
            {
                id = "synaptic_accel",
                label = "Synaptic Accelerator Mk.IV",
                sublabel = "Slows perceived time by 25% on reflex trigger",
                badge = "ACTIVE",
            },
            {
                id = "recon_optics",
                label = "Recon Optic Lens Mk.II",
                sublabel = "+18% targeting accuracy & thermal highlight",
                badge = "MK.II",
            },
            {
                id = "subdermal_weave",
                label = "Subdermal Titanium Weave",
                sublabel = "+12 DT Ballistic & Energy resistance",
                badge = "+12 DT",
            },
            {
                id = "fusion_heart",
                label = "Micro-Fusion Cardiac Core",
                sublabel = "+45 AP & rapid stamina recovery",
                badge = "CORE",
            },
            {
                id = "servo_tendons",
                label = "Hydraulic Servo Tendons",
                sublabel = "+35% jump height & fall shock dampener",
                badge = "LEGS",
            },
        },
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "overclock_slider",
        kind = "slider",
        parent_tab = 0,
        order = 20,
        grid_span = 1,
        label = "Overclock Voltage (%)",
        min = 0,
        max = 100,
        step = 2,
        value = current_voltage,
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "reflex_toggle",
        kind = "toggle",
        parent_tab = 0,
        order = 21,
        grid_span = 1,
        label = "Neural Reflex Boost",
        checked = reflex_boost,
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "profile_input",
        kind = "text-input",
        parent_tab = 0,
        order = 30,
        grid_span = 1,
        label = "Loadout Profile ID",
        placeholder = "Enter profile callsign...",
        text = profile_name,
        max_len = 24,
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "calibrate_btn",
        kind = "button",
        parent_tab = 0,
        order = 31,
        grid_span = 1,
        label = "CALIBRATE NEURAL LINK",
        enabled = true,
        accent = true,
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "grid_caption",
        kind = "label",
        parent_tab = 0,
        order = 40,
        grid_span = 2,
        text = "IMPLANT MODULE BAY (4x2 Drag-and-Drop / Gamepad Pick & Drop)",
        font_size = 12.5,
        color = { r = 0.96, g = 0.76, b = 0.34, a = 1.0 },
        align = "left",
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "module_grid",
        kind = "inventory-grid",
        parent_tab = 0,
        order = 41,
        grid_span = 2,
        cols = 4,
        rows = 2,
        slots = {
            { index = 0, item_id = "core_cell", label = "Neuro Core", count = 1, tint = { r = 0.22, g = 0.86, b = 0.96, a = 1.0 } },
            { index = 1, item_id = "optic_chip", label = "Optic Chip", count = 2, tint = { r = 0.96, g = 0.68, b = 0.20, a = 1.0 } },
            { index = 2, item_id = "coolant_vial", label = "Cryo Vial", count = 4, tint = { r = 0.35, g = 0.92, b = 0.62, a = 1.0 } },
            { index = 4, item_id = "servo_coil", label = "Servo Coil", count = 1, tint = { r = 0.92, g = 0.45, b = 0.28, a = 1.0 } },
            { index = 5, item_id = "fuse_link", label = "Arc Fuse", count = 3, tint = { r = 0.78, g = 0.56, b = 0.98, a = 1.0 } },
        },
    })

    -- TAB 1: IMPLANTS
    ui_menus.upsert_widget(panel, {
        widget_id = "tab1_hdr",
        kind = "label",
        parent_tab = 1,
        order = 10,
        grid_span = 2,
        text = "INSTALLED IMPLANT SCHEMATICS — SELECT MODULE TO INSPECT",
        font_size = 14.0,
        color = { r = 0.22, g = 0.86, b = 0.96, a = 1.0 },
        align = "left",
    })

    ui_menus.upsert_widget(panel, {
        widget_id = "tab1_btn",
        kind = "button",
        parent_tab = 1,
        order = 11,
        grid_span = 1,
        label = "RUN BIO-COMPATIBILITY CHECK",
        enabled = true,
        accent = true,
    })

    -- TAB 2: DIAGNOSTICS
    ui_menus.upsert_widget(panel, {
        widget_id = "tab2_hdr",
        kind = "label",
        parent_tab = 2,
        order = 10,
        grid_span = 2,
        text = "DIAGNOSTICS: ALL NEURAL CHANNELS NOMINAL (0.04 ms LATENCY)",
        font_size = 14.0,
        color = { r = 0.35, g = 0.95, b = 0.60, a = 1.0 },
        align = "left",
    })
end

function on_init()
    events_v03.subscribe("ui-menu")
    build_ui()
    log.info("cyberware-loadout-ui: initialized interactive Cyberware Loadout panel")
end

function on_event_v03(ev)
    if ev.kind ~= "ui-menu" or panel == nil then
        return
    end
    if ev.event_kind == "slider-changed" and ev.widget_id == "overclock_slider" then
        current_voltage = math.floor(ev.float_value + 0.5)
        log.info("cyberware-loadout-ui: overclock voltage = " .. tostring(current_voltage) .. "%")
    elseif ev.event_kind == "toggle-changed" and ev.widget_id == "reflex_toggle" then
        reflex_boost = (ev.int_value ~= 0)
        log.info("cyberware-loadout-ui: neural reflex boost = " .. tostring(reflex_boost))
    elseif ev.event_kind == "list-selected" and ev.widget_id == "implant_list" then
        selected_implant = ev.text_value
        log.info("cyberware-loadout-ui: selected implant " .. tostring(selected_implant))
    elseif ev.event_kind == "grid-dropped" and ev.widget_id == "module_grid" then
        log.info("cyberware-loadout-ui: moved " .. tostring(ev.text_value) .. " from slot " .. tostring(ev.from_slot) .. " to " .. tostring(ev.to_slot))
    elseif ev.event_kind == "clicked" and ev.widget_id == "calibrate_btn" then
        ui_menus.set_widget_value(panel, "grid_caption", {
            kind = "text",
            value = "CALIBRATED [" .. profile_name .. "] @ " .. tostring(current_voltage) .. "% VOLTAGE",
        })
    elseif ev.event_kind == "text-submitted" and ev.widget_id == "profile_input" then
        profile_name = ev.text_value
    end
end
