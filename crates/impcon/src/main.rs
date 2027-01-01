//! The Imperator local sysop console.

mod operator;
mod overview;
mod snoop;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use imp_admin::{Command, Endpoint, Reply, SystemLogPage};
use tokio::sync::{mpsc, watch};

struct OlderPage {
    generation: u64,
    result: Result<SystemLogPage, String>,
}

#[derive(Default)]
struct LogHistory {
    older: Vec<String>,
    cursor: Option<u64>,
    pending: bool,
    generation: u64,
    was_online: bool,
    viewport: overview::LogViewport,
}

impl LogHistory {
    fn update(
        &mut self,
        state: &overview::State,
        page_receiver: &mut mpsc::UnboundedReceiver<OlderPage>,
        visible: usize,
    ) -> Vec<String> {
        let online = matches!(state, overview::State::Online { .. });
        if self.was_online && !online {
            self.older.clear();
            self.cursor = None;
            self.pending = false;
            self.generation += 1;
            self.viewport.live();
        }
        if !self.was_online
            && online
            && self.older.is_empty()
            && let overview::State::Online { log_before, .. } = state
        {
            self.cursor = *log_before;
        }
        self.was_online = online;

        while let Ok(page) = page_receiver.try_recv() {
            if page.generation != self.generation {
                continue;
            }
            self.pending = false;
            match page.result {
                Ok(page) => {
                    let has_lines = !page.lines.is_empty();
                    let mut older = page.lines;
                    older.append(&mut self.older);
                    self.older = older;
                    self.cursor = page.before;
                    if has_lines {
                        let log_length = self.older.len()
                            + match state {
                                overview::State::Online { log, .. } => log.len(),
                                _ => 0,
                            };
                        self.viewport.oldest(visible, log_length);
                    }
                }
                Err(error) => {
                    self.older
                        .insert(0, format!("Cannot read older system log: {error}"));
                    self.cursor = None;
                }
            }
        }

        let mut log = self.older.clone();
        if let overview::State::Online {
            log: current,
            log_before,
            ..
        } = state
        {
            self.viewport.observe(current);
            if self.older.is_empty() {
                self.cursor = *log_before;
            }
            log.extend(current.iter().cloned());
        }
        self.viewport.clamp(visible, log.len());
        log
    }

    fn page_up(
        &mut self,
        visible: usize,
        total: usize,
        endpoint: &Endpoint,
        sender: &mpsc::UnboundedSender<OlderPage>,
    ) {
        self.viewport.scroll_up(visible, total);
        if self.viewport.at_oldest(visible, total)
            && !self.pending
            && let Some(before) = self.cursor
        {
            self.pending = true;
            let sender = sender.clone();
            let endpoint = endpoint.clone();
            let generation = self.generation;
            tokio::spawn(async move {
                let result = fetch_log_page(&endpoint, before).await;
                let _ = sender.send(OlderPage { generation, result });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;
    use std::path::Path;

    #[test]
    fn system_defaults_to_data_and_accepts_override() -> Result<(), clap::Error> {
        assert_eq!(Cli::try_parse_from(["impcon"])?.system, Path::new("data"));
        assert_eq!(
            Cli::try_parse_from(["impcon", "--system", "."])?.system,
            Path::new(".")
        );
        Ok(())
    }
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// System directory or entry control file.
    #[arg(long, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = imp_admin::configured_endpoint(&cli.system)?;
    let (updates, state) = watch::channel(overview::State::Connecting);
    let worker = tokio::spawn(overview::watch(endpoint.clone(), updates));
    let mut terminal = ratatui::try_init()?;
    let (page_sender, page_receiver) = mpsc::unbounded_channel();
    let result = run(
        &mut terminal,
        &state,
        &endpoint,
        &page_sender,
        page_receiver,
    );
    worker.abort();
    result.and(ratatui::try_restore().map_err(Into::into))
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    state: &watch::Receiver<overview::State>,
    endpoint: &Endpoint,
    page_sender: &mpsc::UnboundedSender<OlderPage>,
    mut page_receiver: mpsc::UnboundedReceiver<OlderPage>,
) -> Result<()> {
    let mut selected = 0;
    let mut snoop: Option<snoop::View> = None;
    let mut operator = operator::Controls::default();
    let mut history = LogHistory::default();
    loop {
        operator.update();
        if let Some(view) = &mut snoop {
            view.update();
        }
        let visible = overview::visible_log_lines(terminal.size()?.height);
        let log = history.update(&state.borrow(), &mut page_receiver, visible);
        terminal.draw(|frame| {
            if let Some(view) = &snoop {
                view.draw(frame, &state.borrow());
            } else if !operator.draw_chat(frame, frame.area()) {
                overview::draw(
                    frame,
                    &state.borrow(),
                    selected,
                    &log,
                    history.viewport.offset(),
                );
            }
        })?;
        if event::poll(Duration::from_millis(150))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
        {
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                return Ok(());
            }
            if operator.chat_key(key) {
                continue;
            }
            if let Some(view) = &mut snoop
                && view.key(key, endpoint)
            {
                continue;
            }
            match key.code {
                KeyCode::Esc if snoop.is_some() => snoop = None,
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Up if snoop.is_none() => selected = selected.saturating_sub(1),
                KeyCode::Down if snoop.is_none() => {
                    if let overview::State::Online { nodes, .. } = &*state.borrow() {
                        selected = (selected + 1).min(nodes.len().saturating_sub(1));
                    }
                }
                KeyCode::PageUp if snoop.is_none() => {
                    history.page_up(visible, log.len(), endpoint, page_sender);
                }
                KeyCode::PageDown if snoop.is_none() => {
                    history.viewport.scroll_down(visible);
                }
                KeyCode::Home if snoop.is_none() => {
                    history.viewport.oldest(visible, log.len());
                }
                KeyCode::End if snoop.is_none() => history.viewport.live(),
                KeyCode::Enter if snoop.is_none() => {
                    if let overview::State::Online { nodes, .. } = &*state.borrow()
                        && let Some(node) = nodes.get(selected.min(nodes.len().saturating_sub(1)))
                    {
                        snoop = Some(snoop::View::open(endpoint.clone(), node.number));
                    }
                }
                KeyCode::Char('a') if snoop.is_none() => {
                    if let overview::State::Online { nodes, .. } = &*state.borrow()
                        && let Some(node) = nodes.get(selected.min(nodes.len().saturating_sub(1)))
                        && let Some(page) = node.sysop_page
                    {
                        operator.answer_page(endpoint.clone(), node.number, page);
                    }
                }

                _ => {}
            }
        }
    }
}

async fn fetch_log_page(endpoint: &Endpoint, before: u64) -> Result<SystemLogPage, String> {
    let mut client = overview::Client::connect(endpoint)
        .await
        .map_err(|error| error.to_string())?;
    let response = tokio::time::timeout(
        overview::REQUEST_TIMEOUT,
        client.request(Command::LogPage {
            before: Some(before),
        }),
    )
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    match response {
        Ok(Reply::LogPage(Some(page))) => Ok(page),
        Ok(Reply::LogPage(None)) => Err("No system log is configured".into()),
        Ok(_) => Err("expected a system log page".into()),
        Err(error) => Err(error),
    }
}
