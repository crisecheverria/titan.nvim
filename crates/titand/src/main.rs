//! `titand`: serves the host (`host.rs`) on a Unix socket. Each connection
//! stays open: its lines are commands, and it gets back the session list,
//! the feeds it opened and events. SIGINT, SIGTERM or a client's `quit`
//! lets go of the sessions, which keep running in titan-agentd.
//!
//! A second socket, `titand-tools.sock`, answers the sessions' own
//! `titan-mcp` helpers (Titan's tools: workers, past sessions).
//!
//!   titand [--socket PATH] [--state FILE] [--no-import] [--no-daemon]
//!          [--no-tools] [--claude PATH] [--env K=V]...

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use titand::host::{Host, Options};
use titand::pace::Pace;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn die(msg: &str) -> ! {
    eprintln!("titand: {msg}");
    std::process::exit(2)
}

enum Input {
    Joined(u64, Sender<String>),
    Line(u64, serde_json::Value),
    Left(u64),
    /// A call from a session's helper, and where its answer goes.
    Tool(Vec<u8>, titan_core::control::peer::SocketPeer, Sender<Vec<u8>>),
    /// titan_do or titan_panes from a session's helper.
    Control(Vec<u8>, titan_core::control::peer::SocketPeer, Sender<Vec<u8>>),
    /// A session said something: the next tick takes it in.
    Woken,
}

fn main() {
    let mut socket = titand::socket_path();
    let mut opts = Options {
        state_file: titand::store::default_file(),
        import_from: Some(titan_core::state::SavedState::file()),
        claude: None,
        env: Vec::new(),
        daemon: titan_core::agentd::client::shared(),
        tools: None,
        control: None,
        spaces_file: titand::spaces::default_file(),
        browser: titand::browser::Browser::find(),
        notify: None,
    };
    let mut notify = true;
    let mut tools = true;
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().unwrap_or_else(|| die(&format!("{flag} needs a value")));
        match flag.as_str() {
            "--socket" => socket = value().into(),
            "--state" => opts.state_file = value().into(),
            "--no-import" => {
                opts.import_from = None;
            }
            "--no-daemon" => opts.daemon = None,
            "--no-tools" => tools = false,
            "--no-browser" => opts.browser = None,
            "--no-notify" => notify = false,
            // A notification was clicked: tell the running titand, and go.
            "show" => {
                let key = value();
                let line = format!("{}\n", serde_json::json!({ "op": "show", "session": key }));
                match UnixStream::connect(&socket).and_then(|mut s| std::io::Write::write_all(&mut s, line.as_bytes())) {
                    Ok(()) => std::process::exit(0),
                    Err(e) => die(&format!("titand isn't answering on {}: {e}", socket.display())),
                }
            }
            "--claude" => opts.claude = Some(value().into()),
            "--env" => {
                let kv = value();
                let (k, v) = kv.split_once('=').unwrap_or_else(|| die("--env takes KEY=VALUE"));
                opts.env.push((k.into(), v.into()));
            }
            _ => die(&format!("unknown flag {flag}\nusage: titand [--socket PATH] [--state FILE] [--no-import] [--no-daemon] [--no-tools] [--no-browser] [--no-notify] [--claude PATH] [--env K=V]...")),
        }
    }
    if notify {
        opts.notify = titand::notify::Notifier::find().map(|n| (n, socket.clone()));
    }
    match &opts.browser {
        Some(b) => eprintln!("titand: the browser is Chrome DevTools MCP: {} {}", b.command.display(), b.args.join(" ")),
        None => eprintln!("titand: no browser: Chrome DevTools MCP can't run (no Chrome or npx), or TITAND_BROWSER=off"),
    }
    if UnixStream::connect(&socket).is_ok() {
        die(&format!("another titand answers on {}", socket.display()));
    }
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let (tx, inputs) = mpsc::channel();
    // Titan's tools, when its helper is built beside titand.
    let tools_socket = titand::tools::socket_beside(&socket);
    let mut tool_server = None;
    if tools && let Some(helper) = titan_core::control::helper() {
        let to_host = tx.clone();
        let answer: titan_core::control::socket::Answer = std::sync::Arc::new(move |line, peer| {
            let (reply, answered) = mpsc::channel();
            if to_host.send(Input::Tool(line, peer, reply)).is_err() {
                return titan_core::control::tools::result("titand is closing", true).to_string().into_bytes();
            }
            answered.recv().unwrap_or_else(|_| titan_core::control::tools::result("titand did not answer", true).to_string().into_bytes())
        });
        match titan_core::control::socket::LineServer::start(&tools_socket, answer) {
            Ok(server) => {
                tool_server = Some(server);
                opts.tools = Some((helper, tools_socket.clone()));
            }
            Err(e) => eprintln!("titand: no tools for sessions, couldn't listen on {}: {e}", tools_socket.display()),
        }
    }
    // titan_do and titan_panes: shells in Rex.
    let control_socket = titand::panes::socket_beside(&socket);
    let mut control_server = None;
    if opts.tools.is_some() {
        let to_host = tx.clone();
        let answer: titan_core::control::socket::Answer = std::sync::Arc::new(move |line, peer| {
            let (reply, answered) = mpsc::channel();
            let failed = |why: &str| titan_core::control::wire::Response::failure(why).json().into_bytes();
            if to_host.send(Input::Control(line, peer, reply)).is_err() {
                return failed("titand is closing");
            }
            answered.recv().unwrap_or_else(|_| failed("titand did not answer"))
        });
        match titan_core::control::socket::LineServer::start(&control_socket, answer) {
            Ok(server) => {
                control_server = Some(server);
                opts.control = Some(control_socket.clone());
            }
            Err(e) => eprintln!("titand: no shells for sessions, couldn't listen on {}: {e}", control_socket.display()),
        }
    }
    let mut host = Host::new(opts);
    let (mut pace, waker) = Pace::new(tx.clone(), || Input::Woken);
    host.wake_with(waker);
    let at = socket.clone();
    std::thread::spawn(move || listen(at, tx));

    while !STOP.load(Ordering::SeqCst) && !host.quitting() {
        for input in pace.next(&inputs, host.awaits()) {
            match input {
                Input::Joined(id, out) => host.join(id, out),
                Input::Line(id, v) => host.command(id, &v),
                Input::Left(id) => host.leave(id),
                Input::Tool(line, peer, reply) => {
                    let _ = reply.send(host.tool_call(&line, &peer).to_string().into_bytes());
                }
                Input::Control(line, peer, reply) => host.control_call(&line, &peer, reply),
                Input::Woken => {}
            }
        }
        host.tick();
    }
    host.shutdown();
    for server in [tool_server, control_server].into_iter().flatten() {
        server.stop();
    }
    let _ = std::fs::remove_file(&socket);
}

fn listen(path: PathBuf, tx: Sender<Input>) {
    let _ = std::fs::remove_file(&path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let listener = UnixListener::bind(&path).unwrap_or_else(|e| die(&format!("can't listen on {}: {e}", path.display())));
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    eprintln!("titand: listening on {}", path.display());
    let me = unsafe { libc::getuid() };
    let mut next = 0u64;
    for stream in listener.incoming().flatten() {
        // Only this user.
        if peer_uid(&stream) != Some(me) {
            continue;
        }
        next += 1;
        let id = next;
        let (out_tx, out_rx) = mpsc::channel::<String>();
        let Ok(writer) = stream.try_clone() else {
            continue;
        };
        std::thread::spawn(move || write_loop(writer, out_rx));
        let _ = tx.send(Input::Joined(id, out_tx));
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str(&line) {
                    Ok(v) => {
                        let _ = tx.send(Input::Line(id, v));
                    }
                    Err(e) => eprintln!("titand: a line that isn't JSON: {e}"),
                }
            }
            let _ = tx.send(Input::Left(id));
        });
    }
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    titan_core::control::socket::peer(stream).map(|p| p.uid)
}

/// A client's lines on a thread of its own, so a slow client never holds
/// the sessions up; what piles up meanwhile goes in one write.
fn write_loop(mut stream: UnixStream, rx: Receiver<String>) {
    while let Ok(first) = rx.recv() {
        let mut batch = first;
        while let Ok(more) = rx.try_recv() {
            batch.push_str(&more);
        }
        if stream.write_all(batch.as_bytes()).is_err() {
            return;
        }
    }
}
