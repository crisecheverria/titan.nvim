//! What Benji calls the computer it runs on. Its words are written for a
//! Mac; on Linux "this Mac" is "this computer", and macOS is the system
//! that's there: Omarchy by its name, any other as Linux.

use std::sync::LazyLock;

/// Whether Benji runs on a Mac.
pub const MAC: bool = cfg!(target_os = "macos");

/// The system's name, as Benji says it.
pub fn system() -> &'static str {
    static SYSTEM: LazyLock<&'static str> = LazyLock::new(|| {
        if MAC { "macOS" } else { linux(&std::fs::read_to_string("/etc/os-release").unwrap_or_default(), std::path::Path::new("/usr/share/omarchy").is_dir()) }
    });
    *SYSTEM
}

/// Omarchy says so in `/etc/os-release`, or (an older one) is installed
/// over Arch.
fn linux(os_release: &str, omarchy_there: bool) -> &'static str {
    if omarchy_there || os_release.lines().any(|l| l.trim_matches('"') == "ID=omarchy") { "Omarchy" } else { "Linux" }
}

/// `text`, written for a Mac, as it's said here: unchanged on a Mac.
pub fn words(text: impl Into<String>) -> String {
    let text = text.into();
    if MAC { text } else { elsewhere(&text, system()) }
}

fn elsewhere(text: &str, system: &str) -> String {
    let mut out = text.to_string();
    for (mac, here) in [("his Mac", "his computer"), ("our Mac", "our computer"), ("ny Mac", "ny computer"), ("macOS", system)] {
        out = out.replace(mac, here);
    }
    out
}

/// What's said on a Mac, or elsewhere, where the two aren't the same thing.
pub fn on<T>(mac: T, elsewhere: T) -> T {
    if MAC { mac } else { elsewhere }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_is_a_computer_elsewhere() {
        assert_eq!(elsewhere("Kept on this Mac. This Mac has 16 GB.", "Linux"), "Kept on this computer. This computer has 16 GB.");
        assert_eq!(elsewhere("English and your Mac's other language", "Linux"), "English and your computer's other language");
        assert_eq!(elsewhere("Quick, and runs on any Mac.", "Linux"), "Quick, and runs on any computer.");
        assert_eq!(elsewhere("in the app macOS opens it with", "Omarchy"), "in the app Omarchy opens it with");
        assert_eq!(elsewhere("A machine, a macro", "Linux"), "A machine, a macro");
    }

    #[test]
    fn omarchy_is_told_from_other_linuxes() {
        assert_eq!(linux("NAME=\"Omarchy\"\nID=omarchy\nID_LIKE=arch\n", false), "Omarchy");
        assert_eq!(linux("ID=arch\n", true), "Omarchy");
        assert_eq!(linux("NAME=\"Ubuntu\"\nID=ubuntu\n", false), "Linux");
        assert_eq!(linux("", false), "Linux");
    }
}
