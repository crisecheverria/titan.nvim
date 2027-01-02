//! `titan-mcp --acp-bridge --agent antigravity --command PATH [--resume ID]
//! [--model ID] [--effort LEVEL] [--permission-mode FLAG] [--mcp-config JSON]
//! [--prompt TEXT]`: run an agent over
//! ACP for a Titan session that speaks Claude Code's stream-json
//! (`titan_core::acp`). Titan's lines come on stdin and go back on stdout;
//! the agent is this process's child, on pipes. Either side ending ends
//! both. Swift Titan's `titan-ptyd --acp-bridge`.
//!
//! `--agent pi` runs pi the same way, over its own RPC (`titan_core::pi`),
//! with the extension that asks Titan before a tool runs.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio, exit};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use titan_core::acp::{AcpAgent, Given, Output, Start};

/// The translation for the agent: ACP's, or pi's.
enum Translator {
    Acp(titan_core::acp::Translator),
    Pi(titan_core::pi::Translator),
}

impl Translator {
    fn start(&mut self) -> Output {
        match self {
            Self::Acp(t) => t.start(),
            Self::Pi(t) => t.start(),
        }
    }

    fn titan_said(&mut self, message: &Value) -> Output {
        match self {
            Self::Acp(t) => t.from_titan(message),
            Self::Pi(t) => t.from_titan(message),
        }
    }

    fn agent_said(&mut self, message: &Value) -> Output {
        match self {
            Self::Acp(t) => t.from_agent(message),
            Self::Pi(t) => t.from_agent(message),
        }
    }
}

/// Pi's gate (`pi::GATE_EXTENSION`), written where pi can load it.
fn gate() -> Option<std::path::PathBuf> {
    let file = titan_core::paths::support_dir().join("pi").join("titan-gate.ts");
    std::fs::create_dir_all(file.parent()?).ok()?;
    if std::fs::read_to_string(&file).ok().as_deref() != Some(titan_core::pi::GATE_EXTENSION) {
        std::fs::write(&file, titan_core::pi::GATE_EXTENSION).ok()?;
    }
    Some(file)
}

struct Bridge {
    translator: Translator,
    agent_in: ChildStdin,
    child: Child,
}

impl Bridge {
    fn deliver(&mut self, output: Output) {
        for message in output.to_agent {
            write(&mut self.agent_in, &message);
        }
        let mut out = std::io::stdout().lock();
        for message in output.to_titan {
            write(&mut out, &message);
        }
        if output.finished {
            let _ = self.child.kill();
            exit(1);
        }
    }
}

fn write(to: &mut impl Write, message: &Value) {
    let mut line = serde_json::to_vec(message).unwrap_or_default();
    line.push(b'\n');
    let _ = to.write_all(&line);
    let _ = to.flush();
}

pub fn run(arguments: &[String]) -> ! {
    let value = |flag: &str| arguments.iter().position(|a| a == flag).and_then(|i| arguments.get(i + 1)).cloned();
    let Some(agent) = value("--agent").as_deref().and_then(AcpAgent::parse) else {
        eprintln!("titan-mcp --acp-bridge: --agent antigravity, mistral or pi");
        exit(2)
    };
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let start = Start {
        cwd: cwd.clone(), resume: value("--resume"), model: value("--model"), effort: value("--effort"), permission_mode: value("--permission-mode"),
        given: Given { mcp_config: value("--mcp-config"), prompt: value("--prompt") },
        history: arguments.iter().any(|a| a == "--history") };
    let command = value("--command").unwrap_or_else(|| agent.command().to_string());

    let (translator, agent_arguments) = match agent {
        AcpAgent::Pi => {
            // Without the gate nothing would ask before pi acts: only YOLO goes on.
            let gate = gate();
            if gate.is_none() && start.permission_mode.as_deref() != Some("bypassPermissions") {
                not_started(agent, &command, "Titan couldn't write the extension that asks before pi runs a tool");
            }
            let arguments = titan_core::pi::arguments(&start, gate.as_deref());
            (Translator::Pi(titan_core::pi::Translator::new(start)), arguments)
        }
        _ => (Translator::Acp(titan_core::acp::Translator::new(agent, start)), agent.arguments().iter().map(|a| a.to_string()).collect()),
    };
    let spawned = Command::new(&command).args(&agent_arguments).current_dir(&cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => not_started(agent, &command, &e.to_string()),
    };
    let agent_out = child.stdout.take().expect("piped");
    let agent_in = child.stdin.take().expect("piped");
    let bridge = Arc::new(Mutex::new(Bridge { translator, agent_in, child }));
    {
        let mut b = bridge.lock().unwrap();
        let first = b.translator.start();
        b.deliver(first);
    }

    // The agent's lines; its end is the bridge's.
    let from_agent = bridge.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(agent_out).lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            let mut b = from_agent.lock().unwrap();
            let output = b.translator.agent_said(&message);
            b.deliver(output);
        }
        exit(0);
    });

    // Titan's lines, here, until Titan closes stdin.
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let mut b = bridge.lock().unwrap();
        let output = b.translator.titan_said(&message);
        b.deliver(output);
    }
    let _ = bridge.lock().unwrap().child.kill();
    exit(0)
}

/// The agent didn't run: said in the feed, and Titan's questions answered
/// until it closes the bridge.
fn not_started(agent: AcpAgent, command: &str, error: &str) -> ! {
    let said = format!("{} isn't installed, or Titan can't find it ({command}): {error}", agent.name());
    let mut out = std::io::stdout().lock();
    write(&mut out, &json!({"type": "assistant", "uuid": titan_core::control::new_key(), "message": {"role": "assistant", "content": [{"type": "text", "text": said}]}}));
    write(&mut out, &json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "result": said}));
    drop(out);
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if let Ok(message) = serde_json::from_str::<Value>(&line)
            && message["type"] == "control_request"
        {
            let id = message["request_id"].as_str().unwrap_or("");
            write(&mut std::io::stdout().lock(), &json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": {}}}));
        }
    }
    exit(1)
}
