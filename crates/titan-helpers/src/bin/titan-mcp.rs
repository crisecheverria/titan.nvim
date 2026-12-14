//! `titan-mcp --agent KEY --socket PATH [--pane KEY] [--control PATH]
//! [--workers] [--space] [--workers-only] [--no-session-tools]`: the MCP
//! server Claude Code starts for Titan's tools (`titan_core::control::mcp`).
//! `titan-mcp --benji [--write] [--mail] [--sessions]`: Benji's tools for
//! any agent (`titan_core::control::benji_mcp`).
//! Also the ACP bridge (`--acp-bridge`, `acp_bridge.rs`) and the taint hook.

#[path = "../acp_bridge.rs"]
mod acp_bridge;

fn main() {
    titan_core::init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // An agent other than Claude, over ACP, in claude's place (`acp.rs`).
    if arguments.first().map(String::as_str) == Some(titan_core::acp::BRIDGE_FLAG) {
        acp_bridge::run(&arguments);
    }
    // Claude's PreToolUse hook (`taint.rs`): ask the person before sending
    // out from a conversation that has read outside content.
    if arguments.first().map(String::as_str) == Some(titan_core::taint::HOOK_FLAG) {
        taint_hook();
        return;
    }
    let stdin = std::io::stdin();
    // Benji's tools for any agent (`benji_mcp.rs`).
    if arguments.first().map(String::as_str) == Some(titan_core::control::benji_mcp::FLAG) {
        titan_core::control::benji_mcp::serve(&arguments, stdin.lock(), std::io::stdout(), &titan_core::control::assistant_socket());
        return;
    }
    titan_core::control::mcp::serve(&arguments, stdin.lock(), std::io::stdout(), &titan_core::control::control_socket());
}

/// Reads the call from stdin; asks Titan, over the pane's socket, only for
/// a call that sends out; prints "ask" when it must.
fn taint_hook() {
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let Ok(call) = serde_json::from_str::<serde_json::Value>(&input) else { return };
    let tainted = || {
        let pane = std::env::var("TITAN_PANE").ok()?;
        let socket = std::env::var("TITAN_BROWSER_SOCKET").ok()?;
        let request = serde_json::json!({"agent": pane, "tool": titan_core::taint::TOOL, "arguments": {}});
        let answer = titan_core::control::socket::call(std::path::Path::new(&socket), request.to_string().as_bytes(), std::time::Duration::from_secs(5))?;
        let answer: serde_json::Value = serde_json::from_slice(&answer).ok()?;
        let text = answer["content"][0]["text"].as_str()?;
        Some(text.strip_prefix("tainted: ").map(String::from))
    };
    if let Some(out) = titan_core::taint::hook(&call, tainted) {
        print!("{out}");
    }
}
