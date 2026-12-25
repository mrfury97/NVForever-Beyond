/// The section the rows stand in, beside the mods' own on/off rows.
pub const SECTION: &str = "CodeMods";
/// `1`: the launcher's Play starts the game with `--codemod-dev`.
pub const DEVELOPER_MODE: &str = "Developer_Mode";
/// `1`: the developer options pop-up has been accepted once.
pub const NOTICE_SEEN: &str = "Developer_Notice_Seen";
/// The refresh key by its Controls-page name (`F6`); empty or missing: none.
pub const REFRESH_KEY: &str = "Refresh_Key";
/// `0`: loaded mods are not reloaded when their files change.
pub const FILE_RELOAD: &str = "File_Reload";

/// The key names the launcher stores for [`REFRESH_KEY`], as the game's Controls page spells
/// them; a test in `nvf-play` holds the game to reading each. `F8` is not one: it opens the
/// panel.
pub const KEY_NAMES: &[&str] = &[
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "F1",
    "F2", "F3", "F4", "F5", "F6", "F7", "F9", "F10", "F11", "F12", "`", "Space", "Tab",
    "Enter", "Backspace", "Up", "Down", "Left", "Right", "Insert", "Delete", "Home", "End",
    "Page Up", "Page Down", "Minus", "Equals", "Left Bracket", "Right Bracket", "Semicolon",
    "Apostrophe", "Backslash", "Comma", "Period", "Slash",
];

/// Every game control with a `[Controls]` line, as (its name, its default key's name or "").
/// For the launcher's warning; a test in `nvf-play` holds this to the game's own table.
pub const DEFAULT_CONTROL_KEYS: &[(&str, &str)] = &[
    ("Forward", "W"),
    ("Back", "S"),
    ("Slide Left", "A"),
    ("Slide Right", "D"),
    ("Use", ""),
    ("Activate", "E"),
    ("Block", "Left Alt"),
    ("Ready Item", "R"),
    ("Crouch/Sneak", "Left Ctrl"),
    ("Run", "Left Shift"),
    ("Always Run", "Caps Lock"),
    ("Auto Move", "Q"),
    ("Jump", "Space"),
    ("Toggle POV", "F"),
    ("Menu Mode", "Tab"),
    ("Rest", "T"),
    ("Vats", "V"),
    ("Hotkey1", "1"),
    ("Ammo Swap", "2"),
    ("Hotkey3", "3"),
    ("Hotkey4", "4"),
    ("Hotkey5", "5"),
    ("Hotkey6", "6"),
    ("Hotkey7", "7"),
    ("Hotkey8", "8"),
    ("QuickSave", "F5"),
    ("QuickLoad", "F9"),
    ("Grab", "Z"),
    ("Lower Weapon", "H"),
    ("Pip-Boy Glance", ""),
    ("Sprint", ""),
    ("Photo Mode", ""),
    ("Glance Previous Page", "Q"),
    ("Glance Next Page", "E"),
    ("Vanity Camera", "Z"),
    ("Holster Weapon", ""),
    ("Toggle Light", ""),
    ("Toggle Crosshair", ""),
    ("Toggle Sneak Label", ""),
    ("Toggle Menus", ""),
    ("Exit to Main Menu", ""),
    ("Exit Game", ""),
    ("No Collision", ""),
    ("Pip-Boy Stats", ""),
    ("Pip-Boy Items", ""),
    ("Pip-Boy Data", ""),
    ("Local Map", ""),
    ("World Map", ""),
    ("Quests", ""),
    ("Radio", ""),
    ("Toggle Iron Sights", ""),
    ("Drop Weapon", ""),
    ("Radio Volume Up", ""),
    ("Radio Volume Down", ""),
    ("Last Weapon", ""),
    ("Smooth Camera", ""),
    ("Repeat Activate", ""),
    ("Toggle Sighting Node", ""),
    ("Place Marker Here", ""),
    ("Hide HUD", ""),
    ("Skip Radio Song", ""),
    ("Ping", ""),
    ("Emote", ""),
    ("Voice: Push to Talk", "B"),
    ("Chat", "Y"),
    ("Toggle Visual Preset", ""),
    ("Visual Preset Editor", ""),
    ("Console", "`"),
    ("Screenshot", "F12"),
    ("Accept", ""),
    ("Decline", ""),
];
