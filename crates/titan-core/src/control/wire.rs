//! `titan do`'s request and response, one JSON line each way over
//! `control.sock` (Swift's `RemoteControl.Request`/`Response`/`Pane`, same
//! keys), and what is checked before Titan is asked.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::actions;
use crate::paths;

/// How many lines read_pane gives without lines=, and the most it gives.
pub const READ_LINES: usize = 40;
pub const MAX_READ_LINES: usize = 2000;

/// One call: an action and its own key=value arguments, the pane it came
/// from (TITAN_PANE), and what `titan do` takes besides: `pane=`, the pane
/// to act on instead, and new_split's `command=`, `folder=` and `float=`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub action: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float: Option<bool>,
    /// An agent asked (CLAUDECODE, the titan_do tool). Titan also looks
    /// for itself, at the process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<bool>,
}

impl Request {
    pub fn new(action: &str) -> Self {
        Self { action: action.into(), ..Default::default() }
    }

    /// new_split, however it was written (`new_split:down` too).
    pub fn is_split(&self) -> bool {
        self.action.split(':').next().map(str::to_lowercase).as_deref() == Some("new_split")
    }
}

/// What became of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    /// The action run, as a key binding writes it (`new_split:down`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// The pane it ran in; for new_split, the pane it opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// read_pane: the pane's latest lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// read_pane: its last command, whether it still runs, and what it
    /// exited with; none when the shell marked no command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    #[serde(default, rename = "exitCode", skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, rename = "shellExited", skip_serializing_if = "Option::is_none")]
    pub shell_exited: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panes: Option<Vec<Pane>>,
}

impl Response {
    pub fn ok(action: impl Into<String>, pane: Option<String>) -> Self {
        Self { ok: true, action: Some(action.into()), pane, ..Default::default() }
    }

    pub fn failure(error: impl Into<String>) -> Self {
        Self { ok: false, error: Some(error.into()), ..Default::default() }
    }

    /// One line of JSON, keys sorted, as `titan do` prints it.
    pub fn json(&self) -> String {
        serde_json::to_value(self).map(|v| sorted(&v)).unwrap_or_else(|_| "{}".into())
    }
}

/// One line of JSON with every object's keys sorted, whatever map type
/// serde_json was built with (GPUI's build keeps insertion order).
pub fn sorted(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), sorted(&map[k.as_str()]))).collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(sorted).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// One pane, as `titan panes` and titan_panes list it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    /// What pane= and TITAN_PANE call it.
    pub id: String,
    /// shell, claude or browser.
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Its window and tab, from 1; none for a session no tab shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<usize>,
    /// A shell's running command, as its shell integration marked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<bool>,
    /// The pane the request came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<bool>,
    /// Whether the caller may use it, and why (`access::Right`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted: Option<bool>,
}

/// `name=value` words; Err names the first one that has no `=`.
pub fn arguments<S: AsRef<str>>(words: &[S]) -> Result<BTreeMap<String, String>, String> {
    let mut result = BTreeMap::new();
    for word in words {
        let word = word.as_ref();
        match word.split_once('=') {
            Some((name, value)) if !name.is_empty() => {
                result.insert(name.to_string(), value.to_string());
            }
            _ => return Err(word.to_string()),
        }
    }
    Ok(result)
}

/// What the pull request actions take (Neovim's :PRComment and the like).
/// Not for agents: they post under the person's name.
pub fn pull_request_arguments(action: &str) -> Option<&'static [&'static str]> {
    match action {
        "pr_comment" => Some(&["file", "line", "text"]),
        "pr_reply" => Some(&["file", "thread", "text"]),
        "pr_ask" => Some(&["file", "line", "text"]),
        _ => None,
    }
}

/// `titan do`'s words as a request, or what is wrong with them, checked
/// before Titan is asked. `agent`: an agent asked (its Bash tool, or the
/// titan_do tool), so a send_text with no pane= would type into its own
/// input.
pub fn request(action: &str, given: &BTreeMap<String, String>, caller: Option<&str>, recipes: &[String], agent: bool) -> Result<Request, String> {
    let mut arguments = given.clone();
    let mut request = Request {
        action: action.into(),
        pane: caller.filter(|c| !c.is_empty()).map(String::from),
        agent: agent.then_some(true),
        ..Default::default()
    };
    if let Some(target) = arguments.remove("pane") {
        if target.is_empty() {
            return Err("pane= needs a pane's id, as new_split's result gives it".into());
        }
        request.target = Some(target);
    }
    if request.is_split() {
        request.command = arguments.remove("command").filter(|c| !c.is_empty());
        request.folder = arguments.remove("folder").filter(|f| !f.is_empty());
        if let Some(value) = arguments.remove("float") {
            match value.as_str() {
                "true" => request.float = Some(true),
                "false" => {}
                _ => return Err("float= is true or false".into()),
            }
        }
    }
    request.arguments = arguments.clone();
    match action {
        "read_pane" => {
            if request.target.is_none() {
                return Err("read_pane needs pane=ID, the shell to read; titan panes lists them".into());
            }
            if let Some(extra) = arguments.keys().find(|k| *k != "lines") {
                return Err(format!("{extra}= isn't an argument of read_pane; it takes pane=ID and lines=N"));
            }
            if let Some(lines) = arguments.get("lines")
                && lines.parse::<i64>().unwrap_or(0) < 1
            {
                return Err("lines= is how many lines to read, like lines=50".into());
            }
            return Ok(request);
        }
        "panes" => {
            if !arguments.is_empty() || request.target.is_some() {
                return Err("panes takes no arguments".into());
            }
            return Ok(request);
        }
        "focus_pane" => {
            if request.target.is_none() {
                return Err("focus_pane needs pane=ID, the pane to bring forward; titan panes lists them".into());
            }
            if !arguments.is_empty() {
                return Err("focus_pane takes only pane=ID".into());
            }
            return Ok(request);
        }
        "pr_comment" | "pr_reply" | "pr_ask" => {
            let needed = pull_request_arguments(action).unwrap_or(&[]);
            let takes = needed.iter().map(|n| format!("{n}=")).collect::<Vec<_>>().join(" ");
            if let Some(missing) = needed.iter().find(|n| arguments.get(**n).is_none_or(|v| v.is_empty()))
                && !(action == "pr_ask" && *missing == "text")
            {
                return Err(format!("{action} needs {missing}=; it takes {takes}"));
            }
            if let Some(extra) = arguments.keys().find(|k| !needed.contains(&k.as_str())) {
                return Err(format!("{extra}= isn't an argument of {action}; it takes {takes}"));
            }
            if let Some(line) = arguments.get("line")
                && line.parse::<i64>().unwrap_or(0) < 1
            {
                return Err("line= is a line number, like line=12".into());
            }
            if let Some(thread) = arguments.get("thread")
                && thread.parse::<i64>().is_err()
            {
                return Err("thread= is a thread's number".into());
            }
            return Ok(request);
        }
        "recipe" => {
            recipe(&arguments, recipes)?;
            return Ok(request);
        }
        // A solo Space: its name, goal and project folder.
        "new_space" => {
            if arguments.get("name").is_none_or(|n| n.trim().is_empty()) || arguments.get("folder").is_none_or(|f| f.trim().is_empty()) {
                return Err("new_space takes name=NAME folder=DIR [goal=TEXT] [branch=BRANCH]".into());
            }
            if let Some(extra) = arguments.keys().find(|k| !["name", "folder", "goal", "branch"].contains(&k.as_str())) {
                return Err(format!("{extra}= isn't an argument of new_space; it takes name=NAME folder=DIR [goal=TEXT] [branch=BRANCH]"));
            }
            return Ok(request);
        }
        // The token a Space's agent signs in with (`claude setup-token`).
        "space_token" => {
            if arguments.keys().any(|k| k != "token" && k != "account") || !arguments.contains_key("token") {
                return Err("space_token takes token=sk-ant-oat01-… [account=NAME]".into());
            }
            return Ok(request);
        }
        _ => {}
    }
    let parsed = actions::action(action, &arguments)?;
    if agent && parsed.name == "send_text" && request.target.is_none() {
        return Err("send_text with no pane= types into the pane titan ran in, which is Claude's own input. \
            To run a command, open a pane for it: new_split direction=right command=\"...\"; \
            to type into a shell, give its id: send_text pane=ID text=..."
            .into());
    }
    Ok(request)
}

/// `recipe name="Web app" env=staging`: the recipe's name and the answers
/// given, or what is wrong. Answers from an agent hold only plain words.
pub fn recipe(arguments: &BTreeMap<String, String>, recipes: &[String]) -> Result<(String, BTreeMap<String, String>), String> {
    let names = recipes.iter().map(|r| format!("\"{r}\"")).collect::<Vec<_>>().join(", ");
    let Some(name) = arguments.get("name") else {
        return Err(if recipes.is_empty() {
            "recipe takes name=NAME, and the config has no recipes".into()
        } else {
            format!("recipe takes name=NAME: {names}")
        });
    };
    let Some(found) = recipes.iter().find(|r| *r == name).or_else(|| recipes.iter().find(|r| r.eq_ignore_ascii_case(name))) else {
        return Err(format!("there is no recipe \"{name}\"; the config has {}", if recipes.is_empty() { "none".into() } else { names }));
    };
    let mut answers = arguments.clone();
    answers.remove("name");
    if let Some(bad) = answers.iter().find(|(_, v)| !is_plain_answer(v)) {
        return Err(format!(
            "{}={} has characters a recipe answer may not have from Claude: letters, digits and . _ : / @ % + = , ~ -, \
             not starting with -. Ask the user to give it in Titan's palette instead",
            bad.0, bad.1
        ));
    }
    Ok((found.clone(), answers))
}

/// Whether `value` is plain words, safe to put in a shell command as
/// written (`Remote.isPlainAnswer`).
pub fn is_plain_answer(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.chars().all(|c| c.is_alphanumeric() || "._:/@%+=,~-".contains(c))
}

/// `titan actions`: each action and what it takes, a line each.
pub fn action_list(recipes: &[String]) -> String {
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for command in actions::COMMANDS {
        if seen.contains(&command.name) {
            continue;
        }
        seen.push(command.name);
        let titles: Vec<&str> = actions::COMMANDS.iter().filter(|c| c.name == command.name).map(|c| c.title).collect();
        let mut shown = if titles.len() > 3 { format!("{} … {}", titles[0], titles[titles.len() - 1]) } else { titles.join(", ") };
        let mut usage = actions::usage(command.name);
        if command.name == "new_split" {
            usage += " [command=CMD] [folder=DIR] [float=true]";
            shown += "; a shell beside, running CMD (float=true: floating over the window); answers with the new pane's id";
        }
        let head = [command.name.to_string(), usage].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        rows.push((head, shown));
    }
    rows.push((format!("send_text {}", actions::usage("send_text")), "type into a shell (\\n, \\e, \\xHH): the one titan ran in, or pane=ID".into()));
    rows.push((
        "read_pane pane=ID [lines=N]".into(),
        format!("a shell's last N lines ({READ_LINES}), and whether its command is running or exited, with its code"),
    ));
    rows.push(("panes".into(), "every pane: its id, kind, name, folder, tab and running command (titan panes)".into()));
    rows.push(("focus_pane pane=ID".into(), "bring that pane forward, in its window and tab".into()));
    rows.push((
        "pr_comment file=PATH line=N text=…".into(),
        "comment on that line of the pull request a Review pane checked out (your editor's, not agents')".into(),
    ));
    rows.push(("pr_reply file=PATH thread=ID text=…".into(), "reply to that pull request thread".into()));
    rows.push(("pr_ask file=PATH line=N [text=…]".into(), "ask Claude about that line of the pull request and its thread".into()));
    rows.push((
        "recipe name=NAME [question=answer ...]".into(),
        format!("a recipe from the config{}", if recipes.is_empty() { String::new() } else { format!(": {}", recipes.join(", ")) }),
    ));
    rows.push(("new_space name=NAME folder=DIR [goal=TEXT]".into(), "a solo Space: a worktree on space/NAME and its agent, which runs workers (spaces-server = solo)".into()));
    rows.push(("space_token token=TOKEN [account=NAME]".into(), "the claude setup-token token a Space's agent signs in with, kept in the Keychain".into()));
    rows.push(("pane=ID (with any action)".into(), "act on that pane, not the one titan ran in".into()));
    table(&rows)
}

fn table(rows: &[(String, String)]) -> String {
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    rows.iter().map(|(a, b)| format!("{a:<w$}{b}", w = width + 3)).collect::<Vec<_>>().join("\n")
}

/// `titan panes`: a line each, the id first so it can be cut out.
pub fn pane_table(panes: &[Pane]) -> String {
    let place = |pane: &Pane| match pane.tab {
        None => "-".to_string(),
        Some(tab) => format!(
            "{}tab {tab}{}",
            pane.window.filter(|&w| w > 1).map(|w| format!("w{w} ")).unwrap_or_default(),
            if pane.focused == Some(true) { "*" } else { "" }
        ),
    };
    let mut rows = vec![["ID", "KIND", "WHERE", "NAME", "FOLDER", "USE", "RUNNING"].map(String::from).to_vec()];
    for pane in panes {
        rows.push(vec![
            pane.id.clone(),
            pane.kind.clone(),
            place(pane),
            format!("{}{}", pane.name, if pane.caller == Some(true) { " (this one)" } else { "" }),
            pane.folder.as_deref().map(paths::display).unwrap_or_else(|| "-".into()),
            if pane.usable == Some(false) { "-".into() } else { pane.access.clone().unwrap_or_else(|| "yes".into()) },
            pane.command.clone().or(pane.url.clone()).unwrap_or_default(),
        ]);
    }
    let widths: Vec<usize> = (0..6).map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0)).collect();
    rows.iter()
        .map(|row| {
            let mut line: String = (0..6).map(|c| format!("{:<w$}", row[c], w = widths[c] + 2)).collect();
            line.push_str(&row[6]);
            line.trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The last `lines` lines of a pane's text, blank lines at the end (the
/// empty screen below the prompt) left out.
pub fn tail(text: &str, lines: usize) -> String {
    let mut all: Vec<&str> = text.split('\n').collect();
    while all.last().is_some_and(|l| l.trim().is_empty()) {
        all.pop();
    }
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

/// What a Claude pane is told when remote control is on.
pub const PROMPT: &str = "You can drive Titan itself with the mcp__titan__titan_actions and mcp__titan__titan_do tools \
(or the `titan` command: `titan actions`, `titan do <action> key=value`). To run something the user should watch, \
a dev server, a build or tests, open a pane for it beside this conversation: titan_do new_split with \
direction=right and command=\"npm run dev\"; its result names the new pane, which send_text pane=ID can type into later. \
Don't assume the command worked: after a few seconds, titan_do read_pane with pane=ID shows the pane's latest output \
and whether its command is still running or exited, with its exit code. mcp__titan__titan_panes lists the panes \
already open, with their ids and running commands, so you can read a dev server the user started. \
Or run one of the user's recipes with titan_do recipe name=NAME. \
You may type into and read only the panes you opened and those the user lets agents use (titan_panes marks them \
usable; access \"read\" means read_pane only). For a shell you may not use, send_text and read_pane wait while \
Titan asks the user; if they refuse, ask the user to grant it rather than working around the refusal. \
Running something in a pane you opened (a command for a new pane, or the first text you type into one) \
and running a recipe also wait for the user's Allow; an Allow in This Pane lets you keep typing there.";

/// The tool that takes a picture of Titan's own window (answered by the app on `browser.sock`).
pub const SCREENSHOT: &str = "titan_screenshot";

/// titan_actions, titan_panes, titan_screenshot and titan_do, as MCP's tools/list gives them.
pub fn tools() -> Vec<Value> {
    vec![
        json!({"name": "titan_actions",
            "description": "List the actions titan_do can run in Titan, the terminal app around this conversation, with the arguments each takes, and the user's recipes.",
            "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "titan_panes",
            "description": "List every pane open in Titan: its id (for titan_do's pane), kind (shell, claude or browser), name, folder, window and tab, and for a shell the command running in it. Use it to find a dev server or build the user already runs, then titan_do read_pane with that id to see its output. caller marks this conversation's own pane. usable marks the panes this conversation may type into, read or act on: its own, those it opened, and those the user let agents use; access \"read\" marks those the user lets agents only read (read_pane). For any other, Titan may ask the user when you send_text or read_pane there; if it is refused, ask the user to grant it.",
            "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": SCREENSHOT,
            "description": "A picture of Titan's window as the user sees it now: the sidebar, tabs, panes, this conversation's feed and any open sheet. Use it after changing Titan's own UI, or when the user asks about something on screen, to look instead of guessing. (For a web page in the browser pane, browser_screenshot.)",
            "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "titan_do",
            "description": format!("Run one of Titan's actions (titan_actions lists them) beside this conversation's pane; it changes what the user sees, so check the result. To run something the user should watch (a dev server, a build, tests), open a pane for it: action new_split with arguments {{\"direction\": \"right\", \"command\": \"npm run dev\"}} (and \"folder\" if not this one). The result's pane is the new pane's id. Don't assume the command started: wait a few seconds, then read it back with action read_pane, pane set to that id (arguments {{\"lines\": \"80\"}} for more than {READ_LINES} lines). Its text is the pane's latest output; running says whether its command still runs, and exitCode what it exited with. titan_panes lists the panes already open, so you can read one the user started. Do not start commands with send_text: it types into a shell, and needs pane set to one, such as a pane new_split opened. recipe with {{\"name\": NAME}} runs one of the user's recipes. If remote control is off, the error says how the user turns it on."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "description": "The action, like new_split, send_text, goto_tab or recipe."},
                    "arguments": {"type": "object", "additionalProperties": {"type": "string"},
                        "description": "Its arguments by name, like {\"direction\": \"down\", \"command\": \"swift test\"}."},
                    "pane": {"type": "string", "description": "The pane to act on, by the id new_split gave; this conversation's own pane when left out."}
                },
                "required": ["action"]
            }}),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> BTreeMap<String, String> {
        arguments(words).unwrap()
    }

    #[test]
    fn checks_requests_before_asking() {
        let r = request("new_split", &args(&["direction=right", "command=npm run dev", "pane=abc"]), Some("me"), &[], true).unwrap();
        assert_eq!(r.command.as_deref(), Some("npm run dev"));
        assert_eq!(r.target.as_deref(), Some("abc"));
        assert_eq!(r.pane.as_deref(), Some("me"));
        assert_eq!(r.agent, Some(true));
        assert_eq!(r.arguments, args(&["direction=right"]));

        assert!(request("read_pane", &args(&[]), None, &[], false).unwrap_err().contains("needs pane=ID"));
        assert!(request("read_pane", &args(&["pane=x", "lines=0"]), None, &[], false).is_err());
        assert!(request("read_pane", &args(&["pane=x", "lines=12"]), None, &[], false).is_ok());
        assert!(request("panes", &args(&["x=1"]), None, &[], false).is_err());
        // An agent's send_text with no pane would type into its own input.
        assert!(request("send_text", &args(&["text=hi"]), Some("me"), &[], true).unwrap_err().contains("Claude's own input"));
        assert!(request("send_text", &args(&["text=hi"]), Some("me"), &[], false).is_ok());
        assert!(request("frobnicate", &args(&[]), None, &[], false).unwrap_err().contains("isn't an action"));
        assert!(request("pr_comment", &args(&["file=a", "line=2"]), None, &[], false).unwrap_err().contains("needs text="));
        assert!(request("pr_ask", &args(&["file=a", "line=2"]), None, &[], false).is_ok());
        assert!(request("new_split", &args(&["float=maybe"]), None, &[], false).is_err());
    }

    #[test]
    fn recipes_take_plain_answers_only() {
        let recipes = vec!["Web app".to_string()];
        assert!(recipe(&args(&["name=web app", "env=staging"]), &recipes).is_ok());
        assert!(recipe(&args(&["name=web app", "env=a;rm -rf /"]), &recipes).unwrap_err().contains("characters"));
        assert!(recipe(&args(&["name=nope"]), &recipes).unwrap_err().contains("no recipe"));
        assert!(recipe(&args(&[]), &[]).unwrap_err().contains("no recipes"));
    }

    #[test]
    fn json_is_sorted_and_compact() {
        let mut r = Response::ok("read_pane", Some("p1".into()));
        r.exit_code = Some(0);
        assert_eq!(r.json(), r#"{"action":"read_pane","exitCode":0,"ok":true,"pane":"p1"}"#);
        let back: Response = serde_json::from_str(&r.json()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn tail_drops_the_empty_screen() {
        assert_eq!(tail("a\nb\nc\n\n   \n", 2), "b\nc");
        assert_eq!(tail("a", 5), "a");
    }

    #[test]
    fn lists_actions_and_panes() {
        let list = action_list(&[]);
        assert!(list.contains("new_split direction=right|down [command=CMD]"));
        assert!(list.contains("read_pane pane=ID [lines=N]"));
        let table = pane_table(&[Pane {
            id: "p1".into(),
            kind: "shell".into(),
            name: "zsh".into(),
            tab: Some(1),
            focused: Some(true),
            usable: Some(false),
            ..Default::default()
        }]);
        assert!(table.lines().nth(1).unwrap().starts_with("p1"));
        assert!(table.contains("tab 1*"));
    }
}
