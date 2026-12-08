//! The plan's limits as Claude Code reports them in its stream
//! (`rate_limit_event`, after each request): how much of the session's
//! five hours and the week is used, when each resets, and whether usage
//! credits are paying (Swift's `RateLimits`). What the usage ring beside
//! the context figure draws.
//!
//! Each Claude account's latest limits are also kept, by its Claude folder
//! (`remember`, `last_known`), in `account-usage.json` in the support
//! folder: the composer's account menu shows them before a session has
//! asked anything, when the session's own aren't known yet.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// "five_hour", "seven_day", "seven_day_opus"…
    pub kind: String,
    /// 0 to 1.
    pub used: f64,
    pub resets_at: Option<SystemTime>,
    /// "allowed", "allowed_warning", "rejected".
    pub status: Option<String>,
}

impl Window {
    pub fn percent(&self) -> u32 {
        (self.used * 100.).round() as u32
    }

    /// As /usage names them.
    pub fn title(&self) -> String {
        match self.kind.as_str() {
            "five_hour" => "Current session".into(),
            "seven_day" => "Current week (all models)".into(),
            "seven_day_opus" => "Current week (Opus)".into(),
            "seven_day_sonnet" => "Current week (Sonnet)".into(),
            other => {
                let words: Vec<String> = other
                    .split('_')
                    .map(|w| {
                        let mut c = w.chars();
                        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                    })
                    .collect();
                words.join(" ")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RateLimits {
    /// The session's first, then the week's, then any others.
    pub windows: Vec<Window>,
    /// Usage credits are paying for requests now.
    pub using_credits: bool,
    /// Why credits can't pay, when they can't: "out_of_credits"…
    pub credits_unavailable: Option<String>,
}

impl RateLimits {
    /// The window closest to its limit: what the ring shows.
    pub fn tightest(&self) -> Option<&Window> {
        self.windows.iter().max_by(|a, b| a.used.total_cmp(&b.used))
    }

    /// As they are at `now`: a window whose reset has passed is empty again.
    pub fn as_of(&self, now: SystemTime) -> Self {
        let mut limits = self.clone();
        for w in &mut limits.windows {
            if w.resets_at.is_some_and(|at| at <= now) {
                w.used = 0.;
                w.resets_at = None;
                w.status = None;
            }
        }
        limits
    }

    /// The five hours and the week, short: "5h 42% · week 18%", and
    /// "credits" while usage credits pay.
    pub fn brief(&self) -> String {
        let mut parts: Vec<String> = self
            .windows
            .iter()
            .filter_map(|w| match w.kind.as_str() {
                "five_hour" => Some(format!("5h {}%", w.percent())),
                "seven_day" => Some(format!("week {}%", w.percent())),
                _ => None,
            })
            .collect();
        // Only other windows reported (an older Claude Code): the tightest.
        if parts.is_empty()
            && let Some(w) = self.tightest()
        {
            parts.push(format!("{} {}%", w.title(), w.percent()));
        }
        if self.using_credits {
            parts.push("credits".into());
        }
        parts.join(" · ")
    }

    /// `rate_limit_info`. Newer Claude Code lists every window
    /// (`unifiedWindows`); older ones only the one the request counted
    /// against.
    pub fn parse(info: &Value) -> Option<Self> {
        let mut windows = Vec::new();
        if let Some(unified) = info["unifiedWindows"].as_object() {
            for (kind, window) in unified {
                let Some(used) = fraction(&window["utilization"]) else { continue };
                windows.push(Window { kind: kind.clone(), used, resets_at: date(&window["resetsAt"]), status: window["status"].as_str().map(String::from) });
            }
        } else if let (Some(kind), Some(used)) = (info["rateLimitType"].as_str(), fraction(&info["utilization"])) {
            windows.push(Window { kind: kind.into(), used, resets_at: date(&info["resetsAt"]), status: info["status"].as_str().map(String::from) });
        }
        if windows.is_empty() {
            return None;
        }
        let order = |k: &str| match k {
            "five_hour" => 0,
            "seven_day" => 1,
            _ => 2,
        };
        windows.sort_by(|a, b| (order(&a.kind), &a.kind).cmp(&(order(&b.kind), &b.kind)));
        let rejected = info["overageStatus"].as_str() == Some("rejected");
        Some(Self {
            windows,
            using_credits: info["isUsingOverage"].as_bool().unwrap_or(false),
            credits_unavailable: if rejected { info["overageDisabledReason"].as_str().map(String::from) } else { None },
        })
    }
}

/// Each account's limits, by its Claude folder.
type Known = BTreeMap<PathBuf, RateLimits>;

fn known_path() -> PathBuf {
    crate::paths::support_dir_path().join("account-usage.json")
}

fn read_known() -> Known {
    std::fs::read_to_string(known_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Keeps `limits` as the latest known for the account signed in at
/// `home_root`. A scripted check keeps nothing unless it gives a support
/// folder of its own: it must never write over the person's.
pub fn remember(home_root: &Path, limits: &RateLimits) {
    if std::env::var_os("TITAN_GPUI_SCRIPT").is_some() && std::env::var_os("TITAN_GPUI_SUPPORT_DIR").is_none() {
        return;
    }
    // Kept for Titan's Settings: a session of Benji's on a Mac without
    // Titan makes no folder of Titan's for it.
    if !crate::paths::support_dir_path().is_dir() {
        return;
    }
    let mut known = read_known();
    if known.get(home_root) == Some(limits) {
        return;
    }
    known.insert(home_root.to_path_buf(), limits.clone());
    // An account whose folder is gone (removed from the config and deleted) is forgotten.
    known.retain(|root, _| root.is_dir());
    let path = known_path();
    if let (Some(dir), Ok(json)) = (path.parent(), serde_json::to_string_pretty(&known)) {
        let _ = std::fs::create_dir_all(dir);
        // Written aside, then moved: another pane reading it never sees half a file.
        let aside = path.with_extension("json.tmp");
        if std::fs::write(&aside, json).is_ok() {
            let _ = std::fs::rename(&aside, &path);
        }
    }
}

/// The account at `home_root`'s limits as last reported, as they are now
/// (windows past their reset empty). None before any session on it asked
/// anything.
pub fn last_known(home_root: &Path) -> Option<RateLimits> {
    read_known().get(home_root).map(|l| l.as_of(SystemTime::now()))
}

/// 0.2 for 20%; a value above 1 is read as a percent.
fn fraction(value: &Value) -> Option<f64> {
    let n = value.as_f64().filter(|n| *n >= 0.)?;
    Some((if n > 1. { n / 100. } else { n }).min(1.))
}

fn date(value: &Value) -> Option<SystemTime> {
    value.as_f64().filter(|s| *s > 0.).map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs_f64(s))
}

/// "in 2 h 13 min", "in 5 min", or "in 3 days" for one further off; "now"
/// once passed (Swift's `UsageRing.when`, without the clock time).
pub fn resets_in(at: SystemTime, now: SystemTime) -> String {
    let Ok(left) = at.duration_since(now) else { return "now".into() };
    let secs = left.as_secs();
    let (hours, minutes) = (secs / 3600, secs % 3600 / 60);
    if hours >= 24 {
        let days = (hours + 12) / 24;
        return format!("in {days} day{}", if days == 1 { "" } else { "s" });
    }
    if hours > 0 { format!("in {hours} h {minutes} min") } else { format!("in {} min", minutes.max(1)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn window(kind: &str, used: f64, resets_at: Option<SystemTime>) -> Window {
        Window { kind: kind.into(), used, resets_at, status: None }
    }

    #[test]
    fn brief_and_as_of_now() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let limits = RateLimits {
            windows: vec![window("five_hour", 0.42, Some(now - Duration::from_secs(60))), window("seven_day", 0.18, Some(now + Duration::from_secs(3600)))],
            using_credits: false,
            credits_unavailable: None,
        };
        assert_eq!(limits.brief(), "5h 42% · week 18%");
        // The five hours reset a minute ago: empty again; the week stays.
        let now_limits = limits.as_of(now);
        assert_eq!(now_limits.brief(), "5h 0% · week 18%");
        assert_eq!(now_limits.windows[0].resets_at, None);
        let older = RateLimits { windows: vec![window("seven_day_opus", 0.9, None)], using_credits: true, credits_unavailable: None };
        assert_eq!(older.brief(), "Current week (Opus) 90% · credits");
    }

    #[test]
    fn kept_as_written() {
        let limits = RateLimits { windows: vec![window("five_hour", 0.5, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)))], using_credits: true, credits_unavailable: None };
        let known: Known = [(PathBuf::from("/tmp/a"), limits)].into_iter().collect();
        let back: Known = serde_json::from_str(&serde_json::to_string(&known).unwrap()).unwrap();
        assert_eq!(back, known);
    }

    #[test]
    fn unified_windows() {
        let info = json!({
            "unifiedWindows": {
                "seven_day_opus": {"utilization": 0.1},
                "seven_day": {"utilization": 0.42, "resetsAt": 1_795_100_000, "status": "allowed"},
                "five_hour": {"utilization": 87, "status": "allowed_warning"}
            },
            "isUsingOverage": true
        });
        let limits = RateLimits::parse(&info).unwrap();
        let kinds: Vec<&str> = limits.windows.iter().map(|w| w.kind.as_str()).collect();
        assert_eq!(kinds, ["five_hour", "seven_day", "seven_day_opus"]);
        assert_eq!(limits.windows[0].percent(), 87, "a value above 1 is a percent");
        assert_eq!(limits.tightest().unwrap().kind, "five_hour");
        assert!(limits.using_credits);
        assert_eq!(limits.windows[1].title(), "Current week (all models)");
        assert_eq!(limits.windows[2].title(), "Current week (Opus)");
        assert!(limits.windows[1].resets_at.is_some());
    }

    #[test]
    fn older_single_window_and_nothing() {
        let limits = RateLimits::parse(&json!({"rateLimitType": "five_hour", "utilization": 0.3, "overageStatus": "rejected", "overageDisabledReason": "out_of_credits"})).unwrap();
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.credits_unavailable.as_deref(), Some("out_of_credits"));
        assert!(RateLimits::parse(&json!({"status": "allowed"})).is_none());
        assert_eq!(Window { kind: "some_new_limit".into(), used: 0., resets_at: None, status: None }.title(), "Some New Limit");
    }

    #[test]
    fn reset_times() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(resets_in(now + Duration::from_secs(2 * 3600 + 13 * 60), now), "in 2 h 13 min");
        assert_eq!(resets_in(now + Duration::from_secs(20), now), "in 1 min");
        assert_eq!(resets_in(now + Duration::from_secs(3 * 86_400), now), "in 3 days");
        assert_eq!(resets_in(now - Duration::from_secs(5), now), "now");
    }
}
