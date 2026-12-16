//! The bigger free models: smaller builds of big models (Qwen4-35B-A3B in
//! 14 GB) made with LookAtMyQuant (LAMQ, github.com/ShinMegamiBoson/
//! lookatmyquant, MIT), run on this Mac with Apple's MLX. Benji does it
//! all itself, nothing to install first:
//!
//! - the list of builds and which suits this Mac (`resources/big-models.json`,
//!   and a newer copy from Benji's releases when there is one). The list,
//!   the picks for each Mac's memory and how each family is started come
//!   from ping (github.com/pmndre/ping, MIT, © 2026 pmndre);
//! - downloading a build from Hugging Face, resumable, checked by size;
//! - LAMQ itself, set up once in Benji's folder with `uv` (shipped in the
//!   app), which fetches its Python and MLX (about 0.4 GB);
//! - starting it as a server on this Mac (`local_model.rs`).
//!
//! Builds ping downloaded before (`~/.ping/models`) are used where they are.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Benji's own copy of the list.
const BUILT_IN: &str = include_str!("../resources/big-models.json");

/// The newer list, published with Benji's releases.
pub const LIST_URL: &str = "https://raw.githubusercontent.com/crisecheverria/benji-releases/main/big-models.json";

const SCHEMA: u32 = 1;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub schema: u32,
    pub families: Vec<Family>,
    pub models: Vec<Build>,
    pub lamq: Lamq,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Family {
    pub id: String,
    pub name: String,
    pub license: String,
    pub tagline: String,
    /// What it's good at, in plain words, for Settings (the tagline is
    /// for people who know the numbers).
    #[serde(default)]
    pub about: String,
    /// What the server calls it, and requests name.
    pub model_id: String,
    /// The build for a Mac's memory: (up to this many GB, variant), the
    /// last for any more.
    pub picks: Vec<(Option<f64>, String)>,
    /// How it's started, after the common arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// For a build that fits in memory whole (not split to the disk).
    #[serde(default)]
    pub whole_args: Vec<String>,
    /// A small helper model that makes it faster, downloaded with it.
    #[serde(default)]
    pub drafter: Option<Drafter>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Drafter {
    pub repo: String,
    pub files: Vec<String>,
    pub disk_gb: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    pub id: String,
    pub family: String,
    pub variant: String,
    pub repo: String,
    pub label: String,
    pub summary: String,
    #[serde(default)]
    pub reasoning_note: String,
    pub peak_ram_gb: f64,
    pub disk_gb: f64,
    #[serde(default)]
    pub is_split: bool,
    pub default_context: u64,
    #[serde(default)]
    pub default_router_mode: Option<String>,
}

/// Where LAMQ comes from, at a fixed revision.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lamq {
    pub source: String,
    pub version: String,
    pub python: String,
}

static LIST: Mutex<Option<Arc<Catalog>>> = Mutex::new(None);

fn parse(text: &str) -> Option<Catalog> {
    serde_json::from_str::<Catalog>(text).ok().filter(|c| c.schema == SCHEMA && !c.models.is_empty())
}

fn cached_file() -> PathBuf {
    crate::paths::benji_dir().join("big-models.json")
}

/// The list: the newer one fetched last, else Benji's own.
pub fn catalog() -> Arc<Catalog> {
    let mut slot = LIST.lock().unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert_with(|| {
        let own = parse(BUILT_IN).expect("Benji's own list of bigger models");
        let fetched = std::fs::read_to_string(cached_file()).ok().and_then(|t| parse(&t));
        Arc::new(fetched.map(|f| with_own_words(f, &own)).unwrap_or(own))
    })
    .clone()
}

/// `list` with Benji's own plain words for a family it says nothing
/// about (a list published before `about` was).
fn with_own_words(mut list: Catalog, own: &Catalog) -> Catalog {
    for family in &mut list.families {
        if family.about.is_empty()
            && let Some(mine) = own.family(&family.id)
        {
            family.about = mine.about.clone();
        }
    }
    list
}

/// Fetches the newer list, kept for next time. Blocks for a few seconds at most.
pub fn refresh() {
    let Ok(out) = Command::new("/usr/bin/curl").args(["-sfL", "--max-time", "10", LIST_URL]).stdin(Stdio::null()).output() else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return;
    }
    if let Some(list) = parse(&text) {
        let _ = std::fs::write(cached_file(), text.as_bytes());
        *LIST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(list));
    }
}

impl Catalog {
    pub fn family(&self, id: &str) -> Option<&Family> {
        self.families.iter().find(|f| f.id == id)
    }

    pub fn build(&self, id: &str) -> Option<&Build> {
        self.models.iter().find(|b| b.id == id)
    }

    fn variant(&self, family: &str, variant: &str) -> Option<&Build> {
        self.models.iter().find(|b| b.family == family && b.variant == variant)
    }
}

/// GB as ping counts a Mac's memory: GiB, to a tenth.
pub fn memory_gb(bytes: u64) -> f64 {
    (bytes as f64 / (1u64 << 30) as f64 * 10.).round() / 10.
}

/// The most a build may hold while working: ~22% (at least 2.5 GB) is
/// left for macOS, the apps and the model's working memory.
pub fn comfortable_gb(memory_gb: f64) -> f64 {
    (memory_gb * 0.78).min(memory_gb - 2.5).max(4.)
}

/// `family`'s build for a Mac with `memory_gb`.
pub fn pick<'a>(list: &'a Catalog, family: &Family, memory_gb: f64) -> Option<&'a Build> {
    let variant = family.picks.iter().find(|(up_to, _)| up_to.is_none_or(|g| memory_gb <= g)).map(|(_, v)| v.as_str())?;
    list.variant(&family.id, variant)
}

/// The family to suggest: the first (best) whose pick runs whole in memory
/// and fits the disk; else the last, the lightest.
pub fn suggested_family<'a>(list: &'a Catalog, memory_gb: f64, free_disk_gb: f64) -> Option<&'a Family> {
    let fits = |f: &Family| {
        pick(list, f, memory_gb).is_some_and(|b| !b.is_split && b.peak_ram_gb <= comfortable_gb(memory_gb) && (free_disk_gb <= 0. || free_disk_gb >= b.disk_gb + 2.))
    };
    list.families.iter().find(|f| fits(f)).or(list.families.last())
}

/// What a Mac is offered: each family's pick (the suggested family first),
/// and the builds already downloaded. With whether it's the one suggested.
pub fn offered(list: &Catalog, memory_gb: f64, free_disk_gb: f64) -> Vec<(Build, bool)> {
    let suggested = suggested_family(list, memory_gb, free_disk_gb).map(|f| f.id.clone());
    let mut families: Vec<&Family> = list.families.iter().collect();
    families.sort_by_key(|f| Some(&f.id) != suggested.as_ref());
    let mut out: Vec<(Build, bool)> = Vec::new();
    for family in families {
        if let Some(b) = pick(list, family, memory_gb) {
            out.push((b.clone(), Some(&family.id) == suggested.as_ref()));
        }
        let here: Vec<Build> = list.models.iter().filter(|b| b.family == family.id && !out.iter().any(|(o, _)| o.id == b.id) && installed(b)).cloned().collect();
        out.extend(here.into_iter().map(|b| (b, false)));
    }
    out
}

// --- On disk ---

/// Where Benji keeps them: `big-models` in Benji's folder.
pub fn models_dir() -> PathBuf {
    crate::paths::benji_dir().join("big-models")
}

/// Where ping kept them, used where they are.
fn ping_dir() -> PathBuf {
    crate::paths::home_dir().join(".ping/models")
}

/// A repo's folder name, as ping names it (so ping's downloads are found).
pub fn dir_name(repo: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in repo.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            run = false;
        } else if !run {
            out.push_str("__");
            run = true;
        }
    }
    out
}

/// `repo`'s folder: ping's, when a whole download is there; else Benji's.
pub fn dir_of(repo: &str) -> PathBuf {
    let ping = ping_dir().join(dir_name(repo));
    if whole(&ping) {
        return ping;
    }
    models_dir().join(dir_name(repo))
}

const MANIFEST: &str = ".benji-verified.json";
const PING_MANIFEST: &str = ".ping-verified.json";

#[derive(Default, Deserialize, Serialize)]
struct Manifest {
    repo: String,
    files: HashMap<String, Size>,
}

#[derive(Deserialize, Serialize)]
struct Size {
    size: u64,
}

/// Every file a finished download listed is there, at its size.
fn whole(dir: &Path) -> bool {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok().and_then(|t| serde_json::from_str::<Manifest>(&t).ok());
    let Some(manifest) = read(MANIFEST).or_else(|| read(PING_MANIFEST)) else { return false };
    !manifest.files.is_empty() && manifest.files.iter().all(|(rel, f)| std::fs::metadata(dir.join(rel)).is_ok_and(|m| m.len() == f.size))
}

/// The build's files are all here, and its helper's.
pub fn installed(build: &Build) -> bool {
    let list = catalog();
    let drafter_ok = list.family(&build.family).and_then(|f| f.drafter.as_ref()).is_none_or(|d| whole(&dir_of(&d.repo)));
    whole(&dir_of(&build.repo)) && drafter_ok
}

/// How much of the build is on disk so far, in bytes.
pub fn on_disk(build: &Build) -> u64 {
    fn size(dir: &Path) -> u64 {
        std::fs::read_dir(dir).map(|d| d.flatten().map(|e| if e.path().is_dir() { size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()).unwrap_or(0)
    }
    size(&dir_of(&build.repo))
}

/// Removes the build's files, wherever they are.
pub fn remove(build: &Build) -> Result<(), String> {
    let dir = dir_of(&build.repo);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

// --- Downloading ---

/// How far a download is.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// Setting LAMQ up: what it's doing.
    Engine(String),
    /// The model's files: bytes so far, of all.
    Files(u64, u64),
}

#[derive(Deserialize)]
struct HfFile {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<HfLfs>,
}

#[derive(Deserialize)]
struct HfLfs {
    size: u64,
}

/// A repo's files on Hugging Face, with their sizes.
fn hf_files(repo: &str) -> Result<Vec<(String, u64)>, String> {
    let url = format!("https://huggingface.co/api/models/{repo}/tree/main?recursive=true");
    let out = Command::new("/usr/bin/curl").args(["-sfL", "--max-time", "60", &url]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Hugging Face didn't list {repo}"));
    }
    let all: Vec<HfFile> = serde_json::from_slice(&out.stdout).map_err(|_| format!("Hugging Face's list of {repo} couldn't be read"))?;
    let skip = [".gitattributes", "README.md", ".gitignore"];
    Ok(all
        .into_iter()
        .filter(|f| f.kind == "file" && !skip.contains(&f.path.rsplit('/').next().unwrap_or_default()))
        .map(|f| {
            let size = f.lfs.map(|l| l.size).unwrap_or(f.size);
            (f.path, size)
        })
        .collect())
}

/// Downloads `build` (and its family's helper) into Benji's folder, four
/// files at a time, picking up where an earlier one stopped. `cancel`
/// stops it; `progress` hears how far it is. Blocks.
pub fn download(build: &Build, cancel: &AtomicBool, progress: &(dyn Fn(Progress) + Sync)) -> Result<(), String> {
    let list = catalog();
    let mut repos: Vec<(String, Option<Vec<String>>)> = vec![(build.repo.clone(), None)];
    if let Some(d) = list.family(&build.family).and_then(|f| f.drafter.clone()) {
        repos.push((d.repo, Some(d.files)));
    }
    // Every file first, so the progress is of the whole.
    let mut jobs: Vec<(PathBuf, String, String, u64)> = Vec::new();
    let mut manifests: Vec<(PathBuf, String, Vec<(String, u64)>)> = Vec::new();
    for (repo, only) in &repos {
        let dir = dir_of(repo);
        if whole(&dir) {
            continue;
        }
        let files: Vec<(String, u64)> = hf_files(repo)?.into_iter().filter(|(p, _)| only.as_ref().is_none_or(|o| o.iter().any(|f| f == p))).collect();
        if files.is_empty() {
            return Err(format!("{repo} has no files"));
        }
        for (path, size) in &files {
            jobs.push((dir.clone(), repo.clone(), path.clone(), *size));
        }
        manifests.push((dir, repo.clone(), files));
    }
    if jobs.is_empty() {
        return Ok(());
    }
    let total: u64 = jobs.iter().map(|j| j.3).sum();
    let free = crate::local_model::this_mac().free_disk;
    let have: u64 = jobs.iter().map(|(dir, _, p, _)| got(&dir.join(p))).sum();
    if total > have && free > 0 && free < total - have + (1 << 29) {
        return Err(format!("it needs {:.1} GB free on disk, and there are {:.1} GB", (total - have) as f64 / 1e9, free as f64 / 1e9));
    }
    let queue = Mutex::new(jobs.clone());
    let failed: Mutex<Option<String>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).pop();
                    let Some((dir, repo, path, size)) = next else { return };
                    if let Err(why) = fetch(&repo, &path, size, &dir, cancel, &stop) {
                        failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(why);
                        stop.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            });
        }
        // Progress, while the workers fetch.
        loop {
            let done: u64 = jobs.iter().map(|(dir, _, p, _)| got(&dir.join(p))).sum();
            progress(Progress::Files(done.min(total), total));
            let left = !queue.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
            if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) || (!left && done >= total) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    if cancel.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    if let Some(why) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(why);
    }
    for (dir, repo, files) in manifests {
        let manifest = Manifest { repo, files: files.into_iter().map(|(p, size)| (p, Size { size })).collect() };
        let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(MANIFEST), text).map_err(|e| e.to_string())?;
    }
    progress(Progress::Files(total, total));
    Ok(())
}

/// Bytes of a file so far: whole, or its part.
fn got(file: &Path) -> u64 {
    std::fs::metadata(file).or_else(|_| std::fs::metadata(part_of(file))).map(|m| m.len()).unwrap_or(0)
}

fn part_of(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    file.with_file_name(name)
}

/// One file, resumed from its part, then put in place once its size is right.
fn fetch(repo: &str, path: &str, size: u64, dir: &Path, cancel: &AtomicBool, stop: &AtomicBool) -> Result<(), String> {
    let file = dir.join(path);
    if std::fs::metadata(&file).is_ok_and(|m| m.len() == size) {
        return Ok(());
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let part = part_of(&file);
    let url = format!("https://huggingface.co/{repo}/resolve/main/{path}");
    for attempt in 0..4 {
        if std::fs::metadata(&part).is_ok_and(|m| m.len() == size) {
            break;
        }
        let mut child: Child = Command::new("/usr/bin/curl")
            .args(["-sSL", "--fail", "-C", "-", "--retry", "3", "-o"])
            .arg(&part)
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl didn't start ({e})"))?;
        let status = loop {
            if cancel.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("stopped".into());
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(300));
        };
        // 33: the part is whole already; 416 likewise.
        if status.success() || status.code() == Some(33) {
            continue;
        }
        // A part bigger than the file, or a broken one: start it again.
        if std::fs::metadata(&part).is_ok_and(|m| m.len() > size) || attempt == 2 {
            let _ = std::fs::remove_file(&part);
        }
        if attempt == 3 {
            let mut why = String::new();
            if let Some(mut err) = child.stderr.take() {
                use std::io::Read;
                let _ = err.read_to_string(&mut why);
            }
            return Err(format!("{path} didn't download: {}", crate::clip(why.trim().trim_start_matches("curl: "), 120)));
        }
    }
    let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if len != size {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{path} came with the wrong size ({len} of {size} bytes); try again"));
    }
    std::fs::rename(&part, &file).map_err(|e| e.to_string())
}

// --- The engine ---

fn runtime_dir() -> PathBuf {
    crate::paths::benji_dir().join("runtime")
}

/// LAMQ's program, once set up.
pub fn lamq_program() -> PathBuf {
    runtime_dir().join("lamq/venv/bin/lamq")
}

fn stamp() -> PathBuf {
    runtime_dir().join("lamq/.installed")
}

/// LAMQ is set up, at the revision the list names.
pub fn engine_ready() -> bool {
    lamq_program().is_file() && std::fs::read_to_string(stamp()).is_ok_and(|v| v.trim() == catalog().lamq.version)
}

/// `uv`: inside the app (beside its executable), else one on this Mac.
pub fn uv_program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("uv")));
    crate::executable::find("uv", beside.as_deref())
}

/// Sets LAMQ up in Benji's folder: Python (uv's own) and LAMQ with MLX,
/// at the list's revision. Blocks for a minute or two the first time.
pub fn set_up_engine(cancel: &AtomicBool, progress: &dyn Fn(Progress)) -> Result<(), String> {
    if engine_ready() {
        return Ok(());
    }
    let uv = uv_program().ok_or("uv is missing from Benji; reinstall Benji")?;
    let list = catalog();
    let lamq_dir = runtime_dir().join("lamq");
    let venv = lamq_dir.join("venv");
    std::fs::create_dir_all(&lamq_dir).map_err(|e| e.to_string())?;
    let run = |args: &[&str], what: &str| -> Result<(), String> {
        progress(Progress::Engine(what.into()));
        let mut child = Command::new(&uv)
            .args(args)
            .env("UV_PYTHON_PREFERENCE", "only-managed")
            .env("UV_PYTHON_INSTALL_DIR", runtime_dir().join("python"))
            .env("UV_CACHE_DIR", runtime_dir().join("uv-cache"))
            .env("UV_NO_CONFIG", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("uv didn't start ({e})"))?;
        let err = child.stderr.take();
        let tail = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut err) = err {
                use std::io::Read;
                let _ = err.read_to_string(&mut text);
            }
            text
        });
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("stopped".into());
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(300));
        };
        if status.success() {
            return Ok(());
        }
        let text = tail.join().unwrap_or_default();
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped");
        Err(format!("{what} failed: {}", crate::clip(last.trim(), 160)))
    };
    if !venv.join("bin/python").is_file() {
        run(&["venv", "--python", &list.lamq.python, &venv.to_string_lossy()], "Getting Python")?;
    }
    let python = venv.join("bin/python");
    let spec = format!("lookatmyquant @ {}", list.lamq.source);
    run(&["pip", "install", "--python", &python.to_string_lossy(), "--upgrade", &spec], "Getting LookAtMyQuant and MLX")?;
    if !lamq_program().is_file() {
        return Err("LookAtMyQuant was installed, but its program isn't there".into());
    }
    std::fs::write(stamp(), &list.lamq.version).map_err(|e| e.to_string())?;
    // What uv downloaded on the way (~0.45 GB) isn't needed any more.
    let _ = std::fs::remove_dir_all(runtime_dir().join("uv-cache"));
    Ok(())
}

/// What starts `build` as a server on `port`, with its folder and helper's.
pub fn serve_args(build: &Build, port: u16) -> Option<Vec<String>> {
    let list = catalog();
    let family = list.family(&build.family)?;
    let mut args: Vec<String> = vec![
        "serve".into(),
        dir_of(&build.repo).to_string_lossy().into_owned(),
        "--device".into(),
        "mlx".into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--model-id".into(),
        family.model_id.clone(),
        "--context".into(),
        build.default_context.to_string(),
        "--reasoning-effort".into(),
        "medium".into(),
    ];
    args.extend(family.args.iter().cloned());
    if let Some(d) = &family.drafter {
        let dir = dir_of(&d.repo);
        if whole(&dir) {
            args.extend(["--drafter".into(), dir.to_string_lossy().into_owned()]);
        }
    }
    if build.is_split {
        if let Some(mode) = &build.default_router_mode {
            args.extend(["--router-mode".into(), mode.clone()]);
        }
    } else {
        args.extend(family.whole_args.iter().cloned());
    }
    Some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Catalog {
        parse(BUILT_IN).expect("the built-in list reads")
    }

    #[test]
    fn an_older_list_gets_our_words() {
        let mut older = list();
        older.families.iter_mut().for_each(|f| f.about.clear());
        let mended = with_own_words(older, &list());
        assert!(mended.families.iter().all(|f| !f.about.is_empty()));
    }

    #[test]
    fn the_built_in_list_reads() {
        let list = list();
        assert_eq!(list.families.len(), 2);
        assert!(list.models.iter().all(|b| list.family(&b.family).is_some()));
        assert!(list.families.iter().all(|f| f.picks.iter().all(|(_, v)| list.variant(&f.id, v).is_some())), "every pick is a build");
    }

    #[test]
    fn picks_as_ping_does() {
        let list = list();
        let qwen = list.family("qwen4-35b-a3b").unwrap();
        let inkling = list.family("inkling-2-mini").unwrap();
        // A 36 GB Mac: Qwen4 14.0 GB and Inkling 12.8 GB; Qwen4 suggested.
        assert_eq!(pick(&list, qwen, 36.).unwrap().variant, "14.0gb");
        assert_eq!(pick(&list, inkling, 36.).unwrap().variant, "12.8gb");
        assert_eq!(suggested_family(&list, 36., 95.).unwrap().id, "qwen4-35b-a3b");
        // 16 GB: Qwen4 would be split to the disk, so Inkling 8.9 GB.
        assert_eq!(pick(&list, inkling, 16.).unwrap().variant, "8.9gb");
        assert_eq!(suggested_family(&list, 16., 95.).unwrap().id, "inkling-2-mini");
        // 32 GB with 15 GB free: Qwen4 11.8 GB needs ~20 GB, so Inkling.
        assert_eq!(suggested_family(&list, 32., 15.).unwrap().id, "inkling-2-mini");
        let offered = offered(&list, 36., 95.);
        assert_eq!(offered[0].0.id, "lamq-qwen4-large");
        assert!(offered[0].1 && !offered[1].1);
    }

    #[test]
    fn folders_are_named_as_ping_names_them() {
        assert_eq!(dir_name("shinmegamiboson/Qwen4-35B-A3B-LookAtMyQuant-14.0GB"), "shinmegamiboson__Qwen4-35B-A3B-LookAtMyQuant-14.0GB");
    }

    #[test]
    fn a_build_is_started_with_its_familys_arguments() {
        let list = list();
        let qwen = list.build("lamq-qwen4-large").unwrap();
        let args = serve_args(qwen, 7000).unwrap();
        assert_eq!(args[0], "serve");
        assert!(args.windows(2).any(|w| w == ["--model-id", "qwen4-35b-a3b"]));
        assert!(args.windows(2).any(|w| w == ["--global-kv", "q8_0"]));
        assert!(args.contains(&"--no-mtp".to_string()));
        let tiny = list.build("lamq-qwen4-tiny").unwrap();
        let args = serve_args(tiny, 7000).unwrap();
        assert!(args.windows(2).any(|w| w == ["--router-mode", "stock"]) && !args.contains(&"--no-mtp".to_string()));
    }

    #[test]
    fn a_download_is_whole_when_its_files_are() {
        let dir = std::env::temp_dir().join(format!("benji-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!whole(&dir));
        std::fs::write(dir.join("a.bin"), b"1234").unwrap();
        std::fs::write(dir.join(PING_MANIFEST), r#"{"repo":"x","files":{"a.bin":{"size":4,"mtimeMs":1}}}"#).unwrap();
        assert!(whole(&dir));
        std::fs::write(dir.join("a.bin"), b"12").unwrap();
        assert!(!whole(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }
}
