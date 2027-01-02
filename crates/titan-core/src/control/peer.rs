//! Who is at the far end of a socket connection, and whether a coding agent
//! runs it (Swift's `SocketPeer` and `PeerProcess`): its uid, its pid, and
//! the agent above it in the process tree however it called (with its
//! environment emptied, say, or `node` retitled `pi`).

use std::collections::HashMap;

/// The process at the far end of a connection to one of Titan's sockets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SocketPeer {
    pub uid: u32,
    pub pid: i32,
    /// The coding agent it runs under, if any: Claude's Bash tool or the
    /// MCP helper Claude started, pi's or Codex's shell commands. The
    /// outermost one, so an agent that starts another is still known by
    /// the one the person started.
    pub agent: Option<i32>,
    /// What that agent is (`claude`, `pi`, `codex`), or what the peer's
    /// environment says it is (AI_AGENT, CLAUDECODE) when no agent process
    /// is above it.
    pub agent_name: Option<String>,
    /// The panes the agent was started in, from its own environment as it
    /// was when it started (TITAN_PANE, TITAN_PANE_ID), not from what a
    /// request says: where it may act as itself.
    pub agent_panes: Vec<String>,
}

impl SocketPeer {
    /// Run by a coding agent, by its process or its environment.
    pub fn is_agent(&self) -> bool {
        self.agent.is_some() || self.agent_name.is_some()
    }

    /// Benji's app, by the program it runs; not one an agent started: that
    /// is the agent, whatever it runs.
    pub fn is_benji(&self) -> bool {
        !self.is_agent() && self.pid > 0 && path(self.pid).is_some_and(|p| last_component(&p) == "titan-assistant")
    }

    /// Fill in the agent `pid` runs under, if any. `stop`: Titan itself.
    pub fn find_agent(&mut self, stop: i32) {
        if self.pid <= 0 {
            return;
        }
        if let Some(agent) = agent_ancestor(self.pid, stop) {
            self.agent = Some(agent);
            self.agent_name = agent_name(agent);
            let environment = process_arguments(agent).1;
            self.agent_panes =
                ["TITAN_PANE", "TITAN_PANE_ID"].iter().filter_map(|k| environment.get(*k)).filter(|v| !v.is_empty()).cloned().collect();
        } else {
            // A process left behind by an agent (its parent gone, so not
            // under it) still has the agent's environment, unless it was
            // emptied on purpose.
            self.agent_name = agent_marked(&process_arguments(self.pid).1);
        }
    }
}

/// Coding agents, by the name they run as: Claude Code, and those that run
/// in a shell and can run `titan` (pi retitles itself `pi`).
pub const AGENT_NAMES: &[&str] = &["claude", "pi", "codex", "opencode", "gemini", "aider", "amp", "goose", "crush", "cursor-agent", "agy"];

/// Their npm packages, for an agent run as `node <package>/cli.js`.
const AGENT_PACKAGES: &[(&str, &str)] = &[
    ("@anthropic-ai/claude-code", "claude"),
    ("pi-coding-agent", "pi"),
    ("@openai/codex", "codex"),
    ("opencode-ai", "opencode"),
    ("@google/gemini-cli", "gemini"),
];

const INTERPRETERS: &[&str] = &["node", "bun", "deno", "python", "sh", "bash", "zsh", "env"];

/// What agents set in their commands' environment.
pub const AGENT_MARKERS: &[&str] = &["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "AI_AGENT", "PI_CODING_AGENT"];

/// The agent an environment says it is run by: AI_AGENT (pi sets it),
/// CLAUDECODE (Claude Code's tools), PI_CODING_AGENT.
pub fn agent_marked(environment: &HashMap<String, String>) -> Option<String> {
    if environment.get("CLAUDECODE").map(String::as_str) == Some("1") {
        return Some("claude".into());
    }
    if environment.get("PI_CODING_AGENT").map(String::as_str) == Some("true") {
        return Some("pi".into());
    }
    environment.get("AI_AGENT").filter(|n| !n.is_empty()).cloned()
}

fn last_component(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Which agent `pid` is: its binary's name (`claude`, `codex`), or that of a
/// script run as one (`node …/bin/pi`), or its npm package; none when it is
/// none.
pub fn agent_name(pid: i32) -> Option<String> {
    if let Some(path) = path(pid) {
        let name = last_component(&path);
        if AGENT_NAMES.contains(&name) {
            return Some(name.into());
        }
    }
    agent_in_arguments(&process_arguments(pid).0)
}

/// argv[0], and argv[1] only after an interpreter: `vim pi` is vim.
pub fn agent_in_arguments(words: &[String]) -> Option<String> {
    for (index, word) in words.iter().take(2).enumerate() {
        if index == 1 && !INTERPRETERS.iter().any(|i| last_component(&words[0]).to_lowercase().starts_with(i)) {
            break;
        }
        let name = last_component(word);
        if AGENT_NAMES.contains(&name) {
            return Some(name.into());
        }
        if let Some((_, agent)) = AGENT_PACKAGES.iter().find(|(package, _)| word.contains(package)) {
            return Some((*agent).into());
        }
    }
    None
}

/// The outermost agent above `pid`, or `pid` itself: an agent that starts
/// another (`pi -p` from pi's bash) is still the first one. The walk stops
/// at `stop` (Titan) and at Titan's MCP helper's parents' daemon, so what
/// started Titan is not taken for the caller.
pub fn agent_ancestor(pid: i32, stop: i32) -> Option<i32> {
    let mut current = pid;
    let mut seen = Vec::new();
    let mut found = None;
    while current > 1 && current != stop && seen.len() < 64 && !seen.contains(&current) {
        seen.push(current);
        if current != pid && path(current).is_some_and(|p| last_component(&p) == "titan-ptyd") {
            break;
        }
        if agent_name(current).is_some() {
            found = Some(current);
        }
        let Some(next) = parent(current) else { break };
        current = next;
    }
    found
}

/// argv and environment from KERN_PROCARGS2's layout: argc, the executable's
/// path, NULs, argv, then the environment.
pub fn parse_procargs(buffer: &[u8]) -> (Vec<String>, HashMap<String, String>) {
    if buffer.len() <= 4 {
        return (Vec::new(), HashMap::new());
    }
    let argc = i32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]).max(0) as usize;
    let size = buffer.len();
    let mut index = 4;
    while index < size && buffer[index] != 0 {
        index += 1;
    }
    while index < size && buffer[index] == 0 {
        index += 1;
    }
    let mut arguments = Vec::new();
    while index < size && arguments.len() < argc {
        let start = index;
        while index < size && buffer[index] != 0 {
            index += 1;
        }
        arguments.push(String::from_utf8_lossy(&buffer[start..index]).into_owned());
        index += 1;
    }
    // A program that retitles itself (node's process.title, as pi does)
    // writes over its argv and pads it with NULs, so the environment is
    // found as the words that are NAME=value after it.
    let mut environment = HashMap::new();
    for word in buffer[index.min(size)..].split(|&b| b == 0) {
        let text = String::from_utf8_lossy(word);
        if let Some((name, value)) = text.split_once('=')
            && !name.is_empty()
        {
            environment.insert(name.to_string(), value.to_string());
        }
    }
    (arguments, environment)
}

#[cfg(target_os = "macos")]
mod os {
    use std::collections::HashMap;

    pub fn parent(pid: i32) -> Option<i32> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the buffer is a proc_bsdinfo of the size given.
        let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
        (n == size).then_some(info.pbi_ppid as i32)
    }

    fn procargs(pid: i32) -> Option<Vec<u8>> {
        let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size: libc::size_t = 0;
        // SAFETY: sysctl with a null buffer reports the size.
        if unsafe { libc::sysctl(name.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size <= 4 {
            return None;
        }
        let mut buffer = vec![0u8; size];
        // SAFETY: the buffer holds `size` bytes.
        if unsafe { libc::sysctl(name.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
            return None;
        }
        buffer.truncate(size);
        Some(buffer)
    }

    /// The program it runs. A process whose program file has since been
    /// replaced has no path any more; then the path it was started from.
    pub fn path(pid: i32) -> Option<String> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer holds the size given.
        let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if n > 0 {
            return Some(String::from_utf8_lossy(&buffer[..n as usize]).into_owned());
        }
        let args = procargs(pid)?;
        let end = args[4..].iter().position(|&b| b == 0).map_or(args.len(), |e| e + 4);
        let path = String::from_utf8_lossy(&args[4..end]).into_owned();
        path.starts_with('/').then_some(path)
    }

    pub fn process_arguments(pid: i32) -> (Vec<String>, HashMap<String, String>) {
        procargs(pid).map(|b| super::parse_procargs(&b)).unwrap_or_default()
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    use std::collections::HashMap;

    pub fn parent(pid: i32) -> Option<i32> {
        // pid (comm) state ppid …; comm may hold spaces and parentheses.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let close = stat.rfind(')')?;
        stat[close + 1..].split_whitespace().nth(1)?.parse().ok()
    }

    pub fn path(pid: i32) -> Option<String> {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
    }

    pub fn process_arguments(pid: i32) -> (Vec<String>, HashMap<String, String>) {
        let words = |file: &str| -> Vec<String> {
            std::fs::read(format!("/proc/{pid}/{file}"))
                .map(|d| d.split(|&b| b == 0).filter(|w| !w.is_empty()).map(|w| String::from_utf8_lossy(w).into_owned()).collect())
                .unwrap_or_default()
        };
        let environment = words("environ")
            .into_iter()
            .filter_map(|t| t.split_once('=').filter(|(n, _)| !n.is_empty()).map(|(n, v)| (n.to_string(), v.to_string())))
            .collect();
        (words("cmdline"), environment)
    }
}

pub use os::{parent, path, process_arguments};

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn names_agents_by_their_arguments() {
        assert_eq!(agent_in_arguments(&words(&["/usr/local/bin/claude", "-p"])), Some("claude".into()));
        assert_eq!(agent_in_arguments(&words(&["node", "/x/node_modules/@openai/codex/bin/codex.js"])), Some("codex".into()));
        assert_eq!(agent_in_arguments(&words(&["node", "/x/bin/pi"])), Some("pi".into()));
        // `vim pi` is vim.
        assert_eq!(agent_in_arguments(&words(&["vim", "pi"])), None);
        assert_eq!(agent_in_arguments(&words(&["zsh", "-l"])), None);
    }

    #[test]
    fn reads_procargs_even_when_retitled() {
        let mut buffer = 2i32.to_ne_bytes().to_vec();
        buffer.extend(b"/usr/bin/node\0\0\0node\0cli.js\0HOME=/h\0TITAN_PANE=p1\0");
        let (args, env) = parse_procargs(&buffer);
        assert_eq!(args, words(&["node", "cli.js"]));
        assert_eq!(env.get("TITAN_PANE").map(String::as_str), Some("p1"));
        // Retitled: argv written over and padded with NULs.
        let mut buffer = 2i32.to_ne_bytes().to_vec();
        buffer.extend(b"/usr/bin/node\0\0pi\0\0\0\0\0\0\0\0AI_AGENT=pi\0");
        let (args, env) = parse_procargs(&buffer);
        assert_eq!(args[0], "pi");
        assert_eq!(agent_marked(&env), Some("pi".into()));
    }

    #[test]
    fn markers() {
        let env = |k: &str, v: &str| HashMap::from([(k.to_string(), v.to_string())]);
        assert_eq!(agent_marked(&env("CLAUDECODE", "1")), Some("claude".into()));
        assert_eq!(agent_marked(&env("PI_CODING_AGENT", "true")), Some("pi".into()));
        assert_eq!(agent_marked(&env("AI_AGENT", "")), None);
    }

    #[test]
    fn finds_this_process_and_its_parent() {
        let me = std::process::id() as i32;
        assert!(parent(me).is_some_and(|p| p > 0));
        assert!(path(me).is_some_and(|p| p.starts_with('/')));
        let (args, env) = process_arguments(me);
        assert!(!args.is_empty());
        assert!(env.contains_key("PATH") || env.contains_key("HOME"));
    }

    /// An agent found by its process: a child run by a script named
    /// `claude`, with TITAN_PANE in that script's environment. macOS hides
    /// the environment of Apple's own binaries (/bin/sh), not of others
    /// (claude, node), so the script runs on an interpreter of the person's.
    #[test]
    fn finds_the_agent_above_a_process() {
        let path = std::env::var("PATH").unwrap_or_default();
        let Some(python) = path
            .split(':')
            .filter(|d| !d.starts_with("/usr/bin") && !d.starts_with("/bin"))
            .map(|d| std::path::Path::new(d).join("python3"))
            .find(|p| p.is_file())
        else {
            eprintln!("skipped: no python3 outside /usr/bin");
            return;
        };
        let dir = std::env::temp_dir().join(format!("titan-peer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let claude = dir.join("claude");
        std::fs::write(
            &claude,
            "import subprocess, sys\np = subprocess.Popen(['/bin/sleep', '5'])\nprint(p.pid, flush=True)\np.wait()\n",
        )
        .unwrap();
        let mut child = std::process::Command::new(&python)
            .arg(&claude)
            .env("TITAN_PANE", "pane-7")
            .env_remove("TITAN_PANE_ID")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        let sleeper: i32 = line.trim().parse().unwrap();
        let mut peer = SocketPeer { uid: 0, pid: sleeper, ..Default::default() };
        peer.find_agent(std::process::id() as i32);
        assert_eq!(peer.agent, Some(child.id() as i32));
        assert_eq!(peer.agent_name.as_deref(), Some("claude"));
        assert_eq!(peer.agent_panes, vec!["pane-7".to_string()]);
        let _ = child.kill();
        let _ = std::process::Command::new("kill").arg(sleeper.to_string()).status();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
