//! `~/.config/titan/config`, read the way Swift Titan reads it
//! (`TitanConfig.swift`): Ghostty's syntax, `key = value`, one per line,
//! `#` for comments. The app applies `keybind` lines (`titan-app`'s
//! `config.rs`); here are the lines the control plane and the agents read,
//! which the `titan` command needs too.

use std::path::PathBuf;
use std::time::SystemTime;

/// One `key = value` line.
pub struct Entry {
    pub key: String,
    pub value: String,
    /// From 1.
    pub line: usize,
}

/// `key = value` pairs in order, comments and blank lines dropped; a value
/// in double quotes loses them.
pub fn entries(text: &str) -> Vec<Entry> {
    let mut result = Vec::new();
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let mut value = value.trim();
        if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value = &value[1..value.len() - 1];
        }
        result.push(Entry { key: key.trim().into(), value: value.into(), line: index + 1 });
    }
    result
}

/// `$XDG_CONFIG_HOME/titan/config`, else `~/.config/titan/config`.
/// `TITAN_GPUI_CONFIG` points somewhere else (scripted checks).
pub fn path() -> PathBuf {
    if let Some(path) = std::env::var_os("TITAN_GPUI_CONFIG") {
        return path.into();
    }
    let home = match std::env::var_os("XDG_CONFIG_HOME").filter(|x| !x.is_empty()) {
        Some(xdg) => PathBuf::from(xdg),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    };
    home.join("titan/config")
}

/// The file as a person writes it: `~/.config/titan/config`.
pub fn display_path() -> String {
    crate::paths::display(&path().to_string_lossy())
}

/// The file's text with `key` set to `value`: its last line for the key
/// rewritten in place (others for it dropped, as only the last counts),
/// else one added at the end. Comments and everything else stay.
pub fn with_value(text: &str, key: &str, value: &str) -> String {
    let is_key = |raw: &str| {
        let line = raw.trim();
        !line.starts_with('#') && line.split_once('=').is_some_and(|(k, _)| k.trim() == key)
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.iter().rposition(|l| is_key(l));
    let mut out: Vec<String> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if Some(i) == last {
            out.push(format!("{key} = {value}"));
        } else if !is_key(line) {
            out.push(line.to_string());
        }
    }
    let mut text = out.join("\n");
    if last.is_none() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{key} = {value}\n"));
    }
    text
}

/// Set `key = value` in the config file, making it if need be.
pub fn set(key: &str, value: &str) -> std::io::Result<()> {
    set_in(&path(), key, value)
}

/// Set `key = value` in the config file at `path` (Benji's, say).
pub fn set_in(path: &std::path::Path, key: &str, value: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, with_value(&text, key, value))
}

/// Takes `key`'s lines out of the config file, so its default holds again.
/// Comments and everything else stay.
pub fn unset(key: &str) -> std::io::Result<()> {
    unset_in(&path(), key)
}

/// Takes `key`'s lines out of the config file at `path`.
pub fn unset_in(path: &std::path::Path, key: &str) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else { return Ok(()) };
    std::fs::write(path, without_key(&text, key))
}

fn without_key(text: &str, key: &str) -> String {
    text.split('\n')
        .filter(|raw| {
            let line = raw.trim();
            line.starts_with('#') || !line.split_once('=').is_some_and(|(k, _)| k.trim() == key)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// When the file last changed, to notice a save.
pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

/// `remote-control`: whether `titan do` is listened for, and for whom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemoteControlMode {
    #[default]
    Off,
    /// `true`: agents keep to the panes they may use (`control::access`).
    Restricted,
    /// `all`: anyone may use any pane.
    All,
}

impl RemoteControlMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Restricted => "restricted",
            Self::All => "all",
        }
    }

    /// How much it lets through, to tell a widening from a narrowing.
    pub fn reach(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Restricted => 1,
            Self::All => 2,
        }
    }
}

/// What `spaces-server` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SpacesServer {
    #[default]
    None,
    /// `solo`: Titan keeps the Spaces itself, nothing leaves the Mac.
    Solo,
    /// A team server, `https://…`.
    Url(String),
}

/// How a new Space's agent works (`space-agent` in Titan's config).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentMode {
    /// It does the work itself, as Claude Code does, with its own
    /// subagents, and Titan's workers when it needs one.
    #[default]
    Plain,
    /// It coordinates workers from its sandbox.
    Workers,
}

impl AgentMode {
    pub fn parse(value: &str) -> Option<AgentMode> {
        match value.trim().to_lowercase().as_str() {
            "plain" => Some(AgentMode::Plain),
            "workers" => Some(AgentMode::Workers),
            _ => None,
        }
    }
}

/// The control plane's and the agents' settings (Swift's `TitanConfig`
/// fields of the same names, with their defaults).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub remote_control: RemoteControlMode,
    /// `session-tools`: Claude may read this account's other sessions.
    pub session_tools: bool,
    /// `reminder-tools`: Benji's sessions may use the person's Apple Reminders.
    pub reminder_tools: bool,
    /// `document-tools`: Benji's sessions read, make and change Word documents.
    pub document_tools: bool,
    /// `orchestration`: sessions may run workers.
    pub orchestration: bool,
    /// `worker-ledger`: a session with workers keeps a summary.
    pub worker_ledger: bool,
    /// `space-agent-model`: the model a Space's agent starts on (`opus`
    /// unless set); `default`: its account's own.
    pub space_agent_model: Option<String>,
    /// `space-agent`: how a new Space's agent works: plain (it does the
    /// work itself, with its own subagents) or workers (it coordinates
    /// workers).
    pub space_agent: AgentMode,
    pub spaces_server: SpacesServer,
    /// `spaces-accounts`: which Claude accounts may share to Spaces.
    pub spaces_accounts: Vec<String>,
    /// `worktree-include = ~/repo: .env, node_modules`, one line per
    /// repository: what its new worktrees bring in, as its own
    /// `.worktreeinclude` would say (Swift Titan's key).
    pub worktree_includes: Vec<(std::path::PathBuf, Vec<String>)>,
    /// `space-notes`: the folder of the Spaces' notes (`space_notes.rs`);
    /// none (unset, or `off`): Spaces have no notes.
    pub space_notes: Option<PathBuf>,
    /// `space-notes-group = ~/work: work`, one line per group: the notes of
    /// the projects in that folder go under that name; the first that holds
    /// a project wins, else `other`.
    pub space_note_groups: Vec<(PathBuf, String)>,
    /// `recipe` names, for `titan do recipe` (recipes themselves are not
    /// in the GPUI port yet).
    pub recipes: Vec<String>,
    /// `clean-up-after`: days without use after which a Space's build output
    /// is cleared by itself; 0 or `off`: never.
    pub clean_up_after: u16,
    /// `keep-awake`: hold off idle sleep while Claude works (agentd holds
    /// it for the sessions it keeps, Titan open or not).
    pub keep_awake: bool,
    /// `keep-awake-on-battery`: false lets go the moment the Mac is unplugged.
    pub keep_awake_on_battery: bool,
    /// `claude-account = Name, config folder, project folders…`
    /// (`accounts.rs`).
    pub accounts: Vec<crate::accounts::Account>,
    /// `compact-ahead`: the percent of the context window at which a copy
    /// of the conversation is compacted in the background; 0 never.
    pub compact_ahead: f64,
    /// `claude-pane`: how new Claude panes start, full or lean (`profile.rs`).
    pub claude_pane: crate::PaneProfile,
    /// `lean-tools`: a lean pane's built-in tools.
    pub lean_tools: Vec<String>,
    /// `assistant-avatar`: Benji's face, a gallery name or an
    /// Open Bot Avatar JSON file; none: its own default.
    pub assistant_avatar: Option<String>,
    /// `assistant-color`: the face's colour, `#rgb` or `#rrggbb`.
    pub assistant_color: Option<u32>,
    /// `assistant-sound`: Benji's click when it attaches to a window; on
    /// unless `off`.
    pub assistant_sound: bool,
    /// `gadget`: Benji listens on the local network for its gadget on the
    /// desk (`docs/benji-gadget.md`); off unless `on`.
    pub gadget: bool,
    /// `gadget-port`: where it listens; 8765 unless set.
    pub gadget_port: u16,
    /// `memory`: Benji learns about the person from their free-model chats
    /// and uses what it knows (benjid's nightly work, the free model's
    /// memory tools, and Claude chats' with `memory-claude`); on unless `off`.
    pub memory: bool,
    /// `memory-claude`: Benji's Claude chats get its memory too (what it
    /// knows of the person, and the memory_* tools); off unless `on`, and
    /// only while `memory` is on.
    pub memory_claude: bool,
    /// `new-chats`: who answers in a new chat with Benji, `claude` or `free`
    /// (the free model); none: the free model once it's downloaded.
    pub new_chats_claude: Option<bool>,
    /// `menu-bar-icon`: Benji's item in the menu bar, with Settings and Quit
    /// in its menu; on unless `off`.
    pub menu_bar_icon: bool,
    /// `assistant-home`: where the Benji at home rests, `notch` (hanging
    /// from the notch, the default) or `menu-bar` (an item in the menu
    /// bar, as on a screen without a notch, leaving the top of the
    /// windows under it free to click).
    pub home_in_menu_bar: bool,
    /// `assistant-mode`: how a new Benji's session starts, what it may do
    /// without asking; auto unless set. One whose mode was chosen keeps it.
    pub assistant_mode: crate::PermissionMode,
    /// `fix-english-key`: the keys that send the text selected in any app
    /// to be corrected and put back (`fix_english.rs`); none: `off`.
    pub fix_english_key: Option<String>,
    /// `quick-ask-key`: the keys that open Quick Ask under the notch, a
    /// question for the free model with Reminders and Calendar
    /// (`quick_ask.rs`); none: `off`.
    pub quick_ask_key: Option<String>,
    /// `notes-folders`: where the free model finds the person's notes,
    /// comma-separated (`~/Notas, ~/zk-notes`); `off` for none. Unset:
    /// ~/Notas and the zk notebook (`notes.rs`).
    pub notes_folders: Option<Vec<String>>,
    /// `point-key`: the keys that ask about what's under the pointer (a
    /// message, an event), `None` for off.
    pub point_key: Option<String>,
    /// `shelf-key`: the keys that open the Shelf, the Benjis' conversations
    /// to resume, `None` for off.
    pub shelf_key: Option<String>,
    /// `pick-key`: the keys that let you click something in any app for
    /// the Benji at home to read (its Point button), `None` for off.
    pub pick_key: Option<String>,
    /// `translate-key`: the keys that translate the text selected in any
    /// app with the Mac's own Translation, and put it on the clipboard
    /// (`translate.rs`); none: `off`.
    pub translate_key: Option<String>,
    /// `summarize-key`: the keys that summarize the mail selected in Mail,
    /// or the text selected in any app, with the free model on this Mac
    /// (`summary.rs`); none: `off`.
    pub summarize_key: Option<String>,
    /// `translate-languages`: the languages Translate goes between, as
    /// codes (`en, sv`): text in the first becomes the second, any other
    /// becomes the first. Unless set: English and the Mac's other language.
    pub translate_languages: Vec<String>,
    /// `apps-off`: apps a Benji doesn't sit on, by their windows' owner
    /// (`Ghostty, kitty`), turned off in Settings › Apps.
    pub apps_off: Vec<String>,
    /// `fix-english-model`: `local`, a free model on this Mac (the
    /// default: Benji's download, or a `.gguf` file), or `haiku` (Claude).
    pub fix_english_model: crate::fix_english::Model,
    /// `fix-english-tone`: keep (the default), formal or shorter.
    pub fix_english_tone: crate::fix_english::Tone,
    /// `local-model`: the model on this Mac the free helpers use: `small`
    /// (the default), `medium`, `large`, a `.gguf` file, or a server on this
    /// Mac and its model (`http://localhost:11434/v1 qwen3.5:9b`).
    pub local_model: crate::local_model::Choice,
    /// `acp-agents`: experimental, sessions with agents other than Claude
    /// over ACP (Antigravity, `acp.rs`) from the palette.
    pub acp_agents: bool,
    /// `editor`: what ⌘-click opens a text file with, in a split (`nvim`
    /// unless set; a command, run by the shell, given `+LINE path`).
    pub editor: String,
    pub problems: Vec<String>,
}

/// Fix my English's keys unless `fix-english-key` says otherwise: ⌥⌘E.
pub const DEFAULT_FIX_ENGLISH_KEY: &str = "alt+cmd+e";
/// Quick Ask's keys unless `quick-ask-key` says otherwise: ⌥⌘A.
pub const DEFAULT_QUICK_ASK_KEY: &str = "alt+cmd+a";
/// Point and ask's keys unless `point-key` says otherwise: ⌥⌘P.
pub const DEFAULT_POINT_KEY: &str = "alt+cmd+p";
/// The Shelf unless `shelf-key` says otherwise: ⌃⌥⌘H, for history (⌥⌘H
/// is the Mac's Hide Others).
pub const DEFAULT_SHELF_KEY: &str = "ctrl+alt+cmd+h";
/// Point for a Benji unless `pick-key` says otherwise: ⌥⌘B.
pub const DEFAULT_PICK_KEY: &str = "alt+cmd+b";
/// Where Benji listens for its gadget unless `gadget-port` says otherwise
/// (`gadget_link::protocol::DEFAULT_PORT`).
pub const DEFAULT_GADGET_PORT: u16 = 8765;

/// Translate's keys unless `translate-key` says otherwise: ⌥⌘T.
pub const DEFAULT_TRANSLATE_KEY: &str = "alt+cmd+t";
/// Summarize's keys unless `summarize-key` says otherwise: ⌥⌘S.
pub const DEFAULT_SUMMARIZE_KEY: &str = "alt+cmd+s";

/// A `*-key` setting's keys: None for `off`; Err with what's wrong when
/// it's empty.
fn keys(key: &str, value: &str, like: &str) -> Result<Option<String>, String> {
    match value.trim() {
        "off" | "none" => Ok(None),
        "" => Err(format!("{key} is keys like {like}, or off")),
        keys => Ok(Some(keys.to_string())),
    }
}

/// `~/repo: .env, node_modules`: a repository and the paths its worktrees bring in.
fn worktree_include(value: &str) -> Result<(PathBuf, Vec<String>), String> {
    match value.split_once(':') {
        Some((repo, paths)) if !repo.trim().is_empty() => {
            let paths = paths.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
            Ok((crate::accounts::expand(repo.trim()), paths))
        }
        _ => Err(format!("worktree-include is a repository, a colon, then paths (~/app: .env, node_modules), not \"{value}\"")),
    }
}

/// Where Benji listens for its gadget.
fn gadget_port(value: &str) -> Result<u16, String> {
    value.trim().parse().ok().filter(|port| *port >= 1024).ok_or_else(|| format!("gadget-port is a port from 1024 to 65535, not \"{value}\""))
}

/// Days before a Space's build output is cleared, unless `clean-up-after`
/// says otherwise.
pub const DEFAULT_CLEAN_UP_AFTER: u16 = 7;

/// Whole days up to a year; `off` is 0.
fn clean_up_after(value: &str) -> Result<u16, String> {
    let days = if value.eq_ignore_ascii_case("off") { Some(0) } else { value.parse().ok().filter(|d| *d <= 365) };
    days.ok_or_else(|| format!("clean-up-after is whole days from 0 (never) to 365, or off, not \"{value}\": nothing is cleared until it is"))
}

/// The Spaces' notes' folder; None for `off`.
fn space_notes(value: &str) -> Result<Option<PathBuf>, String> {
    if matches!(value, "" | "off") {
        return Ok(None);
    }
    let folder = crate::accounts::expand(value);
    let problem = || format!("space-notes is a folder starting with / or ~, or off, not \"{value}\"");
    folder.is_absolute().then_some(Some(folder)).ok_or_else(problem)
}

/// `~/work: work`: a folder of projects and the one folder name their notes go under.
fn space_notes_group(value: &str) -> Result<(PathBuf, String), String> {
    let (folder, name) = value.split_once(':').unwrap_or((value, ""));
    let (folder, name) = (crate::accounts::expand(folder.trim()), name.trim());
    let plain = !matches!(name, "" | "." | "..") && !name.contains('/');
    if !(folder.is_absolute() && plain) {
        return Err(format!("space-notes-group is a folder, a colon, then a plain folder name (~/work: work), not \"{value}\""));
    }
    Ok((folder, name.to_string()))
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            remote_control: RemoteControlMode::Off,
            session_tools: true,
            reminder_tools: true,
            document_tools: true,
            orchestration: true,
            worker_ledger: true,
            space_agent_model: Some("opus".into()),
            space_agent: AgentMode::Plain,
            spaces_server: SpacesServer::None,
            spaces_accounts: Vec::new(),
            worktree_includes: Vec::new(),
            space_notes: None,
            space_note_groups: Vec::new(),
            recipes: Vec::new(),
            clean_up_after: DEFAULT_CLEAN_UP_AFTER,
            keep_awake: true,
            keep_awake_on_battery: true,
            accounts: Vec::new(),
            compact_ahead: 60.,
            claude_pane: crate::PaneProfile::Full,
            lean_tools: crate::profile::DEFAULT_LEAN_TOOLS.iter().map(|t| t.to_string()).collect(),
            assistant_avatar: None,
            assistant_color: None,
            assistant_sound: true,
            gadget: false,
            gadget_port: DEFAULT_GADGET_PORT,
            memory: true,
            memory_claude: false,
            new_chats_claude: None,
            menu_bar_icon: true,
            home_in_menu_bar: false,
            assistant_mode: crate::PermissionMode::Auto,
            fix_english_key: Some(DEFAULT_FIX_ENGLISH_KEY.into()),
            fix_english_model: crate::fix_english::Model::default(),
            fix_english_tone: crate::fix_english::Tone::default(),
            local_model: crate::local_model::Choice::default(),
            quick_ask_key: Some(DEFAULT_QUICK_ASK_KEY.into()),
            notes_folders: None,
            point_key: Some(DEFAULT_POINT_KEY.into()),
            shelf_key: Some(DEFAULT_SHELF_KEY.into()),
            pick_key: Some(DEFAULT_PICK_KEY.into()),
            translate_key: Some(DEFAULT_TRANSLATE_KEY.into()),
            summarize_key: Some(DEFAULT_SUMMARIZE_KEY.into()),
            translate_languages: Vec::new(),
            apps_off: Vec::new(),
            editor: "nvim".into(),
            acp_agents: false,
            problems: Vec::new(),
        }
    }
}

/// `#rgb` or `#rrggbb` as 0xrrggbb.
fn hex_color(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => u32::from_str_radix(&hex.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

fn boolean(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// `vim-keys` in the file, wherever it stands: the last line that says
/// true or false. The keys it brings go in before any `keybind` line, so
/// it is looked for first. Off unless turned on.
pub fn vim_keys(text: &str) -> bool {
    entries(text).iter().filter(|e| e.key == "vim-keys").filter_map(|e| boolean(&e.value)).next_back().unwrap_or(false)
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        let mut problems = Vec::new();
        // `space-hosts = Account, host, …`: put on its account once all are read.
        let mut space_hosts: Vec<(usize, String, Vec<String>)> = Vec::new();
        for entry in entries(text) {
            let value = entry.value.trim();
            let line = entry.line;
            let mut bad = |what: String| problems.push(format!("line {line}: {what}"));
            match entry.key.as_str() {
                "remote-control" => {
                    if value.eq_ignore_ascii_case("all") {
                        s.remote_control = RemoteControlMode::All;
                    } else if let Some(on) = boolean(value) {
                        s.remote_control = if on { RemoteControlMode::Restricted } else { RemoteControlMode::Off };
                    } else {
                        bad(format!("remote-control is true, all or false, not \"{value}\""));
                    }
                }
                key @ ("session-tools" | "reminder-tools" | "document-tools" | "orchestration" | "worker-ledger" | "keep-awake" | "keep-awake-on-battery" | "acp-agents") => match boolean(value) {
                    Some(on) => match key {
                        "session-tools" => s.session_tools = on,
                        "reminder-tools" => s.reminder_tools = on,
                        "document-tools" => s.document_tools = on,
                        "orchestration" => s.orchestration = on,
                        "keep-awake" => s.keep_awake = on,
                        "keep-awake-on-battery" => s.keep_awake_on_battery = on,
                        "acp-agents" => s.acp_agents = on,
                        _ => s.worker_ledger = on,
                    },
                    None => bad(format!("{key} is true or false, not \"{value}\"")),
                },
                "spaces-server" => {
                    if value.is_empty() {
                        s.spaces_server = SpacesServer::None;
                    } else if value.eq_ignore_ascii_case("solo") {
                        s.spaces_server = SpacesServer::Solo;
                    } else if value.starts_with("https://")
                        || ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| value.starts_with(p))
                    {
                        s.spaces_server = SpacesServer::Url(value.into());
                    } else {
                        bad(format!("spaces-server is solo or an https:// address, not \"{value}\""));
                    }
                }
                "compact-ahead" => match value.trim_end_matches('%').trim().parse::<f64>() {
                    Ok(n) if (0. ..=95.).contains(&n) => s.compact_ahead = n,
                    _ => bad(format!("compact-ahead is a percent of the context window from 0 (never) to 95, not \"{value}\"")),
                },
                "space-hosts" => {
                    let mut parts = value.splitn(2, ',');
                    let name = parts.next().unwrap_or("").trim();
                    if name.is_empty() {
                        bad("space-hosts is an account's name, then the hosts its new Spaces may reach".into());
                    } else {
                        space_hosts.push((line, name.to_string(), crate::sandbox::clean_hosts(&[parts.next().unwrap_or("").to_string()])));
                    }
                }
                "claude-account" => match crate::accounts::Account::parse(value) {
                    Some(account) => s.accounts.push(account),
                    None => bad(format!("claude-account is a name and its Claude folder, then its project folders, not \"{value}\"")),
                },
                "claude-pane" => match crate::PaneProfile::parse(value) {
                    Some(profile) => s.claude_pane = profile,
                    None => bad(format!("claude-pane is full or lean, not \"{value}\"")),
                },
                "assistant-avatar" if !value.is_empty() => s.assistant_avatar = Some(value.to_string()),
                // `own`: the face's own colours, over a colour set before
                // (Benji's file is read over Titan's).
                "memory-claude" => match crate::memory::switch(value) {
                    Some(on) => s.memory_claude = on,
                    None => bad(format!("memory-claude is on or off, not \"{value}\"")),
                },
                "memory" => match crate::memory::switch(value) {
                    Some(on) => s.memory = on,
                    None => bad(format!("memory is on or off, not \"{value}\"")),
                },
                "assistant-sound" => match value.trim() {
                    "on" => s.assistant_sound = true,
                    "off" => s.assistant_sound = false,
                    _ => bad(format!("assistant-sound is on or off, not \"{value}\"")),
                },
                "gadget" => match value.trim() {
                    "on" => s.gadget = true,
                    "off" => s.gadget = false,
                    _ => bad(format!("gadget is on or off, not \"{value}\"")),
                },
                "gadget-port" => gadget_port(value).map(|port| s.gadget_port = port).unwrap_or_else(&mut bad),
                "new-chats" => match value.trim() {
                    "claude" => s.new_chats_claude = Some(true),
                    "free" => s.new_chats_claude = Some(false),
                    _ => bad(format!("new-chats is claude or free, not \"{value}\"")),
                },
                "menu-bar-icon" => match value.trim() {
                    "on" => s.menu_bar_icon = true,
                    "off" => s.menu_bar_icon = false,
                    _ => bad(format!("menu-bar-icon is on or off, not \"{value}\"")),
                },
                "assistant-home" => match value.trim() {
                    "notch" => s.home_in_menu_bar = false,
                    "menu-bar" => s.home_in_menu_bar = true,
                    _ => bad(format!("assistant-home is notch or menu-bar, not \"{value}\"")),
                },
                "assistant-mode" => match crate::PermissionMode::parse(value) {
                    Some(mode) => s.assistant_mode = mode,
                    None => bad(format!("assistant-mode is ask, edits, auto or yolo, not \"{value}\"")),
                },
                "fix-english-key" => keys("fix-english-key", value, "alt+cmd+e").map(|k| s.fix_english_key = k).unwrap_or_else(&mut bad),
                "point-key" => keys("point-key", value, "alt+cmd+p").map(|k| s.point_key = k).unwrap_or_else(&mut bad),
                "shelf-key" => keys("shelf-key", value, "ctrl+alt+cmd+h").map(|k| s.shelf_key = k).unwrap_or_else(&mut bad),
                "pick-key" => keys("pick-key", value, "alt+cmd+b").map(|k| s.pick_key = k).unwrap_or_else(&mut bad),
                "quick-ask-key" => keys("quick-ask-key", value, "alt+cmd+a").map(|k| s.quick_ask_key = k).unwrap_or_else(&mut bad),
                // Comma-separated; `off` is none.
                "notes-folders" => s.notes_folders = Some(value.split(',').map(str::trim).filter(|f| !f.is_empty() && !matches!(*f, "off" | "none")).map(String::from).collect()),
                "translate-key" => keys("translate-key", value, "alt+cmd+t").map(|k| s.translate_key = k).unwrap_or_else(&mut bad),
                "summarize-key" => keys("summarize-key", value, "alt+cmd+s").map(|k| s.summarize_key = k).unwrap_or_else(&mut bad),
                "apps-off" => s.apps_off = value.split(',').map(str::trim).filter(|a| !a.is_empty()).map(String::from).collect(),
                "translate-languages" => {
                    let codes: Vec<String> = value.split([',', ' ']).map(str::trim).filter(|c| !c.is_empty()).map(str::to_lowercase).collect();
                    if codes.iter().all(|c| c.len() >= 2 && c.len() <= 8 && c.chars().all(|ch| ch.is_ascii_alphabetic() || ch == '-' || ch == '_')) {
                        s.translate_languages = codes;
                    } else {
                        bad(format!("translate-languages is language codes like en, sv, not \"{value}\""));
                    }
                }
                "local-model" => match crate::local_model::Choice::parse(value) {
                    Ok(choice) => s.local_model = choice,
                    Err(why) => bad(why),
                },
                "fix-english-tone" => match crate::fix_english::Tone::parse(value) {
                    Some(tone) => s.fix_english_tone = tone,
                    None => bad(format!("fix-english-tone is keep, formal or shorter, not \"{value}\"")),
                },
                "fix-english-model" => match crate::fix_english::Model::parse(value) {
                    Some(model) => s.fix_english_model = model,
                    None => bad(format!("fix-english-model is local, haiku or a .gguf model file, not \"{value}\"")),
                },
                "assistant-color" if value.trim() == "own" => s.assistant_color = None,
                "assistant-color" => match hex_color(value) {
                    Some(color) => s.assistant_color = Some(color),
                    None => bad(format!("assistant-color is #rgb, #rrggbb or own, not \"{value}\"")),
                },
                "editor" if !value.trim().is_empty() => s.editor = value.trim().to_string(),
                "lean-tools" => {
                    let tools: Vec<String> = value.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
                    if tools.is_empty() {
                        bad("lean-tools names the built-in tools a lean pane has, like Bash, Read, Edit, ToolSearch".into());
                    } else {
                        s.lean_tools = tools;
                    }
                }
                "spaces-accounts" => {
                    s.spaces_accounts = value.split(',').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
                }
                // It deletes files: a value that makes no sense turns it off.
                "clean-up-after" => s.clean_up_after = clean_up_after(value).map_err(&mut bad).unwrap_or(0),
                "worktree-include" => worktree_include(value).map(|include| s.worktree_includes.push(include)).unwrap_or_else(&mut bad),
                "space-notes" => space_notes(value).map(|folder| s.space_notes = folder).unwrap_or_else(&mut bad),
                "space-notes-group" => space_notes_group(value).map(|group| s.space_note_groups.push(group)).unwrap_or_else(&mut bad),
                "space-agent-model" => {
                    let model = value.trim().to_lowercase();
                    s.space_agent_model = match model.as_str() {
                        "" | "default" => None,
                        m if crate::session::MODEL_ALIASES.contains(&m) || m.starts_with("claude-") => Some(model),
                        _ => {
                            bad(format!("space-agent-model is {}, a claude- model id, or default, not \"{value}\"", crate::session::MODEL_ALIASES.join(", ")));
                            s.space_agent_model.clone()
                        }
                    };
                }
                "space-agent" => match AgentMode::parse(value) {
                    Some(mode) => s.space_agent = mode,
                    None => bad(format!("space-agent is plain or workers, not \"{value}\"")),
                },
                "recipe" => {
                    // `recipe = Name: command`; the name is what titan do takes.
                    let name = value.split_once(':').map(|(n, _)| n).unwrap_or(value).trim();
                    if !name.is_empty() {
                        s.recipes.push(name.into());
                    }
                }
                _ => {}
            }
        }
        for (line, name, hosts) in space_hosts {
            match s.accounts.iter_mut().find(|a| a.name.eq_ignore_ascii_case(&name)) {
                Some(account) => account.space_hosts = hosts,
                None => problems.push(format!("line {line}: space-hosts names {name}, which no claude-account line does")),
            }
        }
        s.problems = problems;
        s
    }

    /// `top` over `base` (Benji's file over Titan's): a key `top` sets wins,
    /// the rest come from `base`; the accounts are `top`'s when it lists
    /// any. Only `top`'s problems are told: `base` is another app's.
    pub fn parse_over(base: &str, top: &str) -> Self {
        let own = Self::parse(top);
        let mut s = Self::parse(&format!("{base}\n{top}"));
        if !own.accounts.is_empty() {
            s.accounts = own.accounts;
        }
        s.problems = own.problems;
        s
    }

    /// The file as it is now; the defaults if there is none.
    pub fn load() -> Self {
        Self::of_file(std::fs::read_to_string(path()))
    }

    /// A config that is there and can't be read may say `off`: nothing is
    /// cleared by itself then.
    fn of_file(read: std::io::Result<String>) -> Self {
        let unread = read.as_ref().err().is_some_and(|e| e.kind() != std::io::ErrorKind::NotFound);
        let mut settings = Self::parse(&read.unwrap_or_default());
        if unread {
            settings.clean_up_after = 0;
        }
        settings
    }

    pub fn spaces_solo(&self) -> bool {
        self.spaces_server == SpacesServer::Solo
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_over_another_wins_where_it_says_so() {
        let titan = "claude-pane = lean\nassistant-avatar = owl\nclaude-account = Work, ~/.claude\n";
        let s = Settings::parse_over(titan, "assistant-avatar = cat\n");
        assert_eq!(s.assistant_avatar.as_deref(), Some("cat"));
        assert_eq!(s.claude_pane, crate::PaneProfile::Lean, "the rest from below");
        assert_eq!(s.accounts.len(), 1, "accounts from below when it lists none");
        let own = Settings::parse_over(titan, "claude-account = Solo, ~/.claude-solo\nfont-size = x\n");
        assert_eq!(own.accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Solo"]);
        assert!(Settings::parse_over("remote-control = maybe\n", "").problems.is_empty(), "below's problems aren't told");
    }

    #[test]
    fn a_space_agent_starts_on_opus_unless_told() {
        assert_eq!(Settings::default().space_agent_model.as_deref(), Some("opus"));
        assert_eq!(Settings::default().space_agent, AgentMode::Plain);
        assert_eq!(Settings::parse("space-agent = Workers\n").space_agent, AgentMode::Workers);
        assert_eq!(Settings::parse("space-agent = solo\n").space_agent, AgentMode::Plain);
        assert_eq!(Settings::parse("space-agent-model = Sonnet\n").space_agent_model.as_deref(), Some("sonnet"));
        assert_eq!(Settings::parse("space-agent-model = claude-opus-5-5\n").space_agent_model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(Settings::parse("space-agent-model = default\n").space_agent_model, None);
        let wrong = Settings::parse("space-agent-model = gpt\n");
        assert_eq!(wrong.space_agent_model.as_deref(), Some("opus"));
        assert!(wrong.problems.iter().any(|p| p.contains("space-agent-model")), "{:?}", wrong.problems);
    }

    #[test]
    fn cleans_up_after_days_or_never() {
        let days = |line: &str| {
            let s = Settings::parse(line);
            (s.clean_up_after, s.problems.len())
        };
        assert_eq!(days(""), (7, 0));
        assert_eq!(days("clean-up-after = 14\n"), (14, 0));
        assert_eq!((days("clean-up-after = 0\n"), days("clean-up-after = off\n")), ((0, 0), (0, 0)));
        for rubbish in ["soon", "-1", "1.5", "366", "99999999", ""] {
            assert_eq!(days(&format!("clean-up-after = {rubbish}\n")), (0, 1), "{rubbish:?} turns it off, never to the default");
        }
    }

    #[test]
    fn a_config_that_cant_be_read_clears_nothing() {
        let failed = |kind: std::io::ErrorKind| Settings::of_file(Err(kind.into())).clean_up_after;
        assert_eq!(failed(std::io::ErrorKind::NotFound), 7);
        assert_eq!((failed(std::io::ErrorKind::InvalidData), failed(std::io::ErrorKind::PermissionDenied)), (0, 0));
    }

    #[test]
    fn worktree_includes() {
        let s = Settings::parse_over(
            "",
            "worktree-include = ~/projects/web: node_modules, packages/a/node_modules\nworktree-include = /srv/api: .env\nworktree-include = no colon\n",
        );
        let home = crate::accounts::expand("~");
        assert_eq!(
            s.worktree_includes,
            [
                (home.join("projects/web"), vec!["node_modules".to_string(), "packages/a/node_modules".to_string()]),
                ("/srv/api".into(), vec![".env".to_string()]),
            ]
        );
        assert!(s.problems.iter().any(|p| p.contains("worktree-include is a repository, a colon")), "{:?}", s.problems);
    }


    #[test]
    fn space_notes_and_their_groups() {
        assert_eq!(Settings::default().space_notes, None, "off until a folder is set");
        let s = Settings::parse("space-notes = ~/Notes/Spaces\nspace-notes-group = ~/work: work\nspace-notes-group = /srv/home: at home\n");
        let home = crate::accounts::expand("~");
        assert_eq!(s.space_notes, Some(home.join("Notes/Spaces")));
        assert_eq!(s.space_note_groups, [(home.join("work"), "work".to_string()), ("/srv/home".into(), "at home".to_string())]);
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        for off in ["space-notes = off\n", "space-notes =\n"] {
            assert_eq!(Settings::parse(&format!("space-notes = /n\n{off}")).space_notes, None);
        }
        assert_eq!(Settings::parse("space-notes = Notes\n").problems.len(), 1, "a relative folder");
        for wrong in ["~/work", "~/work:", "~/work: .", "~/work: ..", "~/work: a/b", ": work", "work: work"] {
            let s = Settings::parse(&format!("space-notes-group = {wrong}\n"));
            assert!(s.space_note_groups.is_empty() && s.problems.len() == 1, "{wrong}: {:?}", s.problems);
        }
    }

    #[test]
    fn unset_takes_only_that_key_out() {
        let text = "# assistant-color = #fff\nassistant-color = #ff0000\ntheme = x\nassistant-color = #00ff00\n";
        assert_eq!(without_key(text, "assistant-color"), "# assistant-color = #fff\ntheme = x\n");
    }

    #[test]
    fn sets_a_value_in_place_or_at_the_end() {
        let text = "# mine\ntab-position = top\nfont-size = 13\n";
        assert_eq!(with_value(text, "tab-position", "left"), "# mine\ntab-position = left\nfont-size = 13\n");
        assert_eq!(with_value("font-size = 13", "tab-position", "left"), "font-size = 13\ntab-position = left\n");
        assert_eq!(with_value("", "tab-position", "left"), "tab-position = left\n");
        // Only the last counts, so it is the one kept; a comment is left be.
        assert_eq!(with_value("a = 1\n# a = 0\na = 2\n", "a", "3"), "# a = 0\na = 3\n");
    }

    #[test]
    fn reads_the_control_plane_keys() {
        let s = Settings::parse("remote-control = true\nsession-tools = false\nspaces-server = solo\nrecipe = Web app: npm run dev\n");
        assert_eq!(s.remote_control, RemoteControlMode::Restricted);
        assert!(!s.session_tools);
        assert!(s.reminder_tools && !Settings::parse("reminder-tools = false").reminder_tools);
        assert!(s.document_tools && !Settings::parse("document-tools = false").document_tools);
        assert!(s.orchestration);
        assert!(s.spaces_solo());
        assert_eq!(s.recipes, vec!["Web app".to_string()]);
        assert_eq!(Settings::parse("remote-control = all").remote_control, RemoteControlMode::All);
        let bad = Settings::parse("remote-control = maybe");
        assert_eq!(bad.remote_control, RemoteControlMode::Off);
        assert_eq!(bad.problems, vec!["line 1: remote-control is true, all or false, not \"maybe\"".to_string()]);
    }

    #[test]
    fn reads_the_assistants_face() {
        let s = Settings::parse("assistant-avatar = ghost\nassistant-color = #1fbf68\n");
        assert_eq!(s.assistant_avatar.as_deref(), Some("ghost"));
        assert_eq!(s.assistant_color, Some(0x1fbf68));
        assert_eq!(Settings::parse("assistant-color = #f60").assistant_color, Some(0xff6600));
        assert_eq!(Settings::parse("assistant-color = #f60\nassistant-color = own").assistant_color, None);
        assert!(Settings::parse("").assistant_sound);
        assert!(!Settings::parse("assistant-sound = off").assistant_sound);
        assert!(!Settings::parse("").gadget, "the gadget is off unless turned on");
        assert_eq!(Settings::parse("").gadget_port, 8765);
        let on = Settings::parse("gadget = on\ngadget-port = 9000\n");
        assert!(on.gadget);
        assert_eq!(on.gadget_port, 9000);
        let low = Settings::parse("gadget-port = 80\n");
        assert_eq!((low.gadget_port, low.problems.len()), (8765, 1), "no port only root may open");
        assert!(Settings::parse("").memory, "memory is on unless turned off");
        assert!(!Settings::parse("memory = off").memory);
        assert!(Settings::parse("memory = off\nmemory = on").memory);
        let off = Settings::parse("memory = Off");
        assert!(!off.memory && off.problems.is_empty(), "capitals don't count, as for benjid: {:?}", off.problems);
        assert!(!Settings::parse("").memory_claude, "Claude gets Benji's memory only when asked");
        assert!(Settings::parse("memory-claude = on").memory_claude);
        let bad = Settings::parse("assistant-color = orange");
        assert_eq!(bad.assistant_color, None);
        assert_eq!(bad.problems.len(), 1);
    }

    #[test]
    fn reads_who_answers_new_chats() {
        assert_eq!(Settings::parse("").new_chats_claude, None);
        assert_eq!(Settings::parse("new-chats = claude").new_chats_claude, Some(true));
        assert_eq!(Settings::parse("new-chats = free").new_chats_claude, Some(false));
        let bad = Settings::parse("new-chats = gpt");
        assert_eq!((bad.new_chats_claude, bad.problems.len()), (None, 1));
    }

    #[test]
    fn reads_where_benji_lives() {
        assert!(!Settings::parse("").home_in_menu_bar);
        assert!(Settings::parse("assistant-home = menu-bar").home_in_menu_bar);
        assert!(!Settings::parse("assistant-home = menu-bar\nassistant-home = notch").home_in_menu_bar);
        let bad = Settings::parse("assistant-home = dock");
        assert!(!bad.home_in_menu_bar);
        assert_eq!(bad.problems.len(), 1);
    }

    #[test]
    fn reads_how_a_benji_starts() {
        assert_eq!(Settings::parse("").assistant_mode, crate::PermissionMode::Auto);
        assert_eq!(Settings::parse("assistant-mode = ask").assistant_mode, crate::PermissionMode::Ask);
        assert_eq!(Settings::parse("assistant-mode = auto").assistant_mode, crate::PermissionMode::Auto);
        assert_eq!(Settings::parse_over("assistant-mode = yolo", "assistant-mode = edits").assistant_mode, crate::PermissionMode::AcceptEdits);
        let bad = Settings::parse("assistant-mode = careful");
        assert_eq!(bad.assistant_mode, crate::PermissionMode::Auto);
        assert_eq!(bad.problems.len(), 1);
    }

    #[test]
    fn reads_fix_my_englishs_keys() {
        assert_eq!(Settings::parse("").fix_english_key.as_deref(), Some(DEFAULT_FIX_ENGLISH_KEY));
        assert_eq!(Settings::parse("fix-english-key = cmd+shift+f12").fix_english_key.as_deref(), Some("cmd+shift+f12"));
        assert_eq!(Settings::parse("fix-english-key = off").fix_english_key, None);
        // Benji's file over Titan's.
        assert_eq!(Settings::parse_over("fix-english-key = off", "fix-english-key = ctrl+alt+g").fix_english_key.as_deref(), Some("ctrl+alt+g"));
        assert_eq!(Settings::parse("fix-english-key =").problems.len(), 1);
    }

    #[test]
    fn reads_quick_asks_keys() {
        assert_eq!(Settings::parse("").quick_ask_key.as_deref(), Some(DEFAULT_QUICK_ASK_KEY));
        assert_eq!(Settings::parse("quick-ask-key = off").quick_ask_key, None);
        assert_eq!(Settings::parse("").point_key.as_deref(), Some(DEFAULT_POINT_KEY));
        assert_eq!(Settings::parse("point-key = off").point_key, None);
        assert_eq!(Settings::parse("").pick_key.as_deref(), Some(DEFAULT_PICK_KEY));
        assert_eq!(Settings::parse("pick-key = off").pick_key, None);
        assert_eq!(Settings::parse("quick-ask-key = cmd+shift+space").quick_ask_key.as_deref(), Some("cmd+shift+space"));
    }

    #[test]
    fn notes_folders_are_read() {
        assert_eq!(Settings::parse("").notes_folders, None);
        assert_eq!(Settings::parse("notes-folders = ~/Notas, ~/zk-notes").notes_folders, Some(vec!["~/Notas".to_string(), "~/zk-notes".to_string()]));
        assert_eq!(Settings::parse("notes-folders = off").notes_folders, Some(Vec::new()));
    }

    #[test]
    fn reads_summarizes_keys() {
        assert_eq!(Settings::parse("").summarize_key.as_deref(), Some(DEFAULT_SUMMARIZE_KEY));
        assert_eq!(Settings::parse("summarize-key = off").summarize_key, None);
    }

    #[test]
    fn reads_translates_keys_and_languages() {
        assert_eq!(Settings::parse("").translate_key.as_deref(), Some(DEFAULT_TRANSLATE_KEY));
        assert_eq!(Settings::parse("translate-key = off").translate_key, None);
        assert!(Settings::parse("").translate_languages.is_empty());
        assert_eq!(Settings::parse("translate-languages = en, SV").translate_languages, ["en", "sv"]);
        assert_eq!(Settings::parse("apps-off = Ghostty, kitty").apps_off, ["Ghostty", "kitty"]);
        assert_eq!(Settings::parse("translate-languages = en pt-BR").translate_languages, ["en", "pt-br"]);
        assert_eq!(Settings::parse("translate-languages = en, 4").problems.len(), 1);
    }

    #[test]
    fn reads_the_local_model() {
        use crate::local_model::{Choice, MEDIUM, SMALL};
        assert_eq!(Settings::parse("").local_model, Choice::Size(&SMALL));
        assert_eq!(Settings::parse("local-model = medium").local_model, Choice::Size(&MEDIUM));
        assert_eq!(Settings::parse("local-model = http://10.0.0.2:11434/v1 m").problems.len(), 1);
    }

    #[test]
    fn reads_fix_my_englishs_model() {
        use crate::fix_english::Model;
        assert_eq!(Settings::parse("").fix_english_model, Model::Local(None));
        assert_eq!(Settings::parse("fix-english-model = haiku").fix_english_model, Model::Haiku);
        assert_eq!(Settings::parse("fix-english-model = /m/q.gguf").fix_english_model, Model::Local(Some("/m/q.gguf".into())));
        assert_eq!(Settings::parse("fix-english-model = gpt").problems.len(), 1);
    }

    #[test]
    fn reads_how_claude_panes_start() {
        let s = Settings::default();
        assert_eq!(s.claude_pane, crate::PaneProfile::Full);
        assert!(s.lean_tools.contains(&"ToolSearch".to_string()));
        let s = Settings::parse("claude-pane = lean\nlean-tools = Bash, Read ,ToolSearch\n");
        assert_eq!(s.claude_pane, crate::PaneProfile::Lean);
        assert_eq!(s.lean_tools, ["Bash", "Read", "ToolSearch"]);
        let bad = Settings::parse("claude-pane = tiny\nlean-tools = ,\n");
        assert_eq!(bad.claude_pane, crate::PaneProfile::Full);
        assert_eq!(bad.problems.len(), 2, "{:?}", bad.problems);
        assert!(bad.lean_tools.len() > 3, "the default list stays");
    }
}
