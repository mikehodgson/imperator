use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_config::{ConfigCheck, Diagnostic, Severity};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, List, ListState, Paragraph, Tabs, Wrap};

const GROUPS: [&str; 2] = ["System", "Diagnostics"];

pub(crate) struct App {
    check: ConfigCheck,
    group: usize,
    selected: usize,
    help: bool,
}

impl App {
    pub(crate) fn new(check: ConfigCheck) -> Self {
        Self {
            check,
            group: 0,
            selected: 0,
            help: false,
        }
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return true;
        }
        if self.help {
            if matches!(key.code, KeyCode::F(1) | KeyCode::Esc) {
                self.help = false;
            }
            return false;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Left | KeyCode::BackTab => self.select_group(GROUPS.len() - 1),
            KeyCode::Right | KeyCode::Tab => self.select_group(1),
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down if self.group == 1 => {
                self.selected =
                    (self.selected + 1).min(self.check.diagnostics.len().saturating_sub(1));
            }
            KeyCode::F(1) => self.help = true,
            _ => {}
        }
        false
    }

    fn select_group(&mut self, step: usize) {
        self.group = (self.group + step) % GROUPS.len();
        self.selected = 0;
    }

    pub(crate) fn draw(&self, frame: &mut Frame<'_>) {
        let [tabs, body, guide] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .areas(frame.area());
        frame.render_widget(
            Tabs::new(GROUPS)
                .block(Block::bordered().title("impcfg | Offline configuration"))
                .select(self.group)
                .highlight_style(Style::new().cyan().add_modifier(Modifier::BOLD)),
            tabs,
        );
        if self.help {
            let help = [
                "Choose a system directory or entry control file with --system. No daemon is needed.",
                "Diagnostics are grouped by source. Values in parser messages are hidden.",
            ];
            frame.render_widget(
                Paragraph::new(help[self.group])
                    .block(Block::bordered().title(format!("Help: {}", GROUPS[self.group])))
                    .wrap(Wrap { trim: true }),
                body,
            );
        } else if self.group == 0 {
            let summary = format!(
                "Entry: {}\nControl files: {}\nErrors: {}   Warnings: {}",
                printable(&self.check.entry.display().to_string()),
                self.check.summary.control_files,
                self.check.count(Severity::Error),
                self.check.count(Severity::Warning)
            );
            frame.render_widget(
                Paragraph::new(summary)
                    .block(Block::bordered().title("System"))
                    .wrap(Wrap { trim: false }),
                body,
            );
        } else {
            let lines = if self.check.diagnostics.is_empty() {
                vec!["No configuration diagnostics.".to_owned()]
            } else {
                self.check
                    .by_file()
                    .into_iter()
                    .flat_map(|(_, diagnostics)| diagnostics.into_iter().map(diagnostic_line))
                    .collect()
            };
            let list = List::new(lines)
                .block(Block::bordered().title("Diagnostics (details hidden)"))
                .highlight_symbol("> ");
            let mut state = ListState::default().with_selected(Some(self.selected));
            frame.render_stateful_widget(list, body, &mut state);
        }
        let keys = if self.help {
            "F1/Esc: Close help"
        } else {
            "Left/Right or Tab: Group   Up/Down: Select   F1: Help   Q/Esc: Quit"
        };
        frame.render_widget(Paragraph::new(keys).wrap(Wrap { trim: true }), guide);
    }
}

fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    let kind = match diagnostic.severity {
        Severity::Info => "Ignored",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    };
    format!("{kind} {}", printable(&diagnostic.location.to_string()))
}

pub(crate) fn printable(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn keyboard_navigation_and_contextual_help() -> Result<(), !> {
        let mut app = App::new(ConfigCheck::run("nonexistent-impcfg-test.ctl"));
        let mut terminal = Terminal::new(TestBackend::new(78, 12))?;
        for key in [KeyCode::Right, KeyCode::F(1)] {
            assert!(!app.key(key.into()));
        }
        terminal.draw(|frame| app.draw(frame))?;
        let screen = terminal.backend().to_string();
        assert!(screen.contains("Help: Diagnostics"));
        assert!(screen.contains("F1/Esc: Close help"));
        assert!(!app.key(KeyCode::Esc.into()));
        terminal.draw(|frame| app.draw(frame))?;
        assert!(
            terminal
                .backend()
                .to_string()
                .contains("Error nonexistent-impcfg-test.ctl")
        );
        assert!(app.key(KeyCode::Char('q').into()));
        Ok(())
    }
}
