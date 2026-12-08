//! Program resume (OSC 7577): a program in a shell tells the terminal how
//! to start it again after a restart (`nvim -S <session file>`), and the
//! terminal runs that when the shell comes back.
//!
//! Each shell gets a random token (`OSC7577_TOKEN`) of its own. A report
//! counts only when its `mac` (SHA-256 of the body before `:mac=`, a `:`
//! and the token) matches and its time is within a minute: text that
//! merely passes through the pane (`cat`, ssh) can't make records.
//!
//! - *Ignored*: bad mac or time, or not received whole. Nothing changes.
//! - *Rejected*: mac and time pass but the rest doesn't. The owner's
//!   records go, so an outdated command isn't resumed.
//!
//! Records go when their owner exits (after [`EXIT_GRACE`]: one that
//! ended as Titan quit still counts), and when the user closes the pane
//! (the pane isn't saved). They stay when Titan quits.
//!
//! Spec: https://www.superlogical.com/rex/docs/build/program-resume (0.5)

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const TOKEN_ENV: &str = "OSC7577_TOKEN";
/// The longest report kept while reading (the spec asks for 2048 at least).
pub const MAX_REPORT: usize = 16 * 1024;
const MAX_ARGV: usize = 256;
/// How far a report's time may be from the clock.
const TIME_WINDOW: u64 = 60;
/// An owner gone for less than this still counts: Titan's own quit ends
/// the programs in its shells a moment before the state is written.
pub const EXIT_GRACE: Duration = Duration::from_secs(2);
/// Keys this terminal implements, for `need`.
const KNOWN: [&str; 7] = ["pid", "time", "mac", "argv", "cwd", "clear", "need"];

/// A new random token: 32 of `[A-Za-z0-9_-]` (192 bits) from the OS.
pub fn new_token() -> String {
    const CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes);
    bytes.iter().map(|b| CHARS[(b & 63) as usize] as char).collect()
}

fn random_bytes(buf: &mut [u8]) {
    // SAFETY: arc4random_buf fills the buffer it is given.
    #[cfg(target_os = "macos")]
    unsafe {
        libc::arc4random_buf(buf.as_mut_ptr().cast(), buf.len())
    };
    #[cfg(not(target_os = "macos"))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(buf)).expect("/dev/urandom");
    }
}

pub fn current_uid() -> u32 {
    // SAFETY: getuid can't fail.
    unsafe { libc::getuid() }
}

/// What a program asked to be started as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub argv: Vec<String>,
    /// From the report's `cwd`: the command isn't resumed if it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The owner's folder when the report came, used when `cwd` is unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Who accepted it; another user's record is not run.
    pub uid: u32,
}

impl Command {
    /// The folder to start in: `cwd` (must still exist), else the owner's.
    pub fn start_folder(&self) -> Result<Option<&str>, String> {
        match &self.cwd {
            Some(cwd) if Path::new(cwd).is_dir() => Ok(Some(cwd)),
            Some(cwd) => Err(format!("{cwd} is gone")),
            None => Ok(self.folder.as_deref().filter(|f| Path::new(f).is_dir())),
        }
    }

    /// How the pane shows it: the arguments, spaced.
    pub fn display(&self) -> String {
        self.argv.join(" ")
    }
}

/// A report that passed the mac and time checks and parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Set { pid: u32, time: u64, argv: Vec<String>, cwd: Option<String> },
    Clear { pid: u32, time: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ignored(&'static str),
    /// `owner` is the pid, when one could be read: its records go.
    Rejected { owner: Option<u32>, why: String },
    Accepted(Report),
}

/// SHA-256 of `signed`, `:` and the token, as lowercase hex.
pub fn mac(signed: &[u8], token: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(signed);
    hash.update(b":");
    hash.update(token.as_bytes());
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Check one report body (between `7577;` and the terminator).
pub fn check(body: &[u8], token: &str, now: u64) -> Outcome {
    // The mac first: nothing else is read from a report that fails it.
    let Some(at) = body.windows(5).rposition(|w| w == b":mac=") else { return Outcome::Ignored("no mac") };
    let (signed, given) = (&body[..at], &body[at + 5..]);
    if given.len() != 64 || !given.iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c)) {
        return Outcome::Ignored("mac is not last, or not 64 lowercase hex");
    }
    if !equal(mac(signed, token).as_bytes(), given) {
        return Outcome::Ignored("mac does not match");
    }
    let Ok(signed) = std::str::from_utf8(signed) else { return Outcome::Ignored("not text") };
    let pairs: Vec<(&str, &str)> = signed.split(':').map(|p| p.split_once('=').unwrap_or((p, "\u{0}"))).collect();
    let value = |key: &str| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    // Then the time.
    let Some(time) = value("time").and_then(number) else { return Outcome::Ignored("no time") };
    if time.abs_diff(now) > TIME_WINDOW {
        return Outcome::Ignored("time too far from the clock");
    }
    let owner = value("pid").and_then(number).and_then(|p| u32::try_from(p).ok());
    let reject = |why: &str| Outcome::Rejected { owner, why: why.to_string() };

    let mut seen: Vec<&str> = Vec::new();
    for (key, value) in &pairs {
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_lowercase()) || *value == "\u{0}" {
            return reject("malformed pair");
        }
        if !value.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.,+/=-".contains(&c)) {
            return reject("bad character in a value");
        }
        if seen.contains(key) {
            return reject("repeated key");
        }
        seen.push(key);
    }
    let Some(pid) = owner else { return reject("no pid") };
    if let Some(need) = value("need")
        && let Some(missing) = need.split(',').find(|k| !KNOWN.contains(k))
    {
        return reject(&format!("needs {missing}"));
    }
    match (value("argv"), value("clear")) {
        (Some(_), Some(_)) | (None, None) => reject("needs exactly one of argv and clear"),
        (None, Some("1")) => {
            if value("cwd").is_some() {
                return reject("cwd with clear");
            }
            Outcome::Accepted(Report::Clear { pid, time })
        }
        (None, Some(_)) => reject("clear is not 1"),
        (Some(argv), None) => {
            let mut args = Vec::new();
            for element in argv.split(',') {
                if args.len() == MAX_ARGV {
                    return reject("too many arguments");
                }
                match decode(element) {
                    Some(arg) => args.push(arg),
                    None => return reject("an argument is not base64 text"),
                }
            }
            let program = &args[0];
            let bare = !program.is_empty() && !program.starts_with('-') && !program.contains('/');
            if !(bare || program.starts_with('/')) {
                return reject("the program is neither a bare name nor an absolute path");
            }
            let cwd = match value("cwd") {
                None => None,
                Some(raw) => match decode(raw) {
                    Some(dir) if dir.starts_with('/') => Some(dir),
                    _ => return reject("cwd is not an absolute path"),
                },
            };
            Outcome::Accepted(Report::Set { pid, time, argv: args, cwd })
        }
    }
}

fn number(s: &str) -> Option<u64> {
    (!s.starts_with('0') && !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// Standard base64, padding optional but right when present, to text
/// without control characters.
fn decode(element: &str) -> Option<String> {
    let trimmed = element.trim_end_matches('=');
    let padding = element.len() - trimmed.len();
    if padding > 0 && (!element.len().is_multiple_of(4) || padding > 2) {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    (!text.chars().any(|c| c.is_control())).then_some(text)
}

/// The body of a report for `command`, signed with `token`.
pub fn report(pid: u32, time: u64, argv: &[String], cwd: Option<&str>, token: &str) -> String {
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let mut body = format!("pid={pid}:time={time}:argv={}", argv.iter().map(|a| b64(a)).collect::<Vec<_>>().join(","));
    if let Some(cwd) = cwd {
        body.push_str(&format!(":cwd={}", b64(cwd)));
    }
    let mac = mac(body.as_bytes(), token);
    format!("{body}:mac={mac}")
}

/// Finds OSC 7577 reports in a shell's output, across reads.
#[derive(Default)]
pub struct Scanner {
    state: ScanState,
    buf: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    /// In an OSC; `buf` holds what came after `ESC ]`.
    Osc,
    OscEscape,
    /// An OSC that isn't ours, or ours past the limit: skipped to its end.
    Skip,
    SkipEscape,
}

const PREFIX: &[u8] = b"7577;";

impl Scanner {
    /// The bodies of the reports that ended in `bytes`.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut found = Vec::new();
        for &b in bytes {
            self.state = match self.state {
                ScanState::Ground => {
                    if b == 0x1b {
                        ScanState::Escape
                    } else {
                        ScanState::Ground
                    }
                }
                ScanState::Escape => match b {
                    b']' => {
                        self.buf.clear();
                        ScanState::Osc
                    }
                    0x1b => ScanState::Escape,
                    _ => ScanState::Ground,
                },
                ScanState::Osc | ScanState::OscEscape if b == 0x07 || (self.state == ScanState::OscEscape && b == b'\\') => {
                    if self.buf.starts_with(PREFIX) {
                        found.push(self.buf[PREFIX.len()..].to_vec());
                    }
                    self.buf.clear();
                    ScanState::Ground
                }
                ScanState::OscEscape => {
                    // ESC then anything else ends the OSC unfinished.
                    self.buf.clear();
                    if b == b']' { ScanState::Osc } else { ScanState::Ground }
                }
                ScanState::Osc => {
                    if b == 0x1b {
                        ScanState::OscEscape
                    } else if b == 0x18 || b == 0x1a {
                        // CAN / SUB cancel it.
                        self.buf.clear();
                        ScanState::Ground
                    } else {
                        self.buf.push(b);
                        let ours = self.buf.len() <= PREFIX.len() && PREFIX.starts_with(&self.buf) || self.buf.starts_with(PREFIX);
                        if !ours || self.buf.len() > MAX_REPORT {
                            self.buf.clear();
                            ScanState::Skip
                        } else {
                            ScanState::Osc
                        }
                    }
                }
                ScanState::Skip => match b {
                    0x07 | 0x18 | 0x1a => ScanState::Ground,
                    0x1b => ScanState::SkipEscape,
                    _ => ScanState::Skip,
                },
                ScanState::SkipEscape => match b {
                    b']' => {
                        self.buf.clear();
                        ScanState::Osc
                    }
                    b'\\' => ScanState::Ground,
                    _ => ScanState::Ground,
                },
            };
        }
        found
    }
}

/// One accepted record.
#[derive(Clone, Debug)]
pub struct Record {
    pub pid: u32,
    /// The owner's start (seconds since the epoch): the same pid started
    /// again is someone else.
    pub started: Option<f64>,
    pub command: Command,
    /// Since when the owner has been seen gone.
    gone_since: Option<std::time::Instant>,
}

/// A shell's records, by owner.
#[derive(Default, Debug)]
pub struct Records {
    records: Vec<Record>,
    /// The newest time accepted from each pid: older reports are ignored.
    last_time: HashMap<u32, u64>,
}

/// What a report did to the records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    Unchanged(String),
    Changed,
}

impl Records {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Take a report as read from the shell. `started` and `folder` look
    /// a process up (see [`crate::running::process_started`]).
    pub fn apply(
        &mut self,
        body: &[u8],
        token: &str,
        now: u64,
        started: impl Fn(u32) -> Option<f64>,
        folder: impl Fn(u32) -> Option<String>,
    ) -> Applied {
        // A terminal running as root takes no reports.
        let uid = current_uid();
        if uid == 0 {
            return Applied::Unchanged("Titan runs as root".into());
        }
        let report = match check(body, token, now) {
            Outcome::Ignored(why) => return Applied::Unchanged(why.into()),
            Outcome::Rejected { owner, why } => {
                let before = self.records.len();
                if let Some(owner) = owner {
                    self.records.retain(|r| r.pid != owner);
                }
                return if self.records.len() != before { Applied::Changed } else { Applied::Unchanged(why) };
            }
            Outcome::Accepted(report) => report,
        };
        let (pid, time) = match &report {
            Report::Set { pid, time, .. } | Report::Clear { pid, time } => (*pid, *time),
        };
        if self.last_time.get(&pid).is_some_and(|t| time < *t) {
            return Applied::Unchanged("older than the last report".into());
        }
        self.last_time.insert(pid, time);
        self.records.retain(|r| r.pid != pid);
        if let Report::Set { argv, cwd, .. } = report {
            // The owner must be running: a report for a pid that has gone
            // would make a record nothing ever clears.
            let Some(start) = started(pid) else { return Applied::Changed };
            let folder = if cwd.is_none() { folder(pid) } else { None };
            self.records.push(Record { pid, started: Some(start), command: Command { argv, cwd, folder, uid }, gone_since: None });
        }
        Applied::Changed
    }

    /// Drop records whose owner has been gone [`EXIT_GRACE`]; true if
    /// any went.
    pub fn prune(&mut self, started: impl Fn(u32) -> Option<f64>) -> bool {
        let now = std::time::Instant::now();
        let before = self.records.len();
        for record in &mut self.records {
            let alive = started(record.pid).is_some_and(|s| record.started.is_none_or(|r| (s - r).abs() < 0.5));
            record.gone_since = if alive { None } else { record.gone_since.or(Some(now)) };
        }
        self.records.retain(|r| r.gone_since.is_none_or(|g| now - g < EXIT_GRACE));
        self.records.len() != before
    }

    /// What to resume: the earliest started owner's (an ancestor before
    /// its descendants).
    pub fn command(&self) -> Option<&Command> {
        self.records
            .iter()
            .min_by(|a, b| a.started.unwrap_or(f64::MAX).total_cmp(&b.started.unwrap_or(f64::MAX)))
            .map(|r| &r.command)
    }
}

/// The handoff file a resumed shell's helper reads: argv and folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Whether `cwd` came from the report (sent again when re-reporting).
    #[serde(default)]
    pub reported_cwd: bool,
}

/// Write `handoff` to a new file only this user can read, in `folder`.
pub fn write_handoff(handoff: &Handoff, folder: &Path) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let file = folder.join(format!("{}.json", &new_token()[..16]));
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file)?;
    out.write_all(&serde_json::to_vec(handoff).unwrap_or_default())?;
    Ok(file)
}

/// Read and remove a handoff file.
pub fn take_handoff(file: &Path) -> std::io::Result<Handoff> {
    let data = std::fs::read(file)?;
    let _ = std::fs::remove_file(file);
    serde_json::from_slice(&data).map_err(std::io::Error::other)
}

/// The resumed shell's side: read the handoff, go to its folder, report
/// the command again (so the record is this process's now) and become the
/// program. Returns only on failure, with what went wrong.
pub fn run_handoff(file: &Path) -> String {
    use std::os::unix::process::CommandExt;
    let handoff = match take_handoff(file) {
        Ok(h) if !h.argv.is_empty() => h,
        Ok(_) => return "nothing to resume".into(),
        Err(e) => return format!("could not read {}: {e}", file.display()),
    };
    let name = &handoff.argv[0];
    if let Some(cwd) = &handoff.cwd
        && let Err(e) = std::env::set_current_dir(cwd)
    {
        return format!("could not resume {name} in {cwd}: {e}");
    }
    let path = std::env::var("PATH").unwrap_or_default();
    let Some(program) = find_program(name, &path) else { return format!("could not resume {name}: not found") };
    if let Ok(token) = std::env::var(TOKEN_ENV) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let cwd = handoff.cwd.as_deref().filter(|_| handoff.reported_cwd);
        let body = report(std::process::id(), now, &handoff.argv, cwd, &token);
        if let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty") {
            use std::io::Write;
            let _ = write!(tty, "\x1b]7577;{body}\x1b\\");
        }
    }
    let error = std::process::Command::new(program).arg0(name).args(&handoff.argv[1..]).exec();
    format!("could not resume {name}: {error}")
}

/// Where a bare program name is found on `path` (aliases, functions and
/// builtins don't count: this is not a shell).
pub fn find_program(program: &str, path: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if program.starts_with('/') {
        return Some(program.into());
    }
    std::env::split_paths(path).filter(|d| d.is_absolute()).map(|d| d.join(program)).find(|p| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "dummy-token-replace-me";
    const NOW: u64 = 1795543200;

    fn signed(body: &str) -> Vec<u8> {
        format!("{body}:mac={}", mac(body.as_bytes(), TOKEN)).into_bytes()
    }

    #[test]
    fn the_specs_clear_example_has_its_mac() {
        assert_eq!(
            mac(b"pid=74877:time=1795543200:clear=1", TOKEN),
            "c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93"
        );
        assert_eq!(check(&signed("pid=74877:time=1795543200:clear=1"), TOKEN, NOW), Outcome::Accepted(Report::Clear { pid: 74877, time: NOW }));
    }

    #[test]
    fn the_specs_lazygit_example_has_its_mac() {
        let body = report(74877, NOW, &["lazygit".into()], Some("/home/user/src/project"), TOKEN);
        assert!(body.ends_with(":mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1"), "{body}");
    }

    #[test]
    fn a_report_reads_back() {
        let argv: Vec<String> = ["nvim", "-S", "/tmp/a b.vim", ""].map(String::from).into();
        let body = report(5, NOW, &argv, None, TOKEN);
        assert_eq!(check(body.as_bytes(), TOKEN, NOW + 30), Outcome::Accepted(Report::Set { pid: 5, time: NOW, argv, cwd: None }));
    }

    #[test]
    fn what_fails_the_mac_or_time_is_ignored() {
        let zeros = format!("pid=5:time={NOW}:argv=bnZpbQ==:mac={}", "0".repeat(64));
        assert!(matches!(check(zeros.as_bytes(), TOKEN, NOW), Outcome::Ignored(_)));
        assert!(matches!(check(format!("pid=5:time={NOW}:argv=bnZpbQ==").as_bytes(), TOKEN, NOW), Outcome::Ignored(_)));
        assert!(matches!(check(&signed("pid=5:time=1000000000:argv=bnZpbQ=="), TOKEN, NOW), Outcome::Ignored(_)));
        assert!(matches!(check(&signed("pid=5:argv=bnZpbQ=="), TOKEN, NOW), Outcome::Ignored(_)));
        // Signed with another pane's token.
        let other = format!("pid=5:time={NOW}:clear=1:mac={}", mac(format!("pid=5:time={NOW}:clear=1").as_bytes(), "another-token-of-22chars"));
        assert!(matches!(check(other.as_bytes(), TOKEN, NOW), Outcome::Ignored(_)));
        // mac not last.
        let m = mac(format!("pid=5:time={NOW}").as_bytes(), TOKEN);
        assert!(matches!(check(format!("pid=5:time={NOW}:mac={m}:argv=bnZpbQ==").as_bytes(), TOKEN, NOW), Outcome::Ignored(_)));
    }

    #[test]
    fn what_passes_but_is_wrong_is_rejected() {
        for body in [
            format!("pid=5:time={NOW}:argv=Li9ydW4uc2g="),
            format!("pid=5:time={NOW}:argv=bnZpbQ==:clear=1"),
            format!("pid=5:time={NOW}:argv=bnZpbQ==:cwd=cHJvamVjdA=="),
            format!("pid=5:time={NOW}:argv=bnZpbQ==:need=later"),
            format!("pid=5:time={NOW}:argv="),
            format!("pid=5:time={NOW}:argv=bnZpbQ=:x=1"),
            format!("pid=5:time={NOW}:pid=6:clear=1"),
        ] {
            assert!(matches!(check(&signed(&body), TOKEN, NOW), Outcome::Rejected { owner: Some(5), .. }), "{body}");
        }
    }

    #[test]
    fn unknown_keys_are_skipped_unless_needed() {
        assert!(matches!(check(&signed(&format!("pid=5:time={NOW}:clear=1:later=x")), TOKEN, NOW), Outcome::Accepted(_)));
        assert!(matches!(check(&signed(&format!("pid=5:time={NOW}:clear=1:need=cwd")), TOKEN, NOW), Outcome::Accepted(_)));
    }

    #[test]
    fn the_scanner_finds_reports_across_reads_and_terminators() {
        let mut s = Scanner::default();
        let stream = b"hi\x1b]7577;abc\x07 \x1b]0;title\x07\x1b]757";
        assert_eq!(s.feed(stream), vec![b"abc".to_vec()]);
        assert_eq!(s.feed(b"7;def\x1b\\"), vec![b"def".to_vec()]);
        // Too long: dropped.
        let mut long = b"\x1b]7577;".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_REPORT + 10));
        long.push(0x07);
        assert!(s.feed(&long).is_empty());
        assert_eq!(s.feed(b"\x1b]7577;ok\x07"), vec![b"ok".to_vec()]);
    }

    #[test]
    fn records_follow_their_owners() {
        let mut records = Records::default();
        let me = std::process::id();
        let started = |pid: u32| (pid == me).then_some(100.0);
        let folder = |_| Some("/tmp".to_string());
        let set = report(me, NOW, &["nvim".into()], None, TOKEN);
        assert_eq!(records.apply(set.as_bytes(), TOKEN, NOW, started, folder), Applied::Changed);
        assert_eq!(records.command().map(|c| c.argv.clone()), Some(vec!["nvim".to_string()]));
        assert_eq!(records.command().and_then(|c| c.folder.clone()).as_deref(), Some("/tmp"));
        // An older report is ignored.
        let old = report(me, NOW - 5, &["vim".into()], None, TOKEN);
        assert!(matches!(records.apply(old.as_bytes(), TOKEN, NOW, started, folder), Applied::Unchanged(_)));
        // A rejected one removes the owner's record.
        let bad = signed(&format!("pid={me}:time={NOW}:argv=Li9ydW4uc2g="));
        assert_eq!(records.apply(&bad, TOKEN, NOW, started, folder), Applied::Changed);
        assert!(records.is_empty());
        // A gone owner leaves no record; a stale start time counts as gone.
        let gone = report(7, NOW, &["nvim".into()], None, TOKEN);
        records.apply(gone.as_bytes(), TOKEN, NOW, started, folder);
        assert!(records.is_empty());
        records.apply(set.as_bytes(), TOKEN, NOW + 1, started, folder);
        assert!(!records.prune(started));
        assert!(!records.prune(|_| Some(200.0)), "inside the grace");
        assert!(!records.is_empty());
    }

    #[test]
    fn programs_are_found_on_path_only() {
        assert_eq!(find_program("sh", "/bin:/usr/bin").as_deref(), Some(Path::new("/bin/sh")));
        assert_eq!(find_program("sh", "relative:"), None);
        assert_eq!(find_program("/x/y", ""), Some("/x/y".into()));
    }
}
