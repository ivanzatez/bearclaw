//! The `c` new-session picker: one overlay that chooses the agent, its model and the directory
//! before a session is started — the same picker the Analysis form uses, so "harness + model" is
//! one choice everywhere a session begins. Used for `c` (new session) and for the "start a session
//! on this repo" spawn offered from the Claw tab. The last choice is seeded from [`spawn_pref`]; the
//! caller remembers the new one when it actually spawns.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::core::harness::{self, Harness, ModelOption};
use crate::core::spawn_pref;

pub enum SpawnOutcome {
    None,
    /// Close the picker without starting anything.
    Cancel,
    /// Quit the dashboard (Ctrl-C).
    Quit,
    /// Start a session: the chosen directory, agent and model (empty model = the agent's default).
    Submit {
        dir: String,
        harness: Harness,
        model: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Harness,
    Model,
    Dir,
}

/// Agent + Model + Directory, three fields with `↑/↓` to move, `←/→` to change the agent and model,
/// and typing to edit the directory. `⏎` starts the session; `esc` cancels.
pub struct SpawnForm {
    title: String,
    /// Installed agents and their model pickers (Claude always present, first).
    harnesses: Vec<(Harness, Vec<ModelOption>)>,
    harness_idx: usize,
    model_idx: usize,
    dir: String,
    field: usize,
    edit_dir: bool,
}

impl SpawnForm {
    /// A picker titled `title`, its directory pre-filled with `dir`, seeded to the last agent and
    /// model chosen. Starts on the Directory field so a quick `⏎` (or typing a path) just works.
    pub fn new(title: &str, dir: String) -> Self {
        let harnesses = harness::offered();
        let wanted = spawn_pref::last_harness();
        let selected = harnesses
            .iter()
            .find(|(h, _)| *h == wanted)
            .unwrap_or(&harnesses[0])
            .0;
        let model = spawn_pref::last_model(selected);
        let mut form = Self::picker(title, dir, true, harnesses, selected, &model);
        form.field = form.fields().len() - 1;
        form
    }

    pub fn for_claw() -> Self {
        use crate::core::{claw, config};
        let cfg = config::load_from(&config::path()).config;
        let preference = claw::Preference::from_config(&cfg);
        let harnesses = claw::HARNESSES
            .into_iter()
            .filter_map(|h| {
                let info = harness::info_with(h, &cfg, true);
                (h == Harness::Claude || info.installed || h == preference.harness).then(|| {
                    (
                        h,
                        match h {
                            Harness::Claude => harness::claude_models(),
                            _ if info.models.is_empty() => vec![ModelOption {
                                id: String::new(),
                                label: "Default".into(),
                            }],
                            _ => info.models,
                        },
                    )
                })
            })
            .collect();
        Self::picker(
            "Claw agent and model",
            String::new(),
            false,
            harnesses,
            preference.harness,
            preference.model.as_deref().unwrap_or_default(),
        )
    }

    fn picker(
        title: &str,
        dir: String,
        edit_dir: bool,
        mut harnesses: Vec<(Harness, Vec<ModelOption>)>,
        wanted: Harness,
        model: &str,
    ) -> Self {
        let harness_idx = harnesses
            .iter()
            .position(|(h, _)| *h == wanted)
            .unwrap_or(0);
        let models = &mut harnesses[harness_idx].1;
        let model_idx = if let Some(index) = models.iter().position(|m| m.id == model.trim()) {
            index
        } else if !edit_dir && !model.is_empty() {
            models.push(ModelOption {
                id: model.into(),
                label: model.into(),
            });
            models.len() - 1
        } else {
            0
        };
        Self {
            title: title.into(),
            harnesses,
            harness_idx,
            model_idx,
            dir,
            field: 0,
            edit_dir,
        }
    }

    fn fields(&self) -> Vec<Field> {
        let mut v = Vec::new();
        // The Agent line only appears when more than one agent is installed.
        if self.harnesses.len() > 1 {
            v.push(Field::Harness);
        }
        v.push(Field::Model);
        if self.edit_dir {
            v.push(Field::Dir);
        }
        v
    }

    fn cur(&self) -> Field {
        let fs = self.fields();
        fs[self.field.min(fs.len() - 1)]
    }

    fn cur_harness(&self) -> Harness {
        self.harnesses[self.harness_idx.min(self.harnesses.len() - 1)].0
    }

    fn cur_models(&self) -> &[ModelOption] {
        &self.harnesses[self.harness_idx.min(self.harnesses.len() - 1)].1
    }

    fn cur_model_id(&self) -> String {
        let ms = self.cur_models();
        ms.get(self.model_idx.min(ms.len().saturating_sub(1)))
            .map(|m| m.id.clone())
            .unwrap_or_default()
    }

    pub fn key(&mut self, k: KeyEvent) -> SpawnOutcome {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return match k.code {
                KeyCode::Char('c') => SpawnOutcome::Quit,
                // LF-as-Return / Ctrl-H-as-Backspace: the same mobile-client quirks LineInput honours.
                KeyCode::Char('j') | KeyCode::Char('m') => self.submit(),
                KeyCode::Char('h') if self.cur() == Field::Dir => {
                    self.dir.pop();
                    SpawnOutcome::None
                }
                _ => SpawnOutcome::None,
            };
        }
        let fs = self.fields();
        self.field = self.field.min(fs.len() - 1);
        let here = fs[self.field];
        match k.code {
            KeyCode::Esc => return SpawnOutcome::Cancel,
            KeyCode::Enter => return self.submit(),
            KeyCode::Up | KeyCode::BackTab => self.field = (self.field + fs.len() - 1) % fs.len(),
            KeyCode::Down | KeyCode::Tab => self.field = (self.field + 1) % fs.len(),
            KeyCode::Left => self.adjust(here, false),
            KeyCode::Right => self.adjust(here, true),
            KeyCode::Backspace | KeyCode::Delete if here == Field::Dir => {
                self.dir.pop();
            }
            KeyCode::Char(c) if here == Field::Dir => self.dir.push(c),
            _ => {}
        }
        SpawnOutcome::None
    }

    fn adjust(&mut self, f: Field, right: bool) {
        let step = |v: usize, n: usize| -> usize {
            let n = n.max(1);
            (v + if right { 1 } else { n - 1 }) % n
        };
        match f {
            Field::Harness => {
                self.harness_idx = step(self.harness_idx, self.harnesses.len());
                // A fresh agent starts at its own default model.
                self.model_idx = 0;
            }
            Field::Model => self.model_idx = step(self.model_idx, self.cur_models().len()),
            Field::Dir => {}
        }
    }

    fn submit(&self) -> SpawnOutcome {
        let dir = crate::core::tools::expand_tilde(self.dir.trim());
        let model = Some(self.cur_model_id()).filter(|m| !m.trim().is_empty());
        SpawnOutcome::Submit {
            dir,
            harness: self.cur_harness(),
            model,
        }
    }

    /// Pasted text joins to one line and appends to the directory (the only text field).
    pub fn paste(&mut self, text: &str) {
        if self.edit_dir {
            self.dir
                .push_str(&text.lines().collect::<Vec<_>>().join(" "));
        }
    }

    pub fn draw(&self, f: &mut Frame, area: Rect) {
        let fs = self.fields();
        let height = (fs.len() as u16 + 2).min(area.height.max(1));
        let area = Rect { height, ..area };
        f.render_widget(Clear, area);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow))
            .title(format!(" {} ", self.title))
            .title_bottom(Line::styled(
                if self.edit_dir {
                    " ↑/↓ field · ←/→ agent/model · ⏎ start · esc cancel "
                } else {
                    " ↑/↓ field · ←/→ agent/model · ⏎ continue · esc cancel "
                },
                Style::default().fg(Color::DarkGray),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let sel = self.field.min(fs.len() - 1);
        let lines: Vec<Line> = fs
            .iter()
            .enumerate()
            .map(|(i, &field)| self.field_line(field, i == sel))
            .collect();
        f.render_widget(Paragraph::new(lines), inner);
    }

    fn field_line(&self, f: Field, selected: bool) -> Line<'static> {
        let (label, value) = match f {
            Field::Harness => ("Agent", self.cur_harness().label().to_string()),
            Field::Model => (
                "Model",
                self.cur_models()
                    .get(
                        self.model_idx
                            .min(self.cur_models().len().saturating_sub(1)),
                    )
                    .map(|m| {
                        if m.id.is_empty() {
                            "Default".into()
                        } else {
                            m.label.clone()
                        }
                    })
                    .unwrap_or_else(|| "Default".into()),
            ),
            Field::Dir => ("Directory", self.dir.clone()),
        };
        let marker = if selected { "▸ " } else { "  " };
        let value_span = if selected && f == Field::Dir {
            format!("{value}▏")
        } else {
            value
        };
        let label_style = if selected {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        let value_style = if selected {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        Line::from(vec![
            Span::styled(format!(" {marker}{label:<12}"), label_style),
            Span::styled(value_span, value_style),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn typing_edits_the_dir_and_enter_submits() {
        // The form seeds its harness from spawn-pref; scope that to an empty tempdir so the default
        // is deterministic (Claude) and the real state file is never read. The lock keeps the
        // process-global env var from racing the spawn_pref test.
        let _guard = crate::core::spawn_pref::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let pref = dir.path().join("spawn-pref.json");
        // SAFETY: serialised by TEST_ENV_LOCK; the var scopes spawn-pref to the tempdir for this test.
        unsafe { std::env::set_var("BEARCLAW_SPAWN_PREF_FILE", &pref) };

        let mut form = SpawnForm::new("new session in", "~/".into());
        assert_eq!(form.cur(), Field::Dir);
        for c in "Code".chars() {
            form.key(k(KeyCode::Char(c)));
        }
        let out = form.key(k(KeyCode::Enter));
        unsafe { std::env::remove_var("BEARCLAW_SPAWN_PREF_FILE") };
        match out {
            SpawnOutcome::Submit { dir, harness, .. } => {
                assert!(dir.ends_with("Code"), "dir was {dir}");
                assert_eq!(harness, Harness::Claude);
            }
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn esc_cancels_and_ctrl_c_quits() {
        let mut form = SpawnForm::new("new session in", "/tmp".into());
        assert!(matches!(form.key(k(KeyCode::Esc)), SpawnOutcome::Cancel));
        assert!(matches!(
            form.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            SpawnOutcome::Quit
        ));
    }
}
