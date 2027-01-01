//! Offline configuration editor for Imperator.

mod archivers;
mod binkp;
mod blocks;
mod ctl;
mod doors;
mod events;
mod links;
mod menus;
mod model;
mod references;
mod source;
mod squish;
mod ui;

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use clap::Parser;
use crossterm::event::{self, Event, KeyEventKind};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// System directory or entry control file.
    #[arg(long, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "impcfg needs an interactive terminal"
    );
    let mut app = ui::App::open(&cli.system);
    let result = ratatui::try_init().and_then(|mut terminal| run(&mut terminal, &mut app));
    let restored = ratatui::try_restore();
    match (result, restored) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error).context("configuration console failed"),
        (Ok(()), Err(error)) => Err(error).context("could not restore the terminal"),
        (Err(error), Err(restore)) => Err(error).context(format!(
            "console failed and terminal restore failed: {restore}"
        )),
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut ui::App) -> io::Result<()> {
    loop {
        terminal.draw(|frame| app.draw(frame))?;
        if event::poll(Duration::from_secs(1))?
            && let Event::Key(key) = event::read()?
            && key.kind != KeyEventKind::Release
            && app.key(key)
        {
            return Ok(());
        }
        app.poll();
    }
}
