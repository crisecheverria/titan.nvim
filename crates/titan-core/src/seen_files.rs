//! Files someone else writes (Claude Code's, beside a transcript), looked at
//! again and again while they grow: each is read again only when its size or
//! time changed, and what was made of it is kept.

use std::any::Any;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, PartialEq)]
struct Stamp {
    size: u64,
    modified: Option<SystemTime>,
}

/// What was made of each file, by its path and which part of it was wanted.
#[derive(Default)]
pub struct SeenFiles {
    kept: HashMap<PathBuf, (Stamp, Arc<dyn Any + Send + Sync>)>,
    /// How many times a file was read.
    pub reads: usize,
}

impl SeenFiles {
    /// What `read` makes of the file at `path`, from last time if the file
    /// is as it was then; none when there is no such file. A path is always
    /// read for the same thing (its type).
    pub fn read<T: Any + Send + Sync>(&mut self, path: &Path, read: impl FnOnce(&Path) -> T) -> Option<Arc<T>> {
        let Some(stamp) = stamp(path) else {
            self.kept.remove(path);
            return None;
        };
        let kept = self.kept.get(path).filter(|(at, _)| *at == stamp).and_then(|(_, made)| made.clone().downcast::<T>().ok());
        if kept.is_some() {
            return kept;
        }
        self.reads += 1;
        let made = Arc::new(read(path));
        self.kept.insert(path.to_path_buf(), (stamp, made.clone()));
        Some(made)
    }
}

/// A file's size and time, taken before it is read: what is written
/// meanwhile is read next time.
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some(Stamp { size: meta.len(), modified: meta.modified().ok() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_again_only_when_it_changed() {
        let path = std::env::temp_dir().join(format!("titan-seen-{}.txt", std::process::id()));
        let text = |files: &mut SeenFiles| files.read(&path, |p| std::fs::read_to_string(p).unwrap_or_default()).map(|t| t.to_string());
        let mut files = SeenFiles::default();
        assert_eq!((text(&mut files), files.reads), (None, 0));
        std::fs::write(&path, "one").unwrap();
        assert_eq!(text(&mut files).as_deref(), Some("one"));
        assert_eq!((text(&mut files).as_deref(), files.reads), (Some("one"), 1));
        std::fs::write(&path, "three").unwrap();
        assert_eq!((text(&mut files).as_deref(), files.reads), (Some("three"), 2));
        std::fs::remove_file(&path).unwrap();
        assert_eq!((text(&mut files), files.reads), (None, 2));
    }
}
