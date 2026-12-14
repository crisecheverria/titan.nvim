//! A model that runs on this Mac: llama.cpp's `llama-server` with a GGUF
//! file, for small jobs that don't need Claude (Fix my English first).
//! The server starts on the first request, stays for the next ones (the
//! first answer takes a few seconds, later ones about one), and stops after
//! a few minutes unused, or when the app that started it quits, so its
//! memory (~3 GB for a 4B model) isn't held for nothing.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::executable;

/// How long the server stays unused before it stops.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// How long a model may take to load.
const LOADING: Duration = Duration::from_secs(90);

/// A model Benji knows how to fetch: from a fixed revision, checked by
/// its SHA-256, so what runs is what was tried.
#[derive(Debug, PartialEq)]
pub struct Known {
    /// `small`, `medium`, `large`: what `local-model` calls it.
    pub id: &'static str,
    pub name: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    /// The least memory a Mac needs to run it: macOS lets the GPU use
    /// about three quarters of it, and the model needs room to work.
    pub memory: u64,
}

const GB: u64 = 1 << 30;

/// The default: Qwen3.5-4B (Apache-2.0), 4-bit. As good as Claude Haiku at
/// Fix my English on the messages it was tried with, in about a second.
pub const SMALL: Known = Known {
    id: "small",
    name: "Qwen3.5-4B",
    file: "Qwen3.5-4B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
    size: 2_740_937_888,
    sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
    memory: 8 * GB,
};

/// Qwen3.5-9B (Apache-2.0), 4-bit: better at Quick Ask and summaries.
pub const MEDIUM: Known = Known {
    id: "medium",
    name: "Qwen3.5-9B",
    file: "Qwen3.5-9B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf",
    size: 5_680_522_464,
    sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
    memory: 16 * GB,
};

/// Qwen3.5-35B-A3B (Apache-2.0), 4-bit: a mixture of experts, 3B of its
/// weights at work at a time, so the best answers and still quick.
pub const LARGE: Known = Known {
    id: "large",
    name: "Qwen3.5-35B-A3B",
    file: "Qwen3.5-35B-A3B-UD-IQ4_XS.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-35B-A3B-GGUF/resolve/bc014a17be43adabd7066b7a86075ff935c6a4e2/Qwen3.5-35B-A3B-UD-IQ4_XS.gguf",
    size: 17_486_174_848,
    sha256: "745def087c9ec34d12a94eb9b31eb52dba958b36def510b7e8f6f2e6bf1be123",
    memory: 32 * GB,
};

/// Smallest first.
pub const ALL: [&Known; 3] = [&SMALL, &MEDIUM, &LARGE];

/// What everyone had before there were sizes.
pub const DEFAULT: Known = SMALL;

/// The Mac's memory and the free disk where models go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mac {
    pub memory: u64,
    pub free_disk: u64,
}

/// This Mac's.
pub fn this_mac() -> Mac {
    Mac { memory: memory(), free_disk: free_disk(&models_dir()) }
}

#[cfg(not(target_os = "macos"))]
fn memory() -> u64 {
    // SAFETY: sysconf only reads the system's values.
    let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
    if pages > 0 && size > 0 { pages as u64 * size as u64 } else { 0 }
}

#[cfg(target_os = "macos")]
fn memory() -> u64 {
    let mut bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: hw.memsize is a u64; the name is a C string.
    let ok = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(), &mut size, std::ptr::null_mut(), 0) };
    if ok == 0 { bytes } else { 0 }
}

/// Free bytes on the disk `path` is on, or would be: its nearest folder
/// that exists.
fn free_disk(path: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Some(there) = path.ancestors().find(|p| p.exists()) else { return 0 };
    let Ok(name) = std::ffi::CString::new(there.as_os_str().as_bytes()) else { return 0 };
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a C string and a statvfs to fill.
    if unsafe { libc::statvfs(name.as_ptr(), &mut stats) } != 0 {
        return 0;
    }
    stats.f_bavail as u64 * stats.f_frsize as u64
}

/// Whether `known` suits `mac`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Fits,
    /// It needs this much memory; the Mac has less.
    NeedsMemory(u64),
    /// Its download needs this much free disk, with room to spare.
    NeedsDisk(u64),
}

/// Room left after a download, so the Mac isn't left full.
const SPARE_DISK: u64 = 5 * GB;

pub fn fit(known: &Known, mac: &Mac) -> Fit {
    fit_having(known, mac, downloaded(known))
}

/// As `fit`, with whether the model is downloaded already (no disk needed).
fn fit_having(known: &Known, mac: &Mac, have: bool) -> Fit {
    // A little under, as Macs report: a "16 GB" Mac has 16 GiB exactly.
    if mac.memory + GB / 2 < known.memory {
        return Fit::NeedsMemory(known.memory);
    }
    if !have && mac.free_disk < known.size + SPARE_DISK {
        return Fit::NeedsDisk(known.size + SPARE_DISK);
    }
    Fit::Fits
}

/// The model to suggest for `mac`: the biggest that fits, up to the
/// medium one. In tries on a 36 GB Mac, the 9B gave the best summaries and
/// loads in seconds; the 35B was as good, but took 23 s to load and holds
/// ~19 GB: it's there for those who want it, not suggested.
pub fn recommended(mac: &Mac) -> &'static Known {
    recommended_by(mac, fit)
}

fn recommended_by(mac: &Mac, fit: impl Fn(&Known, &Mac) -> Fit) -> &'static Known {
    [&MEDIUM, &SMALL].into_iter().find(|k| fit(k, mac) == Fit::Fits).unwrap_or(&SMALL)
}

/// What runs a request: a model file Benji runs with its own
/// `llama-server`, or a server the person already runs on this Mac
/// (Ollama, LM Studio, ping), with the model it should use.
#[derive(Clone, Debug, PartialEq)]
pub enum Engine {
    File(PathBuf),
    Server { port: u16, prefix: String, model: String },
}

/// `local-model`: one of Benji's sizes, a GGUF file, or a server on this
/// Mac with its model (`http://localhost:11434/v1 qwen3.5:9b`).
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Size(&'static Known),
    File(PathBuf),
    Server { url: String, port: u16, prefix: String, model: String },
}

impl Default for Choice {
    fn default() -> Self {
        Choice::Size(&SMALL)
    }
}

impl Engine {
    /// Whether it can answer without a download first: its file is here,
    /// or it's the person's own server (which says so if it isn't running).
    /// Whether it's the small built-in model, which follows short,
    /// single-topic instructions best; every other model gets them all.
    pub fn is_small(&self) -> bool {
        matches!(self, Engine::File(path) if path.file_name().is_some_and(|n| n == SMALL.file))
    }

    pub fn ready(&self) -> bool {
        match self {
            Engine::File(path) => path.is_file(),
            Engine::Server { .. } => true,
        }
    }
}

impl Choice {
    pub fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim();
        if let Some(known) = ALL.iter().find(|k| k.id == value) {
            return Ok(Choice::Size(known));
        }
        if value.starts_with("http") {
            return server(value);
        }
        if value.ends_with(".gguf") {
            return Ok(Choice::File(match value.strip_prefix("~/") {
                Some(rest) => crate::paths::home_dir().join(rest),
                None => PathBuf::from(value),
            }));
        }
        Err(format!("local-model is small, medium, large, a .gguf file, or a server on this Mac and its model, not \"{value}\""))
    }

    pub fn engine(&self) -> Engine {
        match self {
            Choice::Size(known) => Engine::File(path_of(known)),
            Choice::File(path) => Engine::File(path.clone()),
            Choice::Server { port, prefix, model, .. } => Engine::Server { port: *port, prefix: prefix.clone(), model: model.clone() },
        }
    }

    /// How Settings and the bubbles name it.
    pub fn name(&self) -> String {
        match self {
            Choice::Size(known) => known.name.to_string(),
            Choice::File(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "your model".into()),
            Choice::Server { model, .. } => model.clone(),
        }
    }
}

/// `http://localhost:11434/v1 qwen3.5:9b`: only a server on this Mac, so
/// what's sent stays on it.
fn server(value: &str) -> Result<Choice, String> {
    let (url, model) = value.split_once(char::is_whitespace).map(|(u, m)| (u, m.trim())).unwrap_or((value, ""));
    if model.is_empty() {
        return Err("local-model with a server needs the model after it: http://localhost:11434/v1 qwen3.5:9b".into());
    }
    let rest = url.strip_prefix("http://").ok_or("local-model's server is http:// on this Mac (localhost or 127.0.0.1)")?;
    let (host_port, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
    let (host, port) = host_port.rsplit_once(':').ok_or("local-model's server needs its port: http://localhost:11434/v1")?;
    if host != "localhost" && host != "127.0.0.1" {
        return Err(format!("local-model's server must be on this Mac (localhost or 127.0.0.1), not {host}: what Benji sends it stays on this Mac"));
    }
    let port: u16 = port.parse().map_err(|_| format!("local-model's port isn't a number: {port}"))?;
    Ok(Choice::Server { url: url.to_string(), port, prefix: path.trim_end_matches('/').to_string(), model: model.to_string() })
}

/// Where downloaded models are kept: `models` in Benji's folder.
pub fn models_dir() -> PathBuf {
    crate::paths::benji_dir().join("models")
}

/// Where `known` is once downloaded.
pub fn path_of(known: &Known) -> PathBuf {
    models_dir().join(known.file)
}

/// Whether `known` is downloaded: there, and whole.
pub fn downloaded(known: &Known) -> bool {
    std::fs::metadata(path_of(known)).is_ok_and(|m| m.len() == known.size)
}

/// Downloads `known` into `models_dir`, telling `progress` the bytes so
/// far about every half second; picks up a download that was stopped. The
/// file is checked against its SHA-256 before it takes its name, so a
/// half or wrong file is never run. Blocks; `cancel` stops it (the part
/// kept stays for next time).
pub fn download(known: &Known, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {} ({e})", dir.display()))?;
    let done = path_of(known);
    let part = dir.join(format!("{}.part", known.file));
    let mut child = Command::new("/usr/bin/curl")
        .args(["--location", "--fail", "--silent", "--show-error", "--continue-at", "-", "--output"])
        .arg(&part)
        .arg(known.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl didn't start ({e})"))?;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("stopped".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        progress(std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0));
        std::thread::sleep(Duration::from_millis(500));
    };
    if !status.success() {
        let mut why = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut why);
        }
        // curl's 33: the part is already whole, nothing left to fetch.
        if status.code() != Some(33) {
            return Err(format!("the download failed: {}", crate::clip(why.trim().trim_start_matches("curl: "), 120)));
        }
    }
    progress(known.size);
    let sum = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&part).output().map_err(|e| format!("couldn't check it ({e})"))?;
    let sum = String::from_utf8_lossy(&sum.stdout);
    if sum.split_whitespace().next() != Some(known.sha256) {
        let _ = std::fs::remove_file(&part);
        return Err("the file that came wasn't the right one; try again".into());
    }
    std::fs::rename(&part, &done).map_err(|e| e.to_string())?;
    Ok(done)
}

struct Server {
    child: Child,
    port: u16,
    model: PathBuf,
    used: Instant,
}

impl Drop for Server {
    fn drop(&mut self) {
        // The server runs in its own process group with the watcher that
        // ends it when the app quits: stop both.
        unsafe { libc::kill(-(self.child.id() as i32), libc::SIGTERM) };
        let _ = self.child.wait();
    }
}

static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// Why the local model gave no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The GGUF file isn't there.
    NoModel(PathBuf),
    /// `llama-server` isn't installed.
    NoServer,
    /// It didn't start, or broke while answering.
    Broken(String),
    TimedOut,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::NoModel(path) => write!(f, "the model file {} isn't there", path.display()),
            Failure::NoServer => write!(f, "llama-server is missing from Benji; reinstall Benji"),
            Failure::Broken(why) => write!(f, "{why}"),
            Failure::TimedOut => write!(f, "it took too long"),
        }
    }
}

/// The model's answer to `user` with `system`'s instructions: greedy, no
/// thinking, at most `limit` for the whole request. Blocks: run it off the
/// main thread. Starts the server if it isn't running with this model.
pub fn chat(engine: &Engine, system: &str, user: &str, limit: Duration) -> Result<String, Failure> {
    let started = Instant::now();
    let (port, path, model) = endpoint(engine)?;
    let mut body = serde_json::json!({
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "temperature": 0,
        "chat_template_kwargs": {"enable_thinking": false},
    });
    if let Some(model) = model {
        body["model"] = model.into();
    }
    let left = limit.saturating_sub(started.elapsed()).max(Duration::from_secs(1));
    let (status, data) = post(port, &path, &body.to_string(), left)?;
    touch();
    let reply: serde_json::Value = serde_json::from_slice(&data).map_err(|_| Failure::Broken("its answer couldn't be read".into()))?;
    if status != 200 {
        let why = reply["error"]["message"].as_str().unwrap_or("an error");
        return Err(Failure::Broken(crate::clip(why, 160)));
    }
    reply["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| Failure::Broken("its answer had no text".into()))
}

/// The model's answer to `user`, using `tools` (OpenAI's function format)
/// as it asks for them: `run` answers each call by name and arguments,
/// with the text the model reads back. At most `ROUNDS` rounds of calls,
/// all within `limit`. Blocks.
pub fn chat_tools(
    engine: &Engine,
    system: &str,
    user: &str,
    tools: &[serde_json::Value],
    run: &mut dyn FnMut(&str, &serde_json::Value) -> String,
    limit: Duration,
) -> Result<String, Failure> {
    const ROUNDS: usize = 12;
    let started = Instant::now();
    let (port, path, model) = endpoint(engine)?;
    let mut messages = vec![serde_json::json!({"role": "system", "content": system}), serde_json::json!({"role": "user", "content": user})];
    for _ in 0..ROUNDS {
        let mut body = serde_json::json!({
            "messages": messages,
            "tools": tools,
            "temperature": 0,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        if let Some(model) = &model {
            body["model"] = model.clone().into();
        }
        let left = limit.checked_sub(started.elapsed()).ok_or(Failure::TimedOut)?;
        let (status, data) = post(port, &path, &body.to_string(), left)?;
        touch();
        let reply: serde_json::Value = serde_json::from_slice(&data).map_err(|_| Failure::Broken("its answer couldn't be read".into()))?;
        if status != 200 {
            let why = reply["error"]["message"].as_str().unwrap_or("an error");
            return Err(Failure::Broken(crate::clip(why, 160)));
        }
        let message = reply["choices"][0]["message"].clone();
        let calls = message["tool_calls"].as_array().cloned().unwrap_or_default();
        if calls.is_empty() {
            return Ok(message["content"].as_str().unwrap_or_default().trim().to_string());
        }
        messages.push(message);
        for call in calls {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            // Arguments come as a JSON string; a model may send an object.
            let arguments = match &call["function"]["arguments"] {
                serde_json::Value::String(text) => serde_json::from_str(text).unwrap_or(serde_json::Value::Null),
                other => other.clone(),
            };
            let said = run(name, &arguments);
            messages.push(serde_json::json!({"role": "tool", "tool_call_id": call["id"], "content": said}));
        }
    }
    Err(Failure::Broken("it went round in circles".into()))
}

/// Where to send a chat: the port, the path, and the model to name (a
/// server of the person's needs it; Benji's own runs one).
fn endpoint(engine: &Engine) -> Result<(u16, String, Option<String>), Failure> {
    match engine {
        Engine::File(model) => Ok((serve(model)?, "/v1/chat/completions".into(), None)),
        Engine::Server { port, prefix, model } => {
            // Said plainly when it isn't running, before a request waits on it.
            let up = || TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], *port)), Duration::from_secs(2)).is_ok();
            // ping's server, started as Benji's own would be.
            if !up() && !start_ping(*port) || !up() {
                return Err(Failure::Broken(format!("your model server on port {port} didn't answer; is it running?")));
            }
            Ok((*port, format!("{prefix}/chat/completions"), Some(model.clone())))
        }
    }
}

/// Starts ping (`pingd start --wait`) when `port` is its: whether it did.
fn start_ping(port: u16) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let pingd = home.join(".local/bin/pingd");
    let its = std::fs::read_to_string(home.join(".ping/config.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["port"].as_u64())
        .unwrap_or(7464);
    if !pingd.is_file() || its != u64::from(port) {
        return false;
    }
    std::process::Command::new(pingd)
        .args(["start", "--wait"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Stops the server now, if it runs.
pub fn stop() {
    *SERVER.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn touch() {
    if let Some(server) = SERVER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        server.used = Instant::now();
    }
}

/// The port of a server running `model`, started if needed.
fn serve(model: &Path) -> Result<u16, Failure> {
    if !model.is_file() {
        return Err(Failure::NoModel(model.to_path_buf()));
    }
    let mut slot = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(server) = slot.as_mut() {
        let alive = matches!(server.child.try_wait(), Ok(None));
        if alive && server.model == model {
            server.used = Instant::now();
            return Ok(server.port);
        }
        *slot = None;
    }
    let program = server_program().ok_or(Failure::NoServer)?;
    let port = free_port()?;
    let child = start(&program, model, port)?;
    let mut server = Server { child, port, model: model.to_path_buf(), used: Instant::now() };
    wait_ready(&mut server)?;
    *slot = Some(server);
    drop(slot);
    reaper();
    Ok(port)
}

/// `llama-server`: the one inside the app (next to its executable) when
/// it ships one, else one installed on this Mac (Homebrew's llama.cpp).
pub fn server_program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("llama-server")));
    executable::find("llama-server", beside.as_deref())
}

/// `llama-server` behind a shell that ends it when this app goes, in a
/// process group of its own so both stop together.
fn start(program: &Path, model: &Path, port: u16) -> Result<Child, Failure> {
    use std::os::unix::process::CommandExt;
    let watcher = r#"app=$1; shift; "$@" & s=$!
trap 'kill $s 2>/dev/null; exit 0' TERM INT
while kill -0 "$app" 2>/dev/null && kill -0 $s 2>/dev/null; do sleep 2; done
kill $s 2>/dev/null"#;
    Command::new("/bin/sh")
        .arg("-c")
        .arg(watcher)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(program)
        .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--ctx-size", "16384", "--n-gpu-layers", "99"])
        .args(["--parallel", "1", "--jinja", "--no-webui", "--model"])
        .arg(model)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| Failure::Broken(format!("llama-server didn't start ({e})")))
}

fn wait_ready(server: &mut Server) -> Result<(), Failure> {
    let started = Instant::now();
    while started.elapsed() < LOADING {
        if let Ok(Some(_)) = server.child.try_wait() {
            return Err(Failure::Broken("llama-server stopped while loading the model".into()));
        }
        if let Ok((200, _)) = get(server.port, "/health", Duration::from_secs(2)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(Failure::TimedOut)
}

/// Stops the server once it has been unused for `IDLE`. One for the app.
fn reaper() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(20));
                let mut slot = SERVER.lock().unwrap_or_else(|e| e.into_inner());
                if slot.as_ref().is_some_and(|s| s.used.elapsed() >= IDLE) {
                    *slot = None;
                }
            }
        });
    });
}

fn free_port() -> Result<u16, Failure> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| Failure::Broken(format!("no free port ({e})")))
}

fn get(port: u16, path: &str, limit: Duration) -> Result<(u16, Vec<u8>), Failure> {
    request(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"), limit)
}

fn post(port: u16, path: &str, body: &str, limit: Duration) -> Result<(u16, Vec<u8>), Failure> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    request(port, &(head + body), limit)
}

/// One HTTP/1.1 exchange with the local server: its status and body.
fn request(port: u16, raw: &str, limit: Duration) -> Result<(u16, Vec<u8>), Failure> {
    let broken = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => Failure::TimedOut,
        _ => Failure::Broken(format!("the local model didn't answer ({e})")),
    };
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(broken)?;
    stream.set_read_timeout(Some(limit)).map_err(broken)?;
    stream.write_all(raw.as_bytes()).map_err(broken)?;
    let mut data = Vec::new();
    stream.read_to_end(&mut data).map_err(broken)?;
    parse_response(&data).ok_or_else(|| Failure::Broken("the local model's answer couldn't be read".into()))
}

/// Status and body of a raw HTTP/1.1 response, chunked or not.
fn parse_response(data: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&data[..split]).ok()?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let body = &data[split + 4..];
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    Some((status, if chunked { unchunk(body)? } else { body.to_vec() }))
}

fn unchunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&body[..end]).ok()?.split(';').next()?.trim(), 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_local_model() {
        assert_eq!(Choice::parse("medium"), Ok(Choice::Size(&MEDIUM)));
        assert_eq!(Choice::default(), Choice::Size(&SMALL));
        assert!(matches!(Choice::parse("~/m/x.gguf"), Ok(Choice::File(p)) if p.ends_with("m/x.gguf")));
        assert_eq!(
            Choice::parse("http://localhost:11434/v1 qwen3.5:9b"),
            Ok(Choice::Server { url: "http://localhost:11434/v1".into(), port: 11434, prefix: "/v1".into(), model: "qwen3.5:9b".into() })
        );
        assert_eq!(Choice::parse("http://127.0.0.1:7464/v1/ auto").unwrap().engine(), Engine::Server { port: 7464, prefix: "/v1".into(), model: "auto".into() });
        // Only on this Mac, and with a model named.
        assert!(Choice::parse("http://192.168.1.5:11434/v1 qwen").unwrap_err().contains("on this Mac"));
        assert!(Choice::parse("https://api.example.com/v1 m").is_err());
        assert!(Choice::parse("http://localhost:11434/v1").unwrap_err().contains("model"));
        assert!(Choice::parse("huge").is_err());
    }

    #[test]
    fn suggests_what_fits() {
        // As on a Mac that has downloaded none of them yet.
        let fit = |k: &Known, mac: &Mac| fit_having(k, mac, false);
        let recommended = |mac: &Mac| recommended_by(mac, fit);
        let plenty = 500 * GB;
        assert_eq!(recommended(&Mac { memory: 8 * GB, free_disk: plenty }).id, "small");
        assert_eq!(recommended(&Mac { memory: 16 * GB, free_disk: plenty }).id, "medium");
        assert_eq!(recommended(&Mac { memory: 24 * GB, free_disk: plenty }).id, "medium");
        assert_eq!(recommended(&Mac { memory: 36 * GB, free_disk: plenty }).id, "medium");
        assert_eq!(fit(&LARGE, &Mac { memory: 36 * GB, free_disk: plenty }), Fit::Fits);
        assert_eq!(fit(&LARGE, &Mac { memory: 24 * GB, free_disk: plenty }), Fit::NeedsMemory(32 * GB));
        // Not enough disk for the download: smaller then.
        assert_eq!(fit(&LARGE, &Mac { memory: 64 * GB, free_disk: 10 * GB }), Fit::NeedsDisk(LARGE.size + SPARE_DISK));
        assert_eq!(recommended(&Mac { memory: 64 * GB, free_disk: 8 * GB }).id, "small");
    }

    #[test]
    fn knows_this_mac() {
        let mac = this_mac();
        assert!(mac.memory >= 4 * GB, "{mac:?}");
        assert!(mac.free_disk > 0);
    }

    #[test]
    fn a_server_not_running_is_said_plainly() {
        let port = free_port().unwrap();
        let why = chat(&Engine::Server { port, prefix: "/v1".into(), model: "m".into() }, "s", "u", Duration::from_secs(3)).unwrap_err();
        assert!(why.to_string().contains("is it running"), "{why}");
    }

    #[test]
    fn reading_plain_and_chunked_responses() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        assert_eq!(parse_response(plain), Some((200, b"ok".to_vec())));
        let chunked = b"HTTP/1.1 500 Internal\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked), Some((500, b"abcde".to_vec())));
        assert_eq!(parse_response(b"garbage"), None);
    }

    #[test]
    fn the_default_model_lives_in_benjis_folder() {
        assert!(path_of(&DEFAULT).ends_with("Benji/models/Qwen3.5-4B-Q4_K_M.gguf") || path_of(&DEFAULT).ends_with("benji/models/Qwen3.5-4B-Q4_K_M.gguf"));
        assert!(DEFAULT.url.contains(DEFAULT.file) && DEFAULT.sha256.len() == 64);
    }

    #[test]
    fn a_missing_model_is_said_before_anything_starts() {
        let path = PathBuf::from("/nonexistent/model.gguf");
        assert_eq!(chat(&Engine::File(path.clone()), "s", "u", Duration::from_secs(1)), Err(Failure::NoModel(path)));
    }

    /// Needs llama-server and a model: `BENJI_TEST_GGUF=/path/model.gguf
    /// cargo test -p titan-engine local_model -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_model_answers_and_stops() {
        let model = PathBuf::from(std::env::var("BENJI_TEST_GGUF").expect("BENJI_TEST_GGUF"));
        let answer = chat(&Engine::File(model), "Answer with one word.", "What colour is the sky on a clear day?", Duration::from_secs(90)).unwrap();
        assert!(answer.to_lowercase().contains("blue"), "{answer}");
        let pid = SERVER.lock().unwrap().as_ref().unwrap().child.id() as i32;
        stop();
        std::thread::sleep(Duration::from_millis(500));
        assert_ne!(unsafe { libc::kill(-pid, 0) }, 0, "the server's group is gone");
    }
}

/// Each model's size is exact: a download counts as done only at that size.
#[cfg(test)]
mod exact_sizes {
    #[test]
    fn sizes_are_bytes_not_rounded() {
        for known in super::ALL {
            assert_ne!(known.size % 1_000_000, 0, "{} looks rounded", known.name);
        }
    }
}

/// With a server already running: `BENJI_TEST_SERVER=http://127.0.0.1:PORT/v1
/// cargo test -p titan-engine talks_to_a_server -- --ignored`.
#[cfg(test)]
mod a_server_of_ones_own {
    use super::*;

    #[test]
    #[ignore]
    fn talks_to_a_server_of_ones_own() {
        let url = std::env::var("BENJI_TEST_SERVER").expect("BENJI_TEST_SERVER");
        let engine = Choice::parse(&format!("{url} any")).unwrap().engine();
        let answer = chat(&engine, "Answer with one word.", "What colour is the sky on a clear day?", Duration::from_secs(60)).unwrap();
        assert!(answer.to_lowercase().contains("blue"), "{answer}");
    }
}
