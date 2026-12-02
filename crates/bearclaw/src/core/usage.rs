//! Claude subscription usage limits — the numbers Claude Code's `/usage` shows
//! (current 5-hour session, weekly all-models, weekly per-model such as Fable,
//! extra usage / spend).
//!
//! **Source.** The plan-usage endpoint Claude Code itself calls
//! (`GET https://api.anthropic.com/api/oauth/usage`), with the OAuth access token
//! Claude Code stores: the macOS keychain item `Claude Code-credentials`, else
//! `<claude home>/.credentials.json`. It is undocumented, so parsing is lenient:
//! the generic `limits` list is used when present, the older named windows
//! (`five_hour`, `seven_day`, `seven_day_opus`, …) otherwise. The token is never
//! refreshed here (that would rewrite Claude Code's credentials); an expired one
//! is reported, and the next Claude Code run renews it.
//!
//! **Cost.** The endpoint rate-limits, so a read is cached in
//! `<claude home>/bearclaw-usage.json` for [`FRESH_SECS`]; a failed refresh serves
//! the last good read marked `stale`, and backs off for [`BACKOFF_SECS`].
//!
//! `curl` does the HTTP (the token goes in on stdin, never on the command line).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ENDPOINT: &str = "https://api.anthropic.com/api/oauth/usage";
/// A read younger than this is served from the cache.
pub const FRESH_SECS: i64 = 60;
/// After a failed read, don't ask again for this long.
pub const BACKOFF_SECS: i64 = 120;
const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

/// `bearclaw usage --json` (and the web's `GET /api/hosts/:host/usage`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// Whose limits these are (from Claude Code's state). Absent when unknown.
    pub account: Option<Account>,
    /// Every limit, in the endpoint's order: session first, then weekly ones.
    pub limits: Vec<Limit>,
    /// Pay-as-you-go usage beyond the plan (absent when the endpoint has none).
    pub extra_usage: Option<ExtraUsage>,
    /// Codex's own usage limits, read from its session logs — shown beside the Anthropic ones so
    /// you can see both accounts. `None` when Codex isn't set up on this machine.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub codex: Option<CodexUsage>,
    /// When these numbers were read from the endpoint (RFC 3339).
    pub fetched_at: String,
    /// True when a refresh failed and this is the last good read.
    pub stale: bool,
    /// Why the last refresh failed (with `stale`).
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub uuid: Option<String>,
    pub email: Option<String>,
    pub organization: Option<String>,
    /// Subscription, as Claude Code records it: `pro`, `max`, `team`, `enterprise`.
    pub plan: Option<String>,
    /// Rate-limit tier, e.g. `default_claude_max_5x`.
    pub tier: Option<String>,
    /// Human plan name, e.g. `Team · Max 5x`.
    pub plan_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// `session`, `weekly_all`, `weekly_scoped`, … (the endpoint's `kind`).
    pub kind: String,
    /// `session` or `weekly`.
    pub group: String,
    /// Display name: `Current session`, `Weekly · all models`, `Weekly · Fable`.
    pub label: String,
    /// The model a scoped limit counts (`Fable`, `Opus`, …).
    pub model: Option<String>,
    /// Used, as a percentage of the limit (0–100, may exceed 100).
    pub percent: f64,
    /// The endpoint's severity: `normal`, `warning`, `critical`, … (open set).
    pub severity: String,
    /// When the window resets (RFC 3339).
    pub resets_at: Option<String>,
    /// The limit currently binding (the one that stops you first).
    pub active: bool,
}

/// Codex's rate limits, read from the `rate_limits` snapshot Codex writes to its session logs (the
/// same data its `/status` shows). Codex (on a ChatGPT login) reports two rolling windows; bearclaw
/// buckets them by length into a 5-hour and a weekly window. A window Codex hasn't reported is
/// `None` — shown as "no data", never guessed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodexUsage {
    /// Codex's plan, from `rate_limits.plan_type` (e.g. `self_serve_business_prolite`). `None` when absent.
    pub plan: Option<String>,
    /// The short (≈5-hour) rolling window.
    pub short: Option<CodexWindow>,
    /// The weekly (7-day) rolling window.
    pub weekly: Option<CodexWindow>,
    /// When the snapshot bearclaw read was recorded (the log event's timestamp, RFC 3339). `None`
    /// when Codex is set up here but has reported no rate limits yet.
    pub fetched_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodexWindow {
    /// Used, as a percentage of the limit (0–100).
    pub percent: f64,
    /// When the window resets (RFC 3339), from Codex's unix `resets_at`.
    pub resets_at: Option<String>,
    /// The window length Codex reported, in minutes (≈300 for 5h, 10080 for weekly).
    pub window_minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtraUsage {
    pub enabled: bool,
    /// Spent this period, in `currency` units (e.g. dollars, not cents).
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub currency: Option<String>,
    pub percent: Option<f64>,
}

/// On-disk cache: the last good read plus the last failure.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    usage: Option<Usage>,
    failed_at: Option<String>,
    error: Option<String>,
}

fn cache_path(home: &Path) -> PathBuf {
    home.join("bearclaw-usage.json")
}

fn read_cache(home: &Path) -> Cache {
    std::fs::read_to_string(cache_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_cache(home: &Path, c: &Cache) {
    if let Ok(text) = serde_json::to_string_pretty(c) {
        let path = cache_path(home);
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

fn age_secs(ts: Option<&str>, now: DateTime<Utc>) -> Option<i64> {
    let t = DateTime::parse_from_rfc3339(ts?).ok()?;
    Some((now - t.with_timezone(&Utc)).num_seconds())
}

/// Usage for the Claude account on this machine. `refresh` skips the cache
/// (but not the backoff after a failure, unless the cache is empty).
///
/// Codex's own limits are read fresh each call from its session logs (cheap, local) and attached as
/// [`Usage::codex`] — never put through the Anthropic cache/backoff, so Codex stays live even when
/// the Anthropic read is served stale.
pub fn get(home: &Path, refresh: bool) -> Result<Usage, String> {
    let now = Utc::now();
    let mut u = get_with(home, refresh, now, &fetch_live)?;
    u.codex = codex_usage(&crate::core::harness::codex_home(), now);
    Ok(u)
}

/// The endpoint's JSON and the account it belongs to (swapped out in tests).
type Fetch<'a> = dyn Fn(&Path) -> Result<(Value, Option<Account>), String> + 'a;

fn get_with(
    home: &Path,
    refresh: bool,
    now: DateTime<Utc>,
    fetch: &Fetch<'_>,
) -> Result<Usage, String> {
    let mut cache = read_cache(home);
    let fresh = cache
        .usage
        .as_ref()
        .and_then(|u| age_secs(Some(&u.fetched_at), now))
        .is_some_and(|a| a < FRESH_SECS);
    let backing_off = age_secs(cache.failed_at.as_deref(), now).is_some_and(|a| a < BACKOFF_SECS);
    let serve_cached = |c: &Cache| {
        c.usage.clone().map(|mut u| {
            u.stale = c.error.is_some();
            u.error = c.error.clone();
            u
        })
    };
    if ((fresh && !refresh) || backing_off)
        && let Some(u) = serve_cached(&cache)
    {
        return Ok(u);
    }
    match fetch(home) {
        Ok((v, account)) => {
            let usage = parse(&v, account, now);
            cache = Cache {
                usage: Some(usage.clone()),
                failed_at: None,
                error: None,
            };
            write_cache(home, &cache);
            Ok(usage)
        }
        Err(e) => {
            cache.failed_at = Some(now.to_rfc3339());
            cache.error = Some(e.clone());
            write_cache(home, &cache);
            serve_cached(&cache).ok_or(e)
        }
    }
}

// --- credentials & HTTP ----------------------------------------------------------

fn credentials(home: &Path) -> Result<Value, String> {
    if cfg!(target_os = "macos")
        && let Ok(out) = Command::new("security")
            .args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-w"])
            .stderr(Stdio::null())
            .output()
        && out.status.success()
        && let Ok(v) = serde_json::from_slice::<Value>(&out.stdout)
    {
        return Ok(v);
    }
    let file = home.join(".credentials.json");
    let text = std::fs::read_to_string(&file)
        .map_err(|_| "no Claude Code login found (run `claude` and /login)".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

fn access_token(creds: &Value) -> Result<String, String> {
    let o = &creds["claudeAiOauth"];
    let token = o["accessToken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or("Claude Code is not logged in with a Claude subscription")?;
    if let Some(exp) = o["expiresAt"].as_i64()
        && exp <= Utc::now().timestamp_millis()
    {
        return Err(
            "the Claude Code login token has expired — run `claude` once to renew it".into(),
        );
    }
    Ok(token.to_string())
}

/// The endpoint's JSON, plus the account it belongs to.
fn fetch_live(home: &Path) -> Result<(Value, Option<Account>), String> {
    let creds = credentials(home)?;
    let token = access_token(&creds)?;
    let account = account(&creds);
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "10",
            "-K",
            "-",
            "-w",
            "\n%{http_code}",
            ENDPOINT,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("curl: no stdin")?;
        let cfg = format!(
            "header = \"Authorization: Bearer {token}\"\n\
             header = \"anthropic-beta: oauth-2025-04-20\"\n\
             header = \"User-Agent: bearclaw/{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        stdin
            .write_all(cfg.as_bytes())
            .map_err(|e| format!("curl: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("usage request failed: {}", err.trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    match code.trim() {
        "200" => serde_json::from_str(body)
            .map(|v| (v, account))
            .map_err(|e| format!("usage endpoint: bad JSON ({e})")),
        "401" | "403" => Err(format!(
            "usage endpoint refused the login (HTTP {}) — run `claude` and /login",
            code.trim()
        )),
        "429" => Err("usage endpoint is rate-limited (HTTP 429)".into()),
        c => Err(format!("usage endpoint answered HTTP {c}")),
    }
}

// --- account ------------------------------------------------------------------------

fn claude_state_path() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(|d| PathBuf::from(d).join(".claude.json"))
        .unwrap_or_else(|| {
            crate::core::tools::home_dir()
                .unwrap_or_default()
                .join(".claude.json")
        })
}

fn account(creds: &Value) -> Option<Account> {
    let state: Value = std::fs::read_to_string(claude_state_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    account_from(&state["oauthAccount"], &creds["claudeAiOauth"])
}

fn account_from(acct: &Value, oauth: &Value) -> Option<Account> {
    let s = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let plan = s(&oauth["subscriptionType"]);
    let tier = s(&oauth["rateLimitTier"]).or_else(|| s(&acct["userRateLimitTier"]));
    let a = Account {
        uuid: s(&acct["accountUuid"]),
        email: s(&acct["emailAddress"]),
        organization: s(&acct["organizationName"]),
        plan_label: plan_label(plan.as_deref(), tier.as_deref()),
        plan,
        tier,
    };
    (a.uuid.is_some() || a.email.is_some() || a.plan.is_some()).then_some(a)
}

/// `team` + `default_claude_max_5x` → `Team · Max 5x`; `max` + `…max_20x` → `Max 20x`.
fn plan_label(plan: Option<&str>, tier: Option<&str>) -> Option<String> {
    let cap = |w: &str| {
        let mut c = w.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    };
    let tier_name = tier
        .map(|t| t.strip_prefix("default_").unwrap_or(t))
        .map(|t| t.strip_prefix("claude_").unwrap_or(t))
        .filter(|t| !t.is_empty() && *t != "raven")
        .map(|t| t.split('_').map(cap).collect::<Vec<_>>().join(" "));
    match (plan.map(cap), tier_name) {
        (Some(p), Some(t)) if t.to_lowercase().starts_with(&p.to_lowercase()) => Some(t),
        (Some(p), Some(t)) => Some(format!("{p} · {t}")),
        (Some(p), None) => Some(p),
        (None, t) => t,
    }
}

// --- Codex usage (from its session logs) --------------------------------------------

/// A window Codex reports shorter than this (minutes) is the 5-hour bucket; longer is weekly.
const CODEX_SHORT_MAX_MINUTES: i64 = 1440;
/// How many of the newest session-day folders to scan for the latest `rate_limits` snapshot.
const CODEX_SCAN_DAYS: usize = 2;
/// How many of the newest rollout files (across those day folders) to read.
const CODEX_SCAN_FILES: usize = 20;

/// Codex's usage limits, read from the newest `rate_limits` snapshot in its session logs. `None`
/// when Codex isn't set up here (no `sessions/` under its home); `Some` with empty windows when it
/// is set up but has reported no rate limits yet.
pub fn codex_usage(home: &Path, now: DateTime<Utc>) -> Option<CodexUsage> {
    let sessions = home.join("sessions");
    if !sessions.is_dir() {
        return None;
    }
    let empty = CodexUsage {
        plan: None,
        short: None,
        weekly: None,
        fetched_at: None,
    };
    let Some((ts, rl)) = latest_rate_limits(&sessions) else {
        return Some(empty);
    };
    let window = |w: &Value| -> Option<(i64, CodexWindow)> {
        if !w.is_object() {
            return None;
        }
        let minutes = w["window_minutes"].as_i64();
        let percent = w["used_percent"].as_f64()?;
        let resets_at = w["resets_at"]
            .as_i64()
            .and_then(|s| DateTime::from_timestamp(s, 0))
            .map(|t| t.with_timezone(&Utc).to_rfc3339());
        Some((
            minutes.unwrap_or(0),
            CodexWindow {
                percent,
                resets_at,
                window_minutes: minutes,
            },
        ))
    };
    let mut short = None;
    let mut weekly = None;
    for key in ["primary", "secondary"] {
        if let Some((minutes, w)) = window(&rl[key]) {
            // Bucket by length, not position: Codex may report the weekly window as `primary`.
            if minutes > 0 && minutes < CODEX_SHORT_MAX_MINUTES {
                short.get_or_insert(w);
            } else {
                weekly.get_or_insert(w);
            }
        }
    }
    let _ = now;
    Some(CodexUsage {
        plan: rl["plan_type"].as_str().map(str::to_string),
        short,
        weekly,
        fetched_at: Some(ts),
    })
}

/// The latest `rate_limits` object (and its event timestamp) across the newest session logs.
fn latest_rate_limits(sessions: &Path) -> Option<(String, Value)> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> =
        newest_day_dirs(sessions, CODEX_SCAN_DAYS)
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
            .filter_map(|e| {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    let m = e.metadata().ok()?.modified().ok()?;
                    Some((m, p))
                } else {
                    None
                }
            })
            .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(CODEX_SCAN_FILES);

    let mut best: Option<(String, Value)> = None;
    for (_, path) in files {
        let Some(text) = crate::core::harness::tail(&path, 256 * 1024) else {
            continue;
        };
        for line in text.lines().filter(|l| l.contains("\"rate_limits\"")) {
            let Ok(o) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let rl = &o["payload"]["rate_limits"];
            if !rl.is_object() {
                continue;
            }
            let ts = o["timestamp"].as_str().unwrap_or("").to_string();
            if best.as_ref().is_none_or(|(bt, _)| ts > *bt) {
                best = Some((ts, rl.clone()));
            }
        }
    }
    best
}

/// The `k` newest `sessions/YYYY/MM/DD` folders (names are zero-padded, so lexicographic order is
/// chronological) — scanned newest-first so a session that ran past midnight is still covered.
fn newest_day_dirs(sessions: &Path, k: usize) -> Vec<PathBuf> {
    let newest = |dir: &Path| -> Vec<PathBuf> {
        let mut subs: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subs.sort();
        subs.reverse();
        subs
    };
    let mut days = Vec::new();
    for year in newest(sessions) {
        for month in newest(&year) {
            for day in newest(&month) {
                days.push(day);
                if days.len() >= k {
                    return days;
                }
            }
        }
    }
    days
}

// --- parsing ------------------------------------------------------------------------

fn parse(v: &Value, account: Option<Account>, now: DateTime<Utc>) -> Usage {
    let limits = match v["limits"].as_array() {
        Some(list) if !list.is_empty() => list.iter().filter_map(limit_from_list).collect(),
        _ => legacy_limits(v),
    };
    Usage {
        account,
        limits,
        extra_usage: extra_usage(v),
        codex: None,
        fetched_at: now.to_rfc3339(),
        stale: false,
        error: None,
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn limit_from_list(l: &Value) -> Option<Limit> {
    let kind = l["kind"].as_str()?.to_string();
    let group = l["group"].as_str().unwrap_or("").to_string();
    let model = l["scope"]["model"]["display_name"]
        .as_str()
        .or_else(|| l["scope"]["model"]["id"].as_str())
        .map(str::to_string);
    let surface = l["scope"]["surface"]["display_name"]
        .as_str()
        .or_else(|| l["scope"]["surface"].as_str())
        .map(str::to_string);
    let label = match (kind.as_str(), &model, &surface) {
        ("session", _, _) => "Current session".to_string(),
        ("weekly_all", _, _) => "Weekly · all models".to_string(),
        (_, Some(m), _) => format!("{} · {m}", group_title(&group)),
        (_, None, Some(s)) => format!("{} · {s}", group_title(&group)),
        (k, None, None) => k.replace('_', " "),
    };
    Some(Limit {
        kind,
        group,
        label,
        model,
        percent: num(&l["percent"]).unwrap_or(0.0),
        severity: l["severity"].as_str().unwrap_or("normal").to_string(),
        resets_at: l["resets_at"].as_str().map(str::to_string),
        active: l["is_active"].as_bool().unwrap_or(false),
    })
}

fn group_title(group: &str) -> String {
    match group {
        "weekly" => "Weekly".into(),
        "session" => "Session".into(),
        "" => "Limit".into(),
        g => g.to_string(),
    }
}

/// Older responses: named windows with `utilization` and `resets_at`.
fn legacy_limits(v: &Value) -> Vec<Limit> {
    let named = [
        ("five_hour", "session", "session", "Current session", None),
        (
            "seven_day",
            "weekly_all",
            "weekly",
            "Weekly · all models",
            None,
        ),
        (
            "seven_day_opus",
            "weekly_scoped",
            "weekly",
            "Weekly · Opus",
            Some("Opus"),
        ),
        (
            "seven_day_sonnet",
            "weekly_scoped",
            "weekly",
            "Weekly · Sonnet",
            Some("Sonnet"),
        ),
    ];
    named
        .iter()
        .filter_map(|(key, kind, group, label, model)| {
            let w = &v[*key];
            let percent = num(&w["utilization"])?;
            Some(Limit {
                kind: kind.to_string(),
                group: group.to_string(),
                label: label.to_string(),
                model: model.map(str::to_string),
                percent,
                severity: "normal".into(),
                resets_at: w["resets_at"].as_str().map(str::to_string),
                active: false,
            })
        })
        .collect()
}

fn money(m: &Value) -> Option<f64> {
    let minor = m["amount_minor"].as_f64()?;
    let exp = m["exponent"].as_i64().unwrap_or(2) as i32;
    Some(minor / 10f64.powi(exp))
}

fn extra_usage(v: &Value) -> Option<ExtraUsage> {
    let spend = &v["spend"];
    let extra = &v["extra_usage"];
    if spend.is_object() {
        return Some(ExtraUsage {
            enabled: spend["enabled"].as_bool().unwrap_or(false),
            used: money(&spend["used"]),
            limit: money(&spend["limit"]).or_else(|| money(&spend["cap"])),
            currency: spend["used"]["currency"].as_str().map(str::to_string),
            percent: num(&spend["percent"]),
        });
    }
    if extra.is_object() {
        return Some(ExtraUsage {
            enabled: extra["is_enabled"].as_bool().unwrap_or(false),
            used: num(&extra["used_credits"]),
            limit: num(&extra["monthly_limit"]),
            currency: extra["currency"].as_str().map(str::to_string),
            percent: num(&extra["utilization"]),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn sample() -> Value {
        serde_json::json!({
            "five_hour": {"utilization": 18.0, "resets_at": "2026-09-29T22:20:00+00:00"},
            "seven_day": {"utilization": 38.0, "resets_at": "2026-10-02T12:00:00+00:00"},
            "limits": [
                {"kind": "session", "group": "session", "percent": 18, "severity": "normal",
                 "resets_at": "2026-09-29T22:20:00+00:00", "scope": null, "is_active": false},
                {"kind": "weekly_all", "group": "weekly", "percent": 38, "severity": "normal",
                 "resets_at": "2026-10-02T12:00:00+00:00", "scope": null, "is_active": true},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 37, "severity": "warning",
                 "resets_at": "2026-10-02T12:00:00+00:00",
                 "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null},
                 "is_active": false}
            ],
            "spend": {"used": {"amount_minor": 1250, "currency": "USD", "exponent": 2},
                      "limit": null, "percent": 0, "enabled": false}
        })
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-09-29T20:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn parses_the_limits_list() {
        let u = parse(&sample(), None, now());
        let labels: Vec<_> = u.limits.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Current session", "Weekly · all models", "Weekly · Fable"]
        );
        assert_eq!(u.limits[2].model.as_deref(), Some("Fable"));
        assert_eq!(u.limits[2].severity, "warning");
        assert!(u.limits[1].active);
        let x = u.extra_usage.unwrap();
        assert_eq!(
            (x.enabled, x.used, x.currency.as_deref()),
            (false, Some(12.5), Some("USD"))
        );
    }

    #[test]
    fn falls_back_to_named_windows() {
        let mut v = sample();
        v.as_object_mut().unwrap().remove("limits");
        let u = parse(&v, None, now());
        assert_eq!(u.limits.len(), 2);
        assert_eq!(
            (u.limits[0].kind.as_str(), u.limits[0].percent),
            ("session", 18.0)
        );
    }

    #[test]
    fn plan_labels() {
        assert_eq!(
            plan_label(Some("team"), Some("default_claude_max_5x")).as_deref(),
            Some("Team · Max 5x")
        );
        assert_eq!(
            plan_label(Some("max"), Some("default_claude_max_20x")).as_deref(),
            Some("Max 20x")
        );
        assert_eq!(plan_label(Some("pro"), None).as_deref(), Some("Pro"));
        assert_eq!(plan_label(None, None), None);
    }

    #[test]
    fn caches_and_backs_off() {
        let d = tempfile::tempdir().unwrap();
        let calls = Cell::new(0);
        let ok = |_: &Path| {
            calls.set(calls.get() + 1);
            Ok((sample(), None))
        };
        let fail = |_: &Path| {
            calls.set(calls.get() + 1);
            Err("usage endpoint is rate-limited (HTTP 429)".to_string())
        };
        let t0 = now();
        let secs = |s| t0 + chrono::Duration::seconds(s);

        // First read fetches; a second within FRESH_SECS is served from the cache.
        assert!(!get_with(d.path(), false, t0, &ok).unwrap().stale);
        get_with(d.path(), false, secs(30), &ok).unwrap();
        assert_eq!(calls.get(), 1);
        // Past FRESH_SECS a failure serves the last read, stale, with the reason.
        let u = get_with(d.path(), false, secs(90), &fail).unwrap();
        assert!(u.stale);
        assert!(u.error.unwrap().contains("429"));
        assert_eq!(calls.get(), 2);
        // Backing off: even --refresh doesn't ask again.
        assert!(get_with(d.path(), true, secs(120), &ok).unwrap().stale);
        assert_eq!(calls.get(), 2);
        // After the backoff a good read clears the error.
        assert!(!get_with(d.path(), false, secs(300), &ok).unwrap().stale);
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_failure_with_no_cache_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let fail = |_: &Path| Err("no Claude Code login found".to_string());
        assert!(get_with(d.path(), false, now(), &fail).is_err());
    }

    /// One Codex rollout `token_count` line with a `rate_limits` snapshot (the real shape).
    fn codex_rollout_line(ts: &str, primary_minutes: i64, used: f64, resets_at: i64) -> String {
        serde_json::json!({
            "timestamp": ts,
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "rate_limits": {
                    "limit_id": "codex",
                    "primary": {"used_percent": used, "window_minutes": primary_minutes, "resets_at": resets_at},
                    "secondary": serde_json::Value::Null,
                    "plan_type": "self_serve_business_prolite"
                }
            }
        })
        .to_string()
    }

    fn write_rollout(home: &Path, ymd: (&str, &str, &str), name: &str, lines: &[String]) {
        let dir = home.join("sessions").join(ymd.0).join(ymd.1).join(ymd.2);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), lines.join("\n") + "\n").unwrap();
    }

    #[test]
    fn codex_usage_reads_the_latest_rate_limits_and_buckets_the_windows() {
        let d = tempfile::tempdir().unwrap();
        // An older snapshot and a newer one, in two different day folders.
        write_rollout(
            d.path(),
            ("2026", "12", "01"),
            "rollout-a.jsonl",
            &[codex_rollout_line(
                "2026-12-01T10:00:00.000Z",
                10080,
                12.0,
                1796800000,
            )],
        );
        write_rollout(
            d.path(),
            ("2026", "12", "02"),
            "rollout-b.jsonl",
            &[
                codex_rollout_line("2026-12-02T09:00:00.000Z", 300, 4.0, 1796810000),
                // The newest line: weekly at 7%, plus (in the same snapshot) no 5h info.
                codex_rollout_line("2026-12-02T12:00:00.000Z", 10080, 7.0, 1796820252),
            ],
        );
        let u = codex_usage(d.path(), now()).expect("codex is set up");
        assert_eq!(u.plan.as_deref(), Some("self_serve_business_prolite"));
        assert_eq!(u.fetched_at.as_deref(), Some("2026-12-02T12:00:00.000Z"));
        // The latest snapshot's primary is the weekly window (10080 min) at 7%.
        let weekly = u.weekly.expect("weekly present");
        assert_eq!(weekly.percent, 7.0);
        assert_eq!(weekly.window_minutes, Some(10080));
        assert!(weekly.resets_at.is_some());
        // That snapshot reported no 5h window → no data, not guessed from an older line.
        assert!(u.short.is_none());
    }

    #[test]
    fn codex_usage_is_none_without_a_codex_home() {
        let d = tempfile::tempdir().unwrap();
        assert!(codex_usage(d.path(), now()).is_none());
    }

    #[test]
    fn codex_usage_is_empty_when_set_up_but_no_limits_reported() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sessions")).unwrap();
        let u = codex_usage(d.path(), now()).expect("codex is set up");
        assert!(u.plan.is_none() && u.short.is_none() && u.weekly.is_none());
    }
}
