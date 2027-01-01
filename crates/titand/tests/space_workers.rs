//! A Space's session leads workers of its own and sets up checks, as any
//! session does: titand itself, on a socket, with a fake `claude`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titan_core::ClaudeHome;

fn git(dir: &Path, args: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
    assert!(Command::new("git").args(who).args(args).current_dir(dir).status().unwrap().success(), "git {args:?}");
}

fn commit(dir: &Path, file: &str) {
    std::fs::write(dir.join(file), "x\n").unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-q", "-m", file]);
}

/// titand in a folder of its own, ended and cleared away with the test.
struct Titand {
    dir: PathBuf,
    child: Child,
    lines: BufReader<UnixStream>,
}

impl Drop for Titand {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Titand {
    fn start(dir: PathBuf) -> Self {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../titan-core/tests/fake_claude.py");
        let socket = dir.join("t.sock");
        let mut titand = Command::new(env!("CARGO_BIN_EXE_titand"));
        titand.args(["--no-import", "--no-daemon", "--no-browser", "--no-notify", "--socket"]).arg(&socket);
        titand.arg("--state").arg(dir.join("support/titand/state.json")).arg("--claude").arg(fake);
        // Run from inside an agent, the fake would pass for an outside one.
        for (k, v) in [("FAKE_LOG", dir.join("log")), ("FAKE_MCP_DIR", dir.clone()), ("FAKE_DELAY", "20".into()), ("CLAUDECODE", "0".into()), ("AI_AGENT", "".into())] {
            titand.arg("--env").arg(format!("{k}={}", v.display()));
        }
        titand.env("CLAUDE_CONFIG_DIR", dir.join("claude")).env("TITAN_GPUI_SCRIPT", "1").env("TITAN_GPUI_CONFIG", dir.join("config"));
        titand.env("TITAN_GPUI_SUPPORT_DIR", dir.join("support"));
        let child = titand.stderr(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        let stream = loop {
            match UnixStream::connect(&socket) {
                Ok(s) => break s,
                Err(e) => assert!(Instant::now() < until, "titand doesn't answer: {e}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        Self { dir, child, lines: BufReader::new(stream) }
    }

    fn ask(&mut self, v: Value) {
        writeln!(self.lines.get_mut(), "{v}").unwrap();
    }

    fn until(&mut self, what: &str, want: impl Fn(&Value) -> bool) -> Value {
        loop {
            let mut line = String::new();
            self.lines.read_line(&mut line).unwrap_or_else(|e| panic!("no {what}: {e}"));
            let v = serde_json::from_str(&line).unwrap();
            if want(&v) {
                return v;
            }
        }
    }

    /// What `session`'s Claude is told when it calls Titan's `tool`.
    fn call(&mut self, session: &str, tool: &str, arguments: Value) -> String {
        self.ask(json!({ "op": "queue", "session": session, "text": format!("mcp {tool} {tool} {arguments}") }));
        let file = self.dir.join(format!("{tool}.json"));
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()) {
                return v["result"]["content"][0]["text"].as_str().map_or_else(|| v.to_string(), String::from);
            }
            assert!(Instant::now() < until, "no answer to {tool}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_spaces_session_starts_workers_from_its_own_work_and_sets_up_checks() {
    // Short: a socket's path is at most 104 bytes.
    let dir = std::fs::canonicalize("/tmp").unwrap().join(format!("titand-lead-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    for d in [&project, &dir.join("claude")] {
        std::fs::create_dir_all(d).unwrap();
    }
    git(&project, &["init", "-q", "-b", "main"]);
    commit(&project, "README.md");
    ClaudeHome::at(dir.join("claude")).trust(&project).unwrap();
    let mut titand = Titand::start(dir.clone());

    titand.ask(json!({ "op": "new_space", "req": 1, "name": "Dark mode", "goal": "add a dark theme", "folder": project }));
    let made = titand.until("Space", |v| v["req"] == 1);
    let lead = made["session"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
    titand.ask(json!({ "op": "open", "session": lead }));
    titand.until("reply to the brief", |v| v["session"] == json!(lead) && v.to_string().contains("reply to [Titan Space]"));
    // Claude knows only the tools its helper lists; the fake calls any.
    let started = std::fs::read_to_string(dir.join("log")).unwrap();
    assert!(started.contains("--workers"), "its helper isn't told to offer workers");
    // Committed in the Space alone.
    commit(&dir.join("project.worktrees/space-dark-mode"), "theme.css");

    let said = titand.call(&lead, "worker_start", json!({ "task": "count the files", "name": "Counter", "worktree": true }));
    assert!(said.starts_with("Started "), "{said}");
    let tree = said.split(", in ").nth(1).and_then(|s| s.split(". It is").next()).unwrap_or_else(|| panic!("{said}"));
    assert!(Path::new(tree).join("theme.css").is_file(), "the worker starts without the Space's work: {said}");
    titand.until("worker of the Space's", |v| v["sessions"].as_array().is_some_and(|all| all.iter().any(|s| s["parent"] == json!(lead) && s["title"] == "Counter")));

    let said = titand.call(&lead, "worker_schedule", json!({ "task": "run the checks", "every_minutes": 60 }));
    assert!(said.starts_with("Scheduled"), "{said}");
    let said = titand.call(&lead, "worker_watch_command", json!({ "task": "say what changed", "command": "true" }));
    assert!(said.starts_with("Watching"), "{said}");
}
