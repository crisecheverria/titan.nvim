//! A tmux pane dead with no exit status: tmux 3.3a (Debian 12's) can miss
//! the end of a pane's process, which then stays a zombie. Read as 0, it
//! made tests/tmux.rs see `exit 3` end with 0 now and then on Linux. A job
//! of tmux's own ending (`run-shell true`) makes it collect the process,
//! and then it has the status. tmux is a stand-in that answers as tmux
//! does then.

use std::path::PathBuf;
use std::process::Command;

use titand::rex::Rex;

/// A stand-in tmux whose `display-message` says `said`, and `then` once it
/// was asked to `run-shell`.
fn tmux_saying(name: &str, said: &str, then: &str) -> PathBuf {
    let dir = PathBuf::from(format!("/tmp/titand-tmux-dead-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux");
    let ran = dir.join("ran");
    std::fs::write(
        &tmux,
        format!("#!/bin/sh\nif [ \"$1\" = run-shell ]; then touch '{r}'; exit 0; fi\nif [ -e '{r}' ]; then echo '{then}'; else echo '{said}'; fi\n", r = ran.display()),
    )
    .unwrap();
    Command::new("chmod").arg("755").arg(&tmux).status().unwrap();
    tmux
}

fn status_of(name: &str, said: &str, then: &str) -> titand::rex::Status {
    let tmux = tmux_saying(name, said, then);
    let status = Rex::tmux(tmux.clone()).status("%1").unwrap();
    let _ = std::fs::remove_dir_all(tmux.parent().unwrap());
    status
}

#[test]
fn a_pane_dead_with_no_status_from_tmux_gets_it_once_tmux_collects_its_process() {
    let status = status_of("missed", "1|||sh", "1|3||sh");
    assert_eq!((status.running, status.exit_code), (false, Some(3)), "{status:?}");
    assert_eq!(status.last_exit.as_deref(), Some("{\"exit_code\":3}"));
}

#[test]
fn a_pane_dead_with_no_code_at_all_ended_with_a_code_not_known() {
    let status = status_of("unknown", "1|||sh", "1|||sh");
    assert!(!status.running, "{status:?}");
    assert_eq!(status.exit_code, None, "not 0: the code isn't known: {status:?}");
    assert_eq!(status.last_exit, None, "{status:?}");
}

#[test]
fn a_pane_ended_by_ctrl_c_says_130() {
    let status = status_of("signal", "1||2|sh", "1||2|sh");
    assert_eq!((status.running, status.exit_code), (false, Some(130)), "{status:?}");
}

#[test]
fn a_pane_dead_with_its_status_says_it() {
    let status = status_of("known", "1|3||sh", "1|3||sh");
    assert_eq!((status.running, status.exit_code), (false, Some(3)), "{status:?}");
    assert_eq!(status.last_exit.as_deref(), Some("{\"exit_code\":3}"));
}

/// A stand-in tmux whose `display-message` says what its `said` file
/// holds, and which counts its `run-shell` calls, one line each in `ran`.
fn tmux_counting(name: &str, said: &str) -> PathBuf {
    let dir = PathBuf::from(format!("/tmp/titand-tmux-dead-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux");
    std::fs::write(dir.join("said"), said).unwrap();
    std::fs::write(
        &tmux,
        format!("#!/bin/sh\nif [ \"$1\" = run-shell ]; then echo x >> '{d}/ran'; exit 0; fi\ncat '{d}/said'; echo\n", d = dir.display()),
    )
    .unwrap();
    Command::new("chmod").arg("755").arg(&tmux).status().unwrap();
    tmux
}

/// How often titand nudges tmux for one pane (MAX_NUDGES in src/rex.rs).
const CAP: usize = 3;

fn nudges(tmux: &PathBuf) -> usize {
    std::fs::read_to_string(tmux.parent().unwrap().join("ran")).map_or(0, |r| r.lines().count())
}

#[test]
fn a_pane_whose_code_is_never_known_is_nudged_a_few_times_not_every_poll() {
    let tmux = tmux_counting("capped", "1|||sh");
    let rex = Rex::tmux(tmux.clone());
    for _ in 0..10 {
        let status = rex.status("%1").unwrap();
        assert_eq!((status.running, status.exit_code), (false, None), "{status:?}");
    }
    assert_eq!(nudges(&tmux), CAP, "nudged only a few times");
    // Each poll reads on a clone of its own: a clone keeps the count.
    for _ in 0..10 {
        assert_eq!(rex.clone().status("%1").unwrap().exit_code, None);
    }
    assert_eq!(nudges(&tmux), CAP, "a clone started the count again");
    // Another pane gets its own tries.
    rex.clone().status("%2").unwrap();
    assert_eq!(nudges(&tmux), CAP + 1);
    let _ = std::fs::remove_dir_all(tmux.parent().unwrap());
}

#[test]
fn a_pane_that_gets_its_code_drops_its_count() {
    let tmux = tmux_counting("dropped", "1|||sh");
    let dir = tmux.parent().unwrap().to_path_buf();
    let rex = Rex::tmux(tmux.clone());
    for _ in 0..5 {
        rex.status("%1").unwrap();
    }
    assert_eq!(nudges(&tmux), CAP);
    std::fs::write(dir.join("said"), "1|3||sh").unwrap();
    assert_eq!(rex.status("%1").unwrap().exit_code, Some(3));
    // Its count was dropped: dead with no status again, it is nudged again.
    std::fs::write(dir.join("said"), "1|||sh").unwrap();
    rex.status("%1").unwrap();
    assert_eq!(nudges(&tmux), CAP + 1, "the count was kept after the code came");
    let _ = std::fs::remove_dir_all(&dir);
}
