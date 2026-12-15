//! The Maximus v4 local sysop console.

mod overview;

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
    let worker = tokio::spawn(overview::watch(endpoint, updates));
    let mut terminal = ratatui::try_init()?;
    let result = run(&mut terminal, &state);
    worker.abort();
    result.and(ratatui::try_restore().map_err(Into::into))
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    state: &watch::Receiver<overview::State>,
) -> Result<()> {
    loop {
        terminal.draw(|frame| overview::draw(frame, &state.borrow()))?;
        if event::poll(Duration::from_millis(150))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
            && (matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
                || key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Ok(());
        }
    }
}
