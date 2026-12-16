//! What Benji runs on, without a window: Claude sessions and where things
//! live on disk. Titan builds on it too; what is Titan's alone stays in
//! titan-core (docs/benji-open-source.md).

pub mod big_model;
pub mod brain;
pub mod compact_ahead;
pub mod decide;
pub mod document_tool;
pub mod executable;
pub mod feed;
pub mod fix_english;
pub mod free_tools;
pub mod hooks;
pub mod home;
pub mod keep_awake;
pub mod local_model;
pub mod paths;
pub mod process;
pub mod profile;
pub mod quick_ask;
pub mod rate_limits;
pub mod redaction;
pub mod reminder_tool;
pub mod session;
pub mod slash;
pub mod summary;
pub mod taint;
pub mod terminal_tool;
pub mod where_is;

/// `text` trimmed, and cut to `limit` characters with " …" when longer.
pub fn clip(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        trimmed.to_string()
    } else {
        format!("{} …", trimmed.chars().take(limit).collect::<String>())
    }
}

/// A short random key: 12 hex characters.
pub fn new_key() -> String {
    let mut bytes = [0u8; 6];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut bytes);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
