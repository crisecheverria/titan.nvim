//! Panes in a real tmux, on a server of the test's own: opened beside
//! Neovim's pane, read, typed into, and how their command ended. Skipped
//! where tmux isn't installed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use titand::rex::Rex;

struct Server {
    dir: PathBuf,
    tmux: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new(&self.tmux).arg("kill-server").output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// tmux on a socket of its own, as a command: `tmux -S <socket> …`.
fn server() -> Option<Server> {
    let real = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"].into_iter().map(Path::new).find(|p| p.is_file())?;
    let dir = PathBuf::from(format!("/tmp/titand-tmux-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux");
    std::fs::write(&tmux, format!("#!/bin/sh\nexec {} -S {} \"$@\"\n", real.display(), dir.join("socket").display())).unwrap();
    Command::new("chmod").arg("755").arg(&tmux).status().unwrap();
    let ok = Command::new(&tmux).args(["-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", "160", "-y", "40", "sh"]).env("SHELL", "/bin/sh").status().unwrap();
    assert!(ok.success());
    Some(Server { dir, tmux })
}

fn until(secs: f64, what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while !done() {
        assert!(Instant::now() < end, "no {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_pane_in_tmux_opens_beside_neovim_runs_and_says_how_it_ended() {
    let Some(server) = server() else {
        eprintln!("no tmux: skipped");
        return;
    };
    let rex = Rex::tmux(server.tmux.clone());
    let out = Command::new(&server.tmux).args(["display-message", "-p", "-t", "t", "#{pane_id}"]).output().unwrap();
    let neovim = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // SAFETY: this test binary's only test.
    unsafe { std::env::set_var("SHELL", "/bin/sh") };

    let pane = rex.split(Some(&neovim), "right", Some(server.dir.to_str().unwrap()), "check", Some("echo built; pwd; exit 3")).unwrap();
    assert!(pane.starts_with('%') && pane != neovim, "{pane}");
    until(5., "end of its command", || rex.status(&pane).is_ok_and(|s| s.exit_code.is_some()));
    let status = rex.status(&pane).unwrap();
    assert_eq!((status.running, status.exit_code), (false, Some(3)), "{status:?}");
    assert_eq!(status.last_exit.as_deref(), Some("{\"exit_code\":3}"));
    let shown = rex.capture(&pane).unwrap();
    assert!(shown.contains("built") && shown.contains(server.dir.to_str().unwrap()), "{shown}");

    let shell = rex.split(Some(&neovim), "below", None, "shell", None).unwrap();
    rex.send(&shell, "echo typed-$((40+2))\n").unwrap();
    until(5., "what was typed", || rex.capture(&shell).is_ok_and(|s| s.contains("typed-42")));
    assert!(!rex.status(&shell).unwrap().running, "a shell waiting runs nothing");
    rex.focus(&shell).unwrap();
    rex.close(&shell).unwrap();
    let out = Command::new(&server.tmux).args(["list-panes", "-a", "-F", "#{pane_id}"]).output().unwrap();
    let panes = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(panes.contains(&pane) && !panes.lines().any(|p| p == shell), "closed: {panes}");
}
