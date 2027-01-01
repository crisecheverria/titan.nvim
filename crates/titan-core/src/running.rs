//! What Titan's panes left running (Swift's `RunningProcesses`): commands
//! that go on out of sight, a dev server a Claude session backgrounded, a
//! `nohup` from a pane since closed, a server a Space's worker opened in a
//! pane of its own tab, which the window doesn't show.
//!
//! Every process a pane starts carries `TITAN_PANE` (the pane's key, as
//! `titan do` names it) in its environment, and `TITAN_SOCKET` (which Titan
//! it belongs to), and keeps them when it is reparented to launchd. So the
//! list comes from every process of this user, by those tags. A Space's
//! sandbox takes `TITAN_SOCKET` away: there a pane key this Titan knows is
//! enough. macOS hides the environment of its own programs (zsh, sleep), and
//! a program that rewrites its title (node's `npm start`) wipes its own:
//! those take the tag of their parent, or of their children when those
//! agree.
//!
//! A job is a command and everything under it, as one row:
//! - `Agent`: a command Claude's Bash tool runs; its wrapper shell sources
//!   a shell snapshot.
//! - `Detached`: one that outlived what started it (its parent is launchd
//!   or a stranger), from a running pane or a closed one.
//! - `Background`: a shell's job not in the foreground (`cmd &`).
//! - `Foreground`: what a shell pane runs now.
//!
//! A pane's first process (the shell, or Claude, or the sandbox around it)
//! is never a job, and neither is what Claude runs beside its Bash tool
//! (its MCP servers).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

/// A process, as the list needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    /// The foreground process group of its terminal; 0 without one.
    pub tpgid: i32,
    /// When it started, in seconds since 1970.
    pub started: f64,
    /// The executable's name, as the kernel keeps it (16 bytes).
    pub name: String,
    pub arguments: Vec<String>,
    /// The pane it is tagged with, when the tag is this Titan's.
    pub pane: Option<String>,
    /// Tagged by another Titan: never this one's, nor its children through it.
    pub elsewhere: bool,
    /// Its environment is out of sight: it may take its children's tag.
    pub hidden: bool,
}

impl Entry {
    /// node's `process.title`: one word with spaces where argv was.
    fn retitled(&self) -> bool {
        self.arguments.first().is_some_and(|first| first.contains(' ') && !first.starts_with('/'))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Agent,
    Detached,
    Background,
    Foreground,
}

impl Kind {
    /// What the list calls it.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Agent => "started by Claude",
            Kind::Detached => "detached",
            Kind::Background => "background job",
            Kind::Foreground => "running in its pane",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub pid: i32,
    /// The pane key it belongs to.
    pub pane: String,
    pub kind: Kind,
    /// The command as typed, near enough: Claude's own for its Bash tool.
    pub command: String,
    pub started: f64,
    /// It and everything under it, it first, each with when it started (so
    /// a pid reused since is never signalled).
    pub processes: Vec<(i32, f64)>,
    /// TCP ports any of them listens on.
    pub ports: Vec<u16>,
    /// Its working folder.
    pub folder: Option<String>,
}

/// Jobs younger than this are left out: a prompt's `git status`, a Bash
/// tool call over in a moment.
pub const MINIMUM_AGE: f64 = 2.;

/// The programs whose children are panes' first processes, besides Titan
/// itself.
const HOSTS: [&str; 2] = ["titan-agentd", "titan-ptyd"];

/// The jobs in a list of processes. `roots`: panes' first processes Titan
/// knows the pid of (its shells), by pid. `host`: Titan itself, whose
/// children are panes when no daemon holds them.
pub fn jobs_in(entries: &[Entry], roots: &HashMap<i32, String>, host: i32, now: f64) -> Vec<Job> {
    let by_pid: HashMap<i32, &Entry> = entries.iter().map(|e| (e.pid, e)).collect();
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for entry in entries.iter().filter(|e| e.ppid != e.pid) {
        children.entry(entry.ppid).or_default().push(entry.pid);
    }

    // Tags, then the untagged take their parent's; those whose own
    // environment is out of sight, their children's too when those agree.
    let mut pane: HashMap<i32, String> = entries.iter().filter_map(|e| Some((e.pid, roots.get(&e.pid).or(e.pane.as_ref())?.clone()))).collect();
    for _ in 0..6 {
        let mut changed = false;
        for entry in entries {
            if pane.contains_key(&entry.pid) || entry.elsewhere || entry.pid <= 1 {
                continue;
            }
            let below = if entry.hidden || entry.retitled() {
                unanimous(children.get(&entry.pid).into_iter().flatten().filter_map(|c| pane.get(c)))
            } else {
                None
            };
            if let Some(key) = pane.get(&entry.ppid).cloned().or(below) {
                pane.insert(entry.pid, key);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let is_host = |pid: i32| pid == host || by_pid.get(&pid).is_some_and(|e| HOSTS.contains(&e.name.as_str()));
    // A pane's first process: tagged, under a host. Whether it is a Claude
    // pane's (the sandbox around Claude counts as Claude).
    let mut roots: HashMap<i32, bool> = HashMap::new();
    for entry in entries {
        let Some(key) = pane.get(&entry.pid) else { continue };
        if pane.get(&entry.ppid) != Some(key) && is_host(entry.ppid) {
            roots.insert(entry.pid, entry.arguments.iter().any(|a| a.contains("stream-json")));
        }
    }

    let mut heads: Vec<(&Entry, Kind)> = Vec::new();
    for entry in entries {
        let Some(key) = pane.get(&entry.pid) else { continue };
        if roots.contains_key(&entry.pid) || now - entry.started < MINIMUM_AGE {
            continue;
        }
        if is_claude_bash(&entry.arguments) {
            heads.push((entry, Kind::Agent));
        } else if let Some(&under_agent) = roots.get(&entry.ppid) {
            // Claude's MCP servers and the like; what a shell runs.
            if under_agent || entry.name.starts_with("gitstatusd") {
                continue;
            }
            let foreground = entry.tpgid > 0 && entry.pgid == entry.tpgid;
            heads.push((entry, if foreground { Kind::Foreground } else { Kind::Background }));
        } else if pane.get(&entry.ppid) != Some(key) {
            heads.push((entry, Kind::Detached));
        }
    }

    let head_pids: HashSet<i32> = heads.iter().map(|(e, _)| e.pid).collect();
    let mut jobs: Vec<Job> = heads
        .into_iter()
        .map(|(entry, kind)| {
            // It, then what it started, down to the next job.
            let mut processes = Vec::new();
            let mut queue = VecDeque::from([entry.pid]);
            while let Some(pid) = queue.pop_front() {
                let Some(process) = by_pid.get(&pid) else { continue };
                processes.push((pid, process.started));
                queue.extend(children.get(&pid).into_iter().flatten().filter(|c| !head_pids.contains(c)));
            }
            Job {
                pid: entry.pid,
                pane: pane.get(&entry.pid).cloned().unwrap_or_default(),
                kind,
                command: command(entry, kind),
                started: entry.started,
                processes,
                ports: Vec::new(),
                folder: None,
            }
        })
        .collect();
    jobs.sort_by(|a, b| (a.kind, a.started, a.pid).partial_cmp(&(b.kind, b.started, b.pid)).unwrap_or(std::cmp::Ordering::Equal));
    jobs
}

fn unanimous<'a>(mut keys: impl Iterator<Item = &'a String>) -> Option<String> {
    let first = keys.next()?;
    keys.all(|k| k == first).then(|| first.clone())
}

/// Claude Code's Bash tool runs each command as `zsh -c "source
/// …/shell-snapshots/snapshot-zsh-….sh … && eval '<command>' …"`.
pub fn is_claude_bash(arguments: &[String]) -> bool {
    arguments.len() >= 3 && arguments[1] == "-c" && arguments[2].contains("/shell-snapshots/snapshot-")
}

/// What to call a job: Claude's command out of its wrapper, or the command
/// line with the program's folder and the home folder cut.
pub fn command(entry: &Entry, kind: Kind) -> String {
    if (kind == Kind::Agent || is_claude_bash(&entry.arguments))
        && entry.arguments.len() >= 3
        && let Some(command) = evaluated(&entry.arguments[2])
    {
        return command;
    }
    let Some(first) = entry.arguments.first() else { return entry.name.clone() };
    let mut rest: Vec<&String> = entry.arguments[1..].iter().collect();
    // A rewritten title (`npm start`) is one word with spaces, and what
    // follows it is what was left of the environment.
    if entry.retitled()
        && let Some(junk) = rest.iter().position(|w| is_assignment(w))
    {
        rest.truncate(junk);
    }
    let program = if entry.retitled() { first.clone() } else { first.rsplit('/').next().unwrap_or(first).to_string() };
    let line = std::iter::once(program).chain(rest.into_iter().cloned()).collect::<Vec<_>>().join(" ").trim().to_string();
    if line.is_empty() { entry.name.clone() } else { abbreviate_home(&line) }
}

/// The single-quoted string after `eval`, unquoted: `'"'"'` splices become
/// a quote. Its first line.
pub fn evaluated(script: &str) -> Option<String> {
    let start = script.find("&& eval '")? + "&& eval '".len();
    let mut out = String::new();
    let mut rest = &script[start..];
    while let Some(quote) = rest.find('\'') {
        out.push_str(&rest[..quote]);
        let after = &rest[quote + 1..];
        if !after.starts_with("\"'\"'") {
            break;
        }
        out.push('\'');
        rest = &after[4..];
    }
    let line = out.split('\n').find(|l| !l.is_empty()).unwrap_or(&out).trim().to_string();
    (!line.is_empty()).then_some(line)
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else { return false };
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn abbreviate_home(text: &str) -> String {
    let home = crate::paths::home_dir().to_string_lossy().into_owned();
    if home.is_empty() { text.to_string() } else { text.replace(&format!("{home}/"), "~/") }
}

/// Command lines already read, by process. They change only with an exec,
/// which changes the name; a rewritten title is missed, which keeps the
/// command as it was started.
#[derive(Default)]
// What macOS reads of its processes (`os`); elsewhere unused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct CommandLines {
    lines: Mutex<HashMap<(i32, u64, String), Line>>,
}

#[derive(Clone, Default)]
// What macOS reads of its processes (`os`); elsewhere unused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Line {
    arguments: Vec<String>,
    pane: Option<String>,
    socket: Option<String>,
    has_environment: bool,
}

/// KERN_PROCARGS2: argc, the executable's path, padding, argv, then the
/// environment, each NUL-terminated. Of the environment, only whether
/// there is one and the two tags: it is most of the bytes.
// What macOS reads of its processes (`os`); elsewhere unused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_line(bytes: &[u8]) -> Line {
    if bytes.len() <= 4 {
        return Line::default();
    }
    let argc = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).max(0) as usize;
    let mut words = bytes[4..].split(|b| *b == 0).filter(|w| !w.is_empty());
    let _path = words.next();
    let arguments: Vec<String> = words.by_ref().take(argc).map(|w| String::from_utf8_lossy(w).into_owned()).collect();
    let mut line = Line { arguments, ..Default::default() };
    for word in words {
        line.has_environment = true;
        if let Some(pane) = word.strip_prefix(b"TITAN_PANE=") {
            line.pane = Some(String::from_utf8_lossy(pane).into_owned());
        } else if let Some(socket) = word.strip_prefix(b"TITAN_SOCKET=") {
            line.socket = Some(String::from_utf8_lossy(socket).into_owned());
        }
    }
    line
}

/// Which tag a process's environment gives it, for the Titan listening on
/// `socket` whose panes are `ours`: (its pane, tagged by another Titan).
// What macOS reads of its processes (`os`); elsewhere unused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tag(line: &Line, socket: &str, ours: &HashSet<String>) -> (Option<String>, bool) {
    match (&line.pane, &line.socket) {
        (Some(pane), Some(s)) if s == socket => (Some(pane.clone()), false),
        (_, Some(_)) => (None, true),
        // A Space's sandbox takes the socket away: a pane of ours is enough.
        (Some(pane), None) if ours.contains(pane) => (Some(pane.clone()), false),
        _ => (None, false),
    }
}

/// Every job of this Titan's panes now: `socket` its control socket, `ours`
/// its pane keys. Reads every process of this user (a few tens of ms, less
/// with `cache` kept between calls), so off the main thread.
pub fn jobs(socket: &str, ours: &HashSet<String>, roots: &HashMap<i32, String>, cache: &CommandLines) -> Vec<Job> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.);
    let entries = os::snapshot(socket, ours, cache);
    let mut jobs = jobs_in(&entries, roots, std::process::id() as i32, now);
    let pids: Vec<i32> = jobs.iter().flat_map(|j| j.processes.iter().map(|(p, _)| *p)).collect();
    let ports = os::listening_ports(&pids);
    for job in &mut jobs {
        let mut found: Vec<u16> = job.processes.iter().flat_map(|(p, _)| ports.get(p).cloned().unwrap_or_default()).collect();
        found.sort_unstable();
        found.dedup();
        job.ports = found;
        job.folder = os::folder(job.pid);
    }
    jobs
}

/// SIGTERM to the job, what it started first; `force`: SIGKILL. A pid that
/// has since gone, or been reused, is left alone.
pub fn stop(job: &Job, force: bool) {
    let me = std::process::id() as i32;
    for &(pid, started) in job.processes.iter().rev() {
        if pid > 1 && pid != me && os::started(pid).is_some_and(|s| same_time(s, started)) {
            // SAFETY: kill with a pid checked a moment ago to be the one started then.
            unsafe { libc::kill(pid, if force { libc::SIGKILL } else { libc::SIGTERM }) };
        }
    }
}

/// Whether anything of the job is still there.
pub fn is_running(job: &Job) -> bool {
    job.processes.iter().any(|&(pid, started)| os::started(pid).is_some_and(|s| same_time(s, started)))
}

/// When a process started (seconds since the epoch), while it runs.
pub fn process_started(pid: u32) -> Option<f64> {
    os::started(i32::try_from(pid).ok()?)
}

/// A process's working folder.
pub fn process_folder(pid: u32) -> Option<String> {
    os::folder(i32::try_from(pid).ok()?)
}

/// A process of this user's: whose child it is, where it works, and the
/// program it runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub pid: i32,
    pub ppid: i32,
    /// Seconds since 1970.
    pub started: f64,
    pub name: String,
    pub folder: PathBuf,
    pub program: PathBuf,
}

/// Every process of this user's, this one included. None when the list
/// can't be trusted: one that runs couldn't be read, or this one isn't in
/// it. Read None as "anything may be running".
pub fn places() -> Option<Vec<Place>> {
    // One that is just ending may still be listed and not be readable.
    let places = (0..3).find_map(|_| {
        os::places().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            None
        })
    })?;
    places.iter().any(|p| p.pid == std::process::id() as i32).then_some(places)
}

/// The path of a file that is gone, without the links on the way to it: of
/// what is left of its folders.
#[cfg(any(target_os = "macos", test))]
fn canonical_of_gone(path: &std::path::Path) -> PathBuf {
    let left = path.ancestors().skip(1).find_map(|folder| Some((folder, folder.canonicalize().ok()?)));
    match left {
        Some((folder, canonical)) => canonical.join(path.strip_prefix(folder).unwrap_or(path)),
        None => path.into(),
    }
}

/// The names of the programs in a process group, its leader or not: the
/// nvim `git commit` started is in git's.
pub fn group_names(group: i32) -> Vec<String> {
    if group > 0 { os::group_names(group) } else { Vec::new() }
}

fn same_time(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.001
}

#[cfg(target_os = "macos")]
mod os {
    use std::collections::{HashMap, HashSet};

    use super::{CommandLines, Entry, Line, Place, parse_line, tag};

    /// `sys/proc_info.h`'s, which libc leaves out.
    const PROC_PGRP_ONLY: u32 = 2;

    fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
        read_bsd_info(pid, false)
    }

    /// `ended`: one that has ended and whose parent hasn't asked yet, which
    /// is found no other way.
    fn read_bsd_info(pid: i32, ended: bool) -> Option<libc::proc_bsdinfo> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the buffer is a proc_bsdinfo of the size given.
        let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, ended.into(), (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
        (n == size && info.pbi_pid as i32 == pid).then_some(info)
    }

    fn started_of(info: &libc::proc_bsdinfo) -> f64 {
        info.pbi_start_tvsec as f64 + info.pbi_start_tvusec as f64 / 1e6
    }

    pub fn started(pid: i32) -> Option<f64> {
        bsd_info(pid).filter(|i| i.pbi_status != libc::SZOMB).map(|i| started_of(&i))
    }

    fn all_pids() -> Vec<i32> {
        // SAFETY: a null buffer asks how many there are.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        // Room for a few more started meanwhile.
        let mut pids = vec![0i32; count as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
        // SAFETY: the buffer holds `bytes` bytes.
        let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        pids.truncate(got.max(0) as usize);
        pids.retain(|p| *p > 0);
        pids
    }

    pub fn group_names(group: i32) -> Vec<String> {
        let mut pids = [0i32; 256];
        // SAFETY: the buffer and its size.
        let bytes = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, group as u32, pids.as_mut_ptr().cast(), std::mem::size_of_val(&pids) as i32) };
        let count = bytes.max(0) as usize / std::mem::size_of::<i32>();
        pids[..count.min(pids.len())].iter().filter(|p| **p > 0).filter_map(|p| name(*p)).collect()
    }

    fn name(pid: i32) -> Option<String> {
        let mut buffer = [0u8; 2 * libc::MAXCOMLEN + 1];
        // SAFETY: the buffer and its size.
        let n = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        (n > 0).then(|| String::from_utf8_lossy(&buffer[..n as usize]).into_owned())
    }

    fn procargs(pid: i32, buffer: &mut Vec<u8>) -> Option<usize> {
        if buffer.is_empty() {
            let mut name = [libc::CTL_KERN, libc::KERN_ARGMAX];
            let mut value: i32 = 0;
            let mut size = std::mem::size_of::<i32>();
            // SAFETY: an int and its size.
            let ok = unsafe { libc::sysctl(name.as_mut_ptr(), 2, (&mut value as *mut i32).cast(), &mut size, std::ptr::null_mut(), 0) } == 0;
            buffer.resize(if ok && value > 0 { value as usize } else { 1 << 20 }, 0);
        }
        let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size = buffer.len();
        // SAFETY: the buffer holds `size` bytes.
        let ok = unsafe { libc::sysctl(name.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } == 0;
        (ok && size > 4).then_some(size)
    }

    pub fn snapshot(socket: &str, ours: &HashSet<String>, cache: &CommandLines) -> Vec<Entry> {
        // SAFETY: getuid can't fail.
        let me = unsafe { libc::getuid() };
        let mut buffer = Vec::new();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for pid in all_pids() {
            let Some(info) = bsd_info(pid) else { continue };
            // Others' processes, and zombies: nothing to stop.
            if info.pbi_uid != me || info.pbi_status == libc::SZOMB {
                continue;
            }
            let started = started_of(&info);
            let name = {
                let raw: Vec<u8> = info.pbi_comm.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
                String::from_utf8_lossy(&raw).into_owned()
            };
            let key = (pid, (started * 1e6) as u64, name.clone());
            seen.insert(key.clone());
            let cached = cache.lines.lock().ok().and_then(|l| l.get(&key).cloned());
            let line = match cached {
                Some(line) => line,
                None => {
                    let line = procargs(pid, &mut buffer).map(|n| parse_line(&buffer[..n])).unwrap_or_default();
                    if let Ok(mut lines) = cache.lines.lock() {
                        lines.insert(key, line.clone());
                    }
                    line
                }
            };
            let (pane, elsewhere) = tag(&line, socket, ours);
            let Line { arguments, has_environment, .. } = line;
            entries.push(Entry {
                pid,
                ppid: info.pbi_ppid as i32,
                pgid: info.pbi_pgid as i32,
                tpgid: info.e_tpgid as i32,
                started,
                name,
                arguments,
                pane,
                elsewhere,
                hidden: !has_environment,
            });
        }
        // Only those still running.
        if let Ok(mut lines) = cache.lines.lock() {
            lines.retain(|k, _| seen.contains(k));
        }
        entries
    }

    /// The TCP ports each of `pids` listens on, from lsof (one run for all).
    pub fn listening_ports(pids: &[i32]) -> HashMap<i32, Vec<u16>> {
        let mut ports: HashMap<i32, Vec<u16>> = HashMap::new();
        if pids.is_empty() {
            return ports;
        }
        let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
        let Ok(output) = std::process::Command::new("/usr/sbin/lsof").args(["-a", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn", "-p", &list]).output() else {
            return ports;
        };
        let mut pid = 0;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(p) = line.strip_prefix('p') {
                pid = p.parse().unwrap_or(0);
            } else if let Some(name) = line.strip_prefix('n')
                && let Some(port) = name.rsplit(':').next().and_then(|p| p.parse().ok())
            {
                ports.entry(pid).or_default().push(port);
            }
        }
        ports
    }

    /// A process's working folder.
    pub fn folder(pid: i32) -> Option<String> {
        let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
        // SAFETY: the buffer is a proc_vnodepathinfo of the size given.
        let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&mut info as *mut libc::proc_vnodepathinfo).cast(), size) };
        if n != size {
            return None;
        }
        let raw: Vec<u8> = info.pvi_cdir.vip_path.iter().flatten().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        (!raw.is_empty()).then(|| String::from_utf8_lossy(&raw).into_owned())
    }

    fn program(pid: i32) -> Option<String> {
        let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer and its size.
        let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if n > 0 {
            return Some(String::from_utf8_lossy(&buffer[..n as usize]).into_owned());
        }
        let gone = std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        gone.then(|| started_from(pid)).flatten()
    }

    /// The file `pid` was started from, now deleted or replaced: Titan
    /// itself after an update, whose titan-agentd carries on.
    fn started_from(pid: i32) -> Option<String> {
        let mut buffer = Vec::new();
        let size = procargs(pid, &mut buffer)?;
        // How many arguments there are, then the file.
        let path: Vec<u8> = buffer[4..size].iter().copied().take_while(|c| *c != 0).collect();
        let path = std::path::PathBuf::from(String::from_utf8_lossy(&path).into_owned());
        // A relative one was from the folder it had then, which can't be told.
        if !path.is_absolute() {
            return None;
        }
        Some(super::canonical_of_gone(&path).to_string_lossy().into_owned())
    }

    /// Whether `pid`, which couldn't be read, may be a process of this
    /// user's that runs. macOS refuses to say anything of another user's
    /// (`login`'s too, though it can be signalled), and one that has ended
    /// works nowhere.
    fn may_be_ours(pid: i32) -> bool {
        let ended = read_bsd_info(pid, true).map(|i| i.pbi_status == libc::SZOMB);
        let refused = std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        // SAFETY: signal 0 only asks.
        ended.map_or_else(|| !refused && unsafe { libc::kill(pid, 0) == 0 }, |ended| !ended)
    }

    /// Where each of this user's processes works; None when one that is
    /// still running can't be read.
    pub fn places() -> Option<Vec<Place>> {
        // SAFETY: getuid can't fail.
        let me = unsafe { libc::getuid() };
        let mut places = Vec::new();
        for pid in all_pids() {
            let Some(info) = bsd_info(pid) else {
                if may_be_ours(pid) {
                    return None;
                }
                continue;
            };
            if info.pbi_uid != me || info.pbi_status == libc::SZOMB {
                continue;
            }
            match (folder(pid), program(pid)) {
                (Some(folder), Some(program)) => places.push(Place {
                    pid,
                    ppid: info.pbi_ppid as i32,
                    started: started_of(&info),
                    name: name(pid).unwrap_or_default(),
                    folder: folder.into(),
                    program: program.into(),
                }),
                _ if started(pid).is_some() => return None,
                _ => {}
            }
        }
        Some(places)
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    use std::collections::{HashMap, HashSet};

    use super::{CommandLines, Entry, Place};

    pub fn places() -> Option<Vec<Place>> {
        None
    }
    pub fn started(_: i32) -> Option<f64> {
        None
    }
    pub fn snapshot(_: &str, _: &HashSet<String>, _: &CommandLines) -> Vec<Entry> {
        Vec::new()
    }
    /// The leader's alone.
    pub fn group_names(group: i32) -> Vec<String> {
        std::fs::read_to_string(format!("/proc/{group}/comm")).map(|n| n.trim().to_string()).into_iter().collect()
    }
    pub fn listening_ports(_: &[i32]) -> HashMap<i32, Vec<u16>> {
        HashMap::new()
    }
    pub fn folder(_: i32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: i32 = 100;
    const NOW: f64 = 1_000.;

    fn entry(pid: i32, ppid: i32, name: &str, arguments: &[&str], pane: Option<&str>) -> Entry {
        Entry {
            pid,
            ppid,
            pgid: pid,
            tpgid: 0,
            started: NOW - 60.,
            name: name.into(),
            arguments: arguments.iter().map(|a| a.to_string()).collect(),
            pane: pane.map(String::from),
            elsewhere: false,
            hidden: false,
        }
    }

    fn bash(command: &str) -> String {
        format!("source /Users/me/.claude/shell-snapshots/snapshot-zsh-1.sh 2>/dev/null || true && eval '{command}' < /dev/null && pwd -P >| /tmp/x")
    }

    #[test]
    fn finds_jobs() {
        let dev = bash("npm run dev");
        let entries = vec![
            entry(HOST, 1, "titan-gpui", &["titan-gpui"], None),
            entry(200, 1, "titan-agentd", &["titan-agentd"], None),
            // A Claude pane, in titan-agentd: its MCP server isn't a job;
            // its Bash tool's command is, with the server under it.
            entry(210, 200, "claude", &["claude", "--output-format", "stream-json"], Some("a")),
            entry(211, 210, "node", &["node", "titan-mcp"], Some("a")),
            entry(212, 210, "zsh", &["/bin/zsh", "-c", &dev], Some("a")),
            entry(213, 212, "node", &["node", "vite"], None),
            // A shell pane, in Titan: a job sent to the background, and what
            // runs in front.
            Entry { tpgid: 330, ..entry(300, HOST, "zsh", &["-zsh"], Some("s")) },
            Entry { pgid: 320, tpgid: 330, ..entry(320, 300, "python3", &["/usr/bin/python3", "-m", "http.server"], None) },
            Entry { pgid: 330, tpgid: 330, ..entry(330, 300, "htop", &["htop"], None) },
            // Outlived its pane: launchd's now.
            entry(400, 1, "node", &["/opt/homebrew/bin/node", "server.js"], Some("gone")),
            // Another Titan's, and a stranger.
            Entry { elsewhere: true, ..entry(500, 1, "node", &["node", "x.js"], None) },
            entry(600, 1, "Finder", &["Finder"], None),
            // Too young to list.
            Entry { started: NOW - 0.5, ..entry(700, 300, "git", &["git", "status"], None) },
        ];
        let jobs = jobs_in(&entries, &HashMap::new(), HOST, NOW);
        let short: Vec<(i32, &str, Kind, &str)> = jobs.iter().map(|j| (j.pid, j.pane.as_str(), j.kind, j.command.as_str())).collect();
        assert_eq!(
            short,
            [
                (212, "a", Kind::Agent, "npm run dev"),
                (400, "gone", Kind::Detached, "node server.js"),
                (320, "s", Kind::Background, "python3 -m http.server"),
                (330, "s", Kind::Foreground, "htop"),
            ]
        );
        assert_eq!(jobs[0].processes.iter().map(|p| p.0).collect::<Vec<_>>(), [212, 213], "what it started is part of it");
    }

    #[test]
    fn sandboxed_claude() {
        // A Space's Claude in srt: the sandbox is the pane's first process,
        // and its Claude and the proxy beside it are not jobs.
        let entries = vec![
            entry(200, 1, "titan-agentd", &["titan-agentd"], None),
            entry(210, 200, "node", &["node", "/x/srt", "--settings", "s.json", "--", "/x/claude", "--output-format", "stream-json"], Some("w")),
            entry(211, 210, "sandbox-exec", &["sandbox-exec", "-p", "…", "/x/claude"], Some("w")),
            entry(212, 211, "claude", &["claude"], Some("w")),
            entry(213, 212, "zsh", &["/bin/zsh", "-c", &bash("cargo watch")], Some("w")),
        ];
        let jobs = jobs_in(&entries, &HashMap::new(), 100, NOW);
        assert_eq!(jobs.iter().map(|j| (j.pid, j.kind)).collect::<Vec<_>>(), [(213, Kind::Agent)]);
    }

    #[test]
    fn hidden_shell() {
        // /bin/zsh and sleep show no environment: the shell is known by its
        // pid, and its job takes its tag.
        let hidden = |e: Entry| Entry { hidden: true, ..e };
        let entries = vec![
            Entry { tpgid: 300, ..hidden(entry(300, HOST, "zsh", &["-zsh"], None)) },
            Entry { pgid: 310, tpgid: 300, ..hidden(entry(310, 300, "sleep", &["sleep", "600"], None)) },
        ];
        assert!(jobs_in(&entries, &HashMap::new(), HOST, NOW).is_empty(), "nothing to go by");
        let roots = HashMap::from([(300, "s".to_string())]);
        let jobs = jobs_in(&entries, &roots, HOST, NOW);
        assert_eq!(jobs.iter().map(|j| (j.pid, j.pane.as_str(), j.kind)).collect::<Vec<_>>(), [(310, "s", Kind::Background)]);
    }

    #[test]
    fn tags() {
        let ours: HashSet<String> = ["w".to_string()].into();
        let line = |pane: Option<&str>, socket: Option<&str>| Line { pane: pane.map(String::from), socket: socket.map(String::from), ..Default::default() };
        assert_eq!(tag(&line(Some("p"), Some("/me")), "/me", &ours), (Some("p".into()), false));
        assert_eq!(tag(&line(Some("p"), Some("/other")), "/me", &ours), (None, true), "another Titan's");
        assert_eq!(tag(&line(Some("w"), None), "/me", &ours), (Some("w".into()), false), "a Space's sandbox has no socket");
        assert_eq!(tag(&line(Some("x"), None), "/me", &ours), (None, false), "a key nobody here has");
        let mut bytes = 2i32.to_ne_bytes().to_vec();
        bytes.extend(b"/bin/zsh\0\0\0zsh\0-l\0HOME=/h\0TITAN_PANE=k1\0TITAN_SOCKET=/s\0");
        let parsed = parse_line(&bytes);
        assert_eq!(parsed.arguments, ["zsh", "-l"]);
        assert_eq!((parsed.pane.as_deref(), parsed.socket.as_deref(), parsed.has_environment), (Some("k1"), Some("/s"), true));
    }

    #[test]
    fn commands() {
        assert_eq!(evaluated(&bash("echo '\"'\"'hi'\"'\"'")).as_deref(), Some("echo 'hi'"));
        assert_eq!(evaluated("plain"), None);
        let retitled = entry(1, 0, "node", &["npm run dev", "", "PATH=/bin", "X=1"], None);
        assert_eq!(command(&retitled, Kind::Detached), "npm run dev");
        assert!(is_assignment("PATH=/bin") && !is_assignment("--port=3"));
    }

    /// Not a test: what `finds_a_program_whose_file_is_gone` starts a copy of.
    #[test]
    #[ignore]
    fn waits_to_be_killed() {
        std::thread::sleep(std::time::Duration::from_secs(20));
    }

    /// titan-agentd after an update: its app was replaced and it runs on.
    #[test]
    #[cfg(target_os = "macos")]
    fn finds_a_program_whose_file_is_gone() {
        use std::io::BufRead;
        let folder = std::env::temp_dir().join(format!("titan-gone-{}", std::process::id()));
        let program = folder.join("Old.app/titan-agentd");
        let work = folder.join("work");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let mut child = std::process::Command::new(&program)
            .args(["--exact", "running::tests::waits_to_be_killed", "--ignored"])
            .current_dir(&work)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Up before its file goes: macOS ends one that is still loading.
        let mut said = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(said.any(|line| line.is_ok_and(|l| l.contains("running 1 test"))));
        let place = |of: u32| places().and_then(|all| all.into_iter().find(|p| p.pid == of as i32));
        let before = place(child.id());
        std::fs::remove_dir_all(program.parent().unwrap()).unwrap();
        let replaced = place(child.id());
        std::fs::remove_dir(&work).unwrap();
        let homeless = place(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(before.is_some());
        assert_eq!(replaced, before, "told as before, the links on the way resolved");
        assert!(homeless.is_some(), "its folder is gone too");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn finds_where_processes_work() {
        let folder = std::env::temp_dir().canonicalize().unwrap().join(format!("titan-inside-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut child = std::process::Command::new("/bin/sleep").arg("30").current_dir(&folder).spawn().unwrap();
        let places = places();
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir(&folder);
        let places = places.unwrap();
        let of = |pid: u32| places.iter().find(|p| p.pid == pid as i32).unwrap();
        let (sleep, me) = (of(child.id()), of(std::process::id()));
        assert_eq!((sleep.ppid, &sleep.folder), (me.pid, &folder));
        assert!(sleep.started >= me.started && me.started > 0.);
        assert_eq!(me.program, std::env::current_exe().unwrap().canonicalize().unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn names_in_a_process_group() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
        // Until exec, the child still has this test's name.
        let started = std::time::Instant::now();
        let mut names = group_names(child.id() as i32);
        while names != ["sleep"] && started.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            names = group_names(child.id() as i32);
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(names, ["sleep"]);
        assert!(group_names(0).is_empty() && group_names(-1).is_empty());
    }
}
