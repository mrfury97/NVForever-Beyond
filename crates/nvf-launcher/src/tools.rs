//! The Tools tab's list of outside programs: `<home>/tools.txt`, one tool a line,
//! `name<TAB>path<TAB>arguments<TAB>folder` (docs/design/launcher-mods.md). A path inside the
//! game folder is stored relative to it, so a copied home still finds the program. A tool is
//! started with its arguments as typed; nothing is downloaded or bundled.
//!
//! A tool with "close the launcher when it starts" set takes a fifth field,
//! `name<TAB>path<TAB>arguments<TAB>folder<TAB>1`. A tool without it keeps the four-field line,
//! so a list stays readable by a launcher that only knows four fields.
//!
//! `<home>/tools-ack.txt` lists, one stored path a line, the programs the player has been told
//! may change files in the game's `Data` folder: the first Run of each asks first.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One outside program: its name on the page, its path, the arguments it is started with and
/// the folder it starts in (empty: the program's own folder) and whether starting it closes the
/// launcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub path: String,
    pub args: String,
    pub workdir: String,
    pub close: bool,
}

/// The command that starts `tool`, its program at `path`: its arguments split as `split_args`
/// does, and its folder (`workdir`, already resolved) or else the program's own. Nothing is
/// started.
pub fn tool_command(tool: &Tool, path: &Path, workdir: Option<&Path>) -> std::process::Command {
    let mut command = std::process::Command::new(path);
    command.args(split_args(&tool.args));
    if let Some(dir) = workdir {
        command.current_dir(dir);
    } else if let Some(parent) = path.parent() {
        command.current_dir(parent);
    }
    command
}

/// The tools a `tools.txt` holds, in its order. A missing file is no tools. Lines with a
/// comment, an empty name or path, or more fields than a line holds (five) are skipped, never
/// guessed at.
pub fn read_tools(text: &str) -> Vec<Tool> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() > 5 {
            continue;
        }
        let name = fields[0].trim();
        let path = fields.get(1).map_or("", |f| f.trim());
        if name.is_empty() || path.is_empty() {
            continue;
        }
        out.push(Tool {
            name: name.to_string(),
            path: path.to_string(),
            args: fields.get(2).map_or("", |f| *f).to_string(),
            workdir: fields.get(3).map_or("", |f| f.trim()).to_string(),
            close: fields.get(4).is_some_and(|f| f.trim() == "1"),
        });
    }
    out
}

/// `tools` as `tools.txt` writes them, one line each, in the order given. A tool whose name,
/// path, arguments or folder holds a tab or a line break cannot go on a line: it is left out
/// rather than written wrong.
pub fn tools_text(tools: &[Tool]) -> String {
    let one_line = |s: &str| !s.contains(['\t', '\n', '\r']);
    let mut out = String::new();
    for tool in tools {
        let (name, path) = (tool.name.trim(), tool.path.trim());
        if name.is_empty() || path.is_empty() || !one_line(name) || !one_line(path) || !one_line(&tool.args) || !one_line(&tool.workdir) {
            continue;
        }
        out.push_str(&format!("{}\t{}\t{}\t{}", name, path, tool.args.trim(), tool.workdir.trim()));
        if tool.close {
            out.push_str("\t1");
        }
        out.push('\n');
    }
    out
}

/// The programs `tools-ack.txt` names, by their stored paths as `tools.txt` holds them. A
/// missing file names none; blank lines are skipped.
pub fn read_acks(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim())
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// `acks` as `tools-ack.txt` writes them: one a line, in sorted order. A path holding a line
/// break cannot go on a line and is left out.
pub fn acks_text(acks: &BTreeSet<String>) -> String {
    acks.iter().filter(|p| !p.contains(['\n', '\r'])).map(|p| format!("{p}\n")).collect()
}

/// A tool's arguments, split where whitespace is outside double quotes. The quotes themselves
/// are not passed on and nothing is escaped inside them, so a path with spaces keeps them.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
            started = true;
        } else if c.is_whitespace() && !quoted {
            if started {
                out.push(std::mem::take(&mut current));
                started = false;
            }
        } else {
            current.push(c);
            started = true;
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// A tool's path: an absolute path as stored, a relative one beside the game's program (the
/// launcher keeps a path inside the game folder that way).
pub fn resolved_path(path: &str, game_root: Option<&Path>) -> PathBuf {
    let path = PathBuf::from(path.trim());
    if path.is_absolute() {
        return path;
    }
    match game_root {
        Some(root) => root.join(path),
        None => path,
    }
}

/// `path` as `tools.txt` stores it: relative to `game_root` when it is inside it, forward
/// slashes and all, else as it is.
pub fn stored_path(path: &Path, game_root: Option<&Path>) -> String {
    if let Some(root) = game_root {
        if let Ok(rel) = path.strip_prefix(root) {
            if !rel.as_os_str().is_empty() {
                return rel.to_string_lossy().replace('\\', "/");
            }
        }
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The asked-about programs read back as written, and a program at another path is not
    /// among them, so moving a tool asks again.
    #[test]
    fn the_acks_file_round_trips_and_keys_on_the_path() {
        let acks: BTreeSet<String> = ["FNVEdit/FNVEdit.exe".to_string(), "/opt/tools/bsarch".to_string()].into();
        let text = acks_text(&acks);
        assert_eq!(text, "/opt/tools/bsarch\nFNVEdit/FNVEdit.exe\n");
        assert_eq!(read_acks(&text), acks);
        assert!(!read_acks(&text).contains("FNVEdit/FNVEdit64.exe"));
        assert_eq!(read_acks("\u{feff}a\r\n\n  \nb\n"), ["a".to_string(), "b".to_string()].into());
        let broken: BTreeSet<String> = ["two\nlines".to_string()].into();
        assert_eq!(acks_text(&broken), "");
    }

    fn tool(name: &str, path: &str, args: &str, workdir: &str) -> Tool {
        Tool { name: name.into(), path: path.into(), args: args.into(), workdir: workdir.into(), ..Tool::default() }
    }

    /// A tool with the close box set writes five fields; one without keeps four, as before,
    /// and both read back as written.
    #[test]
    fn the_close_field_round_trips() {
        let plain = tool("FNVEdit", "FNVEdit.exe", "-FNV", "");
        let closes = Tool { close: true, ..tool("Wrye", "/opt/wrye", "", "Data") };
        let tools = vec![plain, closes];
        let text = tools_text(&tools);
        assert_eq!(text, "FNVEdit\tFNVEdit.exe\t-FNV\t\nWrye\t/opt/wrye\t\tData\t1\n");
        assert_eq!(read_tools(&text), tools);
    }

    #[test]
    fn four_and_five_field_lines_read() {
        // An older list: four fields, no close.
        assert_eq!(read_tools("A\ta.exe\t-x\tData\n"), [tool("A", "a.exe", "-x", "Data")]);
        assert_eq!(read_tools("A\ta.exe\t\t\t1\n"), [Tool { close: true, ..tool("A", "a.exe", "", "") }]);
        assert_eq!(read_tools("A\ta.exe\t\t\t\n"), [tool("A", "a.exe", "", "")]);
        // Six fields is more than a line holds: skipped.
        assert!(read_tools("A\ta.exe\t\t\t22490\t1\n").is_empty());
    }

    /// The built command carries the arguments and the folder, else the program's own, and
    /// sets no environment variables. Nothing is started.
    #[test]
    fn the_tool_command_gets_its_folder_and_arguments() {
        let path = Path::new("/opt/tools/edit");
        let command = tool_command(&tool("E", "/opt/tools/edit", "-a \"b c\"", ""), path, Some(Path::new("/srv/work")));
        assert_eq!(command.get_program(), path.as_os_str());
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["-a", "b c"]);
        assert_eq!(command.get_current_dir(), Some(Path::new("/srv/work")));
        assert_eq!(command.get_envs().count(), 0);
        let without = tool_command(&tool("E", "/opt/tools/edit", "", ""), path, None);
        assert_eq!(without.get_current_dir(), Some(Path::new("/opt/tools")));
    }

    #[test]
    fn the_tools_file_round_trips() {
        let tools = vec![tool("FNVEdit", "FNVEdit.exe", "-FNV -edit", "Data"), tool("BSArch", "C:/Tools/bsarch.exe", "", "")];
        let text = tools_text(&tools);
        assert_eq!(text, "FNVEdit\tFNVEdit.exe\t-FNV -edit\tData\nBSArch\tC:/Tools/bsarch.exe\t\t\n");
        assert_eq!(read_tools(&text), tools);
        // An empty list is an empty file, and an empty file is no tools.
        assert!(tools_text(&[]).is_empty());
        assert!(read_tools("").is_empty());
    }

    #[test]
    fn what_a_line_cannot_hold_is_skipped() {
        // A comment, a blank line, a line with no path and one with too many fields.
        assert!(read_tools("# Tools.\n\nFNVEdit\nFNVEdit\ta\tb\tc\td\te\tf\n").is_empty());
        // A tab in a field would split the tool in two: it is left out.
        assert!(tools_text(&[tool("A\tB", "a.exe", "", "")]).is_empty());
        assert!(tools_text(&[tool("A", "a.exe", "x\ty", "")]).is_empty());
        assert!(tools_text(&[tool("", "a.exe", "", "")]).is_empty());
        // A name and a path with spaces are fine: the tab only separates fields.
        assert_eq!(read_tools(&tools_text(&[tool("My Tool", "/home/a tool/x", "", "")]))[0].name, "My Tool");
    }

    #[test]
    fn arguments_split_outside_quotes_only() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("  -FNV   -edit  "), ["-FNV", "-edit"]);
        assert_eq!(split_args("-p \"My Mods/Quests\""), ["-p", "My Mods/Quests"]);
        assert_eq!(split_args("\"\""), [""]);
        // Unclosed quotes keep the run together to the end.
        assert_eq!(split_args("-p \"two words"), ["-p", "two words"]);
    }

    #[test]
    fn a_path_inside_the_game_folder_is_stored_relative() {
        let root = Path::new("/games/FNV");
        assert_eq!(stored_path(Path::new("/games/FNV/FNVEdit.exe"), Some(root)), "FNVEdit.exe");
        assert_eq!(stored_path(Path::new("/games/FNV/tools/x.exe"), Some(root)), "tools/x.exe");
        // Outside it, or with no game folder, the path is kept as it is.
        assert_eq!(stored_path(Path::new("/usr/bin/bsarch"), Some(root)), "/usr/bin/bsarch");
        assert_eq!(stored_path(Path::new("/usr/bin/bsarch"), None), "/usr/bin/bsarch");
        // Reading it back gives the file again.
        assert_eq!(resolved_path("tools/x.exe", Some(root)), root.join("tools/x.exe"));
        assert_eq!(resolved_path("/usr/bin/bsarch", Some(root)), PathBuf::from("/usr/bin/bsarch"));
        assert_eq!(resolved_path("x.exe", None), PathBuf::from("x.exe"));
    }
}
