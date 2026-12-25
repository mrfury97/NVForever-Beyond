//! What `nvse_unlisted2` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use fnv_sim::FormId;

/// What these commands keep for the session.
#[derive(Debug, Default)]
pub struct Unlisted2State {
    /// The game was started from the New Game menu and no save has been loaded since.
    pub new_game: bool,
    /// SetRaceVoice / SetRaceAgeRace for the session: (race, voice, second) -> form.
    pub race_sets: std::collections::BTreeMap<(FormId, bool, bool), FormId>,
    /// SetCasinoDeckTexture for the session: (casino, index) -> texture path.
    pub casino_deck_textures: std::collections::BTreeMap<(FormId, usize), String>,
    /// ToggleHitEffects: true when hit effects have been switched off (default false = enabled/1).
    /// Currently tracks script-visible toggle state/return value only; renderer visual hit-effect
    /// suppression is not yet wired [design].
    pub hit_effects_disabled: bool,
    /// EnableImprovedRecipeMenu (JIP LN): true when the improved RecipeMenu behavior
    /// (remembering per-category selection/filter across re-opens and skipping the quantity
    /// prompt when only 1 item can be crafted) has been enabled for the session
    /// [documented: https://geckwiki.com/index.php?title=EnableImprovedRecipeMenu;
    /// design, #6766: no third-party DLL or source consulted].
    pub improved_recipe_menu: bool,
}
