//! Claude sessions that outlive the app: `titan-agentd` keeps `claude -p`
//! running, with a log of everything in and out, and the next launch
//! attaches again and rebuilds the feed from the transcript plus the log
//! (Swift's agent half of `titan-ptyd`: `Agents.swift`, `DaemonClient`,
//! `DaemonProtocol`).
//!
//! The app saves each Claude pane's daemon id in `state.json`
//! (`state::SavedAgent`) and attaches with `AgentSession::reattach`.

pub mod client;
pub mod idle;
pub mod server;
pub mod wire;

pub use idle::end_if_idle;
pub use wire::Id;

/// An ISO 8601 time as Claude writes it (`2026-11-19T10:00:00.123Z`), in
/// Unix seconds. Offsets other than Z are applied.
pub fn parse_timestamp(text: &str) -> Option<f64> {
    let (date, time) = text.split_once('T')?;
    let mut d = date.split('-');
    let (y, m, day): (i64, i64, i64) = (d.next()?.parse().ok()?, d.next()?.parse().ok()?, d.next()?.parse().ok()?);
    let (clock, offset) = if let Some(c) = time.strip_suffix('Z') {
        (c, 0.)
    } else if let Some(i) = time.rfind(['+', '-']) {
        let (c, o) = time.split_at(i);
        let sign = if o.starts_with('-') { -1. } else { 1. };
        let o = &o[1..];
        let (h, mi) = o.split_once(':').unwrap_or((o.get(..2)?, o.get(2..).unwrap_or("0")));
        (c, sign * (h.parse::<f64>().ok()? * 3600. + mi.parse::<f64>().unwrap_or(0.) * 60.))
    } else {
        (time, 0.)
    };
    let mut t = clock.split(':');
    let (h, mi, s): (f64, f64, f64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?, t.next().unwrap_or("0").parse().ok()?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days as f64 * 86_400. + h * 3600. + mi * 60. + s - offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0.));
        assert_eq!(parse_timestamp("2026-11-19T10:00:00.500Z"), Some(1_795_082_400.5));
        assert_eq!(parse_timestamp("2026-11-19T12:00:00+02:00"), Some(1_795_082_400.));
        assert_eq!(parse_timestamp("nope"), None);
    }
}
