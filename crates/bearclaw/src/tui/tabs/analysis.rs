//! The Analysis tab: scheduled analyses (a view over `bearclaw jobs`). Each row shows its schedule,
//! last/next run and whether a fresh report is waiting; the tab name shimmers while any report is
//! unread. Enter edits an analysis in a form, `n` adds one, `v` reads its report, `r` runs it now,
//! `p` pauses/resumes.

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};

use super::analysis_form::{AnalysisForm, FormOutcome};
use super::pager::Pager;
use super::{Outcome, View, common_key};
use crate::cli::render::{ago, column, fit, width_of};
use crate::core::discovery::Session;
use crate::core::jobs::{self, Settings};
use crate::core::{analysis, config};

/// How often the list reloads from the job state files (so a finished run shows up without the tab
/// being open — that drives the shimmer too).
const RELOAD_EVERY: Duration = Duration::from_secs(2);

struct Row {
    name: String,
    schedule_text: String,
    enabled: bool,
    next_run: Option<i64>,
    last_outcome: Option<String>,
    last_at: Option<i64>,
    report: Option<String>,
    report_at: Option<i64>,
    unread: bool,
    live: usize,
    /// A live session of this analysis to jump to (`g`).
    session: Option<String>,
}

pub struct AnalysisView {
    rows: Vec<Row>,
    error: Option<String>,
    sel: usize,
    list: ListState,
    reading: Option<Pager>,
    /// The config form, open for a new analysis or to edit one.
    form: Option<AnalysisForm>,
    live: Vec<Session>,
    last_load: Option<Instant>,
    run_rx: Option<Receiver<String>>,
    /// A transient line in the title (a run starting, or why it didn't).
    status: Option<(String, Instant)>,
}

impl Default for AnalysisView {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisView {
    pub fn new() -> Self {
        AnalysisView {
            rows: Vec::new(),
            error: None,
            sel: 0,
            list: ListState::default(),
            reading: None,
            form: None,
            live: Vec::new(),
            last_load: None,
            run_rx: None,
            status: None,
        }
    }

    fn reload(&mut self) {
        self.last_load = Some(Instant::now());
        let s = Settings::load();
        let seen = analysis::load_seen(&analysis::seen_path());
        self.rows = s
            .jobs
            .iter()
            .map(|j| {
                let st = jobs::load_state(&j.name);
                let latest = analysis::latest_reported(&st);
                let last = st.runs.last();
                let live: Vec<&Session> = self
                    .live
                    .iter()
                    .filter(|r| r.origin.as_ref().is_some_and(|o| o.job == j.name))
                    .collect();
                Row {
                    name: j.name.clone(),
                    schedule_text: j.cron.describe(),
                    enabled: j.enabled,
                    next_run: j
                        .enabled
                        .then(|| j.cron.next(Local::now()).map(|t| t.timestamp_millis()))
                        .flatten(),
                    last_outcome: last.map(|r| r.outcome.clone()),
                    last_at: last.map(|r| r.started_at),
                    report: latest.and_then(|r| r.report.clone()),
                    report_at: latest.and_then(|r| r.report_at),
                    unread: analysis::unread(&j.name, &st, &seen),
                    live: live.len(),
                    session: live.iter().find_map(|r| r.session_id.clone()),
                }
            })
            .collect();
        self.error = (!s.problems.is_empty()).then(|| s.problems.join("; "));
        self.sel = self.sel.min(self.rows.len().saturating_sub(1));
    }

    /// Mark everything seen (looking at the tab clears the shimmer).
    fn ack(&self) {
        let _ = analysis::ack_all(&Settings::load().jobs);
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.sel)
    }

    fn set_status(&mut self, s: String) {
        self.status = Some((s, Instant::now()));
    }

    /// Start a run of `name` in the background (`bearclaw jobs run`), so the UI never blocks.
    fn run_now(&mut self, name: &str) {
        let Ok(exe) = crate::cli::hosts::current_exe() else {
            self.set_status("can't find the bearclaw binary".into());
            return;
        };
        self.set_status(format!("starting {name}…"));
        let name = name.to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = std::process::Command::new(exe)
                .args(["--local", "jobs", "run", &name])
                .output();
            let msg = match out {
                Ok(o) if o.status.success() => format!("{name}: started"),
                Ok(o) => format!(
                    "{name}: {}",
                    String::from_utf8_lossy(&o.stderr).trim().replace('\n', " ")
                ),
                Err(e) => format!("{name}: {e}"),
            };
            let _ = tx.send(msg);
        });
        self.run_rx = Some(rx);
    }

    fn toggle_pause(&mut self, name: &str, enabled: bool) {
        match config::patch(&format!("jobs.{name}.enabled"), (!enabled).into()) {
            Ok(()) => self.set_status(format!(
                "{name}: {}",
                if enabled { "paused" } else { "resumed" }
            )),
            Err(e) => self.set_status(format!("{name}: {e}")),
        }
        self.reload();
    }

    fn open_report(&mut self) {
        let Some(r) = self.selected() else { return };
        let Some(report) = r.report.clone() else {
            self.set_status(format!("{}: no report yet", r.name));
            return;
        };
        let title = format!(
            "{} · report {}",
            r.name,
            r.report_at.map(rel).unwrap_or_default()
        );
        self.ack(); // reading it counts as looking
        self.reading =
            Some(Pager::new(title, report).with_hint("esc back · j/k scroll · g/G top/end"));
    }

    /// Open the config form to edit the selected analysis.
    fn open_edit(&mut self) {
        let Some(name) = self.selected().map(|r| r.name.clone()) else {
            return;
        };
        match Settings::load().get(&name) {
            Some(job) => self.form = Some(AnalysisForm::edit(job)),
            None => self.set_status(format!("{name}: not in the config any more")),
        }
    }

    /// Open the config form for a new analysis, its directory pre-filled from an existing one.
    fn open_new(&mut self) {
        let dir = Settings::load()
            .jobs
            .first()
            .map(|j| j.dir.clone())
            .unwrap_or_default();
        self.form = Some(AnalysisForm::new(dir));
    }

    fn row_line(r: &Row, width: usize) -> Line<'static> {
        let (mark, color) = if r.unread {
            ("●", Color::Cyan)
        } else if !r.enabled {
            ("·", Color::DarkGray)
        } else {
            ("○", Color::Gray)
        };
        let when = if !r.enabled {
            "paused".to_string()
        } else {
            r.next_run
                .map(|t| format!("next {}", clock(t)))
                .unwrap_or_else(|| "next never".into())
        };
        let last = match (&r.last_outcome, r.last_at) {
            (Some(o), Some(at)) => format!("last {o} {}", ago(Some(at))),
            _ => "never ran".into(),
        };
        let report = match (r.unread, r.report_at) {
            (true, Some(at)) => format!("  ★ report {}", rel(at)),
            (false, Some(at)) => format!("  report {}", rel(at)),
            _ => String::new(),
        };
        let live = if r.live > 0 {
            format!("  {} live", r.live)
        } else {
            String::new()
        };
        let tail = format!("  {}  · {when} · {last}{live}{report}", r.schedule_text);
        let name_w = width.saturating_sub(3 + width_of(&tail)).clamp(10, 24);
        let name_style = if r.unread {
            Style::default().add_modifier(Modifier::BOLD)
        } else if !r.enabled {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default()
        };
        Line::from(vec![
            Span::styled(format!(" {mark} "), Style::default().fg(color)),
            Span::styled(column(&r.name, name_w), name_style),
            Span::styled(tail, Style::default().fg(Color::Gray)),
        ])
    }
}

/// A due time as a local clock/date: `14:30` today, `tomorrow 09:00`, else `Mon 02.12. 09:00`.
fn clock(ms: i64) -> String {
    let Some(t) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else if t.date_naive() == now.date_naive().succ_opt().unwrap_or_default() {
        t.format("tomorrow %H:%M").to_string()
    } else {
        t.format("%a %d.%m. %H:%M").to_string()
    }
}

/// How long ago, short: `3h ago`, `just now`.
fn rel(ms: i64) -> String {
    let s = ago(Some(ms));
    if s.is_empty() {
        "just now".into()
    } else {
        format!("{s} ago")
    }
}

impl View for AnalysisView {
    fn on_show(&mut self) {
        self.reload();
        if self.rows.iter().any(|r| r.unread) {
            self.ack();
            self.reload();
        }
    }

    fn tick(&mut self) {
        if let Some(rx) = &self.run_rx
            && let Ok(msg) = rx.try_recv()
        {
            self.set_status(msg);
            self.run_rx = None;
            self.reload();
        }
        if self
            .status
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(6))
        {
            self.status = None;
        }
        // Don't churn the list under an open form (its fields are separate state).
        if self.form.is_none() && self.last_load.is_none_or(|t| t.elapsed() >= RELOAD_EVERY) {
            self.reload();
        }
    }

    fn refresh(&mut self) {
        self.reload();
    }

    fn ping(&self) -> bool {
        self.rows.iter().any(|r| r.unread)
    }

    fn typing(&self) -> bool {
        self.reading.is_some() || self.form.is_some()
    }

    fn paste(&mut self, text: &str) {
        if let Some(form) = self.form.as_mut() {
            form.paste(text);
        }
    }

    fn live(&mut self, _ids: &[String]) {}

    fn sessions(&mut self, rows: &[Session]) {
        self.live = rows.to_vec();
    }

    fn draw(&mut self, f: &mut Frame, area: Rect) {
        if let Some(form) = self.form.as_ref() {
            form.draw(f, area);
            return;
        }
        let unread = self.rows.iter().filter(|r| r.unread).count();
        let mut title = format!(
            " Analysis · {} scheduled · {unread} unread ",
            self.rows.len()
        );
        if let Some((s, _)) = &self.status {
            title.push_str(&format!("· {s} "));
        }
        if let Some(e) = &self.error {
            title.push_str(&format!("· ✕ {e} "));
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray))
            .title(fit(&title, area.width.saturating_sub(2) as usize))
            .title_bottom(Line::styled(
                " ⏎ edit · v read report · r run now · p pause · n add · g session · esc back ",
                Style::default().fg(Color::DarkGray),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);
        if let Some(p) = self.reading.as_mut() {
            p.draw(f, inner);
            return;
        }
        if self.rows.is_empty() {
            f.render_widget(
                Paragraph::new(" no analyses — n to add one. Claw can schedule them too."),
                inner,
            );
            return;
        }
        let [body, _] = Layout::vertical([Constraint::Min(0), Constraint::Length(0)]).areas(inner);
        let width = body.width as usize;
        let items: Vec<ListItem> = self
            .rows
            .iter()
            .map(|r| ListItem::new(Self::row_line(r, width)))
            .collect();
        self.list.select(Some(self.sel));
        let list = List::new(items).highlight_style(Style::default().bg(Color::DarkGray));
        f.render_stateful_widget(list, body, &mut self.list);
    }

    fn key(&mut self, k: KeyEvent) -> Outcome {
        if let Some(form) = self.form.as_mut() {
            match form.key(k) {
                FormOutcome::None => {}
                FormOutcome::Cancel => {
                    self.form = None;
                    self.reload();
                }
                FormOutcome::Saved(name) => {
                    self.form = None;
                    self.set_status(format!("{name}: saved"));
                    self.reload();
                }
                // Keep the form open underneath; the editor overlay draws over it.
                FormOutcome::EditPrompt(path) => return Outcome::Edit(path),
            }
            return Outcome::None;
        }
        if let Some(p) = self.reading.as_mut() {
            if !p.key(k) {
                self.reading = None;
            }
            return Outcome::None;
        }
        if let Some(o) = common_key(k) {
            return o;
        }
        match k.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.sel = (self.sel + 1).min(self.rows.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') => self.sel = self.sel.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char('o') => self.open_edit(),
            KeyCode::Char('v') => self.open_report(),
            KeyCode::Char('r') => {
                if let Some(name) = self.selected().map(|r| r.name.clone()) {
                    self.run_now(&name);
                }
            }
            KeyCode::Char('p') => {
                if let Some((name, enabled)) = self.selected().map(|r| (r.name.clone(), r.enabled))
                {
                    self.toggle_pause(&name, enabled);
                }
            }
            KeyCode::Char('n') => self.open_new(),
            KeyCode::Char('g') => {
                if let Some(s) = self.selected().and_then(|r| r.session.clone()) {
                    return Outcome::Session(s);
                }
            }
            _ => {}
        }
        Outcome::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn row(name: &str, unread: bool, report: Option<&str>) -> Row {
        Row {
            name: name.into(),
            schedule_text: "Every day at 08:00".into(),
            enabled: true,
            next_run: Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
            last_outcome: Some("spawned".into()),
            last_at: Some(chrono::Utc::now().timestamp_millis() - 3_600_000),
            report: report.map(str::to_string),
            report_at: report.map(|_| chrono::Utc::now().timestamp_millis() - 600_000),
            unread,
            live: 0,
            session: None,
        }
    }

    fn screen(v: &mut AnalysisView, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| v.draw(f, f.area())).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    #[test]
    fn unread_analyses_are_marked_and_the_report_opens() {
        let mut v = AnalysisView::new();
        v.rows = vec![
            row(
                "report-health",
                true,
                Some("All green: 3 errors, all recovered."),
            ),
            row("ai-venting", false, None),
        ];
        let s = screen(&mut v, 100, 10);
        assert!(
            s.contains("● report-health") && s.contains("★ report"),
            "{s}"
        );
        assert!(s.contains("○ ai-venting"), "{s}");
        // `v` opens the report in a pager (Enter now opens the config form instead).
        assert!(v.reading.is_none());
        v.key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        assert!(v.reading.is_some());
        assert!(screen(&mut v, 100, 10).contains("All green"));
        // Esc closes it.
        v.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(v.reading.is_none());
    }

    #[test]
    fn ping_follows_unread() {
        let mut v = AnalysisView::new();
        assert!(!v.ping());
        v.rows = vec![row("x", true, Some("r"))];
        assert!(v.ping());
        v.rows[0].unread = false;
        assert!(!v.ping());
    }
}
