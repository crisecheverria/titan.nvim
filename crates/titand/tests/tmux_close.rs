//! Closing a tmux pane ends what its command left running in the
//! background, as closing a terminal does: the person's shell is the
//! pane's process, so the hangup reaches its jobs. A real tmux on a server
//! of the test's own, with bash; skipped where either isn't installed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use titand::rex::Rex;

/// The processes whose command line is exactly `line`.
fn running(line: &str) -> Vec<String> {
    let out = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.trim_start().split_once(' ').is_some_and(|(_, args)| args.trim() == line)).map(String::from).collect()
}

#[test]
fn closing_a_pane_ends_its_background_jobs() {
    let Some(real) = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"].into_iter().map(Path::new).find(|p| p.is_file()) else {
        eprintln!("no tmux: skipped");
        return;
    };
    if !Path::new("/bin/bash").is_file() {
        eprintln!("no bash: skipped");
        return;
    }
    let dir = PathBuf::from(format!("/tmp/titand-tmux-close-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux");
    std::fs::write(&tmux, format!("#!/bin/sh\nexec {} -S {} \"$@\"\n", real.display(), dir.join("socket").display())).unwrap();
    Command::new("chmod").arg("755").arg(&tmux).status().unwrap();
    // SAFETY: this test binary's only test.
    unsafe { std::env::set_var("SHELL", "/bin/bash") };
    let ok = Command::new(&tmux).args(["-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", "160", "-y", "40", "sh"]).status().unwrap();
    assert!(ok.success());

    let (job, front) = (format!("sleep 3{:04}", std::process::id() % 10000), format!("sleep 4{:04}", std::process::id() % 10000));
    let rex = Rex::tmux(tmux.clone());
    let pane = rex.split(Some("t"), "right", None, "jobs", Some(&format!("{job} & {front}"))).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while running(&job).is_empty() || running(&front).is_empty() {
        assert!(Instant::now() < end, "the pane's command never ran");
        std::thread::sleep(Duration::from_millis(50));
    }
    rex.close(&pane).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while !running(&job).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    let left = running(&job);
    for p in left.iter().chain(running(&front).iter()) {
        let _ = Command::new("kill").arg(p.split_whitespace().next().unwrap()).status();
    }
    let _ = Command::new(&tmux).arg("kill-server").status();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(left.is_empty(), "closing the pane left its background job running: {left:?}");
}
