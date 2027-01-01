//! A session's words wake whoever runs the host, which may sleep until
//! then. In a file of its own: the environment is the process's.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::task::{Wake, Waker};
use std::time::Duration;

use serde_json::json;
use titan_core::ClaudeHome;
use titand::host::{Host, Options};

struct Tell(std::sync::Mutex<Sender<()>>);

impl Wake for Tell {
    fn wake(self: Arc<Self>) {
        let _ = self.0.lock().unwrap().send(());
    }
}

#[test]
fn a_reply_wakes_the_host_with_no_tick_between() {
    let dir = std::env::temp_dir().join(format!("titand-wake-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    // SAFETY: the only test here, before any session starts.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
        std::env::set_var("TITAN_GPUI_SCRIPT", "1");
        std::env::set_var("TITAN_GPUI_CONFIG", dir.join("titan-config"));
        std::env::set_var("TITAN_GPUI_SUPPORT_DIR", dir.join("support"));
    }
    std::fs::create_dir_all(dir.join("claude")).unwrap();
    ClaudeHome::at(dir.join("claude")).trust(&project).unwrap();
    let env = [("FAKE_LOG", dir.join("log").to_string_lossy().into_owned()), ("FAKE_MODE", "turns".into()), ("FAKE_DELAY", "50".into())];
    let mut host = Host::new(Options {
        state_file: dir.join("state.json"),
        import_from: None,
        claude: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../titan-core/tests/fake_claude.py")),
        env: env.map(|(k, v)| (k.to_string(), v)).to_vec(),
        daemon: None,
        tools: None,
        control: None,
        spaces_file: dir.join("spaces.json"),
        browser: None,
        notify: None,
    });
    let (tx, woken) = channel();
    host.wake_with(Waker::from(Arc::new(Tell(std::sync::Mutex::new(tx)))));
    let (out, lines) = channel();
    host.join(1, out);
    let key = host.create(project, None, None);
    host.command(1, &json!({ "op": "send", "session": key, "text": "hello" }));
    host.tick();
    // Ticked only when woken, the turn still comes to its end.
    let ended = |lines: &std::sync::mpsc::Receiver<String>| lines.try_iter().any(|l| l.contains("turn_ended"));
    while !ended(&lines) {
        woken.recv_timeout(Duration::from_secs(20)).expect("woken before the turn ended");
        host.tick();
    }
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}
