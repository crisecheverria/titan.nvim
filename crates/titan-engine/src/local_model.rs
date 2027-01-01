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
pub use crate::graphics::Graphics;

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
    /// What lets it see pictures, fetched with it.
    pub vision: Vision,
}

/// A model's eyes: the projector (`mmproj`) llama-server loads beside it,
/// so the model reads the pictures it's given. Fetched and checked as the
/// model is.
#[derive(Debug, PartialEq)]
pub struct Vision {
    /// Its name in `models_dir`: the model's, so each has its own.
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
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
    vision: Vision {
        file: "Qwen3.5-4B-mmproj-F16.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/mmproj-F16.gguf",
        size: 672_423_616,
        sha256: "cd88edcf8d031894960bb0c9c5b9b7e1fea6ebee02b9f7ce925a00d12891f864",
    },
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
    vision: Vision {
        file: "Qwen3.5-9B-mmproj-F16.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/mmproj-F16.gguf",
        size: 918_166_080,
        sha256: "f70dc3509053962b0d0d3ee8a7eacebf5d60aa560cad78254ae8698516ae029f",
    },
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
    vision: Vision {
        file: "Qwen3.5-35B-A3B-mmproj-F16.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-35B-A3B-GGUF/resolve/bc014a17be43adabd7066b7a86075ff935c6a4e2/mmproj-F16.gguf",
        size: 899_283_648,
        sha256: "a516ab92e8240da4734d68352bdfba84c16e830ee40010b8fac80d69c77272ff",
    },
};

/// Smallest first.
pub const ALL: [&Known; 3] = [&SMALL, &MEDIUM, &LARGE];

/// What everyone had before there were sizes.
pub const DEFAULT: Known = SMALL;

/// The Mac's memory, the free disk where models go, and what makes them quick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mac {
    pub memory: u64,
    pub free_disk: u64,
    pub graphics: Graphics,
}

/// This Mac's.
pub fn this_mac() -> Mac {
    Mac { memory: memory(), free_disk: free_disk(&models_dir()), graphics: crate::graphics::here() }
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

/// Memory a computer may report less than it was sold with. A "16 GB" Mac
/// has 16 GiB exactly; Linux leaves out what it and the graphics keep.
const HELD_BACK: u64 = if crate::host::MAC { GB / 2 } else { GB * 3 / 2 };

pub fn fit(known: &Known, mac: &Mac) -> Fit {
    fit_having(known, mac, downloaded(known))
}

/// As `fit`, with whether the model is downloaded already (no disk needed).
fn fit_having(known: &Known, mac: &Mac, have: bool) -> Fit {
    if mac.memory + HELD_BACK < known.memory {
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
/// ~19 GB: it's there for those who want it, not suggested. Off a Mac the
/// medium one is only suggested with a graphics card that holds it.
pub fn recommended(mac: &Mac) -> &'static Known {
    recommended_by(mac, fit)
}

fn recommended_by(mac: &Mac, fit: impl Fn(&Known, &Mac) -> Fit) -> &'static Known {
    [&MEDIUM, &SMALL].into_iter().find(|k| fit(k, mac) == Fit::Fits && answers_quickly(k, mac)).unwrap_or(&SMALL)
}

/// Room beside a model for the conversation.
const WORKING: u64 = GB * 3 / 2;

/// Whether `known` answers in seconds on `mac`, not minutes.
pub fn answers_quickly(known: &Known, mac: &Mac) -> bool {
    mac.graphics.runs(known.size + known.vision.size + WORKING)
}

/// What runs a request: a model file Benji runs with its own
/// `llama-server`, or a server the person already runs on this Mac
/// (Ollama, LM Studio, ping), with the model it should use.
#[derive(Clone, Debug, PartialEq)]
pub enum Engine {
    File(PathBuf),
    Server { port: u16, prefix: String, model: String },
    /// One of the bigger models, by its build's id (`big_model.rs`).
    Big(String),
}

/// `local-model`: one of Benji's sizes, a GGUF file, or a server on this
/// Mac with its model (`http://localhost:11434/v1 qwen3.5:9b`).
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Size(&'static Known),
    File(PathBuf),
    Server { url: String, port: u16, prefix: String, model: String },
    /// One of the bigger models (`big lamq-qwen4-large`), by its build's id.
    Big(String),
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

    /// Whether it sees the pictures it's given: one of Benji's sizes with
    /// its eyes downloaded. The bigger models and others' servers don't
    /// here: their pictures are read as text instead.
    pub fn sees(&self) -> bool {
        matches!(self, Engine::File(path) if vision_for(path).is_some())
    }

    pub fn ready(&self) -> bool {
        match self {
            Engine::File(path) => path.is_file(),
            Engine::Server { .. } => true,
            Engine::Big(id) => crate::big_model::catalog().build(id).is_some_and(crate::big_model::installed) && crate::big_model::engine_ready(),
        }
    }
}

impl Choice {
    pub fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim();
        if let Some(known) = ALL.iter().find(|k| k.id == value) {
            return Ok(Choice::Size(known));
        }
        if let Some(id) = value.strip_prefix("big ") {
            return Ok(Choice::Big(id.trim().to_string()));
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
        Err(crate::host::words(format!("local-model is small, medium, large, big and a bigger model's id, a .gguf file, or a server on this Mac and its model, not \"{value}\"")))
    }

    pub fn engine(&self) -> Engine {
        match self {
            Choice::Size(known) => Engine::File(path_of(known)),
            Choice::File(path) => Engine::File(path.clone()),
            Choice::Server { port, prefix, model, .. } => Engine::Server { port: *port, prefix: prefix.clone(), model: model.clone() },
            Choice::Big(id) => Engine::Big(id.clone()),
        }
    }

    /// How people read it outside the Free model page: what kind of model
    /// first, then which, in plain words ("Big model (Qwen 4, 14 GB)",
    /// "Everyday model (Qwen 3.5 9B)"). A file or a server keeps its name.
    pub fn plain(&self) -> String {
        match self {
            Choice::Size(known) => {
                let kind = match known.id {
                    "small" => "Small model",
                    "medium" => "Everyday model",
                    _ => "Large model",
                };
                format!("{kind} ({})", plain_family(known.name))
            }
            Choice::Big(id) => {
                let list = crate::big_model::catalog();
                match list.build(id) {
                    Some(b) => {
                        let family = list.family(&b.family).map(|f| f.name.clone()).unwrap_or_else(|| b.family.clone());
                        // The build's own size, as its label says: "… LAMQ 14.0 GB".
                        let size = b.label.rsplit_once(' ').and_then(|(rest, _)| rest.rsplit_once(' ')).and_then(|(_, n)| n.parse::<f64>().ok()).unwrap_or(b.disk_gb);
                        format!("Big model ({}, {size:.0} GB)", plain_family(&family))
                    }
                    None => id.clone(),
                }
            }
            _ => self.name(),
        }
    }

    /// The full name, as the Free model page shows it.
    pub fn name(&self) -> String {
        match self {
            Choice::Size(known) => known.name.to_string(),
            Choice::File(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "your model".into()),
            Choice::Server { model, .. } => model.clone(),
            Choice::Big(id) => crate::big_model::catalog().build(id).map(|b| b.label.clone()).unwrap_or_else(|| id.clone()),
        }
    }
}

/// "Qwen3.5-35B-A3B" → "Qwen 3.5 35B", "Qwen4-35B-A3B" → "Qwen 4",
/// "Inkling-2-Mini" → "Inkling 2 Mini": the name and its version, without
/// the active-weights tag; a size only for the Qwen 3.5 family, whose
/// models differ by it.
pub fn plain_family(name: &str) -> String {
    let parts: Vec<&str> = name.split('-').filter(|p| !(p.starts_with('A') && p.ends_with('B') && p[1..p.len() - 1].chars().all(|c| c.is_ascii_digit() || c == '.'))).collect();
    let mut words = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let is_size = part.ends_with('B') && part[..part.len() - 1].chars().all(|c| c.is_ascii_digit() || c == '.');
        // A size names the model only when the family has several.
        if is_size && !(i > 0 && parts[0].contains('.')) {
            continue;
        }
        // "Qwen4" → "Qwen 4".
        match part.find(|c: char| c.is_ascii_digit()) {
            Some(at) if at > 0 && !is_size => {
                words.push(part[..at].to_string());
                words.push(part[at..].to_string());
            }
            _ => words.push(part.to_string()),
        }
    }
    words.join(" ")
}

/// `http://localhost:11434/v1 qwen3.5:9b`: only a server on this Mac, so
/// what's sent stays on it.
fn server(value: &str) -> Result<Choice, String> {
    let (url, model) = value.split_once(char::is_whitespace).map(|(u, m)| (u, m.trim())).unwrap_or((value, ""));
    if model.is_empty() {
        return Err("local-model with a server needs the model after it: http://localhost:11434/v1 qwen3.5:9b".into());
    }
    let rest = url.strip_prefix("http://").ok_or_else(|| crate::host::words("local-model's server is http:// on this Mac (localhost or 127.0.0.1)"))?;
    let (host_port, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
    let (host, port) = host_port.rsplit_once(':').ok_or("local-model's server needs its port: http://localhost:11434/v1")?;
    if host != "localhost" && host != "127.0.0.1" {
        return Err(crate::host::words(format!("local-model's server must be on this Mac (localhost or 127.0.0.1), not {host}: what Benji sends it stays on this Mac")));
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

/// The model to look at a picture with when the one in use can't see:
/// the biggest of Benji's sizes that's downloaded with its eyes and fits
/// this Mac. None when there's none.
pub fn seeing_model(mac: &Mac) -> Option<&'static Known> {
    ALL.into_iter().rev().find(|k| downloaded(k) && sees(k) && fit(k, mac) == Fit::Fits)
}

/// Where `known`'s eyes are once downloaded.
pub fn vision_path(known: &Known) -> PathBuf {
    models_dir().join(known.vision.file)
}

/// Whether `known` sees pictures here: its eyes are there, and whole.
pub fn sees(known: &Known) -> bool {
    std::fs::metadata(vision_path(known)).is_ok_and(|m| m.len() == known.vision.size)
}

/// The eyes for the model file `model`, when it's one of Benji's sizes
/// and they're downloaded.
fn vision_for(model: &Path) -> Option<PathBuf> {
    let name = model.file_name()?;
    let known = ALL.into_iter().find(|k| name == k.file)?;
    sees(known).then(|| vision_path(known))
}

/// Everything `known` downloads: the model and its eyes.
pub fn total(known: &Known) -> u64 {
    known.size + known.vision.size
}

/// Downloads `known` and its eyes into `models_dir`, whichever aren't
/// there, telling `progress` the bytes so far of `total` about every half
/// second (what's already here counts as done); picks up a download that
/// was stopped. Each file is checked against its SHA-256 before it takes
/// its name, so a half or wrong file is never run. Blocks; `cancel` stops
/// it (the part kept stays for next time).
pub fn download(known: &Known, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    let done = path_of(known);
    if !downloaded(known) {
        fetch(known.file, known.url, known.size, known.sha256, cancel, &|b| progress(b))?;
    }
    if !sees(known) {
        fetch(known.vision.file, known.vision.url, known.vision.size, known.vision.sha256, cancel, &|b| progress(known.size + b))?;
    }
    progress(total(known));
    Ok(done)
}

/// `file`'s SHA-256, by the system's own tool: a Mac's, or Linux's.
fn sha256_of(file: &Path) -> Result<String, String> {
    let (tool, args): (&str, &[&str]) = if crate::host::MAC { ("/usr/bin/shasum", &["-a", "256"]) } else { ("sha256sum", &[]) };
    let out = Command::new(tool).args(args).arg(file).output().map_err(|e| format!("couldn't check it ({e})"))?;
    Ok(String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or_default().to_string())
}

/// One file into `models_dir` as `file`, from `url`: `size` bytes whose
/// SHA-256 is `sha256`.
pub(crate) fn fetch(file: &str, url: &str, size: u64, sha256: &str, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {} ({e})", dir.display()))?;
    let done = dir.join(file);
    let part = dir.join(format!("{file}.part"));
    let mut child = Command::new("/usr/bin/curl")
        .args(["--location", "--fail", "--silent", "--show-error", "--continue-at", "-", "--output"])
        .arg(&part)
        .arg(url)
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
    progress(size);
    if sha256_of(&part)? != sha256 {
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
    /// The eyes it was started with: eyes downloaded since mean a restart.
    vision: Option<PathBuf>,
    used: Instant,
}

impl Drop for Server {
    fn drop(&mut self) {
        unpublish(&published_file(), self.port);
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
            Failure::NoServer => write!(f, "{}", crate::host::on("llama-server is missing from Benji; reinstall Benji", "llama-server isn't installed; install llama.cpp")),
            Failure::Broken(why) => write!(f, "{why}"),
            Failure::TimedOut => write!(f, "it took too long"),
        }
    }
}

/// The model's answer to `user` with `system`'s instructions: greedy, no
/// thinking, at most `limit` for the whole request. Blocks: run it off the
/// main thread. Starts the server if it isn't running with this model.
pub fn chat(engine: &Engine, system: &str, user: &str, limit: Duration) -> Result<String, Failure> {
    chat_held(engine, system, user, None, limit)
}

/// `chat`, its answer held to the JSON `schema` when there is one (OpenAI's
/// `response_format`; llama-server keeps to it, other servers may not).
pub fn chat_held(engine: &Engine, system: &str, user: &str, schema: Option<&serde_json::Value>, limit: Duration) -> Result<String, Failure> {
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
    if let Some(schema) = schema {
        body["response_format"] = serde_json::json!({"type": "json_schema", "json_schema": {"name": "answer", "strict": true, "schema": schema}});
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
    pictures: &[Picture],
    tools: &[serde_json::Value],
    run: &mut dyn FnMut(&str, &serde_json::Value) -> String,
    limit: Duration,
) -> Result<String, Failure> {
    chat_tools_steered(engine, system, user, pictures, tools, Steered { run, steer: &mut Vec::new }, limit)
}

/// What answers a tool loop's calls, and what the person typed while it
/// works.
pub struct Steered<'a> {
    /// Answers each call by name and arguments, with the text the model
    /// reads back.
    pub run: &'a mut dyn FnMut(&str, &serde_json::Value) -> String,
    /// What the person typed since it was last asked: each goes to the
    /// model as their message, after a round's tool results and before it
    /// is asked again. Not asked once the model has answered.
    pub steer: &'a mut dyn FnMut() -> Vec<String>,
}

/// `chat_tools`, with the person able to steer it while it works: what
/// `work.steer` hands over is in the next call to the model.
pub fn chat_tools_steered(
    engine: &Engine,
    system: &str,
    user: &str,
    pictures: &[Picture],
    tools: &[serde_json::Value],
    work: Steered,
    limit: Duration,
) -> Result<String, Failure> {
    let Steered { run, steer } = work;
    const ROUNDS: usize = 60;
    let started = Instant::now();
    let (port, path, model) = endpoint(engine)?;
    let mut messages = vec![serde_json::json!({"role": "system", "content": system}), user_message(user, pictures)];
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
        messages.extend(steer().iter().map(|text| user_message(text, &[])));
    }
    Err(Failure::Broken("it went round in circles".into()))
}

/// A picture the model sees: its encoded bytes, base64, and their media
/// type (`image/png`).
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub base64: String,
    pub media_type: String,
}

/// The person's message: its text alone, or with its pictures after it,
/// as OpenAI's API (and llama-server) take them.
fn user_message(text: &str, pictures: &[Picture]) -> serde_json::Value {
    if pictures.is_empty() {
        return serde_json::json!({"role": "user", "content": text});
    }
    let mut parts = vec![serde_json::json!({"type": "text", "text": text})];
    for p in pictures {
        parts.push(serde_json::json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", p.media_type, p.base64)}}));
    }
    serde_json::json!({"role": "user", "content": parts})
}

/// Where to send a chat: the port, the path, and the model to name (a
/// server of the person's needs it; Benji's own runs one).
pub(crate) fn endpoint(engine: &Engine) -> Result<(u16, String, Option<String>), Failure> {
    match engine {
        Engine::File(model) => Ok((serve(model)?, "/v1/chat/completions".into(), None)),
        Engine::Big(id) => {
            let list = crate::big_model::catalog();
            let build = list.build(id).ok_or_else(|| Failure::Broken(format!("Benji doesn't know the model {id}; pick one in Settings › Free Model")))?;
            let model = list.family(&build.family).map(|f| f.model_id.clone());
            Ok((serve_big(build)?, "/v1/chat/completions".into(), model))
        }
        Engine::Server { port, prefix, model } => {
            // Said plainly when it isn't running, before a request waits on it.
            let up = || TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], *port)), Duration::from_secs(2)).is_ok();
            if !up() {
                return Err(Failure::Broken(format!("your model server on port {port} didn't answer; is it running?")));
            }
            Ok((*port, format!("{prefix}/chat/completions"), Some(model.clone())))
        }
    }
}

/// Stops the servers now, if they run.
pub fn stop() {
    *EMBEDDER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *QUICK.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
        if alive && server.model == model && server.vision == vision_for(model) {
            server.used = Instant::now();
            return Ok(server.port);
        }
        *slot = None;
    }
    let program = server_program().ok_or(Failure::NoServer)?;
    let port = free_port()?;
    let vision = vision_for(model);
    let child = start(&program, model, vision.as_deref(), port)?;
    let mut server = Server { child, port, model: model.to_path_buf(), vision, used: Instant::now() };
    wait_ready(&mut server)?;
    *slot = Some(server);
    publish(&published_file(), port, None);
    drop(slot);
    reaper();
    Ok(port)
}

/// The small model on a server of its own, for quick decisions
/// (`decide.rs`): the model in use may be one that can't make them (MLX
/// takes no grammar), and swapping models for each would unload it.
static QUICK: Mutex<Option<Server>> = Mutex::new(None);

/// What makes quick decisions: the small model, or the everyday one when
/// only that is here. Started if needed, beside the model in use, unless
/// that's the same one.
pub fn quick() -> Result<Engine, Failure> {
    let model = [&SMALL, &MEDIUM].into_iter().map(path_of).find(|p| p.is_file()).ok_or_else(|| Failure::NoModel(path_of(&SMALL)))?;
    let at = |port: u16| Engine::Server { port, prefix: "/v1".into(), model: "quick".into() };
    let same = SERVER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.model == model);
    if same {
        return Ok(at(serve(&model)?));
    }
    let mut slot = QUICK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(port) = reuse(&mut slot, &model) {
        return Ok(at(port));
    }
    let program = server_program().ok_or(Failure::NoServer)?;
    let port = free_port()?;
    // Small batches and a save point at each: a list of controls read once
    // is kept, and only the words after it are read again.
    let mut args: Vec<String> = ["--host", "127.0.0.1", "--port", &port.to_string(), "--ctx-size", "16384", "--n-gpu-layers", "99"].iter().map(|a| a.to_string()).collect();
    args.extend(["--parallel", "1", "--jinja", "--no-webui", "--ubatch-size", "128", "--checkpoint-min-step", "0", "--model"].iter().map(|a| a.to_string()));
    args.push(model.to_string_lossy().into_owned());
    let child = start_with(&program, &args, &[])?;
    let mut server = Server { child, port, model, vision: None, used: Instant::now() };
    wait_ready(&mut server)?;
    *slot = Some(server);
    drop(slot);
    reaper();
    Ok(at(port))
}

/// The port of `slot`'s server when it still runs `model`, marked used;
/// else the slot is emptied.
fn reuse(slot: &mut Option<Server>, model: &Path) -> Option<u16> {
    let server = slot.as_mut()?;
    if matches!(server.child.try_wait(), Ok(None)) && server.model == model {
        server.used = Instant::now();
        return Some(server.port);
    }
    *slot = None;
    None
}

/// The embedding model (`embed.rs`) on a server of its own.
static EMBEDDER: Mutex<Option<Server>> = Mutex::new(None);

/// The port of a server making embeddings with `model`, started if needed.
pub(crate) fn serve_embedder(model: &Path) -> Result<u16, Failure> {
    if !model.is_file() {
        return Err(Failure::NoModel(model.to_path_buf()));
    }
    let mut slot = EMBEDDER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(port) = reuse(&mut slot, model) {
        return Ok(port);
    }
    let program = server_program().ok_or(Failure::NoServer)?;
    let port = free_port()?;
    let mut args: Vec<String> = ["--host", "127.0.0.1", "--port", &port.to_string(), "--ctx-size", "8192", "--n-gpu-layers", "99"].iter().map(|a| a.to_string()).collect();
    args.extend(["--embedding", "--pooling", "last", "--ubatch-size", "8192", "--no-webui", "--model"].iter().map(|a| a.to_string()));
    args.push(model.to_string_lossy().into_owned());
    let child = start_with(&program, &args, &[])?;
    let mut server = Server { child, port, model: model.to_path_buf(), vision: None, used: Instant::now() };
    wait_ready(&mut server)?;
    *slot = Some(server);
    drop(slot);
    reaper();
    Ok(port)
}

/// The port of a server running a bigger model, started if needed: LAMQ,
/// as `start` starts llama-server, ended with the app.
fn serve_big(build: &crate::big_model::Build) -> Result<u16, Failure> {
    let dir = crate::big_model::dir_of(&build.repo);
    if !crate::big_model::installed(build) {
        return Err(Failure::Broken(format!("{} isn't downloaded yet: Settings › Free Model", build.label)));
    }
    if !crate::big_model::engine_ready() {
        return Err(Failure::Broken("LookAtMyQuant isn't set up yet: Download & Use in Settings › Free Model".into()));
    }
    let mut slot = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(port) = reuse(&mut slot, &dir) {
        return Ok(port);
    }
    let port = free_port()?;
    let args = crate::big_model::serve_args(build, port).ok_or_else(|| Failure::Broken(format!("Benji doesn't know how to start {}", build.label)))?;
    let child = start_with(&crate::big_model::lamq_program(), &args, &[("PYTHONUNBUFFERED", "1"), ("HF_HUB_OFFLINE", "1")])?;
    let mut server = Server { child, port, model: dir, vision: None, used: Instant::now() };
    // A big model takes a while to load from disk the first time.
    wait_ready_for(&mut server, BIG_LOADING)?;
    *slot = Some(server);
    let model = crate::big_model::catalog().family(&build.family).map(|f| f.model_id.clone());
    publish(&published_file(), port, model);
    drop(slot);
    reaper();
    Ok(port)
}

/// How long a bigger model may take to load.
const BIG_LOADING: Duration = Duration::from_secs(300);

/// `llama-server`: the one inside the app (next to its executable) when
/// it ships one, else the installed Benji's (for benjid, which runs from
/// Benji's folder), else one installed on this Mac (Homebrew's llama.cpp).
pub fn server_program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("llama-server")));
    let app = |root: PathBuf| root.join("Benji.app/Contents/MacOS/llama-server");
    let installed = [app(PathBuf::from("/Applications")), app(crate::paths::home_dir().join("Applications"))];
    let found = beside.into_iter().chain(installed).find(|p| executable::is_executable(p));
    executable::find("llama-server", found.as_deref())
}

/// Where the free model's server says its port while it runs, so benjid
/// can use the one Benji already runs instead of starting another
/// (`running`).
fn published_file() -> PathBuf {
    crate::paths::benji_dir().join("free-model-server.json")
}

/// `file` says the free model's server is on `port` (with the model name
/// to send it, for a bigger model), run by this app.
fn publish(file: &Path, port: u16, model: Option<String>) {
    let said = serde_json::json!({"port": port, "pid": std::process::id(), "model": model});
    let _ = std::fs::write(file, said.to_string());
}

/// The server on `port` stopped: `file` goes when it says that one.
fn unpublish(file: &Path, port: u16) {
    let said: Option<serde_json::Value> = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok());
    if said.is_some_and(|s| s["port"].as_u64() == Some(port as u64)) {
        let _ = std::fs::remove_file(file);
    }
}

/// The free model's server another app on this Mac runs now (Benji's, for
/// benjid), when its app is still there and the server answers; on
/// 127.0.0.1 only, so what's sent stays on this Mac.
pub fn running() -> Option<Engine> {
    published_at(&published_file())
}

fn published_at(file: &Path) -> Option<Engine> {
    let said: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let port = u16::try_from(said["port"].as_u64()?).ok()?;
    let pid = i32::try_from(said["pid"].as_u64()?).ok()?;
    if unsafe { libc::kill(pid, 0) } != 0 {
        return None;
    }
    let Ok((200, _)) = get(port, "/health", Duration::from_secs(2)) else { return None };
    let model = said["model"].as_str().unwrap_or("free").to_string();
    Some(Engine::Server { port, prefix: "/v1".into(), model })
}

/// `llama-server` behind a shell that ends it when this app goes, in a
/// process group of its own so both stop together.
fn start(program: &Path, model: &Path, vision: Option<&Path>, port: u16) -> Result<Child, Failure> {
    let mut args: Vec<String> = ["--host", "127.0.0.1", "--port", &port.to_string(), "--ctx-size", "32768", "--n-gpu-layers", "99"].iter().map(|a| a.to_string()).collect();
    args.extend(["--parallel", "1", "--jinja", "--no-webui", "--model"].iter().map(|a| a.to_string()));
    args.push(model.to_string_lossy().into_owned());
    if let Some(vision) = vision {
        args.push("--mmproj".into());
        args.push(vision.to_string_lossy().into_owned());
    }
    start_with(program, &args, &[])
}

/// `program` with `args` behind a shell that ends it when this app goes,
/// in a process group of its own so both stop together.
fn start_with(program: &Path, args: &[String], env: &[(&str, &str)]) -> Result<Child, Failure> {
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
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| Failure::Broken(format!("{} didn't start ({e})", program.file_name().unwrap_or_default().to_string_lossy())))
}

fn wait_ready(server: &mut Server) -> Result<(), Failure> {
    wait_ready_for(server, LOADING)
}

fn wait_ready_for(server: &mut Server, limit: Duration) -> Result<(), Failure> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if let Ok(Some(_)) = server.child.try_wait() {
            return Err(Failure::Broken("the model's server stopped while loading the model".into()));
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
                for server in [&SERVER, &QUICK, &EMBEDDER] {
                    let mut slot = server.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.as_ref().is_some_and(|s| s.used.elapsed() >= IDLE) {
                        *slot = None;
                    }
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

pub(crate) fn post(port: u16, path: &str, body: &str, limit: Duration) -> Result<(u16, Vec<u8>), Failure> {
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

    /// A server on this Mac that answers `/health`, as llama-server does.
    fn healthy() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        port
    }

    #[test]
    fn a_files_sha256_is_the_known_one() {
        let file = std::env::temp_dir().join(format!("benji-sha-{}", std::process::id()));
        std::fs::write(&file, "abc").unwrap();
        let sum = sha256_of(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(sum.unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn another_apps_free_model_is_used_only_while_it_runs() {
        let dir = std::env::temp_dir().join(format!("benji-published-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("free-model-server.json");
        assert_eq!(published_at(&file), None, "nothing said");
        let port = healthy();
        publish(&file, port, Some("qwen4".into()));
        assert_eq!(published_at(&file), Some(Engine::Server { port, prefix: "/v1".into(), model: "qwen4".into() }));
        publish(&file, port, None);
        assert!(matches!(published_at(&file), Some(Engine::Server { model, .. }) if model == "free"));
        // Its app is gone.
        std::fs::write(&file, serde_json::json!({"port": port, "pid": i32::MAX}).to_string()).unwrap();
        assert_eq!(published_at(&file), None);
        // Nothing answers on its port.
        let closed = free_port().unwrap();
        publish(&file, closed, None);
        assert_eq!(published_at(&file), None);
        // Another server's stop leaves it; its own takes it away.
        unpublish(&file, port);
        assert!(file.exists());
        unpublish(&file, closed);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_goes_after_the_text() {
        assert_eq!(user_message("hi", &[]), serde_json::json!({"role": "user", "content": "hi"}));
        let with = user_message("what's this?", &[Picture { base64: "AAA=".into(), media_type: "image/png".into() }]);
        assert_eq!(with["content"][0], serde_json::json!({"type": "text", "text": "what's this?"}));
        assert_eq!(with["content"][1]["image_url"]["url"], "data:image/png;base64,AAA=");
    }

    #[test]
    fn each_size_has_eyes_of_its_own() {
        let files: Vec<_> = ALL.iter().map(|k| k.vision.file).collect();
        assert_eq!(files.len(), 3);
        assert!(ALL.iter().all(|k| k.vision.file != k.file && k.vision.url.ends_with("mmproj-F16.gguf") && k.vision.sha256.len() == 64));
        assert_eq!(total(&SMALL), SMALL.size + 672_423_616);
    }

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
        assert!(Choice::parse("http://192.168.1.5:11434/v1 qwen").unwrap_err().contains(&crate::host::words("on this Mac")));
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
        assert_eq!(recommended(&Mac { memory: 8 * GB, free_disk: plenty, graphics: Graphics::Shared }).id, "small");
        assert_eq!(recommended(&Mac { memory: 16 * GB, free_disk: plenty, graphics: Graphics::Shared }).id, "medium");
        assert_eq!(recommended(&Mac { memory: 24 * GB, free_disk: plenty, graphics: Graphics::Shared }).id, "medium");
        assert_eq!(recommended(&Mac { memory: 36 * GB, free_disk: plenty, graphics: Graphics::Shared }).id, "medium");
        assert_eq!(fit(&LARGE, &Mac { memory: 36 * GB, free_disk: plenty, graphics: Graphics::Shared }), Fit::Fits);
        assert_eq!(fit(&LARGE, &Mac { memory: 24 * GB, free_disk: plenty, graphics: Graphics::Shared }), Fit::NeedsMemory(32 * GB));
        // Not enough disk for the download: smaller then.
        assert_eq!(fit(&LARGE, &Mac { memory: 64 * GB, free_disk: 10 * GB, graphics: Graphics::Shared }), Fit::NeedsDisk(LARGE.size + SPARE_DISK));
        assert_eq!(recommended(&Mac { memory: 64 * GB, free_disk: 8 * GB, graphics: Graphics::Shared }).id, "small");
    }

    #[test]
    fn off_a_mac_the_medium_one_needs_a_graphics_card() {
        let fit = |k: &Known, m: &Mac| fit_having(k, m, false);
        let with = |graphics| Mac { memory: 32 * GB, free_disk: 500 * GB, graphics };
        let recommended = |graphics| recommended_by(&with(graphics), fit).id;
        assert_eq!(recommended(Graphics::None), "small");
        assert_eq!(recommended(Graphics::Unused), "small");
        assert_eq!(recommended(Graphics::Card(6 * GB)), "small");
        // An 8 GB card reports a little less.
        assert_eq!(recommended(Graphics::Card(8188 << 20)), "medium");
        assert!(!answers_quickly(&SMALL, &with(Graphics::None)) && answers_quickly(&SMALL, &with(Graphics::Card(6 * GB))));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn sixteen_gb_of_memory_counts_as_sixteen_on_linux() {
        let sold_as_16 = Mac { memory: 16_235_260 << 10, free_disk: 500 * GB, graphics: Graphics::Card(12 * GB) };
        assert_eq!(fit_having(&MEDIUM, &sold_as_16, false), Fit::Fits);
        assert_eq!(fit_having(&MEDIUM, &Mac { memory: 12 * GB, ..sold_as_16 }, false), Fit::NeedsMemory(16 * GB));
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

#[cfg(test)]
mod plain_tests {
    use super::plain_family;

    #[test]
    fn model_names_read_plainly() {
        assert_eq!(plain_family("Qwen3.5-4B"), "Qwen 3.5 4B");
        assert_eq!(plain_family("Qwen3.5-35B-A3B"), "Qwen 3.5 35B");
        assert_eq!(plain_family("Qwen4-35B-A3B"), "Qwen 4");
        assert_eq!(plain_family("Inkling-2-Mini"), "Inkling 2 Mini");
    }
}

/// The tool loop against a scripted server: what the person types while
/// it works is in the model's next call.
#[cfg(test)]
mod steered {
    use super::*;
    use std::sync::Arc;

    /// A server on this Mac that answers each chat with the next of
    /// `replies`, and keeps what each was sent. A connection that sends
    /// nothing (`endpoint` checking it runs) is let go.
    fn scripted(replies: Vec<serde_json::Value>) -> (u16, Arc<Mutex<Vec<serde_json::Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let kept = asked.clone();
        std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some(body) = read_request(&mut stream) else { continue };
                kept.lock().unwrap().push(body);
                let Some(reply) = replies.next() else { return };
                let reply = reply.to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });
        (port, asked)
    }

    fn read_request(stream: &mut TcpStream) -> Option<serde_json::Value> {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf).ok()?;
            if n == 0 {
                return None;
            }
            data.extend_from_slice(&buf[..n]);
            let Some(split) = data.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let head = String::from_utf8_lossy(&data[..split]).to_ascii_lowercase();
            let length: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if data.len() >= split + 4 + length {
                return serde_json::from_slice(&data[split + 4..split + 4 + length]).ok();
            }
        }
    }

    fn calls_a_tool() -> serde_json::Value {
        serde_json::json!({"choices": [{"message": {"role": "assistant", "content": "", "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "paint", "arguments": "{}"}}
        ]}}]})
    }

    fn says(text: &str) -> serde_json::Value {
        serde_json::json!({"choices": [{"message": {"role": "assistant", "content": text}}]})
    }

    fn ask(port: u16, steer: &mut dyn FnMut() -> Vec<String>) -> Result<String, Failure> {
        let engine = Engine::Server { port, prefix: "/v1".into(), model: "m".into() };
        let mut run = |_: &str, _: &serde_json::Value| "painted red".to_string();
        chat_tools_steered(&engine, "s", "paint the box", &[], &[], Steered { run: &mut run, steer }, Duration::from_secs(10))
    }

    #[test]
    fn a_steer_is_in_the_next_model_call() {
        let (port, asked) = scripted(vec![calls_a_tool(), says("Done, in blue.")]);
        let mut typed = vec!["make it blue".to_string()];
        let answer = ask(port, &mut || std::mem::take(&mut typed)).unwrap();
        assert_eq!(answer, "Done, in blue.");
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        let first = asked[0]["messages"].as_array().unwrap();
        assert!(!first.iter().any(|m| m["content"] == "make it blue"), "not before it was typed");
        let second = asked[1]["messages"].as_array().unwrap();
        let n = second.len();
        assert_eq!(second[n - 2]["role"], "tool");
        assert_eq!(second[n - 2]["content"], "painted red");
        assert_eq!(second[n - 1], serde_json::json!({"role": "user", "content": "make it blue"}));
    }

    #[test]
    fn a_steer_after_the_last_call_isnt_taken() {
        let (port, _) = scripted(vec![says("Painted.")]);
        let mut asked = 0;
        let answer = ask(port, &mut || {
            asked += 1;
            vec!["make it blue".to_string()]
        })
        .unwrap();
        assert_eq!(answer, "Painted.");
        assert_eq!(asked, 0, "the answer is in: what's typed now is the next question");
    }
}
