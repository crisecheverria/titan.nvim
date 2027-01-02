//! Sessions with another agent than Claude, over ACP: a stand-in for it
//! (titan-core's fake_acp.py), run by titan-mcp's bridge.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titand::host::{Host, Options};

const WAIT: Duration = Duration::from_secs(20);

fn opts(dir: &Path) -> Options {
    Options {
        state_file: dir.join("titand/state.json"),
        import_from: None,
        claude: None,
        env: vec![("FAKE_ACP_LOG".into(), dir.join("acp.jsonl").to_string_lossy().into())],
        daemon: None,
        tools: Some((dir.join("titan-mcp"), dir.join("tools.sock"))),
        control: None,
        spaces_file: dir.join("titand/spaces.json"),
        browser: None,
        notify: None,
    }
}

/// Ticks until `f` has something in what the client is sent.
fn until<T>(host: &mut Host, rx: &Receiver<String>, what: &str, f: impl Fn(&Value) -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        host.tick();
        for text in rx.try_iter() {
            if let Some(found) = text.lines().filter_map(|l| serde_json::from_str(l).ok()).find_map(|v| f(&v)) {
                return found;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no {what}");
}

fn turn_ended(v: &Value) -> Option<()> {
    (v["event"] == "turn_ended").then_some(())
}

/// The agent's own record of what it was sent.
fn asked(dir: &Path, method: &str) -> Vec<Value> {
    let log = std::fs::read_to_string(dir.join("acp.jsonl")).unwrap_or_default();
    log.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["method"] == method).collect()
}

#[test]
fn a_session_with_mistral_comes_back_as_mistral() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bin: PathBuf = root.join("../../target/debug");
    assert!(bin.join("titan-mcp").is_file(), "build titan-mcp first: cargo build -p titan-cli");
    let dir = std::env::temp_dir().join(format!("titand-agents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    // SAFETY: this file's only test, before any session starts.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
        std::env::set_var("TITAN_GPUI_SCRIPT", "1");
        std::env::set_var("TITAN_GPUI_CONFIG", dir.join("config"));
        std::env::set_var("TITAN_GPUI_SUPPORT_DIR", dir.join("support"));
        std::env::set_var("TITAN_GPUI_BIN", &bin);
        std::env::set_var("TITAN_GPUI_ACP_COMMAND", root.join("../titan-core/tests/fake_acp.py"));
    }
    let connect = |host: &mut Host| {
        let (tx, rx) = mpsc::channel();
        host.join(1, tx);
        rx
    };

    let mut host = Host::new(opts(&dir));
    let rx = connect(&mut host);
    host.command(1, &json!({ "op": "new", "req": 1, "cwd": project, "agent": "nobody" }));
    let error = until(&mut host, &rx, "refusal", |v| v["error"].as_str().map(String::from));
    assert_eq!(error, "There is no agent nobody.");

    host.command(1, &json!({ "op": "new", "req": 2, "cwd": project, "agent": "mistral" }));
    let key = until(&mut host, &rx, "session", |v| (v["type"] == "created").then(|| v["session"].as_str().unwrap().to_string()));
    host.command(1, &json!({ "op": "open", "session": key }));
    host.command(1, &json!({ "op": "send", "session": key, "text": "hello" }));
    until(&mut host, &rx, "end of the turn", turn_ended);
    let one = host.list()["sessions"][0].clone();
    // Not Claude's trust question, for a folder Claude was never in.
    assert_eq!((&one["agent"], &one["title"], &one["needs_you"]), (&json!("Mistral"), &json!("Mistral"), &json!(false)));
    assert_eq!(one["model"], "Gemini 4 Neon", "as it names it");
    let given = asked(&dir, "session/new")[0]["params"]["mcpServers"].to_string();
    assert!(given.contains("titan"), "it has Titan's tools: {given}");
    host.command(1, &json!({ "op": "workflows", "req": 3, "session": key }));
    let said = until(&mut host, &rx, "answer about workflows", |v| (v["type"] == "workflows").then(|| v["text"].to_string()));
    assert!(said.contains("Mistral has no workflows"), "{said}");
    host.shutdown();

    let mut host = Host::new(opts(&dir));
    let rx = connect(&mut host);
    assert_eq!(host.list()["sessions"][0]["agent"], "Mistral");
    host.command(1, &json!({ "op": "open", "session": key }));
    host.command(1, &json!({ "op": "send", "session": key, "text": "again" }));
    let models = until(&mut host, &rx, "models", |v| v["status"]["models"].as_array().filter(|m| !m.is_empty()).cloned());
    assert_eq!(models, [json!({ "id": "gemini-4-neon", "name": "Gemini 4 Neon" })]);
    until(&mut host, &rx, "end of the turn", turn_ended);
    assert_eq!(asked(&dir, "session/load").len(), 1, "the same conversation");
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
