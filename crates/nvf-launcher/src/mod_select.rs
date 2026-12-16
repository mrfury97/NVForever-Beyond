//! The Mods page's selection model: what a click, a Ctrl/Cmd+click, a Shift+click and a
//! right-click do to the selected mods and the anchor a range grows from. `[design]` The rules
//! follow the usual list selection of file managers.

use std::collections::HashSet;

/// Which modifiers were held on a primary click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
    /// No modifier: the clicked mod alone is selected.
    Plain,
    /// Ctrl or Cmd: the clicked mod is added or taken out.
    Toggle,
    /// Shift: the visible mods between the anchor and the clicked mod are selected.
    Range,
    /// Ctrl or Cmd with Shift: that range is added to the selection.
    RangeToggle,
}

impl ClickKind {
    /// The kind for `ctrl || command` and `shift`.
    pub fn from_modifiers(ctrl: bool, shift: bool) -> Self {
        match (ctrl, shift) {
            (false, false) => Self::Plain,
            (true, false) => Self::Toggle,
            (false, true) => Self::Range,
            (true, true) => Self::RangeToggle,
        }
    }
}

/// The selected mods (by folder name) and the anchor of a Shift range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModSelection {
    pub selected: HashSet<String>,
    pub anchor: Option<String>,
}

impl ModSelection {
    pub fn contains(&self, name: &str) -> bool {
        self.selected.contains(name)
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    /// Applies a primary click on `clicked`. `visible` lists the mods the page shows, in order,
    /// without separators or filtered-out rows.
    pub fn click(&mut self, kind: ClickKind, clicked: &str, visible: &[&str]) {
        match kind {
            ClickKind::Plain => self.select_only(clicked),
            ClickKind::Toggle => {
                if !self.selected.remove(clicked) {
                    self.selected.insert(clicked.to_string());
                }
                self.anchor = Some(clicked.to_string());
            }
            ClickKind::Range | ClickKind::RangeToggle => {
                let Some(range) = self.range(clicked, visible) else {
                    // No anchor to grow from: a plain select, or a toggle-add for Ctrl+Shift.
                    if kind == ClickKind::Range {
                        self.select_only(clicked);
                    } else {
                        self.selected.insert(clicked.to_string());
                        self.anchor = Some(clicked.to_string());
                    }
                    return;
                };
                if kind == ClickKind::Range {
                    self.selected.clear();
                }
                self.selected.extend(range.iter().map(|n| n.to_string()));
            }
        }
    }

    /// Applies a right-click: a mod outside the selection becomes the selection, a mod inside
    /// it leaves the multi-selection as it is.
    pub fn right_click(&mut self, name: &str) {
        if !self.selected.contains(name) {
            self.select_only(name);
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.selected.remove(name);
        if self.anchor.as_deref() == Some(name) {
            self.anchor = None;
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        if self.selected.remove(from) {
            self.selected.insert(to.to_string());
        }
        if self.anchor.as_deref() == Some(from) {
            self.anchor = Some(to.to_string());
        }
    }

    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// Drops every selected name, and the anchor, that is not in `known` (the list was reloaded).
    pub fn retain_known(&mut self, known: &HashSet<String>) {
        self.selected.retain(|n| known.contains(n));
        if self.anchor.as_ref().is_some_and(|a| !known.contains(a)) {
            self.anchor = None;
        }
    }

    fn select_only(&mut self, name: &str) {
        self.selected.clear();
        self.selected.insert(name.to_string());
        self.anchor = Some(name.to_string());
    }

    /// The names from the anchor to `clicked`, inclusive, when both are in `visible`.
    fn range<'a>(&self, clicked: &str, visible: &[&'a str]) -> Option<Vec<&'a str>> {
        let anchor = self.anchor.as_deref()?;
        let a = visible.iter().position(|n| *n == anchor)?;
        let c = visible.iter().position(|n| *n == clicked)?;
        Some(visible[a.min(c)..=a.max(c)].to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: [&str; 5] = ["a", "b", "c", "d", "e"];

    fn sel(names: &[&str], anchor: Option<&str>) -> ModSelection {
        ModSelection { selected: names.iter().map(|n| n.to_string()).collect(), anchor: anchor.map(str::to_string) }
    }

    #[test]
    fn kind_from_modifiers() {
        assert_eq!(ClickKind::from_modifiers(false, false), ClickKind::Plain);
        assert_eq!(ClickKind::from_modifiers(true, false), ClickKind::Toggle);
        assert_eq!(ClickKind::from_modifiers(false, true), ClickKind::Range);
        assert_eq!(ClickKind::from_modifiers(true, true), ClickKind::RangeToggle);
    }

    #[test]
    fn plain_click_replaces_selection_and_sets_anchor() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.click(ClickKind::Plain, "c", &V);
        assert_eq!(s, sel(&["c"], Some("c")));
    }

    #[test]
    fn toggle_keeps_others_and_moves_anchor() {
        let mut s = sel(&["a"], Some("a"));
        s.click(ClickKind::Toggle, "c", &V);
        assert_eq!(s, sel(&["a", "c"], Some("c")));
        s.click(ClickKind::Toggle, "a", &V);
        assert_eq!(s, sel(&["c"], Some("a")));
    }

    #[test]
    fn range_forward_and_backward() {
        let mut s = sel(&["b"], Some("b"));
        s.click(ClickKind::Range, "d", &V);
        assert_eq!(s, sel(&["b", "c", "d"], Some("b")));
        s.click(ClickKind::Range, "a", &V);
        assert_eq!(s, sel(&["a", "b"], Some("b")));
    }

    #[test]
    fn range_skips_separators_and_filtered_rows() {
        // The caller leaves separators and hidden rows out of `visible`.
        let visible = ["a", "c", "e"];
        let mut s = sel(&["a"], Some("a"));
        s.click(ClickKind::Range, "e", &visible);
        assert_eq!(s, sel(&["a", "c", "e"], Some("a")));
    }

    #[test]
    fn repeated_range_adjusts_from_original_anchor() {
        let mut s = sel(&["a"], Some("a"));
        s.click(ClickKind::Range, "e", &V);
        assert_eq!(s.len(), 5);
        s.click(ClickKind::Range, "b", &V);
        assert_eq!(s, sel(&["a", "b"], Some("a")));
    }

    #[test]
    fn range_without_anchor_selects_single() {
        let mut s = ModSelection::default();
        s.click(ClickKind::Range, "c", &V);
        assert_eq!(s, sel(&["c"], Some("c")));
    }

    #[test]
    fn range_with_hidden_anchor_selects_single() {
        let mut s = sel(&["x", "a"], Some("x"));
        s.click(ClickKind::Range, "c", &V);
        assert_eq!(s, sel(&["c"], Some("c")));
    }

    #[test]
    fn range_toggle_extends_selection() {
        let mut s = sel(&["a", "e"], Some("a"));
        s.click(ClickKind::Toggle, "b", &V);
        s.click(ClickKind::RangeToggle, "d", &V);
        assert_eq!(s, sel(&["a", "b", "c", "d", "e"], Some("b")));
    }

    #[test]
    fn range_toggle_without_anchor_adds_clicked() {
        let mut s = sel(&["a"], None);
        s.click(ClickKind::RangeToggle, "c", &V);
        assert_eq!(s, sel(&["a", "c"], Some("c")));
    }

    #[test]
    fn right_click_on_unselected_replaces_selection() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.right_click("d");
        assert_eq!(s, sel(&["d"], Some("d")));
    }

    #[test]
    fn right_click_on_selected_keeps_multi_selection() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.right_click("b");
        assert_eq!(s, sel(&["a", "b"], Some("a")));
    }

    #[test]
    fn rename_updates_selection_and_anchor() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.rename("a", "z");
        assert_eq!(s, sel(&["z", "b"], Some("z")));
        s.rename("q", "r");
        assert_eq!(s, sel(&["z", "b"], Some("z")));
    }

    #[test]
    fn remove_updates_selection_and_anchor() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.remove("b");
        assert_eq!(s, sel(&["a"], Some("a")));
        s.remove("a");
        assert_eq!(s, sel(&[], None));
    }

    #[test]
    fn clear_and_retain_known() {
        let mut s = sel(&["a", "b"], Some("a"));
        s.retain_known(&["b".to_string()].into_iter().collect());
        assert_eq!(s, sel(&["b"], None));
        s.clear();
        assert_eq!(s, ModSelection::default());
    }
}
