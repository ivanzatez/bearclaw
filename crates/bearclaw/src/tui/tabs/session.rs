//! One session up close, inside the Sessions tab: its screen (peek), its brief, and a line to
//! send it a message.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use super::input::{InputResult, LineInput};
use super::loader::Loader;
use super::pager::wrap;
use crate::cli::render::{clean_text, fit, home_rel};
use crate::core::backend;
use crate::core::brief::{self, Brief};
use crate::core::discovery::Session;

/// How often an open detail re-reads the session's screen.
const PEEK_EVERY: Duration = Duration::from_secs(2);

type PeekFn = fn(&Session) -> Result<String, String>;
type SendFn = fn(&Session, &str) -> Result<(), String>;
type FocusFn = fn(&Session) -> Result<(), String>;
type CloseFn = fn(&Session) -> Result<(), String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailOutcome {
    None,
    Close,
    Quit,
    Log(String),
}

pub struct SessionDetail {
    /// The *parent* session's stable key — rows re-sort under us, an index would drift.
    pub key: String,
    /// Which target the detail is acting on: 0 = the session itself, 1..=N = its delegated children
    /// in order. A parent's delegated sessions are reached from here, not from the top-level list.
    child_sel: usize,
    pub(crate) peek: Loader<String>,
    brief: Option<Brief>,
    /// The key of the target whose brief/peek is loaded, so switching targets reloads them.
    shown: Option<String>,
    input: Option<LineInput>,
    sent: Option<Receiver<Result<String, String>>>,
    peek_fn: PeekFn,
    send_fn: SendFn,
    focus_fn: FocusFn,
    close_fn: CloseFn,
}

fn real_peek(s: &Session) -> Result<String, String> {
    backend::peek(s).map_err(|e| e.to_string())
}
fn real_send(s: &Session, text: &str) -> Result<(), String> {
    backend::send(s, text).map_err(|e| e.to_string())
}
fn real_focus(s: &Session) -> Result<(), String> {
    backend::focus(s).map_err(|e| e.to_string())
}
/// Close a delegated child: tear down its tmux session (delegated sessions are always tmux-backed).
fn real_close(s: &Session) -> Result<(), String> {
    match s.tmux_session.as_deref() {
        Some(name) => crate::core::tmux::kill_session(name).map_err(|e| e.to_string()),
        None => Err("no tmux session to close".into()),
    }
}

impl SessionDetail {
    pub fn open(key: String) -> Self {
        Self::open_with(key, real_peek, real_send, real_focus, real_close)
    }

    /// With the backend calls swapped out — tests must never type into or kill a real terminal.
    pub fn open_with(
        key: String,
        peek_fn: PeekFn,
        send_fn: SendFn,
        focus_fn: FocusFn,
        close_fn: CloseFn,
    ) -> Self {
        SessionDetail {
            key,
            child_sel: 0,
            peek: Loader::new(),
            brief: None,
            shown: None,
            input: None,
            sent: None,
            peek_fn,
            send_fn,
            focus_fn,
            close_fn,
        }
    }

    /// The parent session this detail is pinned to.
    fn parent<'a>(&self, rows: &'a [Session]) -> Option<&'a Session> {
        rows.iter().find(|r| r.row_key() == self.key)
    }

    /// The acting-on chain: the parent first, then its delegated children in `rows` order.
    fn targets<'a>(&self, rows: &'a [Session]) -> Vec<&'a Session> {
        let Some(p) = self.parent(rows) else {
            return Vec::new();
        };
        let mut v = vec![p];
        v.extend(crate::core::delegation::children_of(p, rows));
        v
    }

    /// The target the cursor is on (the parent, or one of its children) — clamped to what exists.
    fn current<'a>(&self, rows: &'a [Session]) -> Option<&'a Session> {
        let t = self.targets(rows);
        if t.is_empty() {
            return None;
        }
        Some(t[self.child_sel.min(t.len() - 1)])
    }

    /// Kept for the call sites that only care about the pinned session existing.
    fn find<'a>(&self, rows: &'a [Session]) -> Option<&'a Session> {
        self.current(rows)
    }

    fn load_brief(&mut self, s: &Session) {
        self.brief = s.session_id.as_deref().and_then(|id| {
            let (b, exists) = brief::load(&brief::briefs_dir().ok()?, id).ok()?;
            exists.then_some(b)
        });
    }

    pub fn typing(&self) -> bool {
        self.input.is_some()
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(input) = self.input.as_mut() {
            input.paste(text);
        }
    }

    /// Re-peek on schedule and collect a finished send. Returns a line for the events log.
    pub fn tick(&mut self, rows: &[Session]) -> Option<String> {
        self.peek.poll();
        if let Some(s) = self.current(rows).cloned() {
            // Moving between the parent and a child (or the first load) reloads the brief and starts
            // a fresh peek of the newly selected target.
            let key = s.row_key();
            if self.shown.as_deref() != Some(key.as_str()) {
                self.shown = Some(key);
                self.load_brief(&s);
                self.peek = Loader::new();
            }
            if self.peek.stale(PEEK_EVERY) {
                let f = self.peek_fn;
                self.peek.start(move || f(&s));
            }
        }
        let rx = self.sent.as_ref()?;
        let msg = rx.try_recv().ok()?;
        self.sent = None;
        Some(match msg {
            Ok(m) => m,
            Err(e) => format!("send failed: {e}"),
        })
    }

    pub fn draw(&mut self, f: &mut Frame, area: Rect, rows: &[Session]) {
        let targets = self.targets(rows);
        if targets.is_empty() {
            f.render_widget(
                Paragraph::new(" session ended — esc back")
                    .style(Style::default().fg(Color::DarkGray)),
                area,
            );
            return;
        }
        let cur = self.child_sel.min(targets.len() - 1);
        let s = targets[cur];
        let on_child = cur > 0;
        let hint = if targets.len() > 1 {
            if on_child {
                " ↑↓ pick · ⏎ focus · s send · x close · r re-read · esc back "
            } else {
                " ↑↓ pick delegated · ⏎ focus · s send · r re-read · esc back "
            }
        } else {
            " s send · ⏎ focus · r re-read · esc back "
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray))
            .title(fit(
                &format!(" {} · {} ", s.headline(), s.status),
                area.width.saturating_sub(2) as usize,
            ))
            .title_bottom(Line::styled(hint, Style::default().fg(Color::DarkGray)));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let width = inner.width as usize;

        let mut top: Vec<Line> = vec![Line::styled(
            format!(
                " {}{}",
                s.cwd.as_deref().map(home_rel).unwrap_or_default(),
                s.host
                    .as_deref()
                    .map(|h| format!(" · {h}"))
                    .unwrap_or_default()
            ),
            Style::default().fg(Color::Gray),
        )];
        // The delegated sessions started from this one: a selectable list (the parent is row 0),
        // with the cursor on whichever target the screen below is showing.
        if targets.len() > 1 {
            top.push(Line::styled(
                format!(" Delegated ({})", targets.len() - 1),
                Style::default().add_modifier(Modifier::BOLD),
            ));
            for (i, t) in targets.iter().enumerate() {
                let (dot, word) = crate::cli::render::status_words(&t.status);
                let selected = i == cur;
                let caret = if selected { '▸' } else { ' ' };
                let who = if i == 0 {
                    format!("{} (this)", t.headline())
                } else {
                    format!("⤷ {}", t.headline())
                };
                let text = fit(
                    &format!(" {caret}{dot} {who} · {word}"),
                    width.saturating_sub(1),
                );
                let style = if selected {
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Gray)
                };
                top.push(Line::styled(text, style));
            }
        }
        if let Some(b) = &self.brief {
            let bold = Style::default().add_modifier(Modifier::BOLD);
            if !b.summary.trim().is_empty() {
                top.push(Line::styled(" Summary", bold));
                for l in wrap(b.summary.trim(), width.saturating_sub(2))
                    .into_iter()
                    .take(4)
                {
                    top.push(Line::raw(format!("  {l}")));
                }
            }
            let open: Vec<_> = b.todos.iter().filter(|t| !t.done).take(5).collect();
            if !open.is_empty() {
                top.push(Line::styled(" Todo", bold));
                for t in open {
                    top.push(Line::raw(format!(
                        "  ☐ {}",
                        fit(&t.text, width.saturating_sub(5))
                    )));
                }
            }
        }
        let [head, screen, prompt] = Layout::vertical([
            Constraint::Length(top.len() as u16 + 1),
            Constraint::Min(0),
            Constraint::Length(u16::from(self.input.is_some())),
        ])
        .areas(inner);
        f.render_widget(Paragraph::new(top), head);

        let lines: Vec<Line> = match (&self.peek.data, &self.peek.error) {
            (_, Some(e)) => vec![Line::styled(
                format!(" {e}"),
                Style::default().fg(Color::Red),
            )],
            (Some(text), None) => {
                // The bottom of the screen is where the session is.
                let all: Vec<&str> = text.trim_end().lines().collect();
                let from = all.len().saturating_sub(screen.height as usize);
                all[from..]
                    .iter()
                    .map(|l| Line::from(Span::raw(fit(&clean_text(l), width))))
                    .collect()
            }
            (None, None) => vec![Line::styled(
                " reading the screen…",
                Style::default().fg(Color::DarkGray),
            )],
        };
        f.render_widget(Paragraph::new(lines), screen);
        if let Some(input) = &self.input {
            input.draw(f, prompt);
        }
    }

    pub fn key(&mut self, k: KeyEvent, rows: &[Session]) -> DetailOutcome {
        if let Some(input) = self.input.as_mut() {
            match input.key(k) {
                InputResult::Editing => {}
                InputResult::Cancel => self.input = None,
                InputResult::Quit => return DetailOutcome::Quit,
                InputResult::Submit(text) => {
                    self.input = None;
                    if text.trim().is_empty() {
                        return DetailOutcome::None;
                    }
                    let Some(s) = self.find(rows).cloned() else {
                        return DetailOutcome::Log("not sent: the session ended".into());
                    };
                    let (tx, rx) = channel();
                    let send = self.send_fn;
                    std::thread::spawn(move || {
                        let label = s.label();
                        let _ = tx.send(send(&s, &text).map(|()| format!("sent to {label}")));
                    });
                    self.sent = Some(rx);
                }
            }
            return DetailOutcome::None;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return if k.code == KeyCode::Char('c') {
                DetailOutcome::Quit
            } else {
                DetailOutcome::None
            };
        }
        match k.code {
            KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => DetailOutcome::Close,
            KeyCode::Char('q') => DetailOutcome::Quit,
            // Move the cursor over [parent, …children]; tick reloads the peek/brief for the new one.
            KeyCode::Up | KeyCode::Char('k') => {
                self.child_sel = self.child_sel.saturating_sub(1);
                DetailOutcome::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let last = self.targets(rows).len().saturating_sub(1);
                self.child_sel = (self.child_sel + 1).min(last);
                DetailOutcome::None
            }
            KeyCode::Char('s') => {
                self.input = Some(LineInput::new("send"));
                DetailOutcome::None
            }
            KeyCode::Char('r') => {
                // Force tick to reload the current target's brief and screen.
                self.shown = None;
                self.peek = Loader::new();
                DetailOutcome::None
            }
            // Close a delegated child (never the parent): tear down its terminal.
            KeyCode::Char('x') | KeyCode::Char('K') if self.child_sel > 0 => {
                match self.current(rows) {
                    Some(c) => {
                        let label = c.label();
                        let out = match (self.close_fn)(c) {
                            Ok(()) => DetailOutcome::Log(format!("closed {label}")),
                            Err(e) => DetailOutcome::Log(format!("close failed: {e}")),
                        };
                        // The child is going away; fall back to the parent.
                        self.child_sel = 0;
                        self.shown = None;
                        out
                    }
                    None => DetailOutcome::None,
                }
            }
            KeyCode::Enter | KeyCode::Char('o') => match self.current(rows) {
                Some(s) => match (self.focus_fn)(s) {
                    Ok(()) => DetailOutcome::None,
                    Err(e) => DetailOutcome::Log(format!("focus failed: {e}")),
                },
                None => DetailOutcome::None,
            },
            _ => DetailOutcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static CLOSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn no_peek(_: &Session) -> Result<String, String> {
        Err("fake: peeks are off in tests".into())
    }
    fn record_send(_: &Session, text: &str) -> Result<(), String> {
        SENT.lock().unwrap().push(text.to_string());
        Ok(())
    }
    fn no_focus(_: &Session) -> Result<(), String> {
        Ok(())
    }
    fn record_close(s: &Session) -> Result<(), String> {
        CLOSED.lock().unwrap().push(s.label());
        Ok(())
    }

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn rows() -> Vec<Session> {
        vec![Session {
            name: Some("docs-refresh".into()),
            session_id: Some("id-docs".into()),
            cwd: Some("/tmp/wt/docs".into()),
            status: "idle".into(),
            ..Default::default()
        }]
    }

    fn screen(d: &mut SessionDetail, rows: &[Session]) -> String {
        let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
        t.draw(|f| d.draw(f, f.area(), rows)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..30)
            .map(|y| (0..100).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    /// Tick until `done` holds (background work settles within the deadline).
    fn settle(
        d: &mut SessionDetail,
        rows: &[Session],
        mut done: impl FnMut(&SessionDetail, Option<String>) -> bool,
    ) {
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let msg = d.tick(rows);
            if done(d, msg) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("background work did not settle");
    }

    #[test]
    fn detail_pins_its_session_and_sends_through_input() {
        let rows = rows();
        let key = rows[0].row_key();
        let mut d = SessionDetail::open_with(key, no_peek, record_send, no_focus, record_close);
        settle(&mut d, &rows, |d, _| !d_peek_loading(d));
        let s = screen(&mut d, &rows);
        assert!(
            s.contains("docs-refresh") && s.contains("/tmp/wt/docs"),
            "{s}"
        );
        assert!(s.contains("peeks are off in tests"), "{s}");
        assert!(screen(&mut d, &[]).contains("session ended"));

        assert_eq!(d.key(k(KeyCode::Char('s')), &rows), DetailOutcome::None);
        assert!(d.typing());
        assert_eq!(d.key(k(KeyCode::Char('q')), &rows), DetailOutcome::None);
        assert!(d.typing());
        d.key(k(KeyCode::Esc), &rows);
        assert!(!d.typing());

        d.key(k(KeyCode::Char('s')), &rows);
        for c in "hi there".chars() {
            d.key(k(KeyCode::Char(c)), &rows);
        }
        assert_eq!(d.key(k(KeyCode::Enter), &rows), DetailOutcome::None);
        let mut log = None;
        settle(&mut d, &rows, |_, m| {
            log = m;
            log.is_some()
        });
        assert!(log.unwrap().contains("sent"));
        assert!(SENT.lock().unwrap().contains(&"hi there".to_string()));
        assert_eq!(d.key(k(KeyCode::Esc), &rows), DetailOutcome::Close);
    }

    fn d_peek_loading(d: &SessionDetail) -> bool {
        d.peek.loading || d.peek.error.is_none() && d.peek.data.is_none()
    }

    /// A parent with one delegated child: the child is listed, the cursor reaches it, a send goes to
    /// it, and `x` closes it.
    #[test]
    fn detail_lists_and_acts_on_delegated_children() {
        CLOSED.lock().unwrap().clear();
        let rows = vec![
            Session {
                name: Some("parent".into()),
                session_id: Some("id-parent".into()),
                status: "idle".into(),
                tmux_session: Some("work-main".into()),
                backend: crate::core::discovery::Backend::Tmux,
                ..Default::default()
            },
            Session {
                name: Some("deleg-kid".into()),
                session_id: Some("id-kid".into()),
                status: "busy".into(),
                tmux_session: Some("deleg-1".into()),
                backend: crate::core::discovery::Backend::Tmux,
                delegated_from: Some("work-main".into()),
                ..Default::default()
            },
        ];
        let key = rows[0].row_key();
        let mut d = SessionDetail::open_with(key, no_peek, record_send, no_focus, record_close);
        settle(&mut d, &rows, |d, _| !d_peek_loading(d));

        // The parent's screen names the child under "Delegated".
        let s = screen(&mut d, &rows);
        assert!(
            s.contains("Delegated (1)") && s.contains("deleg-kid"),
            "{s}"
        );

        // `x` on the parent does nothing (you cannot close the session you are in).
        assert_eq!(d.key(k(KeyCode::Char('x')), &rows), DetailOutcome::None);
        assert!(CLOSED.lock().unwrap().is_empty());

        // Move the cursor onto the child, send it a message.
        d.key(k(KeyCode::Down), &rows);
        d.key(k(KeyCode::Char('s')), &rows);
        for c in "ping".chars() {
            d.key(k(KeyCode::Char(c)), &rows);
        }
        d.key(k(KeyCode::Enter), &rows);
        settle(&mut d, &rows, |_, m| m.is_some());
        assert!(SENT.lock().unwrap().contains(&"ping".to_string()));

        // `x` now closes the child and falls back to the parent.
        let out = d.key(k(KeyCode::Char('x')), &rows);
        assert_eq!(out, DetailOutcome::Log("closed deleg-kid".into()));
        assert_eq!(CLOSED.lock().unwrap().as_slice(), ["deleg-kid"]);
    }
}
