//! Saving the sessions when the disk says no for a while. In a file of its
//! own: the environment is the process's.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;
use titand::host::{Host, Options};

fn tick_for(host: &mut Host, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        host.tick();
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[test]
fn a_save_that_failed_is_tried_again() {
    let dir = std::env::temp_dir().join(format!("titand-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    // SAFETY: the only test here, before any session starts.
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
        std::env::set_var("TITAN_GPUI_SCRIPT", "1");
        std::env::set_var("TITAN_GPUI_CONFIG", dir.join("titan-config"));
        std::env::set_var("TITAN_GPUI_SUPPORT_DIR", dir.join("support"));
    }
    // A file where the state's folder goes: nothing can be saved.
    let folder = dir.join("titand");
    std::fs::write(&folder, "").unwrap();
    let mut host = Host::new(Options {
        state_file: folder.join("state.json"),
        import_from: None,
        claude: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../titan-core/tests/fake_claude.py")),
        env: Vec::new(),
        daemon: None,
        tools: None,
        control: None,
        spaces_file: dir.join("spaces.json"),
        browser: None,
        notify: None,
    });
    host.create(project.clone(), None, None);
    tick_for(&mut host, 1500);
    std::fs::remove_file(&folder).unwrap();
    tick_for(&mut host, 1500);
    // Nothing changed meanwhile, and it is saved all the same.
    let saved: Value = serde_json::from_slice(&std::fs::read(folder.join("state.json")).unwrap()).unwrap();
    assert!(saved.to_string().contains(&*project.to_string_lossy()), "{saved}");
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}
