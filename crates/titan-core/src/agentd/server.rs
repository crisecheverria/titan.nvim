//! `titan-agentd`: keeps Claude sessions running while the app is closed
//! (Swift's `titan-ptyd` agent socket, `Agents.swift`).
//!
//! Each session is `claude -p` on pipes plus a log of every line in and out
//! since it started. Claude's transcript has the conversation before that;
//! the log has what the transcript lacks (a permission prompt still
//! waiting, the reply arriving), so an app that attaches later replays it
//! and the feed is exactly as it would have been. Messages queued for the
//! end of a turn are kept here too, so they go in with the app closed.
//!
//! One thread owns all the state (`run`'s loop); sockets and pipes are read
//! and written on threads of their own that only pass bytes to it. It
//! leaves once it has no sessions and nobody is connected.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::wire::{Decoder, Id, Message, Queued, SessionInfo, Spawn, VERSION};
use crate::keep_awake::KeepAwake;

/// How long an idle session is kept with no app showing it. Its transcript
/// has the whole conversation by then, so the app resumes it from there; a
/// running turn or a waiting prompt is never ended.
/// `TITAN_AGENT_IDLE_SECONDS` changes it (checks).
pub fn forget_idle_after() -> Duration {
    std::env::var("TITAN_AGENT_IDLE_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .map(Duration::from_secs_f64)
        .unwrap_or(Duration::from_secs(30 * 60))
}

enum Event {
    Connected(u64, Sender<Vec<u8>>),
    Received(u64, Message),
    Disconnected(u64),
    Stdout(Id, Vec<u8>),
    Stderr(Id, Vec<u8>),
    StdoutClosed(Id),
    Exited(Id, i32),
    Tick,
}

enum Entry {
    Out(Vec<u8>),
    Err(Vec<u8>),
    Sent(Vec<u8>),
}

struct Agent {
    command: Vec<String>,
    cwd: Option<String>,
    pid: i32,
    started_at: f64,
    running: bool,
    status: i32,
    /// The app showing it; at most one.
    client: Option<u64>,
    /// When the last app showing it went away.
    detached_at: Option<Instant>,
    /// Every line, in order, except the partial-message deltas.
    log: Vec<Entry>,
    /// Deltas since the last complete message: the reply still arriving.
    partials: Vec<Vec<u8>>,
    /// When the message that started the running turn went in.
    busy_since: Option<f64>,
    /// Permission prompts Claude waits on.
    waiting_on: Vec<String>,
    stdin: Option<Sender<Vec<u8>>>,
    out_closed: bool,
    exit_status: Option<i32>,
    queue: Vec<(String, Vec<u8>)>,
    /// Interrupted: the turn that ends next is not followed by the queue.
    hold_queue: bool,
    /// Results still to come, counted as the session counts them.
    owed: u32,
    turn_open: bool,
}

impl Agent {
    fn is_idle(&self) -> bool {
        self.busy_since.is_none() && self.waiting_on.is_empty()
    }

    fn is_working(&self) -> bool {
        self.running && self.busy_since.is_some() && self.waiting_on.is_empty()
    }
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.)
}

struct Daemon {
    agents: HashMap<Id, Agent>,
    clients: HashMap<u64, Sender<Vec<u8>>>,
    events: Sender<Event>,
    awake: KeepAwake,
}

/// Serve `socket` until there is nothing left to keep. Returns at once when
/// another daemon already serves it.
pub fn run(socket: &Path) {
    run_with(socket, forget_idle_after());
}

/// As `run`, letting idle sessions nobody watches go after `idle`.
pub fn run_with(socket: &Path, idle: Duration) {
    // Not tied to whoever started us: a hangup or a closed pipe must not
    // end the sessions.
    // SAFETY: setting dispositions before any thread of ours exists.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    if UnixStream::connect(socket).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(socket);
    if let Some(dir) = socket.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(listener) = UnixListener::bind(socket) else { return };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600));
    }
    let (tx, rx) = mpsc::channel::<Event>();
    let accept = tx.clone();
    std::thread::spawn(move || {
        for (id, stream) in (1u64..).zip(listener.incoming().flatten()) {
            serve_client(id, stream, accept.clone());
        }
    });
    let interval = Duration::from_secs_f64((idle.as_secs_f64() / 2.).clamp(1., 15.));
    let ticker = tx.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(interval);
            if ticker.send(Event::Tick).is_err() {
                break;
            }
        }
    });
    let mut daemon = Daemon { agents: HashMap::new(), clients: HashMap::new(), events: tx, awake: KeepAwake::new("Claude is working in Titan") };
    daemon.run_loop(rx, socket, idle);
}

/// A client's reader and writer, each on a thread of its own.
fn serve_client(id: u64, stream: UnixStream, events: Sender<Event>) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
    let _ = events.send(Event::Connected(id, out_tx));
    std::thread::spawn(move || {
        for frame in out_rx {
            if writer.write_all(&frame).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(std::net::Shutdown::Both);
    });
    std::thread::spawn(move || {
        let mut reader = stream;
        let mut decoder = Decoder::default();
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for m in decoder.feed(&buffer[..n]) {
                        if events.send(Event::Received(id, m)).is_err() {
                            return;
                        }
                    }
                    if decoder.corrupt {
                        break;
                    }
                }
            }
        }
        let _ = events.send(Event::Disconnected(id));
    });
}

impl Daemon {
    fn run_loop(&mut self, rx: Receiver<Event>, socket: &Path, idle: Duration) {
        for event in rx {
            match event {
                Event::Connected(id, writer) => {
                    self.clients.insert(id, writer);
                }
                Event::Received(client, message) => self.handle(client, message),
                Event::Disconnected(client) => {
                    self.clients.remove(&client);
                    for agent in self.agents.values_mut() {
                        if agent.client == Some(client) {
                            agent.client = None;
                            agent.detached_at = Some(Instant::now());
                        }
                    }
                }
                Event::Stdout(id, line) => self.stdout(id, line),
                Event::Stderr(id, line) => {
                    if let Some(agent) = self.agents.get_mut(&id) {
                        agent.log.push(Entry::Err(line.clone()));
                        let client = agent.client;
                        self.send_line(client, Message::Stderr { id, data: with_newline(line) });
                    }
                }
                Event::StdoutClosed(id) => {
                    if let Some(agent) = self.agents.get_mut(&id) {
                        agent.out_closed = true;
                    }
                    self.finish_if_done(id);
                }
                Event::Exited(id, status) => {
                    if let Some(agent) = self.agents.get_mut(&id) {
                        agent.exit_status = Some(status);
                    }
                    self.finish_if_done(id);
                }
                Event::Tick => {
                    self.end_forgotten(idle);
                    self.update_awake();
                    if self.agents.is_empty() && self.clients.is_empty() {
                        let _ = std::fs::remove_file(socket);
                        return;
                    }
                }
            }
        }
    }

    fn send(&self, client: u64, message: Message) {
        if let Some(writer) = self.clients.get(&client) {
            let _ = writer.send(message.encode());
        }
    }

    fn send_line(&self, client: Option<u64>, message: Message) {
        if let Some(c) = client {
            self.send(c, message);
        }
    }

    fn handle(&mut self, client: u64, message: Message) {
        match message {
            Message::Hello { .. } => self.send(client, Message::Welcome { version: VERSION, pid: std::process::id() as i32 }),
            Message::Spawn(request) => self.spawn(request, client),
            Message::Attach { id } => self.attach(id, client),
            Message::Input { id, data } => {
                if let Some(agent) = self.agents.get_mut(&id) {
                    write_lines(agent, &data);
                }
            }
            Message::Close { id } => {
                if let Some(agent) = self.agents.get_mut(&id) {
                    terminate(agent);
                }
            }
            Message::List => {
                let list = self
                    .agents
                    .iter()
                    .map(|(id, a)| SessionInfo {
                        id: *id,
                        command: a.command.clone(),
                        cwd: a.cwd.clone(),
                        running: a.running,
                        pid: Some(a.pid),
                        working: a.is_working(),
                    })
                    .collect();
                self.send(client, Message::Sessions(list));
            }
            Message::Signal { id, signal } => {
                if let Some(agent) = self.agents.get_mut(&id) {
                    if signal == libc::SIGINT && agent.busy_since.is_some() {
                        agent.hold_queue = true;
                    }
                    if agent.running {
                        // SAFETY: our own child, not yet reaped (running).
                        unsafe { libc::kill(agent.pid, signal) };
                    }
                }
            }
            Message::Enqueue(Queued { id, item, line }) => {
                if let Some(agent) = self.agents.get_mut(&id) {
                    agent.queue.push((item, line.into_bytes()));
                    // The turn may have ended on the way here.
                    if agent.busy_since.is_none() {
                        self.flush_queue(id);
                    }
                }
            }
            Message::Dequeue { id, item } => {
                if let Some(agent) = self.agents.get_mut(&id) {
                    agent.queue.retain(|(i, _)| *i != item);
                }
            }
            _ => {}
        }
    }

    fn spawn(&mut self, request: Spawn, client: u64) {
        let id = request.id;
        if self.agents.contains_key(&id) {
            self.send(client, Message::Failed { id: Some(id), reason: "cannot create".into() });
            return;
        }
        let mut command = Command::new(&request.executable);
        command.args(&request.arguments).env_clear().envs(request.env.iter().cloned());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(cwd) = request.cwd.as_ref().filter(|c| Path::new(c).is_dir()) {
            command.current_dir(cwd);
        }
        // The daemon ignores SIGHUP and SIGPIPE to outlive the app; ignored
        // signals survive exec, and Claude's own children would inherit them.
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.send(client, Message::Failed { id: Some(id), reason: format!("spawn failed: {e}") });
                return;
            }
        };
        let pid = child.id() as i32;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
        // A big image never stalls the daemon: what doesn't fit in the
        // pipe waits here for Claude to read.
        std::thread::spawn(move || {
            for line in in_rx {
                if stdin.write_all(&line).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::with_capacity(256 * 1024, stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.strip_suffix(b"\n").unwrap_or(&line).to_vec();
                        if !trimmed.is_empty() && events.send(Event::Stdout(id, trimmed)).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = events.send(Event::StdoutClosed(id));
        });
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.strip_suffix(b"\n").unwrap_or(&line).to_vec();
                        if events.send(Event::Stderr(id, trimmed)).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        let events = self.events.clone();
        std::thread::spawn(move || {
            use std::os::unix::process::ExitStatusExt;
            let status = child.wait().map(|s| s.code().unwrap_or_else(|| s.signal().unwrap_or(0))).unwrap_or(-1);
            let _ = events.send(Event::Exited(id, status));
        });
        let started_at = now();
        self.agents.insert(
            id,
            Agent {
                command: std::iter::once(request.executable).chain(request.arguments).collect(),
                cwd: request.cwd,
                pid,
                started_at,
                running: true,
                status: 0,
                client: Some(client),
                detached_at: None,
                log: Vec::new(),
                partials: Vec::new(),
                busy_since: None,
                waiting_on: Vec::new(),
                stdin: Some(in_tx),
                out_closed: false,
                exit_status: None,
                queue: Vec::new(),
                hold_queue: false,
                owed: 0,
                turn_open: false,
            },
        );
        self.send(client, Message::Spawned { id, running: true, started_at, busy_since: None });
        self.send(client, Message::CaughtUp { id });
    }

    /// The log first, then live lines: the feed rebuilt as it was.
    fn attach(&mut self, id: Id, client: u64) {
        let Some(agent) = self.agents.get_mut(&id) else {
            self.send(client, Message::Failed { id: Some(id), reason: "no such session".into() });
            return;
        };
        if let Some(previous) = agent.client.filter(|c| *c != client)
            && let Some(w) = self.clients.get(&previous) {
                let _ = w.send(Message::Failed { id: Some(id), reason: "attached elsewhere".into() }.encode());
            }
        agent.client = Some(client);
        agent.detached_at = None;
        let Some(writer) = self.clients.get(&client) else { return };
        let send = |m: Message| {
            let _ = writer.send(m.encode());
        };
        send(Message::Spawned { id, running: agent.running, started_at: agent.started_at, busy_since: agent.busy_since });
        for entry in &agent.log {
            send(match entry {
                Entry::Out(l) => Message::Output { id, data: with_newline(l.clone()) },
                Entry::Err(l) => Message::Stderr { id, data: with_newline(l.clone()) },
                Entry::Sent(l) => Message::Sent { id, data: with_newline(l.clone()) },
            });
        }
        for line in &agent.partials {
            send(Message::Output { id, data: with_newline(line.clone()) });
        }
        for (item, line) in &agent.queue {
            send(Message::QueuedLine(Queued { id, item: item.clone(), line: String::from_utf8_lossy(line).into_owned() }));
        }
        send(Message::CaughtUp { id });
        if !agent.running {
            send(Message::Exited { id, status: agent.status });
            self.agents.remove(&id);
        }
    }

    fn stdout(&mut self, id: Id, line: Vec<u8>) {
        let Some(agent) = self.agents.get_mut(&id) else { return };
        // Stream deltas are most of the lines and need no decoding.
        let delta = line.len() >= 10 && contains(&line[..line.len().min(48)], br#""type":"stream_event""#);
        let event: Option<Value> = if delta { None } else { serde_json::from_slice(&line).ok() };
        let kind = if delta { "stream_event" } else { event.as_ref().and_then(|e| e["type"].as_str()).unwrap_or("") };
        let mut ended = false;
        match kind {
            "stream_event" => agent.partials.push(line.clone()),
            "assistant" => {
                agent.partials.clear();
                agent.log.push(Entry::Out(line.clone()));
            }
            "result" => {
                agent.partials.clear();
                agent.turn_open = false;
                agent.owed = agent.owed.saturating_sub(1);
                // More owed: a message sent during it runs next.
                if agent.owed == 0 {
                    agent.busy_since = None;
                    ended = true;
                }
                agent.log.push(Entry::Out(line.clone()));
            }
            "user" => {
                if event.as_ref().is_some_and(|e| e["isReplay"] == true) {
                    if agent.turn_open {
                        agent.owed = agent.owed.saturating_sub(1);
                    } else {
                        agent.turn_open = true;
                    }
                }
                agent.log.push(Entry::Out(line.clone()));
            }
            "control_request" => {
                if let Some(e) = &event
                    && e["request"]["subtype"] == "can_use_tool"
                    && let Some(rid) = e["request_id"].as_str()
                {
                    agent.waiting_on.push(rid.to_string());
                }
                agent.log.push(Entry::Out(line.clone()));
            }
            "control_cancel_request" => {
                if let Some(rid) = event.as_ref().and_then(|e| e["request_id"].as_str()) {
                    agent.waiting_on.retain(|r| r != rid);
                }
                agent.log.push(Entry::Out(line.clone()));
            }
            _ => agent.log.push(Entry::Out(line.clone())),
        }
        let client = agent.client;
        self.send_line(client, Message::Output { id, data: with_newline(line) });
        // After the result went to the app, so the new turn starts after the
        // old one ends there too.
        if ended {
            let agent = self.agents.get_mut(&id).unwrap();
            if agent.hold_queue {
                agent.hold_queue = false;
            } else {
                self.flush_queue(id);
            }
        }
        self.update_awake();
    }

    /// The next queued line, as a turn of its own.
    fn flush_queue(&mut self, id: Id) {
        let Some(agent) = self.agents.get_mut(&id) else { return };
        if !agent.running || agent.queue.is_empty() {
            return;
        }
        let (item, line) = agent.queue.remove(0);
        write_lines(agent, &line);
        let client = agent.client;
        self.send_line(client, Message::Flushed { id, item });
        self.update_awake();
    }

    /// Reported once stdout is drained as well, so the last reply is never
    /// behind the exit.
    fn finish_if_done(&mut self, id: Id) {
        let Some(agent) = self.agents.get_mut(&id) else { return };
        let (true, Some(status), true) = (agent.out_closed, agent.exit_status, agent.running) else { return };
        agent.running = false;
        agent.status = status;
        agent.owed = 0;
        agent.busy_since = None;
        agent.waiting_on.clear();
        agent.stdin = None;
        if let Some(client) = agent.client {
            self.send(client, Message::Exited { id, status });
            self.agents.remove(&id);
        }
        // Unattached: kept, with its log, until an app attaches.
        self.update_awake();
    }

    /// Each idle Claude process holds a few hundred megabytes; one nobody
    /// has looked at for a while is ended, to be resumed when next shown.
    fn end_forgotten(&mut self, idle: Duration) {
        let mut gone = Vec::new();
        for (id, agent) in self.agents.iter_mut() {
            let Some(detached) = agent.detached_at.filter(|_| agent.client.is_none()) else { continue };
            if !agent.running && detached.elapsed() > Duration::from_secs(24 * 3600) {
                gone.push(*id);
            } else if agent.running && agent.is_idle() && detached.elapsed() > idle {
                terminate(agent);
                gone.push(*id);
            }
        }
        for id in gone {
            self.agents.remove(&id);
        }
    }

    /// Held while any session works, whether or not an app is open. The
    /// config is read each time, so turning it off applies at the next turn.
    fn update_awake(&mut self) {
        let working = self.agents.values().any(Agent::is_working);
        if !working && !self.awake.is_held() {
            return;
        }
        let settings = crate::config::Settings::load();
        self.awake.hold(working && settings.keep_awake, settings.keep_awake_on_battery);
    }
}

/// Lines from the app, to stdin, noted for the log and the turn's accounting.
fn write_lines(agent: &mut Agent, data: &[u8]) {
    for line in data.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        note_sent(agent, line);
        agent.log.push(Entry::Sent(line.to_vec()));
        if let Some(stdin) = &agent.stdin {
            let _ = stdin.send(with_newline(line.to_vec()));
        }
    }
}

fn note_sent(agent: &mut Agent, line: &[u8]) {
    let Ok(object) = serde_json::from_slice::<Value>(line) else { return };
    match object["type"].as_str() {
        Some("user") => {
            agent.owed += 1;
            if agent.busy_since.is_none() {
                agent.busy_since = Some(now());
            }
        }
        Some("control_response") => {
            if let Some(rid) = object["response"]["request_id"].as_str() {
                agent.waiting_on.retain(|r| r != rid);
            }
        }
        Some("control_request")
            // The app's stop button: what is queued stays queued.
            if object["request"]["subtype"] == "interrupt" && agent.busy_since.is_some() => {
                agent.hold_queue = true;
            }
        _ => {}
    }
}

/// End it as the app ends its own: stdin closed, then SIGTERM.
fn terminate(agent: &mut Agent) {
    agent.stdin = None;
    if agent.running {
        // SAFETY: our own child; its waiter thread reaps it.
        unsafe { libc::kill(agent.pid, libc::SIGTERM) };
    }
}

fn with_newline(mut line: Vec<u8>) -> Vec<u8> {
    line.push(b'\n');
    line
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}
