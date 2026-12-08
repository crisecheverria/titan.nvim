//! `titan-agentd [--socket PATH]`: keeps the GPUI app's Claude sessions
//! running while it is closed (`titan_core::agentd::server`). The app
//! starts it on demand; it leaves once it keeps nothing and nobody is
//! connected.

fn main() {
    titan_core::init();
    let arguments: Vec<String> = std::env::args().collect();
    let socket = arguments
        .iter()
        .position(|a| a == "--socket")
        .and_then(|i| arguments.get(i + 1))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(titan_core::agentd::client::socket_path);
    // The sessions are the person's, whoever started the app.
    for key in ["CLAUDECODE", "AI_AGENT", "TITAN_PANE", "TITAN_PANE_ID"] {
        // SAFETY: first thing in main, before any other thread exists.
        unsafe { std::env::remove_var(key) };
    }
    titan_core::agentd::server::run(&socket);
}
