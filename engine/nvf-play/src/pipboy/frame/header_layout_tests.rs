use super::*;
use crate::tiles::{
    draw::{Look, Piece},
    layout,
};
use bevy::{
    camera::NormalizedRenderTarget,
    picking::{
        backend::HitData,
        events::Pointer,
        pointer::{Location, PointerButton, PointerId},
    },
};
use fnv_ui::{MemSource, TileId, Ui};
use std::time::Duration;

fn bounds(node: &Node) -> Rect {
    let (Val::Vh(left), Val::Vh(top), Val::Vh(width), Val::Vh(height)) =
        (node.left, node.top, node.width, node.height)
    else {
        panic!("screen shell uses canvas-relative units");
    };
    // The shell uses original interface units, 960 per canvas height.
    Rect::new(
        left * 9.6,
        top * 9.6,
        (left + width) * 9.6,
        (top + height) * 9.6,
    )
}

fn layout_text_pieces(ui: &Ui, root: TileId) -> Vec<Piece> {
    let font = plain_font(31.0, 13.0);
    let measure = |_f: f64, s: &str, wrap: Option<f64>| {
        let lines = font.lines(s, wrap.map(|w| w as f32));
        let width = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        let height = font.size * lines.len().max(1) as f32;
        (f64::from(width), f64::from(height))
    };
    layout::layout_visible(ui, root, &measure, false)
        .into_iter()
        .filter_map(|item| {
            let layout::Kind::Text(text) = item.kind else {
                return None;
            };
            Some(Piece {
                tile: item.tile,
                look: Look::Text {
                    string: text.string,
                    font: text.font as u8,
                    wrap: text.wrapwidth,
                    alignment: text.alignment,
                    scale: 1.0,
                    fallback_halo: false,
                },
                rect: item.rect,
                clip: item.clip,
                colour: [1.0, 0.7, 0.2, 1.0],
                depth: item.depth,
                tex: None,
                turn: None,
                crop: None,
                head: false,
            })
        })
        .collect()
}

fn check_screen_page(
    page: Page,
    tiled: Option<Ui>,
    expected_lifted: bool,
    clear_of: Option<Rect>,
) {
    let mut app = App::new();
    let camera = app.world_mut().spawn_empty().id();
    let mut pip = PipBoy {
        frame: super::super::frame_for(true, true),
        page,
        ..default()
    };
    pip.raise();

    if let Some(ui) = tiled {
        let mut stats = crate::tiles::stats_menu::StatsTiles::default();
        if let Some(root) = ui.menu("StatsMenu") {
            stats.pieces = layout_text_pieces(&ui, root);
            stats.ready = Some(root);
        }
        let mut items = crate::tiles::inventory_menu::InventoryTiles::default();
        if let Some(root) = ui.menu("InventoryMenu") {
            items.pieces = layout_text_pieces(&ui, root);
            items.ready = Some(root);
        }
        assert!(stats.ready.is_some() || items.ready.is_some());
        app.insert_resource(stats).insert_resource(items);
    }
    app.insert_resource(pip)
        .insert_resource(PipBoyScreen {
            image: Handle::default(),
            camera,
            on_model: false,
            pointer: None,
            scale: 1.0,
        })
        .init_resource::<Kit>()
        .init_resource::<Assets<Image>>()
        .init_resource::<crate::pad::PadGlyphs>()
        .add_message::<PipBoyInput>()
        .add_message::<super::super::sounds::TabHovered>()
        .add_systems(Update, draw);
    app.update();

    let world = app.world_mut();
    let mut targets = world
        .query::<(Entity, &Node, &Clickable, &Pickable)>()
        .iter(world)
        .filter_map(|(entity, node, clickable, pickable)| {
            let PipBoyInput::Page(page) = clickable.0 else {
                return None;
            };
            assert!(pickable.is_hoverable && pickable.should_block_lower);
            Some((page, entity, bounds(node)))
        })
        .collect::<Vec<_>>();
    targets.sort_by_key(|(page, _, _)| page.index());
    assert_eq!(
        targets.iter().map(|(page, _, _)| *page).collect::<Vec<_>>(),
        Page::ALL
    );
    assert!((targets[0].2.min.x - (MAIN.min.x + TITLE_X - TAB_HORBUF / 2.0)).abs() < 1e-3);
    assert!(targets[2].2.max.x < MAIN.min.x + MAIN.width() * 0.75);
    for pair in targets.windows(2) {
        assert!(pair[1].2.min.x - pair[0].2.max.x >= HEADER_GAP - 1e-3);
    }

    let expected_foot = if expected_lifted {
        MAIN.min.y - TAB_VERBUF
    } else {
        MAIN.min.y + THICK
    };
    for (destination, entity, rect) in targets {
        assert!(
            rect.min.y >= 0.0 && (rect.max.y - expected_foot).abs() < 1e-3,
            "expected foot {expected_foot}, got {rect:?}"
        );
        assert!(rect.width() > 0.0 && rect.height() > 0.0);
        if let Some(figures) = clear_of {
            let intersection = rect.intersect(figures);
            assert!(
                intersection.width() == 0.0 || intersection.height() == 0.0,
                "{rect:?} overlaps {figures:?}"
            );
        }

        world.trigger(PointerClick {
            entity,
            pointer: Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: CANVAS.x as u32,
                        height: CANVAS.y as u32,
                    },
                    position: rect.center() * (CANVAS.y / 960.0),
                },
            ),
            button: PointerButton::Primary,
            hit: HitData::new(camera, 0.0, None, None),
            duration: Duration::ZERO,
            count: 1,
        });
        let clicks = world
            .resource_mut::<Messages<PipBoyInput>>()
            .drain()
            .collect::<Vec<_>>();
        assert!(
            matches!(clicks.as_slice(), [PipBoyInput::Page(clicked)] if *clicked == destination)
        );
    }
}

#[test]
fn stock_screen_header_stays_on_the_heading_line_and_is_clickable() {
    // Hand-built stock Stats, Items, and Data pages keep header buttons on the heading line.
    let card_text = Rect::new(MAIN.min.x + 215.0, MAIN.min.y + CARD_TEXT_Y, MAIN.max.x, MAIN.min.y + CARD_TEXT_Y + 31.0);
    for page in Page::ALL {
        check_screen_page(page, None, false, Some(card_text));
    }

    // Tiled stock pages whose card figures sit below the heading rule (y = 70) also stay on the line.
    for (page, name) in [(Page::Stats, "StatsMenu"), (Page::Items, "InventoryMenu")] {
        let xml = format!(
            "<menu name='{name}'><text name='Figures'><string>HP 100/100</string><x>380</x><y>70</y><width>155</width><height>26</height></text></menu>"
        );
        let source = MemSource::default().with("fixture.xml", &xml);
        let mut ui = Ui::new();
        ui.load_menu(&source, "fixture.xml").unwrap();
        ui.update();
        let figures = Rect::new(380.0, 70.0, 535.0, 96.0);
        check_screen_page(page, Some(ui), false, Some(figures));
    }
}

#[test]
fn screen_header_lifts_for_vanilla_ui_plus_stats_and_items_figures() {
    // Synthetic bounds approximating the 1280 x 720 NVForever capture in canvas units.
    // Both sets of figures extend just above the heading and across the Items button.
    for (page, name, left, text) in [
        (Page::Stats, "StatsMenu", 302.0, "HP 333/333"),
        (Page::Items, "InventoryMenu", 315.0, "WG 1600/2000"),
    ] {
        let xml = format!(
            "<menu name='{name}'><text name='Figures'><string>{text}</string><x>{left}</x><y>46</y><width>580</width><height>26</height></text></menu>"
        );
        let source = MemSource::default().with("fixture.xml", &xml);
        let mut ui = Ui::new();
        ui.load_menu(&source, "fixture.xml").unwrap();
        ui.update();
        let trait_value = |name_of_trait| {
            ui.get_float(&format!("{name}/Figures/{name_of_trait}"))
                .unwrap() as f32
        };
        let (x, y) = (trait_value("x"), trait_value("y"));
        let figures = Rect::new(x, y, x + trait_value("width"), y + trait_value("height"));
        check_screen_page(page, Some(ui), true, Some(figures));
    }
}

#[test]
fn screen_header_lifts_only_when_long_carry_weight_reaches_the_header_boxes() {
    // Right-aligned carry-weight text anchored just right of the DATA button:
    // a short value stays clear of the on-the-line boxes; a long value reaches into DATA and lifts them.
    let data_right = header_boxes([65.0, 65.0, 52.0], 31.0)[2].max.x;
    let anchor_x = data_right + 90.0;

    let build_ui = |value: &str| {
        let xml = format!(
            "<menu name='InventoryMenu'><text name='CarryWeight'><string>{value}</string><x>{anchor_x}</x><y>46</y><justify>&right;</justify></text></menu>"
        );
        let source = MemSource::default().with("fixture.xml", &xml);
        let mut ui = Ui::new();
        ui.load_menu(&source, "fixture.xml").unwrap();
        ui.update();
        let root = ui.menu("InventoryMenu").unwrap();
        let piece = layout_text_pieces(&ui, root).pop().unwrap();
        let rect = Rect::new(
            piece.rect.left as f32,
            piece.rect.top as f32,
            (piece.rect.left + piece.rect.width) as f32,
            (piece.rect.top + piece.rect.height) as f32,
        );
        (ui, rect)
    };

    let (short_ui, short_rect) = build_ui("40/200");
    assert!(short_rect.min.x > data_right, "short value should stay right of DATA: {short_rect:?}");
    check_screen_page(Page::Items, Some(short_ui), false, Some(short_rect));

    let (long_ui, long_rect) = build_ui("1600/2000");
    assert!(long_rect.min.x < data_right, "long value should intrude into DATA: {long_rect:?}");
    check_screen_page(Page::Items, Some(long_ui), true, Some(long_rect));
}
