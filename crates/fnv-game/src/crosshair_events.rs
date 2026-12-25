//! Activation-range crosshair event delivery; see ext-events.md.
use crate::game::Game;
use crate::ui_hud::CrosshairPromptPreview;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

impl Game<'_> {
    /// Publish the activation ray's current reference. JohnnyGuitar retains its
    /// existing before-publication callback; OnCrosshairOff (for the previous
    /// reference) and OnCrosshairOn (for the new reference) see the current getter.
    pub fn set_crosshair_ref(&mut self, now: Option<FormId>) {
        self.set_crosshair_ref_with_prompt(now, None);
    }

    /// Publish formatted weight and value for the exact item passed to OnCrosshairOn.
    pub fn set_crosshair_ref_with_item_figures(&mut self, now: Option<FormId>, figures: Option<&[String; 2]>) {
        let preview = figures.cloned().map(|f| CrosshairPromptPreview { figures: Some(f), ..Default::default() });
        self.set_crosshair_ref_with_prompt(now, preview.as_ref());
    }

    /// Publish the full prompt preview (name, verb, key, lock text, and optional item
    /// figures) onto `HUDMainMenu/Info` for the exact target passed to `OnCrosshairOn`.
    pub fn set_crosshair_ref_with_prompt(&mut self, now: Option<FormId>, preview: Option<&CrosshairPromptPreview>) {
        let prev = self.senses.crosshair_ref;
        let changed = now != prev;
        if let Some(r) = now.filter(|_| changed) {
            (crate::ext_calls::EXTENDER.jg8_crosshair)(self, r);
        }
        self.senses.crosshair_ref = now;
        self.sync_pc_target();
        if !changed {
            return;
        }
        if let Some(old) = prev {
            self.dispatch_crosshair_event("OnCrosshairOff", "oncrosshairoff", old, None);
        }
        if let Some(r) = now {
            self.dispatch_crosshair_event("OnCrosshairOn", "oncrosshairon", r, preview);
        }
    }

    fn dispatch_crosshair_event(&mut self, event: &str, lower: &str, target: FormId, preview: Option<&CrosshairPromptPreview>) {
        if !self.handlers.iter().any(|h| {
            h.event == lower
                || (h.event.starts_with(lower)
                    && h.event.as_bytes().get(lower.len()) == Some(&b':'))
        }) {
            return;
        }
        if let Some(preview) = preview {
            crate::ui_hud::publish_prompt_preview(self, preview);
        }
        // Snapshot the type before callbacks can change the reference's data.
        let ty = crate::functions::base_of(self, target)
            .and_then(|base| self.data.sig(base))
            .and_then(|sig| fnv_script::vm::form_type_code(&sig));
        self.dispatch_event(event, vec![XVal::Ref(target.0)], Some(target));
        if let Some(ty) = ty {
            self.dispatch_event(
                &format!("{event}:{ty}"),
                vec![XVal::Ref(target.0)],
                Some(target),
            );
        }
    }
}
