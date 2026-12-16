//! Code-mod API 0.3 Pillar 6 (Phase 3F) domain types, validation, budgets,
//! and host-bridge traits: Full Interactive UI Framework (`ui-menus` / `ui.menus`).

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::validate_asset_path;
use crate::phase2b1::{Rgba, TextAlign};
use crate::ScopeEvent;

/// Hard per-mod and global quotas for interactive UI panels & 3D previews.
pub const MAX_UI_PANELS_PER_MOD: usize = 8;
pub const MAX_GLOBAL_UI_PANELS: usize = 16;
pub const MAX_WIDGETS_PER_PANEL: usize = 128;
pub const MAX_PREVIEW_3D_PER_PANEL: usize = 2;
pub const MAX_GLOBAL_PREVIEW_3D: usize = 4;

pub const MAX_KEY_BYTES: usize = 64;
pub const MAX_TITLE_BYTES: usize = 128;
pub const MAX_LABEL_TEXT_BYTES: usize = 512;
pub const MAX_CONTROL_LABEL_BYTES: usize = 128;
pub const MAX_BADGE_BYTES: usize = 32;
pub const MAX_TEXT_INPUT_BYTES: usize = 256;
pub const MAX_TABS: usize = 8;
pub const MAX_LIST_ITEMS: usize = 128;
pub const MAX_GRID_COLS: u32 = 10;
pub const MAX_GRID_ROWS: u32 = 8;
pub const MAX_GRID_COLUMNS_LAYOUT: u32 = 12;

pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 48.0;
pub const MIN_SCROLL_HEIGHT_PX: f32 = 64.0;
pub const MAX_SCROLL_HEIGHT_PX: f32 = 600.0;
pub const MIN_PREVIEW_PX: u32 = 64;
pub const MAX_PREVIEW_PX: u32 = 512;
pub const MIN_PREVIEW_ZOOM: f32 = 0.2;
pub const MAX_PREVIEW_ZOOM: f32 = 10.0;
pub const MIN_AUTO_SPIN_DEG: f32 = -360.0;
pub const MAX_AUTO_SPIN_DEG: f32 = 360.0;

/// Layout mode for a UI panel's body container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiLayoutMode {
    FlexColumn,
    FlexRow,
    Grid,
}

/// Specification for creating an interactive UI panel.
#[derive(Clone, Debug, PartialEq)]
pub struct UiPanelSpec {
    pub panel_key: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub modal: bool,
    pub layout: UiLayoutMode,
    pub grid_columns: u32,
    pub bg_color: Rgba,
    pub border_color: Rgba,
    pub accent_color: Rgba,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiLabelSpec {
    pub text: String,
    pub font_size: f32,
    pub color: Rgba,
    pub align: TextAlign,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiTabsSpec {
    pub labels: Vec<String>,
    pub active_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiButtonSpec {
    pub label: String,
    pub enabled: bool,
    pub accent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiSliderSpec {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiToggleSpec {
    pub label: String,
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiTextInputSpec {
    pub label: String,
    pub placeholder: String,
    pub text: String,
    pub max_len: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiListItem {
    pub id: String,
    pub label: String,
    pub sublabel: Option<String>,
    pub badge: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiScrollListSpec {
    pub items: Vec<UiListItem>,
    pub selected_id: Option<String>,
    pub max_height_px: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiGridSlot {
    pub index: u32,
    pub item_id: String,
    pub label: String,
    pub count: u32,
    pub icon_path: Option<String>,
    pub tint: Option<Rgba>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiInventoryGridSpec {
    pub cols: u32,
    pub rows: u32,
    pub slots: Vec<UiGridSlot>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiPreview3dSpec {
    pub asset_path: String,
    pub width_px: u32,
    pub height_px: u32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub zoom: f32,
    pub auto_spin_deg_per_sec: f32,
    pub bg_color: Rgba,
}

/// Retained widget kind.
#[derive(Clone, Debug, PartialEq)]
pub enum UiWidgetKind {
    Label(UiLabelSpec),
    Tabs(UiTabsSpec),
    Button(UiButtonSpec),
    Slider(UiSliderSpec),
    Toggle(UiToggleSpec),
    TextInput(UiTextInputSpec),
    ScrollList(UiScrollListSpec),
    InventoryGrid(UiInventoryGridSpec),
    Preview3d(UiPreview3dSpec),
}

impl UiWidgetKind {
    pub fn is_preview_3d(&self) -> bool {
        matches!(self, Self::Preview3d(_))
    }
}

/// Full retained widget descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct UiWidgetSpec {
    pub widget_id: String,
    pub kind: UiWidgetKind,
    pub parent_tab: Option<u32>,
    pub order: i32,
    pub grid_span: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiPreviewAngles {
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub zoom: f32,
}

/// Fast live widget value update payload.
#[derive(Clone, Debug, PartialEq)]
pub enum UiWidgetValue {
    Text(String),
    Slider(f32),
    Toggle(bool),
    ActiveTab(u32),
    ListSelection(Option<String>),
    GridSlots(Vec<UiGridSlot>),
    PreviewAngles(UiPreviewAngles),
}

/// Event kind emitted by interactive UI panels into `events-v03::ui-menu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiMenuEventKind {
    Clicked,
    TabChanged,
    SliderChanged,
    ToggleChanged,
    TextChanged,
    TextSubmitted,
    ListSelected,
    GridDropped,
    PanelClosed,
}

/// Interactive UI menu event routed strictly to the owning mod.
#[derive(Clone, Debug, PartialEq)]
pub struct UiMenuEvent {
    pub target_mod_id: String,
    pub panel_token: u64,
    pub panel_key: String,
    pub widget_id: String,
    pub kind: UiMenuEventKind,
    pub int_value: i32,
    pub float_value: f32,
    pub text_value: String,
    pub from_slot: u32,
    pub to_slot: u32,
}

/// Committed Phase 3F command emitted by a guest call transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3fCommand {
    CreatePanel {
        token: HandleToken,
        spec: UiPanelSpec,
    },
    SetPanelVisible {
        token: HandleToken,
        visible: bool,
    },
    UpsertWidget {
        token: HandleToken,
        widget: UiWidgetSpec,
    },
    RemoveWidget {
        token: HandleToken,
        widget_id: String,
    },
    SetWidgetValue {
        token: HandleToken,
        widget_id: String,
        value: UiWidgetValue,
    },
    DestroyPanel {
        token: HandleToken,
    },
}

/// Action delivered to [`Phase3fHost`] in exact chronological order.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3fAction {
    Command {
        owner: OwnerScope,
        command: Phase3fCommand,
    },
    Scope(ScopeEvent),
}

/// Host bridge for Phase 3F (`ui-menus`).
pub trait Phase3fHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase3fAction]);

    /// Number of currently retained widgets on `panel` owned by `owner`.
    fn panel_widget_count(&self, _owner: &OwnerScope, _token: HandleToken) -> usize {
        0
    }

    /// Whether `panel` currently retains a widget with `widget_id`, and whether it is a `Preview3d`.
    fn panel_widget_info(&self, _owner: &OwnerScope, _token: HandleToken, _widget_id: &str) -> Option<bool> {
        None
    }

    /// Number of `Preview3d` widgets currently on `panel`.
    fn panel_preview_count(&self, _owner: &OwnerScope, _token: HandleToken) -> usize {
        0
    }

    /// Total number of `Preview3d` widgets across all panels globally.
    fn global_preview_count(&self) -> usize {
        0
    }

    /// Drain queued `UiMenuEvent`s produced by engine UI interactions.
    fn drain_events(&self) -> Vec<UiMenuEvent> {
        Vec::new()
    }

    /// Drain panel handles reported as finished/destroyed on the engine side.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Strict validation helpers
// ---------------------------------------------------------------------------

pub fn validate_key(label: &str, value: &str) -> Result<String, String> {
    if value.is_empty() || value.len() > MAX_KEY_BYTES {
        return Err(format!(
            "{label} must be 1..={MAX_KEY_BYTES} ASCII bytes (got {})",
            value.len()
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b.is_ascii_whitespace())
    {
        return Err(format!(
            "{label} must contain only printable non-whitespace ASCII characters"
        ));
    }
    Ok(value.to_owned())
}

pub fn validate_text(label: &str, value: &str, max_bytes: usize, allow_empty: bool, allow_newlines: bool) -> Result<String, String> {
    if !allow_empty && value.trim().is_empty() {
        return Err(format!("{label} cannot be empty"));
    }
    if value.len() > max_bytes {
        return Err(format!(
            "{label} exceeds maximum {max_bytes} bytes (got {})",
            value.len()
        ));
    }
    for ch in value.chars() {
        if ch.is_control() && !(allow_newlines && (ch == '\n' || ch == '\t')) {
            return Err(format!("{label} cannot contain control characters"));
        }
    }
    Ok(value.to_owned())
}

pub fn validate_rgba(label: &str, c: Rgba) -> Result<Rgba, String> {
    for (name, v) in [("r", c.r), ("g", c.g), ("b", c.b), ("a", c.a)] {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(format!("{label}.{name} must be finite in 0.0..=1.0"));
        }
    }
    Ok(c)
}

pub fn validate_panel_spec(spec: &UiPanelSpec) -> Result<UiPanelSpec, String> {
    let panel_key = validate_key("panel-key", &spec.panel_key)?;
    let title = validate_text("title", &spec.title, MAX_TITLE_BYTES, true, false)?;
    for (name, v) in [("x", spec.x), ("y", spec.y), ("w", spec.w), ("h", spec.h)] {
        if !v.is_finite() {
            return Err(format!("panel {name} must be finite"));
        }
    }
    if spec.w <= 0.0 || spec.h <= 0.0 {
        return Err("panel width and height must be positive".into());
    }
    if spec.x < -0.5 || spec.x > 1.0 || spec.y < -0.5 || spec.y > 1.0 {
        return Err("panel x/y must be within -0.5..=1.0".into());
    }
    let w = spec.w.clamp(0.05, 1.0);
    let h = spec.h.clamp(0.05, 1.0);
    let x = spec.x.clamp(0.0, (1.0 - w).max(0.0));
    let y = spec.y.clamp(0.0, (1.0 - h).max(0.0));
    let grid_columns = spec.grid_columns.clamp(1, MAX_GRID_COLUMNS_LAYOUT);
    let bg_color = validate_rgba("bg-color", spec.bg_color)?;
    let border_color = validate_rgba("border-color", spec.border_color)?;
    let accent_color = validate_rgba("accent-color", spec.accent_color)?;
    Ok(UiPanelSpec {
        panel_key,
        title,
        x,
        y,
        w,
        h,
        modal: spec.modal,
        layout: spec.layout,
        grid_columns,
        bg_color,
        border_color,
        accent_color,
        visible: spec.visible,
    })
}

pub fn validate_grid_slot(slot: &UiGridSlot, max_slots: Option<u32>) -> Result<UiGridSlot, String> {
    if let Some(cap) = max_slots {
        if slot.index >= cap {
            return Err(format!(
                "grid slot index {} out of bounds (grid has {} slots)",
                slot.index, cap
            ));
        }
    } else if slot.index >= MAX_GRID_COLS * MAX_GRID_ROWS {
        return Err(format!(
            "grid slot index {} exceeds maximum {}",
            slot.index,
            MAX_GRID_COLS * MAX_GRID_ROWS - 1
        ));
    }
    let item_id = validate_key("slot.item-id", &slot.item_id)?;
    let label = validate_text("slot.label", &slot.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
    let icon_path = match &slot.icon_path {
        Some(p) => {
            validate_asset_path(p, &[".png", ".dds"], false, "slot.icon-path")?;
            Some(p.clone())
        }
        None => None,
    };
    let tint = match slot.tint {
        Some(c) => Some(validate_rgba("slot.tint", c)?),
        None => None,
    };
    Ok(UiGridSlot {
        index: slot.index,
        item_id,
        label,
        count: slot.count,
        icon_path,
        tint,
    })
}

pub fn validate_widget_spec(spec: &UiWidgetSpec) -> Result<UiWidgetSpec, String> {
    let widget_id = validate_key("widget-id", &spec.widget_id)?;
    let grid_span = spec.grid_span.clamp(1, MAX_GRID_COLUMNS_LAYOUT);
    let kind = match &spec.kind {
        UiWidgetKind::Label(l) => {
            let text = validate_text("label.text", &l.text, MAX_LABEL_TEXT_BYTES, true, true)?;
            if !l.font_size.is_finite() || !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&l.font_size) {
                return Err(format!(
                    "label.font-size must be finite in {MIN_FONT_SIZE}..={MAX_FONT_SIZE}"
                ));
            }
            let color = validate_rgba("label.color", l.color)?;
            UiWidgetKind::Label(UiLabelSpec {
                text,
                font_size: l.font_size,
                color,
                align: l.align,
            })
        }
        UiWidgetKind::Tabs(t) => {
            if t.labels.is_empty() || t.labels.len() > MAX_TABS {
                return Err(format!(
                    "tabs.labels must have 1..={MAX_TABS} items (got {})",
                    t.labels.len()
                ));
            }
            let mut labels = Vec::with_capacity(t.labels.len());
            for lbl in &t.labels {
                labels.push(validate_text("tabs.label", lbl, MAX_KEY_BYTES, false, false)?);
            }
            let active_index = t.active_index.min((labels.len() - 1) as u32);
            UiWidgetKind::Tabs(UiTabsSpec {
                labels,
                active_index,
            })
        }
        UiWidgetKind::Button(b) => {
            let label = validate_text("button.label", &b.label, MAX_CONTROL_LABEL_BYTES, false, false)?;
            UiWidgetKind::Button(UiButtonSpec {
                label,
                enabled: b.enabled,
                accent: b.accent,
            })
        }
        UiWidgetKind::Slider(s) => {
            let label = validate_text("slider.label", &s.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            for (name, v) in [("min", s.min), ("max", s.max), ("step", s.step), ("value", s.value)] {
                if !v.is_finite() {
                    return Err(format!("slider.{name} must be finite"));
                }
            }
            if s.max <= s.min {
                return Err("slider.max must be strictly greater than slider.min".into());
            }
            if s.step < 0.0 {
                return Err("slider.step cannot be negative".into());
            }
            let value = s.value.clamp(s.min, s.max);
            UiWidgetKind::Slider(UiSliderSpec {
                label,
                min: s.min,
                max: s.max,
                step: s.step,
                value,
            })
        }
        UiWidgetKind::Toggle(t) => {
            let label = validate_text("toggle.label", &t.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            UiWidgetKind::Toggle(UiToggleSpec {
                label,
                checked: t.checked,
            })
        }
        UiWidgetKind::TextInput(ti) => {
            let label = validate_text("text-input.label", &ti.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            let placeholder = validate_text(
                "text-input.placeholder",
                &ti.placeholder,
                MAX_CONTROL_LABEL_BYTES,
                true,
                false,
            )?;
            let max_len = ti.max_len.clamp(1, MAX_TEXT_INPUT_BYTES as u32);
            let text = validate_text("text-input.text", &ti.text, max_len as usize, true, false)?;
            UiWidgetKind::TextInput(UiTextInputSpec {
                label,
                placeholder,
                text,
                max_len,
            })
        }
        UiWidgetKind::ScrollList(sl) => {
            if sl.items.len() > MAX_LIST_ITEMS {
                return Err(format!(
                    "scroll-list.items exceeds maximum {MAX_LIST_ITEMS} (got {})",
                    sl.items.len()
                ));
            }
            if !sl.max_height_px.is_finite()
                || !(MIN_SCROLL_HEIGHT_PX..=MAX_SCROLL_HEIGHT_PX).contains(&sl.max_height_px)
            {
                return Err(format!(
                    "scroll-list.max-height-px must be finite in {MIN_SCROLL_HEIGHT_PX}..={MAX_SCROLL_HEIGHT_PX}"
                ));
            }
            let mut items = Vec::with_capacity(sl.items.len());
            for item in &sl.items {
                let id = validate_key("list-item.id", &item.id)?;
                let label = validate_text("list-item.label", &item.label, MAX_CONTROL_LABEL_BYTES, false, false)?;
                let sublabel = match &item.sublabel {
                    Some(s) => Some(validate_text("list-item.sublabel", s, MAX_CONTROL_LABEL_BYTES, true, false)?),
                    None => None,
                };
                let badge = match &item.badge {
                    Some(b) => Some(validate_text("list-item.badge", b, MAX_BADGE_BYTES, true, false)?),
                    None => None,
                };
                items.push(UiListItem {
                    id,
                    label,
                    sublabel,
                    badge,
                });
            }
            let selected_id = match &sl.selected_id {
                Some(id) => Some(validate_key("scroll-list.selected-id", id)?),
                None => None,
            };
            UiWidgetKind::ScrollList(UiScrollListSpec {
                items,
                selected_id,
                max_height_px: sl.max_height_px,
            })
        }
        UiWidgetKind::InventoryGrid(g) => {
            if !(1..=MAX_GRID_COLS).contains(&g.cols) {
                return Err(format!("inventory-grid.cols must be in 1..={MAX_GRID_COLS}"));
            }
            if !(1..=MAX_GRID_ROWS).contains(&g.rows) {
                return Err(format!("inventory-grid.rows must be in 1..={MAX_GRID_ROWS}"));
            }
            let total = g.cols * g.rows;
            if g.slots.len() > total as usize {
                return Err(format!(
                    "inventory-grid.slots ({}) exceeds grid capacity ({total})",
                    g.slots.len()
                ));
            }
            let mut slots = Vec::with_capacity(g.slots.len());
            for slot in &g.slots {
                slots.push(validate_grid_slot(slot, Some(total))?);
            }
            UiWidgetKind::InventoryGrid(UiInventoryGridSpec {
                cols: g.cols,
                rows: g.rows,
                slots,
            })
        }
        UiWidgetKind::Preview3d(p) => {
            validate_asset_path(&p.asset_path, &[".glb", ".gltf"], false, "preview-3d.asset-path")?;
            if !(MIN_PREVIEW_PX..=MAX_PREVIEW_PX).contains(&p.width_px)
                || !(MIN_PREVIEW_PX..=MAX_PREVIEW_PX).contains(&p.height_px)
            {
                return Err(format!(
                    "preview-3d dimensions must be in {MIN_PREVIEW_PX}..={MAX_PREVIEW_PX} px"
                ));
            }
            if !p.yaw_deg.is_finite() || !p.pitch_deg.is_finite() {
                return Err("preview-3d yaw-deg and pitch-deg must be finite".into());
            }
            if !p.zoom.is_finite() || !(MIN_PREVIEW_ZOOM..=MAX_PREVIEW_ZOOM).contains(&p.zoom) {
                return Err(format!(
                    "preview-3d.zoom must be finite in {MIN_PREVIEW_ZOOM}..={MAX_PREVIEW_ZOOM}"
                ));
            }
            if !p.auto_spin_deg_per_sec.is_finite()
                || !(MIN_AUTO_SPIN_DEG..=MAX_AUTO_SPIN_DEG).contains(&p.auto_spin_deg_per_sec)
            {
                return Err(format!(
                    "preview-3d.auto-spin-deg-per-sec must be finite in {MIN_AUTO_SPIN_DEG}..={MAX_AUTO_SPIN_DEG}"
                ));
            }
            let bg_color = validate_rgba("preview-3d.bg-color", p.bg_color)?;
            UiWidgetKind::Preview3d(UiPreview3dSpec {
                asset_path: p.asset_path.clone(),
                width_px: p.width_px,
                height_px: p.height_px,
                yaw_deg: p.yaw_deg,
                pitch_deg: p.pitch_deg.clamp(-85.0, 85.0),
                zoom: p.zoom,
                auto_spin_deg_per_sec: p.auto_spin_deg_per_sec,
                bg_color,
            })
        }
    };
    Ok(UiWidgetSpec {
        widget_id,
        kind,
        parent_tab: spec.parent_tab,
        order: spec.order,
        grid_span,
    })
}

pub fn validate_widget_value(value: &UiWidgetValue) -> Result<UiWidgetValue, String> {
    match value {
        UiWidgetValue::Text(s) => Ok(UiWidgetValue::Text(validate_text(
            "value.text",
            s,
            MAX_LABEL_TEXT_BYTES,
            true,
            true,
        )?)),
        UiWidgetValue::Slider(v) => {
            if !v.is_finite() {
                return Err("value.slider must be finite".into());
            }
            Ok(UiWidgetValue::Slider(*v))
        }
        UiWidgetValue::Toggle(b) => Ok(UiWidgetValue::Toggle(*b)),
        UiWidgetValue::ActiveTab(idx) => {
            if (*idx as usize) >= MAX_TABS {
                return Err(format!("value.active-tab must be < {MAX_TABS}"));
            }
            Ok(UiWidgetValue::ActiveTab(*idx))
        }
        UiWidgetValue::ListSelection(sel) => match sel {
            Some(id) => Ok(UiWidgetValue::ListSelection(Some(validate_key(
                "value.list-selection",
                id,
            )?))),
            None => Ok(UiWidgetValue::ListSelection(None)),
        },
        UiWidgetValue::GridSlots(slots) => {
            if slots.len() > (MAX_GRID_COLS * MAX_GRID_ROWS) as usize {
                return Err(format!(
                    "value.grid-slots exceeds max {}",
                    MAX_GRID_COLS * MAX_GRID_ROWS
                ));
            }
            let mut out = Vec::with_capacity(slots.len());
            for slot in slots {
                out.push(validate_grid_slot(slot, None)?);
            }
            Ok(UiWidgetValue::GridSlots(out))
        }
        UiWidgetValue::PreviewAngles(a) => {
            if !a.yaw_deg.is_finite() || !a.pitch_deg.is_finite() {
                return Err("preview-angles yaw-deg and pitch-deg must be finite".into());
            }
            if !a.zoom.is_finite() || !(MIN_PREVIEW_ZOOM..=MAX_PREVIEW_ZOOM).contains(&a.zoom) {
                return Err(format!(
                    "preview-angles.zoom must be finite in {MIN_PREVIEW_ZOOM}..={MAX_PREVIEW_ZOOM}"
                ));
            }
            Ok(UiWidgetValue::PreviewAngles(UiPreviewAngles {
                yaw_deg: a.yaw_deg,
                pitch_deg: a.pitch_deg.clamp(-85.0, 85.0),
                zoom: a.zoom,
            }))
        }
    }
}
