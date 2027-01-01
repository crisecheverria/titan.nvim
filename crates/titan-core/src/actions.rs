//! Titan's actions and key bindings, ported from `KeyBindings.swift`.
//!
//! One table of commands (`COMMANDS`): their names, titles and default
//! keys. Key bindings, the palette, the menus and `titan do` all go through
//! it, so a key rebound in the config shows wherever the command does.
//! Names are Ghostty's where Ghostty has the same thing.
//!
//! No GPUI here: the workspace turns key presses into [`KeyTrigger`]s
//! ([`triggers_for`]) and runs what [`KeySequencer`] returns.

// Titles, keywords and the move/reveal helpers are for the palette, the
// tab bar's drag and `titan do`, which come next.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;

/// Modifier keys, as Ghostty writes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mods(u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const CONTROL: Mods = Mods(1);
    pub const OPTION: Mods = Mods(2);
    pub const SHIFT: Mods = Mods(4);
    pub const COMMAND: Mods = Mods(8);

    pub fn contains(self, other: Mods) -> bool {
        self.0 & other.0 == other.0
    }
    pub fn insert(&mut self, other: Mods) {
        self.0 |= other.0;
    }
    pub fn without(self, other: Mods) -> Mods {
        Mods(self.0 & !other.0)
    }
}

impl std::ops::BitOr for Mods {
    type Output = Mods;
    fn bitor(self, rhs: Mods) -> Mods {
        Mods(self.0 | rhs.0)
    }
}

/// A key and the modifiers held with it: `cmd+shift+d`, `ctrl+a`,
/// `cmd+enter`, `cmd+]`. `key` is one character, lowercase, or a named key
/// (`enter`, `arrow_up`, `f1`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyTrigger {
    pub key: String,
    pub mods: Mods,
}

/// Keys with a name of their own, and the other names they go by.
const NAMED_KEYS: &[(&str, &[&str])] = &[
    ("enter", &["return"]),
    ("tab", &[]),
    ("escape", &["esc"]),
    ("space", &[]),
    ("backspace", &[]),
    ("delete", &["forward_delete"]),
    ("arrow_up", &["up"]),
    ("arrow_down", &["down"]),
    ("arrow_left", &["left"]),
    ("arrow_right", &["right"]),
    ("home", &[]),
    ("end", &[]),
    ("page_up", &[]),
    ("page_down", &[]),
];

/// Names Ghostty uses for keys that type a character.
fn character_name(name: &str) -> Option<String> {
    let fixed = match name {
        "equal" => "=",
        "minus" => "-",
        "plus" => "+",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "backquote" | "grave_accent" => "`",
        "bracket_left" | "left_bracket" => "[",
        "bracket_right" | "right_bracket" => "]",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.into());
    }
    if let Some(digit) = name.strip_prefix("digit_")
        && digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) {
            return Some(digit.into());
        }
    if let Some(letter) = name.strip_prefix("key_")
        && letter.len() == 1 && letter.chars().all(|c| c.is_ascii_lowercase()) {
            return Some(letter.into());
        }
    None
}

fn named_key(name: &str) -> Option<String> {
    for (key, aliases) in NAMED_KEYS {
        if *key == name || aliases.contains(&name) {
            return Some((*key).into());
        }
    }
    let n = name.strip_prefix('f')?.parse::<u32>().ok()?;
    (1..=20).contains(&n).then(|| name.into())
}

impl KeyTrigger {
    pub fn new(key: impl Into<String>, mods: Mods) -> Self {
        Self { key: key.into(), mods }
    }

    /// `cmd+shift+d`; None if it is not a key Titan knows. An uppercase
    /// letter is the letter with shift.
    pub fn parse(text: &str) -> Option<KeyTrigger> {
        let mut parts: Vec<&str> = text.trim().split('+').collect();
        // `cmd++`: the last key is plus itself.
        if parts.len() >= 2 && parts[parts.len() - 1].is_empty() && parts[parts.len() - 2].is_empty() {
            parts.truncate(parts.len() - 2);
            parts.push("+");
        }
        let last = parts.pop().filter(|l| !l.is_empty())?;
        let mut mods = Mods::NONE;
        for part in parts {
            match part.to_lowercase().as_str() {
                "shift" => mods.insert(Mods::SHIFT),
                "ctrl" | "control" => mods.insert(Mods::CONTROL),
                "alt" | "opt" | "option" => mods.insert(Mods::OPTION),
                "cmd" | "command" | "super" => mods.insert(Mods::COMMAND),
                _ => return None,
            }
        }
        let mut chars = last.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_uppercase() && c.is_alphabetic() {
                mods.insert(Mods::SHIFT);
            }
            return Some(KeyTrigger::new(last.to_lowercase(), mods));
        }
        let name = last.to_lowercase();
        if let Some(c) = character_name(&name) {
            return Some(KeyTrigger::new(c, mods));
        }
        named_key(&name).map(|key| KeyTrigger::new(key, mods))
    }

    /// `ctrl+a>c`: keys pressed one after another.
    pub fn parse_sequence(text: &str) -> Option<Vec<KeyTrigger>> {
        text.split('>').map(KeyTrigger::parse).collect()
    }

    /// As a Mac menu shows it: ⇧⌘D.
    pub fn symbol(&self) -> String {
        let mut text = String::new();
        if self.mods.contains(Mods::CONTROL) {
            text.push('⌃');
        }
        if self.mods.contains(Mods::OPTION) {
            text.push('⌥');
        }
        if self.mods.contains(Mods::SHIFT) {
            text.push('⇧');
        }
        if self.mods.contains(Mods::COMMAND) {
            text.push('⌘');
        }
        let glyph = match self.key.as_str() {
            "enter" => "↩",
            "tab" => "⇥",
            "escape" => "⎋",
            "space" => "Space",
            "backspace" => "⌫",
            "delete" => "⌦",
            "arrow_up" => "↑",
            "arrow_down" => "↓",
            "arrow_left" => "←",
            "arrow_right" => "→",
            "home" => "↖",
            "end" => "↘",
            "page_up" => "⇞",
            "page_down" => "⇟",
            "-" => "−",
            _ => "",
        };
        if glyph.is_empty() {
            text.push_str(&self.key.to_uppercase());
        } else {
            text.push_str(glyph);
        }
        text
    }

    pub fn describe(sequence: &[KeyTrigger]) -> String {
        sequence.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(">")
    }

    pub fn symbols(sequence: &[KeyTrigger]) -> String {
        sequence.iter().map(|t| t.symbol()).collect::<Vec<_>>().join(" ")
    }
}

/// As it would be written in the config: `ctrl+shift+cmd+d`.
impl fmt::Display for KeyTrigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (m, name) in [(Mods::CONTROL, "ctrl"), (Mods::OPTION, "alt"), (Mods::SHIFT, "shift"), (Mods::COMMAND, "cmd")] {
            if self.mods.contains(m) {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(if self.key == "+" { "plus" } else { &self.key })
    }
}

/// US-layout characters typed with shift, and the key under them.
const SHIFTED: &[(char, char)] = &[
    ('~', '`'), ('!', '1'), ('@', '2'), ('#', '3'), ('$', '4'), ('%', '5'), ('^', '6'), ('&', '7'),
    ('*', '8'), ('(', '9'), (')', '0'), ('_', '-'), ('+', '='), ('{', '['), ('}', ']'), ('|', '\\'),
    (':', ';'), ('"', '\''), ('<', ','), ('>', '.'), ('?', '/'),
];

/// What a key press could have been written as in the config, from a GPUI
/// keystroke's key name and modifiers: the key without shift
/// (`cmd+shift+]`), and the character shift gives (`cmd+}`, `cmd+plus`).
/// GPUI reports a shifted symbol as that symbol with shift dropped
/// (`cmd-}`), so the unshifted form comes from the US layout.
pub fn triggers_for(key: &str, control: bool, alt: bool, shift: bool, command: bool) -> Vec<KeyTrigger> {
    let mut mods = Mods::NONE;
    for (on, m) in [(control, Mods::CONTROL), (alt, Mods::OPTION), (shift, Mods::SHIFT), (command, Mods::COMMAND)] {
        if on {
            mods.insert(m);
        }
    }
    let named = match key {
        "up" => Some("arrow_up"),
        "down" => Some("arrow_down"),
        "left" => Some("arrow_left"),
        "right" => Some("arrow_right"),
        "pageup" => Some("page_up"),
        "pagedown" => Some("page_down"),
        "enter" | "tab" | "escape" | "space" | "backspace" | "delete" | "home" | "end" => Some(key),
        _ if key.len() > 1 && named_key(key).is_some() => Some(key),
        _ => None,
    };
    if let Some(named) = named {
        return vec![KeyTrigger::new(named, mods)];
    }
    let mut chars = key.chars();
    let Some(c) = chars.next().filter(|_| chars.next().is_none()) else { return Vec::new() };
    if let Some(&(_, base)) = SHIFTED.iter().find(|(s, _)| *s == c) {
        // Shift already dropped by GPUI: the key under it, with shift; then
        // the character itself, without.
        return vec![KeyTrigger::new(base, mods | Mods::SHIFT), KeyTrigger::new(c, mods.without(Mods::SHIFT))];
    }
    if c.is_uppercase() {
        return vec![KeyTrigger::new(c.to_lowercase().to_string(), mods | Mods::SHIFT)];
    }
    let mut result = vec![KeyTrigger::new(c.to_string(), mods)];
    // Shift with a key under a symbol, reported unshifted: the symbol too.
    if shift
        && let Some(&(s, _)) = SHIFTED.iter().find(|(_, b)| *b == c) {
            result.push(KeyTrigger::new(s, mods.without(Mods::SHIFT)));
        }
    result
}

/// Something a key can do: an action's name and, for some, an argument
/// (`new_split:right`, `goto_tab:3`, `send_text:\x0c`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyAction {
    pub name: String,
    pub argument: Option<String>,
}

impl KeyAction {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), argument: None }
    }
    pub fn with(name: &str, argument: &str) -> Self {
        Self { name: name.into(), argument: Some(argument.into()) }
    }
}

impl fmt::Display for KeyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.argument {
            Some(a) => write!(f, "{}:{a}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// A command Titan's menus, palette and key bindings share.
pub struct Command {
    pub name: &'static str,
    pub argument: Option<&'static str>,
    pub title: &'static str,
    pub default_key: Option<&'static str>,
    /// SF Symbol name in Swift Titan, for the palette row.
    pub icon: Option<&'static str>,
    /// Matched as well as the title in the palette.
    pub keywords: &'static [&'static str],
    /// Offered in the palette, not only in the menus.
    pub in_palette: bool,
}

impl Command {
    pub fn action(&self) -> KeyAction {
        KeyAction { name: self.name.into(), argument: self.argument.map(Into::into) }
    }
}

const fn cmd(
    name: &'static str,
    argument: Option<&'static str>,
    title: &'static str,
    key: Option<&'static str>,
    icon: Option<&'static str>,
    keywords: &'static [&'static str],
    in_palette: bool,
) -> Command {
    Command { name, argument, title, default_key: key, icon, keywords, in_palette }
}

/// Every command, with its title and default key, in Swift Titan's order.
pub static COMMANDS: &[Command] = &[
    cmd("new_claude_session", None, "New Claude Session", Some("cmd+n"), Some("sparkle"), &[], true),
    cmd("new_lean_claude_session", None, "New Lean Claude Session", None, Some("sparkle"),
        &["lean", "small", "light", "minimal", "few tools", "short prompt", "local"], true),
    cmd("new_full_claude_session", None, "New Full Claude Session", None, Some("sparkle"),
        &["full", "all tools", "claude code", "default prompt"], true),
    cmd("new_claude_session_worktree", None, "New Claude Session on Branch…", Some("cmd+shift+n"), Some("arrow.triangle.branch"),
        &["git", "branch", "worktree", "parallel", "isolated", "checkout"], true),
    cmd("new_claude_session_in_folder", None, "New Claude Session in Folder…", Some("cmd+o"), Some("folder"),
        &["open", "project", "directory", "choose", "pick"], true),
    cmd("new_project", None, "New Project…", Some("cmd+shift+o"), Some("folder.badge.plus"),
        &["clone", "repository", "repo", "git", "github", "bitbucket", "open", "folder"], true),
    cmd("show_sessions", None, "Sessions…", Some("cmd+k"), Some("square.stack"),
        &["switch", "change", "list", "resume", "open", "go to", "jump"], true),
    cmd("new_tab", None, "New Tab", Some("cmd+t"), Some("plus.square.on.square"), &["terminal", "shell", "window"], true),
    cmd("new_shell", None, "New Shell", None, Some("chevron.left.forwardslash.chevron.right"), &["terminal", "zsh"], true),
    cmd("new_browser", None, "New Browser", Some("cmd+shift+b"), Some("globe"), &["web", "url", "localhost", "safari"], true),
    cmd("open_location", None, "Open Location…", Some("cmd+l"), Some("globe"), &["address", "url"], false),
    cmd("toggle_web_inspector", None, "Web Inspector", Some("cmd+shift+i"), Some("wrench.and.screwdriver"),
        &["devtools", "developer", "tools", "console", "network", "browser", "inspect"], true),
    cmd("open_settings", None, "Settings…", Some("cmd+,"), Some("gearshape"),
        &["preferences", "config", "theme", "font", "recipes", "profile"], true),
    cmd("check_for_updates", None, "Check for Updates…", None, Some("arrow.down.circle"),
        &["update", "upgrade", "version", "release", "new"], true),
    cmd("open_help", None, "Titan Help", Some("cmd+shift+/"), Some("questionmark.circle"),
        &["help", "docs", "documentation", "website", "manual"], true),
    // Puck's key in Amp. In a shell ⌃/ is ^_ (undo in zsh's emacs keys),
    // given up here as Puck gives it up.
    cmd("toggle_benji", None, "Benji", Some("ctrl+/"), Some("sparkles"),
        &["assistant", "puck", "agents", "orchestrate", "dispatch", "sessions", "ask"], true),
    cmd("show_shortcuts", None, "Keyboard Shortcuts", Some("cmd+/"), Some("keyboard"),
        &["keys", "keycaps", "cheat sheet", "hotkeys", "keybind", "list"], true),
    cmd("show_welcome", None, "Welcome to Titan", None, Some("infinity"),
        &["onboarding", "tour", "intro", "getting started", "help"], true),
    cmd("open_config", None, "Open Config File…", Some("cmd+alt+,"), Some("doc.text"), &["settings", "preferences"], true),
    cmd("close_pane", None, "Close Pane", Some("cmd+w"), Some("xmark.square"), &[], true),
    cmd("close_tab", None, "Close Tab", Some("cmd+alt+w"), Some("xmark.rectangle"), &["window"], true),
    cmd("close_window", None, "Close Window", Some("cmd+shift+w"), None, &[], false),
    cmd("toggle_command_palette", None, "Command Palette…", Some("cmd+p"), None, &[], false),
    cmd("toggle_tab_overview", None, "Show All Tabs", Some("cmd+e"), Some("square.grid.2x2"),
        &["tiles", "overview", "tabs", "switch"], true),
    cmd("goto_waiting_session", None, "Go to Waiting Session", Some("cmd+j"), Some("bell.badge"),
        &["blocked", "permission", "attention", "next", "claude", "jump"], true),
    cmd("show_inbox", None, "Inbox…", Some("cmd+shift+j"), Some("tray"),
        &["approvals", "approve", "permission", "allow", "deny", "questions", "waiting", "needs you", "blocked"], true),
    cmd("show_running", None, "Running in Background…", None, Some("gearshape.2"),
        &["processes", "jobs", "servers", "ports", "detached", "stop", "kill"], true),
    cmd("show_clean_up", None, "Clean Up…", None, Some("trash"),
        &["worktrees", "disk", "space", "target", "build", "delete", "remove", "merged", "old"], true),
    cmd("show_workflows", None, "Workflows and Agents", None, Some("person.2"),
        &["subagents", "background", "runs", "phases", "progress", "claude", "pane"], true),
    // The person's own: refused to every remote caller (workspace/remote.rs).
    cmd("toggle_agent_use", None, "Let Agents Use This Pane", None, Some("hand.raised"),
        &["grant", "claude", "agent", "remote", "access", "titan do"], true),
    cmd("toggle_agent_read", None, "Let Agents Read This Pane", None, Some("eye"),
        &["grant", "claude", "agent", "remote", "access", "read_pane"], true),
    cmd("show_remote_log", None, "Remote Control Log", None, Some("list.bullet.rectangle"),
        &["titan do", "agents", "claude", "access", "history"], true),
    cmd("new_split", Some("right"), "Split Right", Some("cmd+d"), Some("rectangle.split.2x1"), &["vertical", "side"], true),
    cmd("new_split", Some("down"), "Split Down", Some("cmd+shift+d"), Some("rectangle.split.1x2"), &["horizontal", "below"], true),
    // The port's own: a Claude session beside the focused pane.
    cmd("new_claude_split", Some("right"), "New Claude Split Right", Some("cmd+alt+d"), Some("sparkle"), &["claude", "session", "side", "vertical"], true),
    cmd("new_claude_split", Some("down"), "New Claude Split Down", Some("cmd+alt+shift+d"), Some("sparkle"), &["claude", "session", "below", "horizontal"], true),
    // The port's own: Swift flips these from its palette and Settings,
    // writing the config; here they are actions too, for keys and `titan do`.
    cmd("toggle_tab_position", None, "Tabs Across the Top or Down the Left", None, Some("sidebar.left"),
        &["vertical", "horizontal", "sidebar", "tab position", "left", "top"], false),
    cmd("toggle_sidebar_projects", None, "Group Tabs by Project", None, Some("folder"),
        &["sidebar", "projects", "groups", "folders"], false),
    cmd("toggle_sidebar_status", None, "Sidebar Status Card", None, Some("info.circle"),
        &["sidebar", "branch", "worktree", "status"], false),
    cmd("float_pane", None, "Float Pane", None, Some("pip.enter"),
        &["picture in picture", "pip", "always on top", "detach", "window", "pop out"], true),
    cmd("toggle_split_zoom", None, "Expand or Collapse Pane", Some("cmd+shift+enter"), Some("arrow.up.left.and.arrow.down.right"),
        &["zoom", "maximize", "full"], true),
    cmd("goto_split", Some("next"), "Next Pane", Some("cmd+]"), Some("arrow.right.square"), &[], true),
    cmd("goto_split", Some("previous"), "Previous Pane", Some("cmd+["), Some("arrow.left.square"), &[], true),
    // The port's own: by where the panes are. No key of their own, but
    // `vim-keys` gives them ctrl+h/j/k/l.
    cmd("goto_split", Some("left"), "Pane Left", None, Some("arrow.left.square"), &["focus", "west"], true),
    cmd("goto_split", Some("right"), "Pane Right", None, Some("arrow.right.square"), &["focus", "east"], true),
    cmd("goto_split", Some("up"), "Pane Above", None, Some("arrow.up.square"), &["focus", "north", "up"], true),
    cmd("goto_split", Some("down"), "Pane Below", None, Some("arrow.down.square"), &["focus", "south", "down"], true),
    cmd("next_tab", None, "Next Tab", Some("cmd+shift+]"), Some("arrow.right.to.line"), &[], true),
    cmd("previous_tab", None, "Previous Tab", Some("cmd+shift+["), Some("arrow.left.to.line"), &[], true),
    cmd("goto_tab", Some("1"), "Tab 1", Some("cmd+1"), None, &[], false),
    cmd("goto_tab", Some("2"), "Tab 2", Some("cmd+2"), None, &[], false),
    cmd("goto_tab", Some("3"), "Tab 3", Some("cmd+3"), None, &[], false),
    cmd("goto_tab", Some("4"), "Tab 4", Some("cmd+4"), None, &[], false),
    cmd("goto_tab", Some("5"), "Tab 5", Some("cmd+5"), None, &[], false),
    cmd("goto_tab", Some("6"), "Tab 6", Some("cmd+6"), None, &[], false),
    cmd("goto_tab", Some("7"), "Tab 7", Some("cmd+7"), None, &[], false),
    cmd("goto_tab", Some("8"), "Tab 8", Some("cmd+8"), None, &[], false),
    cmd("last_tab", None, "Last Tab", Some("cmd+9"), None, &[], false),
    cmd("increase_font_size", None, "Bigger Text", Some("cmd+="), Some("plus.magnifyingglass"), &[], false),
    cmd("decrease_font_size", None, "Smaller Text", Some("cmd+-"), Some("minus.magnifyingglass"), &[], false),
    cmd("reset_font_size", None, "Default Text Size", Some("cmd+0"), Some("1.magnifyingglass"), &[], false),
    // Its key is the right Option key, which no binding can name
    // (`dictation-key`). Held, it listens until let go; tapped, until pressed again
    // (workspace/dictation.rs). The person's own, like the grants above.
    cmd("dictate", None, "Dictate", None, Some("mic"),
        &["voice", "speech to text", "microphone", "talk", "speak", "transcribe", "whisper"], true),
    cmd("start_search", None, "Find…", Some("cmd+f"), Some("magnifyingglass"), &["search"], true),
    cmd("navigate_search", Some("next"), "Find Next", Some("cmd+g"), None, &[], false),
    cmd("navigate_search", Some("previous"), "Find Previous", Some("cmd+shift+g"), None, &[], false),
];

pub fn command(action: &KeyAction) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == action.name && c.argument == action.argument.as_deref())
}

/// What an action's argument may be.
#[derive(Clone, Debug, PartialEq)]
pub enum Argument {
    None,
    Choice(Vec<&'static str>),
    /// A tab's number, from 1.
    TabNumber,
    /// Points to change the text size by; 1 when left out.
    Step,
    /// Text with Ghostty's escapes (\x0c, \n, \e, \u{2603}).
    Text,
}

/// What an action's argument takes; None for a name Titan doesn't know.
pub fn argument(name: &str) -> Option<Argument> {
    match name {
        "goto_tab" => return Some(Argument::TabNumber),
        "increase_font_size" | "decrease_font_size" => return Some(Argument::Step),
        "send_text" => return Some(Argument::Text),
        // Swallow the key: neither Titan nor the program gets it.
        "ignore" => return Some(Argument::None),
        _ => {}
    }
    let mut found = false;
    let mut options = Vec::new();
    for c in COMMANDS.iter().filter(|c| c.name == name) {
        found = true;
        if let Some(a) = c.argument {
            options.push(a);
        }
    }
    found.then_some(if options.is_empty() { Argument::None } else { Argument::Choice(options) })
}

/// What `titan do` calls each action's argument: `new_split direction=down`.
pub fn argument_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "new_split" | "new_claude_split" | "goto_split" | "navigate_search" => "direction",
        "goto_tab" => "number",
        "increase_font_size" | "decrease_font_size" => "points",
        "send_text" => "text",
        _ => return None,
    })
}

/// Every action name a key can be bound to, sorted (as `titan actions`).
pub fn action_names() -> Vec<&'static str> {
    let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).chain(["send_text", "ignore"]).collect();
    names.sort();
    names.dedup();
    names
}

/// The arguments an action takes, as `titan do` writes them:
/// `direction=right|down`, `[points=N]`, or "" for none.
pub fn usage(name: &str) -> String {
    let Some(kind) = argument(name) else { return String::new() };
    let key = argument_name(name).unwrap_or("value");
    match kind {
        Argument::None => String::new(),
        Argument::Choice(options) => format!("{key}={}", options.join("|")),
        Argument::TabNumber => format!("{key}=N"),
        Argument::Step => format!("[{key}=N]"),
        Argument::Text => format!("{key}=TEXT"),
    }
}

/// Ghostty's names for what Titan calls otherwise.
pub fn alias(name: &str) -> &str {
    match name {
        "close_surface" => "close_pane",
        "text" => "send_text",
        other => other,
    }
}

/// `name:argument` checked against what the action takes; the words for
/// what is wrong otherwise. `Ok(None)` is `unbind`.
pub fn parse_action(text: &str) -> Result<Option<KeyAction>, String> {
    let (name, raw) = match text.split_once(':') {
        Some((n, r)) => (n, Some(r)),
        None => (text, None),
    };
    let name = name.trim().to_lowercase();
    let name = alias(&name).to_string();
    if name == "unbind" {
        return match raw {
            None => Ok(None),
            Some(_) => Err("unbind takes nothing after it".into()),
        };
    }
    let Some(kind) = argument(&name) else {
        let shown = if name.is_empty() { format!("\"{text}\"") } else { name };
        return Err(format!("{shown} isn't an action Titan knows"));
    };
    let argument = raw.map(|r| r.trim().to_lowercase());
    match kind {
        Argument::None => match raw {
            None => Ok(Some(KeyAction::new(&name))),
            Some(raw) => Err(format!("{name} takes nothing after it, not \":{raw}\"")),
        },
        Argument::Choice(options) => match argument {
            Some(a) if options.contains(&a.as_str()) => Ok(Some(KeyAction::with(&name, &a))),
            other => Err(format!(
                "{name} takes {}, like {name}:{}{}",
                options.join(" or "),
                options[0],
                other.map(|a| format!(", not \"{a}\"")).unwrap_or_default()
            )),
        },
        Argument::TabNumber => match argument.as_deref().and_then(|a| a.parse::<i64>().ok()) {
            Some(n) if n >= 1 => Ok(Some(KeyAction::with(&name, &n.to_string()))),
            _ => Err("goto_tab takes a tab number, like goto_tab:3".into()),
        },
        Argument::Step => {
            let Some(a) = argument else { return Ok(Some(KeyAction::new(&name))) };
            match a.parse::<f64>() {
                Ok(points) if points > 0. && points <= 20. => {
                    // One point is what it does anyway.
                    if points == 1. {
                        Ok(Some(KeyAction::new(&name)))
                    } else {
                        Ok(Some(KeyAction::with(&name, &format_points(points))))
                    }
                }
                _ => Err(format!("{name} takes a number of points, like {name}:2, not \"{a}\"")),
            }
        }
        Argument::Text => {
            let Some(raw) = raw.filter(|r| !r.is_empty()) else {
                return Err("send_text needs the text to send, like send_text:\\x0c".into());
            };
            if unescape(raw).is_none() {
                return Err(format!(
                    "send_text has an escape Titan can't read in \"{raw}\"; use \\n, \\r, \\t, \\e, \\\\, \\xHH or \\u{{HHHH}}"
                ));
            }
            Ok(Some(KeyAction::with(&name, raw)))
        }
    }
}

/// `%g`: 2 not 2.0, 1.5 as is.
fn format_points(points: f64) -> String {
    if points.fract() == 0. { format!("{}", points as i64) } else { format!("{points}") }
}

/// An action as `titan do` gives it: its name and key=value arguments, or
/// Ghostty's `new_split:down`. The words for what is wrong otherwise,
/// naming what the action takes.
pub fn action(name: &str, given: &BTreeMap<String, String>) -> Result<KeyAction, String> {
    if name.contains(':') {
        if !given.is_empty() {
            return Err(format!("give the argument once: {name}, or its name=value form"));
        }
        return match parse_action(name)? {
            Some(action) => Ok(action),
            None => Err("unbind is for key bindings, not titan do".into()),
        };
    }
    let lower = name.to_lowercase();
    let canonical = alias(&lower).to_string();
    if argument(&canonical).is_none() || canonical == "ignore" {
        return Err(format!("{name} isn't an action Titan knows; titan actions lists them"));
    }
    let takes = usage(&canonical);
    let says = if takes.is_empty() { format!("{canonical} takes no arguments") } else { format!("{canonical} takes {takes}") };
    let key = argument_name(&canonical);
    if let Some(extra) = given.keys().find(|k| Some(k.as_str()) != key) {
        return Err(format!("{extra}= isn't an argument of {canonical}; {says}"));
    }
    let value = key.and_then(|k| given.get(k));
    let text = match value {
        Some(v) => format!("{canonical}:{v}"),
        None => canonical.clone(),
    };
    match parse_action(&text) {
        Ok(Some(action)) => Ok(action),
        Ok(None) => Err("unbind is for key bindings, not titan do".into()),
        Err(problem) => {
            let (Some(key), Some(value)) = (key, value) else { return Err(format!("{canonical} needs {takes}")) };
            if argument(&canonical) == Some(Argument::Text) {
                return Err(problem);
            }
            Err(format!("{says}, not {key}={value}"))
        }
    }
}

/// send_text's text with its escapes turned into the characters they stand
/// for, as in Ghostty (Zig's string escapes, plus \e).
pub fn unescape(text: &str) -> Option<String> {
    let mut result = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c != '\\' {
            result.push(c);
            continue;
        }
        let e = *chars.get(i)?;
        i += 1;
        match e {
            'n' => result.push('\n'),
            'r' => result.push('\r'),
            't' => result.push('\t'),
            'e' => result.push('\u{1b}'),
            '\\' | '\'' | '"' => result.push(e),
            'x' => {
                let hex: String = chars.get(i..i + 2)?.iter().collect();
                let value = u8::from_str_radix(&hex, 16).ok()?;
                i += 2;
                result.push(value as char);
            }
            'u' => {
                if chars.get(i) != Some(&'{') {
                    return None;
                }
                let close = chars[i..].iter().position(|&c| c == '}')? + i;
                let hex: String = chars[i + 1..close].iter().collect();
                result.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                i = close + 1;
            }
            _ => return None,
        }
    }
    Some(result)
}

/// Vim's keys for the four directions, with ctrl under `vim-keys`.
const VIM_MOVES: [(&str, &str); 4] = [("h", "left"), ("j", "down"), ("k", "up"), ("l", "right")];

/// One key (or sequence of keys) and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyBinding {
    pub sequence: Vec<KeyTrigger>,
    pub action: KeyAction,
    /// The config line it came from; None for Titan's default.
    pub line: Option<usize>,
}

/// The keys in effect: Titan's defaults, then the config's `keybind` lines
/// in order, a later line replacing what an earlier one bound to its key.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyBindings {
    /// Oldest first, so the last for an action is the one to show.
    pub all: Vec<KeyBinding>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self::defaults()
    }
}

impl KeyBindings {
    pub fn defaults() -> Self {
        let all = COMMANDS
            .iter()
            .filter_map(|c| {
                let trigger = KeyTrigger::parse(c.default_key?)?;
                Some(KeyBinding { sequence: vec![trigger], action: c.action(), line: None })
            })
            .collect();
        Self { all }
    }

    /// The defaults, with `vim-keys` on or off: ctrl+h/j/k/l between the
    /// panes. Defaults like the others, so any `keybind` line wins over them.
    pub fn defaults_for(vim: bool) -> Self {
        let mut bindings = Self::defaults();
        if vim {
            for (key, direction) in VIM_MOVES {
                bindings.bind(vec![KeyTrigger::new(key, Mods::CONTROL)], Some(KeyAction::with("goto_split", direction)), None);
            }
        }
        bindings
    }

    /// The direction a press moves in by `vim-keys` alone, not by a
    /// `keybind` line: only these keys are left to Neovim and fzf.
    pub fn vim_move(&self, candidates: &[KeyTrigger]) -> Option<&'static str> {
        VIM_MOVES.into_iter().map(|(_, direction)| direction).find(|direction| {
            let action = KeyAction::with("goto_split", direction);
            self.all.iter().any(|b| b.line.is_none() && b.action == action && b.sequence.len() == 1 && candidates.contains(&b.sequence[0]))
        })
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }

    /// Bind `sequence` to `action` (None: unbind it). A sequence that starts
    /// with this one, or that this one starts with, is dropped, as keys
    /// cannot both act and wait for the next key. Returns what was dropped.
    pub fn bind(&mut self, sequence: Vec<KeyTrigger>, action: Option<KeyAction>, line: Option<usize>) -> Vec<KeyBinding> {
        let (dropped, kept): (Vec<_>, Vec<_>) = self.all.drain(..).partition(|b| overlaps(&b.sequence, &sequence));
        self.all = kept;
        if let Some(action) = action {
            self.all.push(KeyBinding { sequence, action, line });
        }
        dropped
    }

    pub fn action_for(&self, sequence: &[KeyTrigger]) -> Option<&KeyAction> {
        self.all.iter().find(|b| b.sequence == sequence).map(|b| &b.action)
    }

    /// Whether a longer binding starts with these keys: wait for the next.
    pub fn is_prefix(&self, sequence: &[KeyTrigger]) -> bool {
        self.all.iter().any(|b| b.sequence.len() > sequence.len() && b.sequence[..sequence.len()] == *sequence)
    }

    /// The key a menu shows for `action`: the newest single key bound to it.
    pub fn trigger_for(&self, action: &KeyAction) -> Option<&KeyTrigger> {
        self.all.iter().rev().find(|b| b.action == *action && b.sequence.len() == 1).map(|b| &b.sequence[0])
    }

    /// What the palette shows for `action`: its menu key, else the newest
    /// sequence bound to it (⌃A C).
    pub fn symbol_for(&self, action: &KeyAction) -> Option<String> {
        if let Some(t) = self.trigger_for(action) {
            return Some(t.symbol());
        }
        self.all.iter().rev().find(|b| b.action == *action).map(|b| KeyTrigger::symbols(&b.sequence))
    }
}

/// The same keys, or one the start of the other.
pub fn overlaps(a: &[KeyTrigger], b: &[KeyTrigger]) -> bool {
    let n = a.len().min(b.len());
    a[..n] == b[..n]
}

/// What a `keybind` line's file bound so far, so two of its lines giving
/// one key different actions can be pointed out.
pub type FileBound = Vec<(Vec<KeyTrigger>, KeyAction, usize)>;

/// One `keybind` line: `cmd+d=new_split:right`, `cmd+shift+t=unbind`,
/// `ctrl+a>c=new_tab`, or `clear`. Problems are worded as Swift Titan's.
pub fn apply_keybind(value: &str, line: usize, bindings: &mut KeyBindings, file_bound: &mut FileBound, problems: &mut Vec<String>) {
    if value.eq_ignore_ascii_case("clear") {
        bindings.clear();
        file_bound.clear();
        return;
    }
    for prefix in ["global:", "all:", "unconsumed:", "performable:"] {
        if value.to_lowercase().starts_with(prefix) {
            problems.push(format!("line {line}: keybind prefixes like {prefix} aren't supported in Titan"));
            return;
        }
    }
    // The `=` between the keys and the action; one right after `+` or `>`,
    // or first, is the = key itself (`cmd+==increase_font_size`).
    let chars: Vec<char> = value.chars().collect();
    let Some(split) = (1..chars.len()).find(|&i| chars[i] == '=' && chars[i - 1] != '+' && chars[i - 1] != '>') else {
        problems.push(format!("line {line}: keybind needs a key and an action, like cmd+d=new_split:right, not \"{value}\""));
        return;
    };
    let keys: String = chars[..split].iter().collect::<String>().trim().to_string();
    let what: String = chars[split + 1..].iter().collect::<String>().trim().to_string();
    let Some(sequence) = KeyTrigger::parse_sequence(&keys) else {
        problems.push(format!(
            "line {line}: \"{keys}\" isn't a key Titan knows; write it as Ghostty does, like cmd+shift+t or ctrl+a>c"
        ));
        return;
    };
    let action = match parse_action(&what) {
        Ok(action) => action,
        Err(problem) => {
            problems.push(format!("line {line}: {problem}"));
            return;
        }
    };
    let mut i = 0;
    while i < file_bound.len() {
        if !overlaps(&file_bound[i].0, &sequence) {
            i += 1;
            continue;
        }
        let (bound, other, other_line) = file_bound.remove(i);
        // Unbinding, or binding it again to the same, contradicts nothing.
        let Some(action) = &action else { continue };
        if *action == other {
            continue;
        }
        let keys_text = KeyTrigger::describe(&sequence);
        if bound == sequence {
            problems.push(format!("line {line}: {keys_text} is bound to {other} on line {other_line} as well; this line wins"));
        } else {
            problems.push(format!(
                "line {line}: {keys_text} and {} on line {other_line} ({other}) start with the same key, so only one can work; this line wins",
                KeyTrigger::describe(&bound)
            ));
        }
    }
    bindings.bind(sequence.clone(), action.clone(), Some(line));
    if let Some(action) = action {
        file_bound.push((sequence, action, line));
    }
}

/// What a key press does under the bindings, sequences included
/// (`ctrl+a>c`). The workspace feeds it every key press before the panes
/// see it.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Not Titan's: the key goes where it would have.
    Pass,
    /// A key the menu shows (with ⌘): Swift's menu runs it, held or not.
    Menu(KeyAction),
    /// Taken: the start of a sequence, Escape, or a held key's repeat.
    Swallow,
    Perform(KeyAction),
}

#[derive(Default)]
pub struct KeySequencer {
    /// The keys of a sequence pressed so far; Escape lets go of them.
    pub pending: Vec<KeyTrigger>,
    /// The key that ended a sequence, while it is still held: its repeats
    /// are not presses.
    finished: Vec<KeyTrigger>,
}

impl KeySequencer {
    /// `candidates`: what the press could be written as ([`triggers_for`]).
    /// `is_repeat`: the key held down, not pressed again.
    pub fn press(&mut self, candidates: &[KeyTrigger], is_repeat: bool, is_escape: bool, bindings: &KeyBindings) -> Outcome {
        if is_repeat {
            // Holding a sequence's key a little long must not count as
            // pressing it again: ctrl+a held, with ctrl+a>ctrl+a bound, would
            // end the sequence and let the next key through.
            if let Some(last) = self.pending.last()
                && candidates.contains(last) {
                    return Outcome::Swallow;
                }
            if candidates.iter().any(|c| self.finished.contains(c)) {
                return Outcome::Swallow;
            }
        } else {
            self.finished.clear();
        }
        if !self.pending.is_empty() {
            if is_escape {
                self.pending.clear();
                return Outcome::Swallow;
            }
            let sequences: Vec<Vec<KeyTrigger>> = candidates
                .iter()
                .map(|c| {
                    let mut s = self.pending.clone();
                    s.push(c.clone());
                    s
                })
                .collect();
            if let Some((sequence, action)) = sequences.iter().find_map(|s| bindings.action_for(s).map(|a| (s, a.clone()))) {
                self.finished = vec![sequence.last().unwrap().clone()];
                self.pending.clear();
                return Outcome::Perform(action);
            }
            if let Some(longer) = sequences.into_iter().find(|s| bindings.is_prefix(s)) {
                self.pending = longer;
                return Outcome::Swallow;
            }
            // Not one of the sequence's keys: it goes where it would have.
            self.pending.clear();
            return Outcome::Pass;
        }
        for trigger in candidates {
            let single = std::slice::from_ref(trigger);
            if let Some(action) = bindings.action_for(single) {
                let menu_shows_it = command(action).is_some() && bindings.trigger_for(action) == Some(trigger);
                if menu_shows_it && trigger.mods.contains(Mods::COMMAND) {
                    return Outcome::Menu(action.clone());
                }
                // A single key repeats on purpose (bigger text, held).
                return Outcome::Perform(action.clone());
            }
            if bindings.is_prefix(single) {
                // A held key that starts a sequence does not start it again.
                if is_repeat {
                    return Outcome::Swallow;
                }
                self.pending = vec![trigger.clone()];
                return Outcome::Swallow;
            }
        }
        Outcome::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Vec<KeyTrigger> {
        KeyTrigger::parse_sequence(text).unwrap()
    }
    fn t(text: &str) -> KeyTrigger {
        KeyTrigger::parse(text).unwrap()
    }

    /// `TitanConfig.apply` for `keybind` lines only.
    fn apply(text: &str) -> (KeyBindings, Vec<String>) {
        let mut bindings = KeyBindings::defaults_for(crate::config::vim_keys(text));
        let mut problems = Vec::new();
        let mut bound = FileBound::new();
        for entry in crate::config::entries(text) {
            if entry.key == "keybind" {
                apply_keybind(&entry.value, entry.line, &mut bindings, &mut bound, &mut problems);
            }
        }
        (bindings, problems)
    }

    #[test]
    fn defaults() {
        let d = KeyBindings::defaults();
        assert_eq!(d.all.len(), COMMANDS.iter().filter(|c| c.default_key.is_some()).count(), "every default key parses");
        let mut seqs: Vec<_> = d.all.iter().map(|b| b.sequence.clone()).collect();
        seqs.sort();
        seqs.dedup();
        assert_eq!(seqs.len(), d.all.len(), "no two defaults share a key");
    }

    #[test]
    fn ghostty_spellings() {
        assert_eq!(KeyTrigger::parse("super+Shift+bracket_right"), KeyTrigger::parse("cmd+shift+]"));
        assert_eq!(KeyTrigger::parse("cmd+D"), KeyTrigger::parse("cmd+shift+d"));
        assert_eq!(KeyTrigger::parse("ctrl+return"), Some(KeyTrigger::new("enter", Mods::CONTROL)));
        assert_eq!(KeyTrigger::parse("cmd+equal"), KeyTrigger::parse("cmd+="));
        assert_eq!(KeyTrigger::parse("cmd++"), KeyTrigger::parse("cmd+plus"));
        assert_eq!(t("cmd+shift+d").symbol(), "⇧⌘D");
        assert_eq!(t("ctrl+alt+enter").symbol(), "⌃⌥↩");
        assert_eq!(t("cmd+shift+d").to_string(), "shift+cmd+d");
        assert_eq!(t("cmd++").to_string(), "cmd+plus");
        assert!(KeyTrigger::parse("cmd+hyper+d").is_none());
    }

    #[test]
    fn keybind_lines() {
        let (kb, problems) = apply(
            "keybind = cmd+d=new_split:down\n\
             keybind = cmd+shift+t=unbind\n\
             keybind = cmd+k=send_text:\\x0c\n\
             keybind = ctrl+a>c=new_tab\n\
             keybind = ctrl+a>s=new_shell\n\
             keybind = cmd+==increase_font_size:2\n\
             keybind = cmd+shift+w=close_surface\n",
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(kb.action_for(&key("cmd+d")), Some(&KeyAction::with("new_split", "down")));
        assert_eq!(kb.trigger_for(&KeyAction::with("new_split", "down")), Some(&t("cmd+d")));
        assert_eq!(kb.trigger_for(&KeyAction::with("new_split", "right")), None);
        assert_eq!(kb.action_for(&key("cmd+shift+d")), Some(&KeyAction::with("new_split", "down")));
        assert_eq!(kb.action_for(&key("cmd+t")), Some(&KeyAction::new("new_tab")));
        assert_eq!(kb.action_for(&key("cmd+shift+t")), None);
        assert_eq!(kb.action_for(&key("cmd+k")), Some(&KeyAction::with("send_text", "\\x0c")));
        assert_eq!(unescape("\\x0c").as_deref(), Some("\u{0c}"));
        assert_eq!(unescape("ls\\n\\e[A\\u{2603}").as_deref(), Some("ls\n\u{1b}[A\u{2603}"));
        assert_eq!(kb.action_for(&key("ctrl+a>c")), Some(&KeyAction::new("new_tab")));
        assert!(kb.is_prefix(&key("ctrl+a")));
        assert_eq!(kb.action_for(&key("cmd+=")), Some(&KeyAction::with("increase_font_size", "2")));
        assert_eq!(kb.action_for(&key("cmd+shift+w")), Some(&KeyAction::new("close_pane")));
        assert_eq!(kb.symbol_for(&KeyAction::new("new_tab")).as_deref(), Some("⌘T"));
        assert_eq!(kb.symbol_for(&KeyAction::new("new_shell")).as_deref(), Some("⌃A S"));
        assert_eq!(kb.all.iter().find(|b| b.sequence == key("cmd+d")).unwrap().line, Some(1));
        assert_eq!(kb.all.iter().find(|b| b.sequence == key("cmd+t")).unwrap().line, None);

        let (cleared, problems) = apply("keybind = clear\nkeybind = cmd+p=toggle_command_palette");
        assert!(cleared.all.len() == 1 && problems.is_empty());
    }

    #[test]
    fn keybind_problems() {
        let (kb, problems) = apply(
            "keybind = cmd+d=new_spilt:right\n\
             keybind = cmd+hyper+d=new_tab\n\
             keybind = cmd+d=new_split:left\n\
             keybind = cmd+1=goto_tab:first\n\
             keybind = cmd+k=send_text\n\
             keybind = cmd+k=send_text:\\q\n\
             keybind = cmd+0=reset_font_size:3\n\
             keybind = cmd+e=new_tab\n\
             keybind = cmd+e=new_shell\n\
             keybind = ctrl+a=new_tab\n\
             keybind = ctrl+a>c=new_shell\n\
             keybind = global:cmd+d=new_tab\n\
             keybind = cmd+d\n\
             keybind = cmd+e=new_shell\n\
             keybind = cmd+e=unbind\n",
        );
        let reported = |line: usize, words: &str| problems.iter().any(|p| p.starts_with(&format!("line {line}:")) && p.contains(words));
        assert!(reported(1, "new_spilt isn't an action"), "{problems:?}");
        assert!(reported(2, "isn't a key Titan knows"));
        assert!(reported(3, "right or down") && reported(4, "tab number") && reported(5, "needs the text"));
        assert!(reported(6, "escape") && reported(7, "takes nothing"));
        assert!(reported(9, "cmd+e is bound to new_tab on line 8 as well"));
        assert!(reported(11, "start with the same key"));
        assert!(reported(12, "global:") && reported(13, "needs a key and an action"));
        assert!(!problems.iter().any(|p| p.starts_with("line 14:") || p.starts_with("line 15:")));
        assert_eq!(problems.len(), 11, "{problems:?}");
        assert_eq!(kb.action_for(&key("cmd+1")), Some(&KeyAction::with("goto_tab", "1")));
    }

    #[test]
    fn sequencer() {
        let (sb, _) = apply(
            "keybind = ctrl+a>c=new_tab\n\
             keybind = ctrl+a>ctrl+a=send_text:\\x01\n\
             keybind = ctrl+t=new_shell\n",
        );
        let presses = |steps: &[(&str, bool)]| -> Vec<Outcome> {
            let mut s = KeySequencer::default();
            steps
                .iter()
                .map(|(text, held)| {
                    let candidates = if *text == "escape" { vec![KeyTrigger::new("escape", Mods::NONE)] } else { key(text) };
                    s.press(&candidates, *held, *text == "escape", &sb)
                })
                .collect()
        };
        let new_tab = Outcome::Perform(KeyAction::new("new_tab"));
        use Outcome::*;
        assert_eq!(presses(&[("ctrl+a", false), ("c", false)]), [Swallow, new_tab.clone()]);
        assert_eq!(
            presses(&[("ctrl+a", false), ("ctrl+a", true), ("ctrl+a", true), ("c", false)]),
            [Swallow, Swallow, Swallow, new_tab.clone()]
        );
        assert_eq!(presses(&[("ctrl+a", false), ("ctrl+a", false)]), [Swallow, Perform(KeyAction::with("send_text", "\\x01"))]);
        assert_eq!(presses(&[("ctrl+a", false), ("escape", false), ("ctrl+a", true), ("c", false)]), [Swallow, Swallow, Swallow, Pass]);
        assert_eq!(presses(&[("ctrl+a", false), ("c", false), ("c", true), ("c", false)]), [Swallow, new_tab, Swallow, Pass]);
        let shell = Perform(KeyAction::new("new_shell"));
        assert_eq!(presses(&[("ctrl+t", false), ("ctrl+t", true)]), [shell.clone(), shell]);
        let bigger = Menu(KeyAction::new("increase_font_size"));
        assert_eq!(presses(&[("cmd+=", false), ("cmd+=", true)]), [bigger.clone(), bigger]);
    }

    #[test]
    fn gpui_keystrokes() {
        // GPUI reports cmd+shift+] as cmd-} with shift dropped.
        assert_eq!(triggers_for("}", false, false, false, true), vec![t("cmd+shift+]"), t("cmd+}")]);
        assert_eq!(triggers_for("d", false, false, true, true), vec![t("cmd+shift+d")]);
        assert_eq!(triggers_for("enter", false, false, true, true), vec![t("cmd+shift+enter")]);
        assert_eq!(triggers_for("up", true, false, false, false), vec![t("ctrl+arrow_up")]);
        assert_eq!(triggers_for("?", false, false, false, true), vec![t("cmd+shift+/"), t("cmd+?")]);
        assert_eq!(triggers_for("/", true, false, false, false), vec![t("ctrl+/")]);
        // As `Keystroke::parse("cmd-shift-]")` gives it, in scripts.
        assert_eq!(triggers_for("]", false, false, true, true), vec![t("cmd+shift+]"), t("cmd+}")]);
        let kb = KeyBindings::defaults();
        let next = triggers_for("}", false, false, false, true);
        assert_eq!(KeySequencer::default().press(&next, false, false, &kb), Outcome::Menu(KeyAction::new("next_tab")));
    }

    #[test]
    fn titan_do() {
        let args = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let none = BTreeMap::new();
        assert_eq!(action("new_split", &args(&[("direction", "down")])), Ok(KeyAction::with("new_split", "down")));
        assert_eq!(action("goto_tab", &args(&[("number", "3")])), Ok(KeyAction::with("goto_tab", "3")));
        assert_eq!(action("send_text", &args(&[("text", "ls\\n")])), Ok(KeyAction::with("send_text", "ls\\n")));
        assert_eq!(action("new_tab", &none), Ok(KeyAction::new("new_tab")));
        assert_eq!(action("new_split:down", &none), Ok(KeyAction::with("new_split", "down")));
        assert_eq!(action("close_surface", &none), Ok(KeyAction::new("close_pane")));
        assert_eq!(action("new_split", &none), Err("new_split needs direction=right|down".into()));
        assert_eq!(
            action("new_split", &args(&[("direction", "left")])),
            Err("new_split takes direction=right|down, not direction=left".into())
        );
        assert_eq!(action("goto_tab", &args(&[("number", "x")])), Err("goto_tab takes number=N, not number=x".into()));
        assert_eq!(
            action("new_tab", &args(&[("direction", "down")])),
            Err("direction= isn't an argument of new_tab; new_tab takes no arguments".into())
        );
        assert!(action("new_split", &args(&[("dir", "down")])).unwrap_err().contains("new_split takes direction=right|down"));
        assert!(action("new_splt", &none).unwrap_err().contains("isn't an action Titan knows"));
        assert!(action("unbind", &none).is_err() && action("ignore", &none).is_err());
    }

    #[test]
    fn panes_by_direction() {
        assert_eq!(parse_action("goto_split:left"), Ok(Some(KeyAction::with("goto_split", "left"))));
        let given = BTreeMap::from([("direction".to_string(), "up".to_string())]);
        assert_eq!(action("goto_split", &given), Ok(KeyAction::with("goto_split", "up")));
        assert_eq!(usage("goto_split"), "direction=next|previous|left|right|up|down");
        assert!(parse_action("goto_split:sideways").is_err());
    }

    #[test]
    fn vim_keys() {
        let moves = |b: &KeyBindings| ["h", "j", "k", "l"].map(|k| b.vim_move(&triggers_for(k, true, false, false, false)));
        let on = [Some("left"), Some("down"), Some("up"), Some("right")];
        assert_eq!(moves(&apply("").0), [None; 4], "off unless turned on");
        assert_eq!(apply("").0, KeyBindings::defaults());
        assert_eq!(moves(&apply("vim-keys = true\n").0), on);
        assert_eq!(apply("vim-keys = true\n").0.vim_move(&triggers_for("h", true, false, true, false)), None, "not ctrl+shift+h");
        // Any keybind line wins, also above vim-keys, and says nothing is wrong.
        let (b, problems) = apply("keybind = ctrl+h=new_tab\nkeybind = ctrl+j=unbind\nkeybind = ctrl+k>x=new_tab\nvim-keys = true\n");
        assert_eq!(moves(&b), [None, None, None, Some("right")]);
        assert_eq!(b.action_for(&key("ctrl+h")), Some(&KeyAction::new("new_tab")));
        assert_eq!(b.action_for(&key("ctrl+j")), None);
        assert!(b.is_prefix(&key("ctrl+k")) && problems.is_empty());
        assert_eq!(moves(&apply("vim-keys = on\nkeybind = clear\n").0), [None; 4]);
        // The person's own line for the same move is theirs: no program is asked.
        assert_eq!(moves(&apply("vim-keys = on\nkeybind = ctrl+h=goto_split:left\n").0)[0], None);
        assert_eq!(moves(&apply("vim-keys = true\nvim-keys = maybe\n").0), on);
        assert_eq!(moves(&apply("vim-keys = true\nvim-keys = off\n").0), [None; 4]);
    }
}
