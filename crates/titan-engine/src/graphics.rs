//! What a free model can count on to answer quickly. A Mac's graphics chip
//! shares its memory, so there the memory says it all (`local_model::Mac`).
//! Elsewhere it takes a graphics card with memory of its own, and one the
//! model's engine can use: both are looked at, once, as llama-server lists
//! the devices it has and Linux the cards that are there.

/// The graphics card a model can run on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Graphics {
    /// Shared with the computer's memory, as on a Mac.
    Shared,
    /// A card of its own, with this much memory.
    Card(u64),
    /// A card is there, but the engine can't use it.
    Unused,
    /// None but the processor's own: answers can take minutes.
    None,
}

impl Graphics {
    /// Whether a model that takes `needed` bytes runs on it.
    pub fn runs(self, needed: u64) -> bool {
        match self {
            Graphics::Shared => true,
            Graphics::Card(memory) => memory >= needed,
            Graphics::Unused | Graphics::None => false,
        }
    }
}

/// This computer's, looked up once: call it early, away from the windows.
pub fn here() -> Graphics {
    #[cfg(target_os = "macos")]
    return Graphics::Shared;
    #[cfg(not(target_os = "macos"))]
    {
        static HERE: std::sync::OnceLock<Graphics> = std::sync::OnceLock::new();
        *HERE.get_or_init(|| tried().unwrap_or_else(|| judge(&engine_devices(), &cards())))
    }
}

/// `BENJI_GRAPHICS=none|unused|12`: that instead (a card of 12 GB), to look
/// at what Settings says then.
#[cfg(not(target_os = "macos"))]
fn tried() -> Option<Graphics> {
    match std::env::var("BENJI_GRAPHICS").ok()?.as_str() {
        "none" => Some(Graphics::None),
        "unused" => Some(Graphics::Unused),
        gb => gb.parse().ok().map(|gb: u64| Graphics::Card(gb << 30)),
    }
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Maker {
    Amd,
    Intel,
    Nvidia,
}

/// A card with memory of its own, and how much where Linux says.
#[cfg(any(not(target_os = "macos"), test))]
struct Card {
    maker: Maker,
    memory: Option<u64>,
}

/// Less than this set aside for it, an AMD chip is the processor's own.
#[cfg(any(not(target_os = "macos"), test))]
const OWN_MEMORY: u64 = 3 << 30;

/// The best of the cards that the engine can use. `devices` is what
/// `llama-server --list-devices` says: "  Vulkan0: NAME (8192 MiB, 7900 MiB free)".
#[cfg(any(not(target_os = "macos"), test))]
fn judge(devices: &str, cards: &[Card]) -> Graphics {
    let usable = devices.lines().filter_map(|line| {
        let (name, memory) = line.trim().rsplit_once(" (")?;
        let memory = memory.split_once(" MiB,")?.0.parse::<u64>().ok()? << 20;
        let maker = maker_of(name)?;
        // The processor's own graphics count the computer's memory as theirs.
        if maker == Maker::Intel && !name.contains("Arc") {
            return None;
        }
        let card = cards.iter().filter(|c| c.maker == maker).max_by_key(|c| c.memory)?;
        Some(card.memory.map_or(memory, |own| own.min(memory)))
    });
    match usable.max() {
        Some(memory) => Graphics::Card(memory),
        None if cards.is_empty() => Graphics::None,
        None => Graphics::Unused,
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn maker_of(device: &str) -> Option<Maker> {
    let has = |names: &[&str]| names.iter().any(|n| device.contains(n));
    if has(&["NVIDIA", "GeForce", "CUDA"]) {
        Some(Maker::Nvidia)
    } else if has(&["AMD", "Radeon", "ROCm"]) {
        Some(Maker::Amd)
    } else if has(&["Intel"]) {
        Some(Maker::Intel)
    } else {
        None
    }
}

/// What's in /sys/class/drm about one card: who made it, where it sits, and
/// the memory AMD's driver gives for it. None: the processor's own.
#[cfg(any(not(target_os = "macos"), test))]
fn card(vendor: &str, place: &str, memory: Option<u64>) -> Option<Card> {
    match vendor.trim() {
        "0x10de" => Some(Card { maker: Maker::Nvidia, memory: None }),
        "0x1002" => memory.filter(|m| *m >= OWN_MEMORY).map(|m| Card { maker: Maker::Amd, memory: Some(m) }),
        // Intel's own graphics always sit at this place.
        "0x8086" if place != "0000:00:02.0" => Some(Card { maker: Maker::Intel, memory: None }),
        _ => None,
    }
}

#[cfg(not(target_os = "macos"))]
fn cards() -> Vec<Card> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return Vec::new() };
    entries
        .flatten()
        // card0, not its sockets (card0-HDMI-A-1).
        .filter(|e| e.file_name().to_str().and_then(|n| n.strip_prefix("card")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| {
            let device = std::fs::canonicalize(e.path().join("device")).ok()?;
            let read = |name: &str| std::fs::read_to_string(device.join(name)).ok();
            card(&read("vendor")?, device.file_name()?.to_str()?, read("mem_info_vram_total").and_then(|m| m.trim().parse().ok()))
        })
        .collect()
}

/// What the engine says it can use; nothing when it isn't installed.
#[cfg(not(target_os = "macos"))]
fn engine_devices() -> String {
    use std::process::{Command, Stdio};
    let Some(program) = crate::local_model::server_program() else { return String::new() };
    let out = Command::new(program).arg("--list-devices").stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn a_card_counts_when_the_engine_can_use_it() {
        let nvidia = || card("0x10de\n", "0000:01:00.0", None).unwrap();
        let listed = "Available devices:\n  Vulkan0: NVIDIA GeForce RTX 3070 (8192 MiB, 7900 MiB free)\n";
        assert_eq!(judge(listed, &[nvidia()]), Graphics::Card(8 * GB));
        assert_eq!(judge("Available devices:\n  (none)\n", &[nvidia()]), Graphics::Unused);
        assert_eq!(judge("Available devices:\n  (none)\n", &[]), Graphics::None);
        assert_eq!(judge("", &[]), Graphics::None);
    }

    #[test]
    fn the_processors_own_graphics_dont_count() {
        assert!(card("0x8086\n", "0000:00:02.0", None).is_none());
        assert!(card("0x1002\n", "0000:04:00.0", Some(GB / 2)).is_none());
        let intel = "  Vulkan0: Intel(R) Iris(R) Pro Graphics 5200 (HSW GT3) (11800 MiB, 11000 MiB free)";
        assert_eq!(judge(intel, &[]), Graphics::None);
        let radeon = "  Vulkan0: AMD Radeon 780M Graphics (RADV PHOENIX) (15800 MiB, 15000 MiB free)";
        assert_eq!(judge(radeon, &[]), Graphics::None);
    }

    #[test]
    fn a_card_beside_the_processors_own_has_its_own_memory() {
        let amd = card("0x1002\n", "0000:03:00.0", Some(12 * GB)).unwrap();
        let both = "  Vulkan0: AMD Radeon RX 7700 XT (RADV NAVI32) (12288 MiB, 12000 MiB free)\n  Vulkan1: AMD Radeon Graphics (RADV RAPHAEL) (31000 MiB, 30000 MiB free)";
        assert_eq!(judge(both, &[amd]), Graphics::Card(12 * GB));
        let arc = card("0x8086\n", "0000:03:00.0", None).unwrap();
        assert_eq!(judge("  Vulkan0: Intel(R) Arc(tm) A770 Graphics (DG2) (16288 MiB, 16000 MiB free)", &[arc]), Graphics::Card(16288 << 20));
    }
}
