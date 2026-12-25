//! The load page's rename prompt (docs/design/save-load.md §6.1.2): the name being typed for
//! the chosen save, edited from the keyboard or a controller, and what a refused name says.
//! Only the name's editing is here; the keys and the drawing are the pause menu's.

/// The most characters a save's name has (`fnv_save::check_name`).
pub(super) const MAX_NAME: usize = 64;

/// The characters a controller's D-pad steps through, in order: the ones a save's name may
/// hold (`fnv_save::check_name`) [design].
const STEPS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 -_";

/// The prompt: the row it renames, the name typed and why the last one was refused.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RenameAsk {
    pub row: usize,
    pub text: String,
    pub error: Option<String>,
}

/// A character a save's name may hold.
fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')
}

impl RenameAsk {
    /// The prompt over `row`, with the save's name to edit.
    pub fn new(row: usize, name: &str) -> RenameAsk {
        let mut ask = RenameAsk { row, ..RenameAsk::default() };
        ask.type_text(name);
        ask
    }

    /// Typed text: the characters a name may hold, up to [`MAX_NAME`]; the others are left
    /// out, so the box never shows a name the check would refuse for them.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars().filter(|c| allowed(*c)) {
            if self.text.chars().count() >= MAX_NAME {
                break;
            }
            self.text.push(c);
        }
        self.error = None;
    }

    /// Backspace, or the controller's Left: the last character goes.
    pub fn backspace(&mut self) {
        self.text.pop();
        self.error = None;
    }

    /// Delete, or the controller's X: the whole name goes.
    pub fn clear(&mut self) {
        self.text.clear();
        self.error = None;
    }

    /// The controller's Right: a new last character, "A", to step with Up and Down.
    pub fn add(&mut self) {
        self.type_text("A");
    }

    /// The controller's Up (`by` -1) or Down (+1): the last character steps through
    /// [`STEPS`], round; an empty name gets its first.
    pub fn step(&mut self, by: i32) {
        let n = STEPS.len() as i32;
        match self.text.pop() {
            None => self.text.push('A'),
            Some(c) => {
                let at = STEPS.find(c).map_or(0, |i| i as i32);
                let next = (at + by).rem_euclid(n) as usize;
                self.text.push(STEPS.as_bytes()[next] as char);
            }
        }
        self.error = None;
    }

    /// The name to rename to: the typed one, its spaces at either end left out.
    pub fn name(&self) -> &str {
        self.text.trim()
    }
}

/// What the prompt says when `fnv_save::rename` refuses a name [design: our own words].
pub(super) fn refusal(e: &fnv_save::SaveError) -> String {
    match e {
        fnv_save::SaveError::Taken(_) => "Another save has that name.".into(),
        fnv_save::SaveError::SlotName(_) => "That name is the quick, auto or system save's.".into(),
        fnv_save::SaveError::BadName(n) if n.trim().is_empty() => "Type a name.".into(),
        fnv_save::SaveError::BadName(_) => "Not a name a save can have.".into(),
        _ => "The save could not be renamed.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_keeps_only_a_names_characters_up_to_its_length() {
        let mut ask = RenameAsk::new(2, "Save 1");
        assert_eq!((ask.row, ask.text.as_str()), (2, "Save 1"));
        ask.type_text("/x.y?");
        assert_eq!(ask.text, "Save 1xy");
        ask.type_text(&"z".repeat(100));
        assert_eq!(ask.text.chars().count(), MAX_NAME);
        ask.clear();
        assert_eq!(ask.text, "");
    }

    #[test]
    fn the_controller_steps_adds_and_removes_the_last_character() {
        let mut ask = RenameAsk::new(0, "");
        ask.step(1);
        assert_eq!(ask.text, "A");
        ask.step(1);
        assert_eq!(ask.text, "B");
        ask.step(-1);
        ask.step(-1);
        assert_eq!(ask.text, "_", "round from the first to the last");
        ask.step(1);
        assert_eq!(ask.text, "A");
        ask.add();
        ask.step(1);
        ask.step(1);
        assert_eq!(ask.text, "AC");
        ask.backspace();
        assert_eq!(ask.text, "A");
    }

    #[test]
    fn an_edit_clears_the_refusal_and_the_name_is_trimmed() {
        let mut ask = RenameAsk::new(0, " Kept ");
        assert_eq!(ask.name(), "Kept");
        ask.error = Some(refusal(&fnv_save::SaveError::Taken("Kept".into())));
        ask.backspace();
        assert_eq!(ask.error, None);
        assert_eq!(refusal(&fnv_save::SaveError::BadName(" ".into())), "Type a name.");
    }
}
