//! Code Mods 0.3 Pillar 6 (`ui-menus` / `ui.menus`) engine bridge (`nvf-play`).
//!
//! Thread-safe `Arc<Mutex<Inner>>` bridge between `fnv-codemod`'s `Phase3fHost`
//! and `engine/nvforever`'s `CodemodUiMenusPlugin`:
//! - Tracks retained panels, per-panel widget counts, and per-panel / global
//!   `Preview3d` counts for quota enforcement.
//! - Queues `Phase3fEngineOp`s for the Bevy main world.
//! - Tracks `has_modal_open()` via an `AtomicBool` (lock-free fast path for
//!   `player.rs` cursor grab & look/movement guards — zero overhead when no
//!   modal panel is open).
//! - Queues `UiMenuEvent`s from engine UI interactions for `events-v03` dispatch.
//! - Retires every owned panel cleanly on `HandlesReleased` and `OwnerRetired`.

use bevy::prelude::Resource;
pub use fnv_codemod;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase3f::{
    Phase3fAction, Phase3fCommand, Phase3fHost, UiMenuEvent, UiPanelSpec, UiWidgetSpec,
    UiWidgetValue,
};
use fnv_codemod::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Engine-side operation drained each frame by `engine/nvforever/src/codemod_ui_menus.rs`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3fEngineOp {
    CreatePanel {
        owner: OwnerScope,
        token: HandleToken,
        spec: UiPanelSpec,
    },
    SetPanelVisible {
        owner: OwnerScope,
        token: HandleToken,
        visible: bool,
    },
    UpsertWidget {
        owner: OwnerScope,
        token: HandleToken,
        widget: UiWidgetSpec,
    },
    RemoveWidget {
        owner: OwnerScope,
        token: HandleToken,
        widget_id: String,
    },
    SetWidgetValue {
        owner: OwnerScope,
        token: HandleToken,
        widget_id: String,
        value: UiWidgetValue,
    },
    DestroyPanel {
        owner: OwnerScope,
        token: HandleToken,
    },
    RetireOwner {
        owner: OwnerScope,
    },
}

#[derive(Default)]
struct TrackedPanel {
    /// `widget_id -> is_preview_3d`
    widgets: BTreeMap<String, bool>,
}

#[derive(Default)]
struct Inner {
    panels: BTreeMap<(OwnerScope, HandleToken), TrackedPanel>,
    engine_ops: Vec<Phase3fEngineOp>,
    pending_events: Vec<UiMenuEvent>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
}

/// Thread-safe engine bridge for API 0.3 Pillar 6 (`ui-menus`).
#[derive(Resource, Clone, Default)]
pub struct Phase3fBridge {
    inner: Arc<Mutex<Inner>>,
    modal_open: Arc<AtomicBool>,
}

impl Phase3fBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lock-free check for whether any visible modal codemod UI panel is open.
    pub fn has_modal_open(&self) -> bool {
        self.modal_open.load(Ordering::Relaxed)
    }

    /// Synchronized by `CodemodUiMenusPlugin` whenever modal panel visibility changes.
    pub fn set_modal_open(&self, open: bool) {
        self.modal_open.store(open, Ordering::Relaxed);
    }

    /// Drain pending engine operations for `CodemodUiMenusPlugin`.
    pub fn drain_engine_ops(&self) -> Vec<Phase3fEngineOp> {
        std::mem::take(&mut self.lock().engine_ops)
    }

    /// Push a UI interaction event to be dispatched via `events-v03::ui-menu`.
    pub fn push_event(&self, event: UiMenuEvent) {
        self.lock().pending_events.push(event);
    }

    /// Drain pending UI interaction events (called by engine tick or `Phase3fHost`).
    pub fn drain_pending_events(&self) -> Vec<UiMenuEvent> {
        std::mem::take(&mut self.lock().pending_events)
    }

    /// Report a panel handle that was closed/failed on the engine side so
    /// `OwnedHandleRegistry` reclaims it cleanly.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.panels.remove(&(owner.clone(), token));
        inner.finished_handles.push((owner, token));
    }
}

impl Phase3fHost for Phase3fBridge {
    fn apply_actions(&self, actions: &[Phase3fAction]) {
        if actions.is_empty() {
            return;
        }
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3fAction::Command { owner, command } => match command {
                    Phase3fCommand::CreatePanel { token, spec } => {
                        inner
                            .panels
                            .insert((owner.clone(), *token), TrackedPanel::default());
                        inner.engine_ops.push(Phase3fEngineOp::CreatePanel {
                            owner: owner.clone(),
                            token: *token,
                            spec: spec.clone(),
                        });
                    }
                    Phase3fCommand::SetPanelVisible { token, visible } => {
                        inner.engine_ops.push(Phase3fEngineOp::SetPanelVisible {
                            owner: owner.clone(),
                            token: *token,
                            visible: *visible,
                        });
                    }
                    Phase3fCommand::UpsertWidget { token, widget } => {
                        if let Some(panel) = inner.panels.get_mut(&(owner.clone(), *token)) {
                            panel
                                .widgets
                                .insert(widget.widget_id.clone(), widget.kind.is_preview_3d());
                        }
                        inner.engine_ops.push(Phase3fEngineOp::UpsertWidget {
                            owner: owner.clone(),
                            token: *token,
                            widget: widget.clone(),
                        });
                    }
                    Phase3fCommand::RemoveWidget { token, widget_id } => {
                        if let Some(panel) = inner.panels.get_mut(&(owner.clone(), *token)) {
                            panel.widgets.remove(widget_id);
                        }
                        inner.engine_ops.push(Phase3fEngineOp::RemoveWidget {
                            owner: owner.clone(),
                            token: *token,
                            widget_id: widget_id.clone(),
                        });
                    }
                    Phase3fCommand::SetWidgetValue {
                        token,
                        widget_id,
                        value,
                    } => {
                        inner.engine_ops.push(Phase3fEngineOp::SetWidgetValue {
                            owner: owner.clone(),
                            token: *token,
                            widget_id: widget_id.clone(),
                            value: value.clone(),
                        });
                    }
                    Phase3fCommand::DestroyPanel { token } => {
                        inner.panels.remove(&(owner.clone(), *token));
                        inner.engine_ops.push(Phase3fEngineOp::DestroyPanel {
                            owner: owner.clone(),
                            token: *token,
                        });
                    }
                },
                Phase3fAction::Scope(scope_event) => match scope_event {
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, entry) in released {
                            if entry.kind == HandleKind::UiPanel {
                                inner.panels.remove(&(owner.clone(), *token));
                                inner.engine_ops.push(Phase3fEngineOp::DestroyPanel {
                                    owner: owner.clone(),
                                    token: *token,
                                });
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        inner.panels.retain(|(o, _), _| o != owner);
                        inner
                            .pending_events
                            .retain(|ev| ev.target_mod_id.as_str() != owner.mod_id.as_ref());
                        inner.engine_ops.push(Phase3fEngineOp::RetireOwner {
                            owner: owner.clone(),
                        });
                    }
                    _ => {}
                },
            }
        }
    }

    fn panel_widget_count(&self, owner: &OwnerScope, token: HandleToken) -> usize {
        self.lock()
            .panels
            .get(&(owner.clone(), token))
            .map_or(0, |p| p.widgets.len())
    }

    fn panel_widget_info(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        widget_id: &str,
    ) -> Option<bool> {
        self.lock()
            .panels
            .get(&(owner.clone(), token))
            .and_then(|p| p.widgets.get(widget_id).copied())
    }

    fn panel_preview_count(&self, owner: &OwnerScope, token: HandleToken) -> usize {
        self.lock()
            .panels
            .get(&(owner.clone(), token))
            .map_or(0, |p| p.widgets.values().filter(|&&is_p| is_p).count())
    }

    fn global_preview_count(&self) -> usize {
        self.lock()
            .panels
            .values()
            .map(|p| p.widgets.values().filter(|&&is_p| is_p).count())
            .sum()
    }

    fn drain_events(&self) -> Vec<UiMenuEvent> {
        self.drain_pending_events()
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}
