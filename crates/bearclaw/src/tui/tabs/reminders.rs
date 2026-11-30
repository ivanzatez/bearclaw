//! The Reminders tab: one-line notes with an optional link and an optional due time. Due ones sit
//! at the top; when one falls due the tab shimmers (the ping) until you open this tab, which
//! acknowledges it. Add one, mark it done, snooze it, or delete it.

use std::path::PathBuf;
use std::time::SystemTime;

use chrono::Local;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};

use super::input::{InputResult, LineInput};
use super::{Outcome, View, common_key};
use crate::cli::render::{column, fit, width_of};
use crate::core::reminders::{self, Reminder, Reminders, due_clock, due_label};
use crate::core::tools::open_url;

pub struct RemindersView {
    path: PathBuf,
    reminders: Reminders,
    error: Option<String>,
    /// The file's mtime when last read: the CLI and web write it, so it is re-read when it moves.
    seen: Option<SystemTime>,
    sel: usize,
    list: ListState,
    input: Option<LineInput>,
    confirm_delete: Option<u64>,
    /// The reminder a snooze menu is open for.
    snooze_for: Option<u64>,
    /// How a link opens — swapped out in tests, which must not launch a browser.
    pub(crate) opener: fn(&str) -> Result<(), String>,
}

impl Default for RemindersView {
    fn default() -> Self {
        Self::new()
    }
}

impl RemindersView {
    pub fn new() -> Self {
        Self::at(reminders::path())
    }

    pub fn at(path: PathBuf) -> Self {
        RemindersView {
            path,
            reminders: Reminders::default(),
            error: None,
            seen: None,
            sel: 0,
            list: ListState::default(),
            input: None,
            confirm_delete: None,
            snooze_for: None,
            opener: open_url,
        }
    }

    fn now() -> i64 {
        chrono::Utc::now().timestamp_millis()
    }

    fn mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok()
    }

    fn reload(&mut self) {
        self.seen = self.mtime();
        match reminders::load(&self.path) {
            Ok(r) => {
                self.reminders = r;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.sel = self.sel.min(self.order().len().saturating_sub(1));
    }

    fn order(&self) -> Vec<usize> {
        self.reminders.order(Self::now())
    }

    fn selected(&self) -> Option<&Reminder> {
        self.order()
            .get(self.sel)
            .map(|&i| &self.reminders.items[i])
    }

    /// Change the file under its lock, then show what is there now.
    fn change(&mut self, f: impl FnOnce(&mut Reminders) -> crate::error::Result<()>) -> Outcome {
        let result = reminders::update(&self.path, f);
        self.reload();
        match result {
            Ok(()) => Outcome::None,
            Err(e) => Outcome::Log(format!("reminders: {e}")),
        }
    }

    /// New-reminder text may carry a due time after an `@`: "Call the dentist @ tomorrow 14:00".
    /// The part after the last `@` is tried as a time; if it doesn't parse, the whole line is text.
    fn parse_new(line: &str) -> (String, Option<i64>) {
        if let Some(at) = line.rfind('@') {
            let (text, when) = (line[..at].trim(), line[at + 1..].trim());
            if !text.is_empty()
                && let Ok(ms) = reminders::parse_due(when, Local::now())
            {
                return (text.to_string(), Some(ms));
            }
        }
        (line.trim().to_string(), None)
    }

    fn row(r: &Reminder, width: usize, now: i64) -> Line<'static> {
        let pinging = r.is_pinging(now);
        // All one column wide, so every row's text lines up (a wide ⏰ would shift the due rows).
        let (mark, color) = if r.done {
            ("✓", Color::DarkGray)
        } else if r.is_due(now) {
            ("●", if pinging { Color::Red } else { Color::Yellow })
        } else if r.due_ms.is_some() {
            ("○", Color::Cyan)
        } else {
            ("·", Color::DarkGray)
        };
        let when = r
            .due_ms
            .map(|d| {
                if r.done {
                    format!("  ⟐ {}", due_clock(d))
                } else {
                    format!("  ⟐ {} ({})", due_label(d, now), due_clock(d))
                }
            })
            .unwrap_or_default();
        let link = if r.link.is_some() { "  ↗ link" } else { "" };
        let text_w = width.saturating_sub(3 + width_of(&when) + width_of(link) + 1);
        let text_style = if r.done {
            Style::default().fg(Color::DarkGray)
        } else if pinging {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        Line::from(vec![
            Span::styled(format!(" {mark} "), Style::default().fg(color)),
            Span::styled(column(&r.text, text_w), text_style),
            Span::styled(when, Style::default().fg(Color::Gray)),
            Span::styled(link.to_string(), Style::default().fg(Color::Blue)),
        ])
    }
}

impl View for RemindersView {
    fn on_show(&mut self) {
        self.reload();
        // Looking at the tab acknowledges whatever is due: the ping stops, the reminders stay.
        if self.reminders.pinging(Self::now()) {
            let now = Self::now();
            let _ = reminders::update(&self.path, |r| {
                r.ack_due(now);
                Ok(())
            });
            self.reload();
        }
    }

    fn tick(&mut self) {
        if self.mtime() != self.seen {
            self.reload();
        }
    }

    fn refresh(&mut self) {
        self.reload();
    }

    fn ping(&self) -> bool {
        self.reminders.pinging(Self::now())
    }

    fn typing(&self) -> bool {
        self.input.is_some() || self.confirm_delete.is_some() || self.snooze_for.is_some()
    }

    fn paste(&mut self, text: &str) {
        if let Some(input) = self.input.as_mut() {
            input.paste(text);
        }
    }

    fn draw(&mut self, f: &mut Frame, area: Rect) {
        let now = Self::now();
        let due = self.reminders.due_count(now);
        let upcoming = self
            .reminders
            .items
            .iter()
            .filter(|r| !r.done && !r.is_due(now) && r.due_ms.is_some())
            .count();
        let mut title = format!(" Reminders · {due} due · {upcoming} upcoming ");
        if let Some(e) = &self.error {
            title.push_str(&format!("· ✕ {e} "));
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray))
            .title(fit(&title, area.width.saturating_sub(2) as usize))
            .title_bottom(Line::styled(
                " ⏎ open link · n new (text @ when) · x done · s snooze · d delete · esc back ",
                Style::default().fg(Color::DarkGray),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let asking =
            self.input.is_some() || self.confirm_delete.is_some() || self.snooze_for.is_some();
        let [body, prompt] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(u16::from(asking))])
                .areas(inner);
        if let Some(input) = &self.input {
            input.draw(f, prompt);
        }
        if let Some(id) = self.confirm_delete {
            f.render_widget(
                Paragraph::new(Line::styled(
                    format!(" delete #{id}? y/n"),
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                )),
                prompt,
            );
        }
        if let Some(id) = self.snooze_for {
            f.render_widget(
                Paragraph::new(Line::styled(
                    format!(" snooze #{id}:  1 +1h · 2 +3h · 3 tomorrow 9:00 · esc cancel"),
                    Style::default().fg(Color::Yellow),
                )),
                prompt,
            );
        }
        let order = self.order();
        if order.is_empty() {
            f.render_widget(
                Paragraph::new(" no reminders yet — n to add one, or let Claw schedule them"),
                body,
            );
            return;
        }
        let width = body.width as usize;
        let items: Vec<ListItem> = order
            .iter()
            .map(|&i| ListItem::new(Self::row(&self.reminders.items[i], width, now)))
            .collect();
        self.list.select(Some(self.sel));
        let list = List::new(items).highlight_style(Style::default().bg(Color::DarkGray));
        f.render_stateful_widget(list, body, &mut self.list);
    }

    fn key(&mut self, k: KeyEvent) -> Outcome {
        if let Some(input) = self.input.as_mut() {
            return match input.key(k) {
                InputResult::Editing => Outcome::None,
                InputResult::Quit => Outcome::Quit,
                InputResult::Cancel => {
                    self.input = None;
                    Outcome::None
                }
                InputResult::Submit(line) => {
                    self.input = None;
                    let (text, due) = Self::parse_new(&line);
                    if text.is_empty() {
                        return Outcome::None;
                    }
                    self.change(|r| {
                        r.add(&text, None, due);
                        Ok(())
                    })
                }
            };
        }
        if let Some(id) = self.confirm_delete.take() {
            if k.code == KeyCode::Char('y') {
                return self.change(|r| r.remove(id));
            }
            return Outcome::None;
        }
        if let Some(id) = self.snooze_for {
            let delta = match k.code {
                KeyCode::Char('1') => Some(reminders::parse_duration_ms("1h").unwrap()),
                KeyCode::Char('2') => Some(reminders::parse_duration_ms("3h").unwrap()),
                KeyCode::Char('3') => {
                    self.snooze_for = None;
                    let when = reminders::parse_due("tomorrow", Local::now())
                        .unwrap_or_else(|_| Self::now() + 24 * 60 * 60_000);
                    return self.change(move |r| r.snooze(id, when));
                }
                _ => None,
            };
            self.snooze_for = None;
            if let Some(ms) = delta {
                let when = Self::now() + ms;
                return self.change(move |r| r.snooze(id, when));
            }
            return Outcome::None;
        }
        if let Some(o) = common_key(k) {
            return o;
        }
        let selected = self.selected().cloned();
        match k.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.sel = (self.sel + 1).min(self.order().len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') => self.sel = self.sel.saturating_sub(1),
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('n') => self.input = Some(LineInput::new("new reminder (text @ when)")),
            KeyCode::Char('d') => self.confirm_delete = selected.map(|r| r.id),
            KeyCode::Char('s') => self.snooze_for = selected.map(|r| r.id),
            KeyCode::Char('x') => {
                if let Some(r) = selected {
                    return self.change(move |rs| {
                        if r.done {
                            rs.reopen(r.id)
                        } else {
                            rs.done(r.id)
                        }
                    });
                }
            }
            KeyCode::Enter => {
                if let Some(Reminder {
                    link: Some(url), ..
                }) = selected
                    && let Err(e) = (self.opener)(&url)
                {
                    return Outcome::Log(e);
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
    use std::sync::Mutex;

    static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    fn record(url: &str) -> Result<(), String> {
        OPENED.lock().unwrap().push(url.to_string());
        Ok(())
    }
    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }
    fn screen(v: &mut RemindersView, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| v.draw(f, f.area())).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    /// #1 due now (link), #2 upcoming, #3 dateless.
    fn seeded() -> (tempfile::TempDir, RemindersView, i64) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("reminders.json");
        let now = chrono::Utc::now().timestamp_millis();
        reminders::update(&p, |r| {
            r.add(
                "Ship it",
                Some("https://app.example/t/7"),
                Some(now - 60_000),
            );
            r.add("Dentist", None, Some(now + 24 * 60 * 60_000));
            r.add("Someday", None, None);
            Ok(())
        })
        .unwrap();
        let mut v = RemindersView::at(p);
        v.opener = record;
        // reload without the on_show ack, so the "pinging" cases are testable.
        v.reload();
        (d, v, now)
    }

    #[test]
    fn due_sorts_to_the_top_with_its_time_and_link() {
        let (_d, mut v, _now) = seeded();
        let s = screen(&mut v, 100, 10);
        let (due, up, date) = (
            s.find("● Ship it").unwrap(),
            s.find("○ Dentist").unwrap(),
            s.find("· Someday").unwrap(),
        );
        assert!(due < up && up < date, "{s}");
        assert!(s.contains("↗ link") && s.contains("overdue"), "{s}");
    }

    #[test]
    fn opening_the_tab_acknowledges_the_ping() {
        let (_d, mut v, now) = seeded();
        assert!(v.ping(), "a reminder is due → it should ping");
        v.on_show(); // looking at the tab acknowledges it
        assert!(!v.ping(), "the ping should stop once looked at");
        // Still due, just acknowledged.
        assert!(
            v.reminders
                .items
                .iter()
                .any(|r| r.is_due(now) && !r.is_pinging(now))
        );
    }

    #[test]
    fn keys_add_with_a_time_snooze_done_delete_and_open() {
        let (d, mut v, _now) = seeded();
        let p = d.path().join("reminders.json");
        // Enter on the due item (it has a link) opens it.
        assert_eq!(v.key(k(KeyCode::Enter)), Outcome::None);
        assert!(
            OPENED
                .lock()
                .unwrap()
                .contains(&"https://app.example/t/7".to_string())
        );
        // `n` adds one with an inline time.
        v.key(k(KeyCode::Char('n')));
        assert!(v.typing());
        for c in "Call bank @ tomorrow 9:00".chars() {
            v.key(k(KeyCode::Char(c)));
        }
        v.key(k(KeyCode::Enter));
        let added = reminders::load(&p).unwrap();
        let bank = added.items.iter().find(|r| r.text == "Call bank").unwrap();
        assert!(
            bank.due_ms.is_some(),
            "the @time should have been parsed off"
        );
        // `s` then `1` snoozes the selected reminder by an hour.
        let before = v.selected().unwrap().clone();
        v.key(k(KeyCode::Char('s')));
        assert!(v.typing());
        v.key(k(KeyCode::Char('1')));
        let after = reminders::load(&p).unwrap();
        let snoozed = after.get(before.id).unwrap();
        assert!(snoozed.due_ms.unwrap() > before.due_ms.unwrap_or(0));
        // `x` marks it done, `d`+`y` deletes it.
        v.key(k(KeyCode::Char('x')));
        assert!(reminders::load(&p).unwrap().get(before.id).unwrap().done);
        let count = reminders::load(&p).unwrap().items.len();
        v.key(k(KeyCode::Char('d')));
        v.key(k(KeyCode::Char('y')));
        assert_eq!(reminders::load(&p).unwrap().items.len(), count - 1);
    }
}
