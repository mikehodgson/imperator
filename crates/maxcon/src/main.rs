//! The Maximus v4 local sysop console.

mod operator;
mod overview;
mod snoop;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use tokio::sync::watch;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// System directory or entry control file.
    #[arg(long, default_value = ".")]
    system: PathBuf,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = max_admin::configured_endpoint(&cli.system)?;
    let (updates, state) = watch::channel(overview::State::Connecting);
    let worker = tokio::spawn(overview::watch(endpoint.clone(), updates));
    let mut terminal = ratatui::try_init()?;
    let result = run(&mut terminal, &state, &endpoint);
    worker.abort();
    result.and(ratatui::try_restore().map_err(Into::into))
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    state: &watch::Receiver<overview::State>,
    endpoint: &max_admin::Endpoint,
) -> Result<()> {
    let mut selected = 0;
    let mut snoop: Option<snoop::View> = None;
    loop {
        if let Some(view) = &mut snoop {
            view.update();
        }
        terminal.draw(|frame| {
            if let Some(view) = &snoop {
                view.draw(frame, &state.borrow());
            } else {
                overview::draw(frame, &state.borrow(), selected);
            }
        })?;
        if event::poll(Duration::from_millis(150))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
        {
            if let Some(view) = &mut snoop
                && view.key(key, endpoint)
            {
                continue;
            }
            match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(());
                }
                KeyCode::Esc if snoop.is_some() => snoop = None,
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Up if snoop.is_none() => selected = selected.saturating_sub(1),
                KeyCode::Down if snoop.is_none() => {
                    if let overview::State::Online { nodes, .. } = &*state.borrow() {
                        selected = (selected + 1).min(nodes.len().saturating_sub(1));
                    }
                }
                KeyCode::Enter if snoop.is_none() => {
                    if let overview::State::Online { nodes, .. } = &*state.borrow()
                        && let Some(node) = nodes.get(selected.min(nodes.len().saturating_sub(1)))
                    {
                        snoop = Some(snoop::View::open(endpoint.clone(), node.number));
                    }
                }
                _ => {}
            }
        }
    }
}
