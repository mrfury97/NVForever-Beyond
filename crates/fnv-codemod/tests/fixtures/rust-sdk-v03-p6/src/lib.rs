// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::export_codemod_v03;
use nvforever_codemod::v02::{Rgba, TextAlign};
use nvforever_codemod::v03::{
    events_v03, ui_menus, CodeModV03, EventKindV03, EventV03, UiButtonSpec, UiGridSlot,
    UiInventoryGridSpec, UiLabelSpec, UiLayoutMode, UiListItem, UiPanelSpec, UiPreview3dSpec,
    UiPreviewAngles, UiScrollListSpec, UiSliderSpec, UiTabsSpec, UiTextInputSpec, UiToggleSpec,
    UiWidgetKind, UiWidgetSpec, UiWidgetValue,
};

struct P6Fixture;

impl CodeModV03 for P6Fixture {
    fn init() -> Result<(), String> {
        events_v03::subscribe_v03(EventKindV03::UiMenu);

        let panel = ui_menus::create_panel(&UiPanelSpec {
            panel_key: "parity_panel".into(),
            title: "Cyberware Parity".into(),
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
            modal: true,
            layout: UiLayoutMode::Grid,
            grid_columns: 2,
            bg_color: Rgba { r: 0.05, g: 0.06, b: 0.09, a: 0.95 },
            border_color: Rgba { r: 0.95, g: 0.68, b: 0.22, a: 1.0 },
            accent_color: Rgba { r: 0.22, g: 0.85, b: 0.95, a: 1.0 },
            visible: true,
        })
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "tabs".into(),
                kind: UiWidgetKind::Tabs(UiTabsSpec {
                    labels: vec!["Loadout".into(), "Implants".into()],
                    active_index: 0,
                }),
                parent_tab: None,
                order: 0,
                grid_span: 2,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "hdr".into(),
                kind: UiWidgetKind::Label(UiLabelSpec {
                    text: "System Ready".into(),
                    font_size: 16.0,
                    color: Rgba { r: 0.95, g: 0.95, b: 0.92, a: 1.0 },
                    align: TextAlign::Left,
                }),
                parent_tab: Some(0),
                order: 1,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "apply_btn".into(),
                kind: UiWidgetKind::Button(UiButtonSpec {
                    label: "Apply".into(),
                    enabled: true,
                    accent: true,
                }),
                parent_tab: Some(0),
                order: 2,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "voltage".into(),
                kind: UiWidgetKind::Slider(UiSliderSpec {
                    label: "Voltage".into(),
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    value: 70.0,
                }),
                parent_tab: Some(0),
                order: 3,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "boost".into(),
                kind: UiWidgetKind::Toggle(UiToggleSpec {
                    label: "Reflex Boost".into(),
                    checked: true,
                }),
                parent_tab: Some(0),
                order: 4,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "profile".into(),
                kind: UiWidgetKind::TextInput(UiTextInputSpec {
                    label: "Profile".into(),
                    placeholder: "Enter name".into(),
                    text: "UNIT-06".into(),
                    max_len: 32,
                }),
                parent_tab: Some(0),
                order: 5,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "implants_list".into(),
                kind: UiWidgetKind::ScrollList(UiScrollListSpec {
                    items: vec![UiListItem {
                        id: "optic_mk2".into(),
                        label: "Optic Lens Mk.II".into(),
                        sublabel: Some("+15% Crit".into()),
                        badge: Some("MK2".into()),
                    }],
                    selected_id: Some("optic_mk2".into()),
                    max_height_px: 160.0,
                }),
                parent_tab: Some(0),
                order: 6,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "inv_grid".into(),
                kind: UiWidgetKind::InventoryGrid(UiInventoryGridSpec {
                    cols: 4,
                    rows: 2,
                    slots: vec![UiGridSlot {
                        index: 0,
                        item_id: "core_v3".into(),
                        label: "Neuro Core".into(),
                        count: 1,
                        icon_path: None,
                        tint: None,
                    }],
                }),
                parent_tab: Some(0),
                order: 7,
                grid_span: 2,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::upsert_widget(
            panel,
            &UiWidgetSpec {
                widget_id: "core_preview".into(),
                kind: UiWidgetKind::Preview3d(UiPreview3dSpec {
                    asset_path: "assets/cyberware_core.glb".into(),
                    width_px: 256,
                    height_px: 256,
                    yaw_deg: 25.0,
                    pitch_deg: 12.0,
                    zoom: 1.1,
                    auto_spin_deg_per_sec: 30.0,
                    bg_color: Rgba { r: 0.04, g: 0.05, b: 0.08, a: 1.0 },
                }),
                parent_tab: Some(0),
                order: 8,
                grid_span: 1,
            },
        )
        .map_err(|e| e.message)?;

        ui_menus::set_widget_value(panel, "voltage", &UiWidgetValue::Slider(75.0))
            .map_err(|e| e.message)?;
        ui_menus::set_widget_value(
            panel,
            "core_preview",
            &UiWidgetValue::PreviewAngles(UiPreviewAngles {
                yaw_deg: 45.0,
                pitch_deg: 15.0,
                zoom: 1.25,
            }),
        )
        .map_err(|e| e.message)?;
        ui_menus::remove_widget(panel, "hdr").map_err(|e| e.message)?;
        ui_menus::set_panel_visible(panel, false).map_err(|e| e.message)?;
        ui_menus::set_panel_visible(panel, true).map_err(|e| e.message)?;
        ui_menus::destroy_panel(panel).map_err(|e| e.message)?;
        Ok(())
    }

    fn on_event_v03(event: EventV03) {
        if let EventV03::UiMenu(ev) = event {
            nvforever_codemod::log::write(
                nvforever_codemod::log::Level::Info,
                &format!("ui-menu:{}:{}:{:?}", ev.panel_key, ev.widget_id, ev.kind),
            );
        }
    }
}

export_codemod_v03!(P6Fixture);
