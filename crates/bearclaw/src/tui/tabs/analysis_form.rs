//! The config form behind the Analysis tab: edit an analysis (Enter) or add one (`n`) without
//! touching `config.json` by hand. Schedule is a simple picker — frequency + day + time — and the
//! cron stays under the hood; the prompt opens in the built-in editor; saving writes the config and
//! the prompt file through [`crate::core::analysis::save`].

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::core::analysis::{self, Freq};
use crate::core::harness::{self, Harness, ModelOption};
use crate::core::jobs::{self, Job, PromptSrc};
use crate::core::tools;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const PROMPT_TEMPLATE: &str = "Describe the analysis to run on this schedule.\n\nEnd with a short, self-contained report — the final message is captured as the analysis report.\n";

pub enum FormOutcome {
    None,
    /// Close the form, back to the list.
    Cancel,
    /// Saved this analysis — reload the list.
    Saved(String),
    /// Open this prompt file in the built-in editor.
    EditPrompt(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
enum F {
    Name,
    Freq,
    Day,
    Hour,
    Minute,
    Cron,
    Harness,
    Model,
    Dir,
    Enabled,
    Prompt,
    Save,
}

pub struct AnalysisForm {
    original: Option<String>,
    name: String,
    simple: bool,
    freq: Freq,
    weekday: u32,
    monthday: u32,
    hour: u32,
    minute: u32,
    cron: String,
    /// Installed harnesses and their model pickers (Claude always present, first). `←/→` on the
    /// Harness and Model fields step these; a saved model that is no longer listed is added back.
    harnesses: Vec<(Harness, Vec<ModelOption>)>,
    harness_idx: usize,
    model_idx: usize,
    dir: String,
    enabled: bool,
    prompt_file: String,
    field: usize,
    error: Option<String>,
}

impl AnalysisForm {
    /// A new analysis, its directory pre-filled with `dir` (the first spawn dir, say).
    pub fn new(dir: String) -> Self {
        AnalysisForm {
            original: None,
            name: String::new(),
            simple: true,
            freq: Freq::Weekly,
            weekday: 1,
            monthday: 1,
            hour: 9,
            minute: 0,
            cron: String::new(),
            harnesses: harness::offered(),
            harness_idx: 0,
            model_idx: 0,
            dir,
            enabled: true,
            prompt_file: String::new(),
            field: 0,
            error: None,
        }
    }

    /// Edit an existing analysis, its fields read from the job.
    pub fn edit(job: &Job) -> Self {
        let mut f = AnalysisForm::new(job.dir.clone());
        f.original = Some(job.name.clone());
        f.name = job.name.clone();
        f.seed_harness(job.harness, job.model.as_deref());
        f.enabled = job.enabled;
        f.prompt_file = match &job.prompt {
            PromptSrc::File(p) => p.clone(),
            _ => analysis::default_prompt_file(&job.name),
        };
        match analysis::parse_simple(&job.schedule) {
            Some((freq, day, hour, minute)) => {
                f.simple = true;
                f.freq = freq;
                f.hour = hour;
                f.minute = minute;
                match freq {
                    Freq::Weekly => f.weekday = day,
                    Freq::Monthly => f.monthday = day.max(1),
                    Freq::Daily => {}
                }
            }
            None => {
                f.simple = false;
                f.cron = job.schedule.clone();
            }
        }
        f
    }

    /// Point the harness/model pickers at a saved `(harness, model)`, adding the model back to the
    /// list when it is no longer among the offered ones (a renamed or pinned id).
    fn seed_harness(&mut self, harness: Harness, model: Option<&str>) {
        self.harness_idx = self
            .harnesses
            .iter()
            .position(|(h, _)| *h == harness)
            .unwrap_or(0);
        let model = model.unwrap_or("").trim();
        let models = &mut self.harnesses[self.harness_idx].1;
        self.model_idx = match models.iter().position(|m| m.id == model) {
            Some(i) => i,
            None if !model.is_empty() => {
                models.push(ModelOption {
                    id: model.into(),
                    label: model.into(),
                });
                models.len() - 1
            }
            None => 0,
        };
    }

    fn cur_models(&self) -> &[ModelOption] {
        &self.harnesses[self.harness_idx.min(self.harnesses.len() - 1)].1
    }

    fn cur_harness(&self) -> Harness {
        self.harnesses[self.harness_idx.min(self.harnesses.len() - 1)].0
    }

    fn cur_model_id(&self) -> String {
        let ms = self.cur_models();
        ms.get(self.model_idx.min(ms.len().saturating_sub(1)))
            .map(|m| m.id.clone())
            .unwrap_or_default()
    }

    fn fields(&self) -> Vec<F> {
        let mut v = Vec::new();
        if self.original.is_none() {
            v.push(F::Name);
        }
        if self.simple {
            v.push(F::Freq);
            if self.freq != Freq::Daily {
                v.push(F::Day);
            }
            v.push(F::Hour);
            v.push(F::Minute);
        } else {
            v.push(F::Cron);
        }
        // The Harness field only appears when more than one agent is installed.
        if self.harnesses.len() > 1 {
            v.push(F::Harness);
        }
        v.extend([F::Model, F::Dir, F::Enabled, F::Prompt, F::Save]);
        v
    }

    fn cur(&self) -> F {
        let fs = self.fields();
        fs[self.field.min(fs.len() - 1)]
    }

    fn effective_name(&self) -> String {
        self.original
            .clone()
            .unwrap_or_else(|| self.name.trim().to_string())
    }

    fn text_mut(&mut self, f: F) -> Option<&mut String> {
        match f {
            F::Name => Some(&mut self.name),
            F::Cron => Some(&mut self.cron),
            F::Dir => Some(&mut self.dir),
            _ => None,
        }
    }

    pub fn paste(&mut self, text: &str) {
        let one = text.lines().collect::<Vec<_>>().join(" ");
        let f = self.cur();
        if let Some(buf) = self.text_mut(f) {
            buf.push_str(&one);
        }
    }

    /// Build the cron from the picker and save through the core (which also writes the prompt file).
    fn try_save(&mut self) -> FormOutcome {
        let name = self.effective_name();
        let schedule = if self.simple {
            let day = match self.freq {
                Freq::Weekly => self.weekday,
                Freq::Monthly => self.monthday,
                Freq::Daily => 0,
            };
            analysis::build_cron(self.freq, day, self.hour, self.minute)
        } else {
            self.cron.trim().to_string()
        };
        let model = Some(self.cur_model_id()).filter(|m| !m.trim().is_empty());
        match analysis::save(&analysis::SaveSpec {
            name: name.clone(),
            schedule,
            dir: self.dir.clone(),
            harness: self.cur_harness(),
            model,
            enabled: self.enabled,
            prompt: None,
        }) {
            Ok(()) => FormOutcome::Saved(name),
            Err(e) => {
                self.error = Some(e.to_string());
                FormOutcome::None
            }
        }
    }

    /// Open the prompt file in the editor — creating it (with a template) when it is new.
    fn edit_prompt(&mut self) -> FormOutcome {
        let name = self.effective_name();
        if !jobs::valid_name(&name) {
            self.error = Some("enter a valid name first".into());
            return FormOutcome::None;
        }
        let file = if self.prompt_file.trim().is_empty() {
            analysis::default_prompt_file(&name)
        } else {
            self.prompt_file.clone()
        };
        self.prompt_file = file.clone();
        let path = PathBuf::from(tools::expand_tilde(&file));
        if !path.exists() {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&path, PROMPT_TEMPLATE);
        }
        FormOutcome::EditPrompt(path)
    }

    pub fn key(&mut self, k: KeyEvent) -> FormOutcome {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return match k.code {
                KeyCode::Char('s') => self.try_save(),
                KeyCode::Char('c') => FormOutcome::Cancel,
                _ => FormOutcome::None,
            };
        }
        let fs = self.fields();
        self.field = self.field.min(fs.len() - 1);
        let here = fs[self.field];
        match k.code {
            KeyCode::Esc => return FormOutcome::Cancel,
            KeyCode::Up | KeyCode::BackTab => {
                self.field = (self.field + fs.len() - 1) % fs.len();
            }
            KeyCode::Down | KeyCode::Tab => self.field = (self.field + 1) % fs.len(),
            KeyCode::Enter => match here {
                F::Prompt => return self.edit_prompt(),
                F::Save => return self.try_save(),
                _ => self.field = (self.field + 1) % fs.len(),
            },
            KeyCode::Left | KeyCode::Right => {
                let right = k.code == KeyCode::Right;
                self.adjust(here, right);
            }
            KeyCode::Char(' ') if !matches!(here, F::Name | F::Cron | F::Dir) => {
                self.adjust(here, true);
            }
            KeyCode::Char(c) => {
                if let Some(buf) = self.text_mut(here) {
                    buf.push(c);
                }
            }
            KeyCode::Backspace => {
                if let Some(buf) = self.text_mut(here) {
                    buf.pop();
                }
            }
            _ => {}
        }
        FormOutcome::None
    }

    fn adjust(&mut self, f: F, right: bool) {
        let step = |v: u32, n: u32, by: i64| -> u32 {
            (((v as i64 + if right { by } else { -by }) % n as i64 + n as i64) % n as i64) as u32
        };
        match f {
            F::Freq => {
                self.freq = match (self.freq, right) {
                    (Freq::Daily, true) | (Freq::Monthly, false) => Freq::Weekly,
                    (Freq::Weekly, true) | (Freq::Daily, false) => Freq::Monthly,
                    (Freq::Monthly, true) | (Freq::Weekly, false) => Freq::Daily,
                };
            }
            F::Day => match self.freq {
                Freq::Weekly => self.weekday = step(self.weekday, 7, 1),
                Freq::Monthly => {
                    self.monthday =
                        (((self.monthday - 1) + 28 + if right { 1 } else { 27 }) % 28) + 1
                }
                Freq::Daily => {}
            },
            F::Hour => self.hour = step(self.hour, 24, 1),
            F::Minute => self.minute = step(self.minute, 60, 5),
            F::Harness => {
                let n = self.harnesses.len() as u32;
                self.harness_idx = step(self.harness_idx as u32, n, 1) as usize;
                // Keep the same model when the new harness also offers it, else its default.
                self.model_idx = 0;
            }
            F::Model => {
                let n = self.cur_models().len().max(1) as u32;
                self.model_idx = step(self.model_idx as u32, n, 1) as usize;
            }
            F::Enabled => self.enabled = !self.enabled,
            _ => {}
        }
    }

    pub fn draw(&self, f: &mut Frame, area: Rect) {
        let title = match &self.original {
            Some(n) => format!(" Edit analysis · {n} "),
            None => " New analysis ".to_string(),
        };
        let mut bottom = String::from(
            " ↑/↓ field · ←/→ change · type to edit · ⏎ edit prompt/save · ctrl+s save · esc cancel ",
        );
        if let Some(e) = &self.error {
            bottom = format!(" ✕ {e} ");
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray))
            .title(title)
            .title_bottom(Line::styled(
                bottom,
                Style::default().fg(if self.error.is_some() {
                    Color::Red
                } else {
                    Color::DarkGray
                }),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let fs = self.fields();
        let sel = self.field.min(fs.len() - 1);
        let lines: Vec<Line> = fs
            .iter()
            .enumerate()
            .map(|(i, &field)| self.field_line(field, i == sel))
            .collect();
        f.render_widget(Paragraph::new(lines), inner);
    }

    fn field_line(&self, f: F, selected: bool) -> Line<'static> {
        let (label, value) = match f {
            F::Name => ("Name", self.name.clone()),
            F::Freq => (
                "Frequency",
                match self.freq {
                    Freq::Daily => "Daily".into(),
                    Freq::Weekly => "Weekly".into(),
                    Freq::Monthly => "Monthly".into(),
                },
            ),
            F::Day => (
                "Day",
                match self.freq {
                    Freq::Weekly => WEEKDAYS[self.weekday as usize % 7].to_string(),
                    Freq::Monthly => format!("the {}", self.monthday),
                    Freq::Daily => String::new(),
                },
            ),
            F::Hour => ("Hour", format!("{:02}", self.hour)),
            F::Minute => ("Minute", format!("{:02}", self.minute)),
            F::Cron => ("Schedule (cron)", self.cron.clone()),
            F::Harness => ("Agent", self.cur_harness().label().to_string()),
            F::Model => (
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
            F::Dir => ("Directory", self.dir.clone()),
            F::Enabled => (
                "Enabled",
                if self.enabled {
                    "on".into()
                } else {
                    "paused".into()
                },
            ),
            F::Prompt => ("Prompt", "⏎ edit in the editor".into()),
            F::Save => ("", "[ Save ]  (ctrl+s)".into()),
        };
        let marker = if selected { "▸ " } else { "  " };
        let is_text = matches!(f, F::Name | F::Cron | F::Dir);
        let value_span = if selected && is_text {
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
            Span::styled(format!(" {marker}{label:<16}"), label_style),
            Span::styled(value_span, value_style),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn the_picker_builds_the_cron_and_cancels() {
        let mut form = AnalysisForm::new("/tmp".into());
        // New → the Name field is first.
        assert!(matches!(form.cur(), F::Name));
        for c in "nightly".chars() {
            form.key(k(KeyCode::Char(c)));
        }
        assert_eq!(form.name, "nightly");
        // Frequency → Daily (one left from Weekly), then the Day field disappears.
        form.key(k(KeyCode::Down)); // to Frequency
        assert!(matches!(form.cur(), F::Freq));
        form.key(k(KeyCode::Left)); // Weekly → Daily
        assert_eq!(form.freq, Freq::Daily);
        assert!(!form.fields().contains(&F::Day));
        // Esc cancels.
        assert!(matches!(form.key(k(KeyCode::Esc)), FormOutcome::Cancel));
    }

    #[test]
    fn hour_and_minute_wrap() {
        let mut form = AnalysisForm::new("/tmp".into());
        form.hour = 23;
        form.adjust(F::Hour, true);
        assert_eq!(form.hour, 0);
        form.minute = 0;
        form.adjust(F::Minute, false);
        assert_eq!(form.minute, 55);
    }
}
