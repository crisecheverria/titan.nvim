//! Closing a tmux pane ends what its command left running in the
//! background, as closing a terminal does, whatever the person's shell:
//! bash passes the hang-up on to its jobs itself, but zsh and dash (sh on
//! Debian) exec the last command in the shell's place, so titand hangs up
//! the pane's session itself (issue #5). And nothing outside the pane is
//! signalled: a job of the same kind in another pane keeps running.
//! A real tmux on a server of the test's own, with each of bash, zsh and
//! dash installed; skipped where tmux isn't. The pane's shell is
//! interactive, so HOME is the test's own (an empty .zshrc, so zsh asks
//! nothing): the person's ~/.bashrc (completions and all) made it start
//! late on a busy machine.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use titand::rex::Rex;

/// One shell's tmux server, its folder and the pane's processes (command
/// lines starting with `prefixes`), ended however the test ends: a failed
/// run left them running.
struct Cleanup {
    tmux: PathBuf,
    dir: PathBuf,
    prefixes: Vec<String>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for p in self.prefixes.iter().flat_map(|l| running_like(l)) {
            let _ = Command::new("kill").arg(p.split_whitespace().next().unwrap()).status();
        }
        let _ = Command::new(&self.tmux).arg("kill-server").status();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The processes whose command line is exactly `line`.
fn running(line: &str) -> Vec<String> {
    let out = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.trim_start().split_once(' ').is_some_and(|(_, args)| args.trim() == line)).map(String::from).collect()
}

/// The processes whose command line starts with `prefix`.
fn running_like(prefix: &str) -> Vec<String> {
    let out = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.trim_start().split_once(' ').is_some_and(|(_, args)| args.trim().starts_with(prefix))).map(String::from).collect()
}

fn wait_running(lines: &[&str]) {
    let end = Instant::now() + Duration::from_secs(20);
    while lines.iter().any(|l| running(l).is_empty()) {
        assert!(Instant::now() < end, "the pane's command never ran: {lines:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// With `shell` as the person's shell, on a tmux server of its own started
/// with it (a pane gets its SHELL from the server): which shell ran the
/// command, what closing one pane left running of its background jobs (a
/// pane with `a & b`, then one starting jobs in a loop), and whether a pane
/// beside them kept its jobs.
fn close_with(real: &Path, shell: &str, n: usize) -> (String, Vec<String>, bool) {
    let dir = PathBuf::from(format!("/tmp/titand-tmux-close-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux");
    std::fs::write(&tmux, format!("#!/bin/sh\nexec {} -S {} \"$@\"\n", real.display(), dir.join("socket").display())).unwrap();
    Command::new("chmod").arg("755").arg(&tmux).status().unwrap();
    std::fs::write(dir.join(".zshrc"), "").unwrap();
    // SAFETY: this test binary's only test; nothing else reads the
    // environment while it runs.
    unsafe {
        std::env::set_var("SHELL", shell);
        std::env::set_var("HOME", &dir);
    }
    let id = std::process::id() % 1000;
    let line = |k: u32| format!("sleep {k}{n}{id:03}");
    let _cleanup = Cleanup { tmux: tmux.clone(), dir: dir.clone(), prefixes: (3..=7).map(line).collect() };
    let ok = Command::new(&tmux).args(["-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", "160", "-y", "40", "sh"]).status().unwrap();
    assert!(ok.success());

    let (job, front, other_job, other_front) = (line(3), line(4), line(5), line(6));
    let ran = dir.join("ran");
    let rex = Rex::tmux(tmux.clone());
    let pane = rex.split(Some("t"), "right", None, "jobs", Some(&format!("echo \"$0\" > {}; {job} & {front}", ran.display()))).unwrap();
    let other = rex.split(Some("t"), "below", None, "other", Some(&format!("{other_job} & {other_front}"))).unwrap();
    wait_running(&[&job, &front, &other_job, &other_front]);
    rex.close(&pane).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while !running(&job).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let left = running(&job);
    let other_kept = !running(&other_job).is_empty() && !running(&other_front).is_empty();
    let ran = std::fs::read_to_string(&ran).unwrap_or_default().trim().to_string();
    // A pane starting jobs all the time: those it starts while it's being
    // closed (after its processes are first listed) are hung up too.
    let spawned = line(7);
    let busy = rex.split(Some("t"), "right", None, "busy", Some(&format!("while :; do {spawned} & sleep 0.005; done"))).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while running_like(&spawned).len() < 20 {
        assert!(Instant::now() < end, "the busy pane never started its jobs");
        std::thread::sleep(Duration::from_millis(50));
    }
    rex.close(&busy).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let mut left = left;
    left.extend(running_like(&spawned));
    rex.close(&other).unwrap();
    (ran, left, other_kept)
}

#[test]
fn closing_a_pane_ends_its_background_jobs() {
    let Some(real) = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"].into_iter().map(Path::new).find(|p| p.is_file()) else {
        eprintln!("no tmux: skipped");
        return;
    };
    let shells: Vec<&str> = ["/bin/bash", "/bin/zsh", "/bin/dash"].into_iter().filter(|s| Path::new(s).is_file()).collect();
    eprintln!("shells: {shells:?}");
    let mut wrong = Vec::new();
    for (n, shell) in shells.iter().enumerate() {
        let (ran, left, other_kept) = close_with(real, shell, n);
        eprintln!("{shell}: ran by {ran:?}, left {left:?}, other pane kept its jobs: {other_kept}");
        assert_eq!(Path::new(&ran).file_name(), Path::new(shell).file_name(), "the pane's command wasn't run by {shell}");
        if !left.is_empty() {
            wrong.push(format!("{shell}: closing the pane left its background job running: {left:?}"));
        }
        if !other_kept {
            wrong.push(format!("{shell}: closing one pane ended the jobs of another"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
