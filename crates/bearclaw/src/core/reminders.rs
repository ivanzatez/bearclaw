//! Reminders: one-line notes with an optional link and an optional due time, scheduled by Claw or
//! added by you. One JSON file, locked read-modify-write like the todo — the CLI writes it, the
//! web server only reads it. When a reminder falls due it *pings*: the Reminders tab shimmers and a
//! notification goes out, until you look at the tab (which acknowledges it) or mark it done/snooze.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::core::todo::{one_line, task_url_ok};
use crate::error::{Error, Result};

/// One line of reminder text: the same cap the todo uses.
pub const TEXT_MAX: usize = 120;

/// A date given without a time of day falls due in the morning.
pub const DEFAULT_HOUR: u32 = 9;

/// Done reminders stay listed (at the bottom) this long, then drop off.
pub const DONE_FOR_MS: i64 = 3 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: u64,
    pub text: String,
    /// An optional link (a Productive task, a PR, anything web).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// When it falls due, in epoch milliseconds (UTC). `None` = no time: it just sits in the list
    /// and never pings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_ms: Option<i64>,
    #[serde(default)]
    pub done: bool,
    /// The due time you have acknowledged (looked at, or acted on): the ping stops once this is at
    /// or past `due_ms`. Reset implicitly by snooze, which moves `due_ms` forward.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acked_ms: Option<i64>,
    pub created_ms: i64,
    pub updated_ms: i64,
}

impl Reminder {
    /// Due now: has a time, that time has arrived, and it isn't done.
    pub fn is_due(&self, now_ms: i64) -> bool {
        !self.done && self.due_ms.is_some_and(|d| d <= now_ms)
    }

    /// Pinging: due, and you haven't acknowledged this due time yet.
    pub fn is_pinging(&self, now_ms: i64) -> bool {
        self.is_due(now_ms) && self.acked_ms.unwrap_or(i64::MIN) < self.due_ms.unwrap_or(i64::MAX)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminders {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub items: Vec<Reminder>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Reminders {
    pub fn get(&self, id: u64) -> Option<&Reminder> {
        self.items.iter().find(|r| r.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut Reminder> {
        self.items
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| Error::Other(format!("no reminder #{id}")))
    }

    /// A new reminder. `due_ms` None = no time (never pings).
    pub fn add(&mut self, text: &str, link: Option<&str>, due_ms: Option<i64>) -> u64 {
        self.next_id = self
            .next_id
            .max(self.items.iter().map(|r| r.id).max().unwrap_or(0))
            + 1;
        let now = now_ms();
        self.items.push(Reminder {
            id: self.next_id,
            text: one_line(text, TEXT_MAX),
            link: link.map(str::to_string),
            due_ms,
            done: false,
            acked_ms: None,
            created_ms: now,
            updated_ms: now,
        });
        self.next_id
    }

    pub fn done(&mut self, id: u64) -> Result<()> {
        let r = self.get_mut(id)?;
        r.done = true;
        r.updated_ms = now_ms();
        Ok(())
    }

    /// Un-done: back to pending. A past due time pings again; acknowledge it or snooze it.
    pub fn reopen(&mut self, id: u64) -> Result<()> {
        let r = self.get_mut(id)?;
        r.done = false;
        r.acked_ms = None;
        r.updated_ms = now_ms();
        Ok(())
    }

    /// Push a reminder's due time to `until_ms` (and un-done it). Because the new time is later than
    /// any acknowledgement, it will ping again when it arrives.
    pub fn snooze(&mut self, id: u64, until_ms: i64) -> Result<()> {
        let r = self.get_mut(id)?;
        r.due_ms = Some(until_ms);
        r.done = false;
        r.updated_ms = now_ms();
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> Result<()> {
        let before = self.items.len();
        self.items.retain(|r| r.id != id);
        if self.items.len() == before {
            return Err(Error::Other(format!("no reminder #{id}")));
        }
        Ok(())
    }

    /// Acknowledge every reminder that is pinging right now: the ping stops, the reminder stays.
    /// Returns whether anything changed (so a caller can skip a needless write).
    pub fn ack_due(&mut self, now_ms: i64) -> bool {
        let mut changed = false;
        for r in &mut self.items {
            if r.is_pinging(now_ms) {
                r.acked_ms = r.due_ms;
                r.updated_ms = now_ms;
                changed = true;
            }
        }
        changed
    }

    /// Any reminder pinging right now (the tab should shimmer).
    pub fn pinging(&self, now_ms: i64) -> bool {
        self.items.iter().any(|r| r.is_pinging(now_ms))
    }

    /// The reminders pinging right now (what to notify about).
    pub fn pinging_items(&self, now_ms: i64) -> impl Iterator<Item = &Reminder> {
        self.items.iter().filter(move |r| r.is_pinging(now_ms))
    }

    pub fn due_count(&self, now_ms: i64) -> usize {
        self.items.iter().filter(|r| r.is_due(now_ms)).count()
    }

    /// What to show, in order: due (most overdue first), then upcoming (soonest first), then
    /// dateless (newest first), then recently done (newest first); stale done drop off.
    pub fn order(&self, now_ms: i64) -> Vec<usize> {
        #[derive(PartialEq, Eq)]
        enum Band {
            Due,
            Upcoming,
            Dateless,
            Done,
        }
        let band = |r: &Reminder| {
            if r.done {
                Band::Done
            } else if r.is_due(now_ms) {
                Band::Due
            } else if r.due_ms.is_some() {
                Band::Upcoming
            } else {
                Band::Dateless
            }
        };
        let mut out: Vec<usize> = (0..self.items.len())
            .filter(|&i| {
                let r = &self.items[i];
                !r.done || now_ms - r.updated_ms < DONE_FOR_MS
            })
            .collect();
        out.sort_by(|&a, &b| {
            let (ra, rb) = (&self.items[a], &self.items[b]);
            let rank = |r: &Reminder| match band(r) {
                Band::Due => 0,
                Band::Upcoming => 1,
                Band::Dateless => 2,
                Band::Done => 3,
            };
            rank(ra)
                .cmp(&rank(rb))
                .then_with(|| match (band(ra), band(rb)) {
                    // Due and upcoming sort by the due time itself (ascending).
                    (Band::Due, _) | (Band::Upcoming, _) => ra.due_ms.cmp(&rb.due_ms),
                    // Dateless and done sort newest change first.
                    _ => rb.updated_ms.cmp(&ra.updated_ms),
                })
        });
        out
    }
}

/// `$BEARCLAW_REMINDERS_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/reminders.json`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("BEARCLAW_REMINDERS_FILE").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            crate::core::tools::home_dir()
                .unwrap_or_default()
                .join(".local/state")
        })
        .join("bearclaw/reminders.json")
}

/// A missing file is an empty list; one that doesn't parse is an error (and stays untouched).
pub fn load(path: &Path) -> Result<Reminders> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| Error::Other(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Reminders::default()),
        Err(e) => Err(e.into()),
    }
}

/// Lock, load, change, save. `f`'s error leaves the file as it was.
pub fn update<T>(path: &Path, f: impl FnOnce(&mut Reminders) -> Result<T>) -> Result<T> {
    use crate::core::tools::PrivateMode;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let guard = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .private(0o600)
        .open(PathBuf::from(lock))?;
    guard.lock()?;
    let mut reminders = load(path)?;
    let out = f(&mut reminders)?;
    reminders.version = 1;
    crate::core::brief::write_private(path, &(serde_json::to_string_pretty(&reminders)? + "\n"))?;
    Ok(out)
}

/// The link, when given, has to be a web link (it is printed to terminals and opened in a browser).
pub fn link_ok(link: &str) -> bool {
    task_url_ok(link)
}

// --- Parsing when a reminder falls due, and how long to snooze --------------------------------

fn local_to_ms(naive: NaiveDateTime) -> i64 {
    // A clock jump can make a wall-clock time ambiguous or skipped; take the earliest real instant.
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| Local::now().timestamp_millis())
}

/// Parse `+<n><unit>` (`m`/`h`/`d`/`w`, or `min`/`hour`/`day`/`week`) into milliseconds. The leading
/// `+` is optional. `None` when it isn't a duration.
pub fn parse_duration_ms(s: &str) -> Option<i64> {
    let t = s.trim().trim_start_matches('+').trim();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    let unit = t[digits.len()..].trim().to_ascii_lowercase();
    let mul = match unit.as_str() {
        "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60 * 60_000,
        "d" | "day" | "days" => 24 * 60 * 60_000,
        "w" | "wk" | "week" | "weeks" => 7 * 24 * 60 * 60_000,
        _ => return None,
    };
    Some(n * mul)
}

/// Parse when a reminder falls due, as of `now` (local), into epoch milliseconds (UTC). Accepts:
/// a relative `+2h` / `30m` / `3d`; `tomorrow` or `tomorrow 14:30`; a bare `15:00` (today);
/// `YYYY-MM-DD` (09:00 local); `YYYY-MM-DD HH:MM`, `YYYY-MM-DDTHH:MM[:SS]`; or an RFC3339 instant.
pub fn parse_due(s: &str, now: DateTime<Local>) -> Result<i64> {
    let t = s.trim();
    if t.is_empty() {
        return Err(Error::Other("--at needs a time".into()));
    }
    let lower = t.to_ascii_lowercase();

    // Relative: +2h, 30m, 3d, 1w.
    if (t.starts_with('+') || t.chars().next().is_some_and(|c| c.is_ascii_digit()))
        && let Some(ms) = parse_duration_ms(t)
    {
        return Ok(now.timestamp_millis() + ms);
    }

    // tomorrow [HH:MM], today [HH:MM]
    for (word, day) in [("tomorrow", 1i64), ("today", 0)] {
        if let Some(rest) = lower.strip_prefix(word) {
            let date = (now + chrono::Duration::days(day)).date_naive();
            let time = rest.trim();
            let naive = if time.is_empty() {
                date.and_hms_opt(DEFAULT_HOUR, 0, 0)
            } else {
                parse_hm(time).and_then(|(h, m)| date.and_hms_opt(h, m, 0))
            };
            return naive
                .map(local_to_ms)
                .ok_or_else(|| Error::Other(format!("could not read a time from {t:?}")));
        }
    }

    // A bare HH:MM means today at that time.
    if let Some((h, m)) = parse_hm(t)
        && let Some(naive) = now.date_naive().and_hms_opt(h, m, 0)
    {
        return Ok(local_to_ms(naive));
    }

    // RFC3339 (carries its own offset) → UTC.
    if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
        return Ok(dt.timestamp_millis());
    }

    // YYYY-MM-DD HH:MM[:SS] or with a 'T'.
    let normalized = t.replacen('T', " ", 1);
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, fmt) {
            return Ok(local_to_ms(naive));
        }
    }

    // YYYY-MM-DD alone → the default morning hour, local.
    if let Ok(date) = NaiveDate::parse_from_str(t, "%Y-%m-%d")
        && let Some(naive) = date.and_hms_opt(DEFAULT_HOUR, 0, 0)
    {
        return Ok(local_to_ms(naive));
    }

    Err(Error::Other(format!(
        "could not read a time from {t:?} — try +2h, 30m, tomorrow 9:00, 2026-12-02, or 2026-12-02 14:30"
    )))
}

fn parse_hm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

/// A friendly "due in 3h" / "overdue 2d" / "Dec 2, 09:00" for one due time, as of `now`.
pub fn due_label(due_ms: i64, now_ms: i64) -> String {
    let delta = due_ms - now_ms;
    let abs = delta.abs();
    let mins = abs / 60_000;
    let span = if mins < 1 {
        "now".to_string()
    } else if mins < 60 {
        format!("{mins}m")
    } else if mins < 24 * 60 {
        format!("{}h", mins / 60)
    } else {
        format!("{}d", mins / (24 * 60))
    };
    if delta >= 0 {
        if mins < 1 {
            "due now".into()
        } else {
            format!("in {span}")
        }
    } else {
        format!("overdue {span}")
    }
}

/// The due time as a short local clock/date for display, e.g. `14:30` (today) or `Dec 2 09:00`.
pub fn due_clock(due_ms: i64) -> String {
    let dt = Local.timestamp_millis_opt(due_ms).single();
    let Some(dt) = dt else {
        return String::new();
    };
    let today = Local::now().date_naive();
    if dt.date_naive() == today {
        dt.format("%H:%M").to_string()
    } else if dt.year() == today.year() {
        dt.format("%b %-d %H:%M").to_string()
    } else {
        dt.format("%Y-%m-%d %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(local: &str) -> DateTime<Local> {
        // local is "YYYY-MM-DD HH:MM"
        let naive = NaiveDateTime::parse_from_str(local, "%Y-%m-%d %H:%M").unwrap();
        Local.from_local_datetime(&naive).unwrap()
    }

    #[test]
    fn reminders_move_through_their_states() {
        let mut r = Reminders::default();
        let now = 1_000_000_000_000;
        let a = r.add(
            "Ship the thing",
            Some("https://app.example/t/7"),
            Some(now + 60_000),
        );
        let b = r.add("No date note", None, None);
        assert_eq!(r.items.len(), 2);
        // Not due yet.
        assert!(!r.pinging(now));
        // Due a minute later → pinging.
        assert!(r.get(a).unwrap().is_due(now + 60_000));
        assert!(r.pinging(now + 60_000));
        // The dateless one never pings.
        assert!(!r.get(b).unwrap().is_due(now + 10 * 60_000));
        // Acknowledge: the ping stops but the reminder stays due.
        assert!(r.ack_due(now + 60_000));
        assert!(!r.pinging(now + 60_000));
        assert!(r.get(a).unwrap().is_due(now + 60_000));
        // A second ack is a no-op.
        assert!(!r.ack_due(now + 60_000));
        // Snooze past the ack → pings again.
        r.snooze(a, now + 120_000).unwrap();
        assert!(r.pinging(now + 120_000));
        // Done → never pings; reopen brings it back.
        r.done(a).unwrap();
        assert!(!r.pinging(now + 200_000));
        r.reopen(a).unwrap();
        assert!(r.pinging(now + 200_000));
        r.remove(a).unwrap();
        assert!(r.get(a).is_none());
        assert!(r.done(999).is_err());
    }

    #[test]
    fn order_is_due_then_upcoming_then_dateless_then_done() {
        let mut r = Reminders::default();
        let now = 1_000_000_000_000;
        let overdue = r.add("overdue", None, Some(now - 10 * 60_000));
        let due = r.add("just due", None, Some(now - 60_000));
        let soon = r.add("soon", None, Some(now + 60_000));
        let later = r.add("later", None, Some(now + 10 * 60_000));
        let dateless = r.add("someday", None, None);
        let fin = r.add("finished", None, Some(now - 60_000));
        r.done(fin).unwrap();
        let order = r.order(now);
        let ids: Vec<u64> = order.iter().map(|&i| r.items[i].id).collect();
        // overdue (most overdue first), due, soon, later, dateless, done last.
        assert_eq!(ids, vec![overdue, due, soon, later, dateless, fin]);
    }

    #[test]
    fn parse_due_relative_keywords_and_absolute() {
        let now = at("2026-11-30 10:00");
        let ms = |s: &str| parse_due(s, now).unwrap();
        // +2h from 10:00 → 12:00.
        assert_eq!(ms("+2h"), at("2026-11-30 12:00").timestamp_millis());
        assert_eq!(ms("30m"), at("2026-11-30 10:30").timestamp_millis());
        assert_eq!(ms("1d"), at("2026-12-01 10:00").timestamp_millis());
        // tomorrow → 09:00 next day; tomorrow 14:30 → that time.
        assert_eq!(ms("tomorrow"), at("2026-12-01 09:00").timestamp_millis());
        assert_eq!(
            ms("tomorrow 14:30"),
            at("2026-12-01 14:30").timestamp_millis()
        );
        // bare time = today.
        assert_eq!(ms("15:00"), at("2026-11-30 15:00").timestamp_millis());
        // date alone → 09:00 local.
        assert_eq!(ms("2026-12-02"), at("2026-12-02 09:00").timestamp_millis());
        // date + time, with and without the T.
        assert_eq!(
            ms("2026-12-02 14:30"),
            at("2026-12-02 14:30").timestamp_millis()
        );
        assert_eq!(
            ms("2026-12-02T14:30"),
            at("2026-12-02 14:30").timestamp_millis()
        );
        assert!(parse_due("not a time", now).is_err());
    }

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration_ms("30m"), Some(30 * 60_000));
        assert_eq!(parse_duration_ms("+1h"), Some(60 * 60_000));
        assert_eq!(parse_duration_ms("2 days"), Some(2 * 24 * 60 * 60_000));
        assert_eq!(parse_duration_ms("1w"), Some(7 * 24 * 60 * 60_000));
        assert_eq!(parse_duration_ms("nope"), None);
    }

    #[test]
    fn labels_read_naturally() {
        let now = 1_000_000_000_000;
        assert_eq!(due_label(now + 2 * 60 * 60_000, now), "in 2h");
        assert_eq!(due_label(now + 30 * 60_000, now), "in 30m");
        assert_eq!(due_label(now, now), "due now");
        assert_eq!(due_label(now - 2 * 24 * 60 * 60_000, now), "overdue 2d");
    }

    #[test]
    fn missing_is_empty_and_corrupt_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        assert!(load(&d.path().join("none.json")).unwrap().items.is_empty());
        let bad = d.path().join("bad.json");
        std::fs::write(&bad, "{ nope").unwrap();
        assert!(load(&bad).is_err());
        assert!(update(&bad, |r| Ok(r.add("x", None, None))).is_err());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ nope");
    }

    #[test]
    fn concurrent_writers_lose_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("reminders.json");
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let p = p.clone();
                std::thread::spawn(move || {
                    update(&p, |r| Ok(r.add(&format!("item {i}"), None, None))).unwrap()
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let r = load(&p).unwrap();
        assert_eq!(r.items.len(), 8);
        let mut ids: Vec<u64> = r.items.iter().map(|i| i.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 8);
    }
}
