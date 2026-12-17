use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use impd::{Daemon, SHUTDOWN_MESSAGE};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};

struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        if let Err(error) = terminal::disable_raw_mode() {
            tracing::error!(%error, "could not restore the local terminal");
        }
    }
}

pub(super) async fn run(system: &Path, grace: Duration) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "--local requires an interactive terminal on stdin and stdout"
    );
    #[cfg(windows)]
    ensure!(
        crossterm::ansi_support::supports_ansi(),
        "--local requires an ANSI-capable console"
    );
    let (columns, rows) = terminal::size().context("cannot read the local terminal size")?;
    terminal::enable_raw_mode().context("cannot enter local terminal raw mode")?;
    let _raw = RawMode;
    let (mut daemon, stream) = Daemon::start_local(system, (rows, columns)).await?;
    let relay = relay(stream);
    tokio::pin!(relay);
    let request = tokio::select! {
        result = &mut relay => {
            daemon.shutdown(SHUTDOWN_MESSAGE, grace).await;
            return result.context("local terminal I/O failed");
        }
        result = impd::shutdown_requested() => {
            result.context("cannot wait for a shutdown signal")?;
            (SHUTDOWN_MESSAGE.to_owned(), grace)
        }
        request = daemon.wait_for_admin_shutdown() => {
            let request = request.context("admin shutdown channel closed")?;
            (request.message, request.grace)
        }
    };
    // Keep displaying output while the node logs off.
    let (_, result) = tokio::join!(daemon.shutdown(&request.0, request.1), &mut relay);
    result.context("local terminal I/O failed during shutdown")
}

async fn relay(stream: DuplexStream) -> Result<()> {
    let (mut read, mut write) = tokio::io::split(stream);
    let display = async {
        let mut stdout = tokio::io::stdout();
        let mut bytes = [0; 4096];
        let mut carried = 0;
        loop {
            let count = read.read(&mut bytes[carried..]).await?;
            if count == 0 {
                ensure!(carried == 0, "local output ended inside a UTF-8 character");
                return Ok(());
            }
            let len = count + carried;
            let ready = match std::str::from_utf8(&bytes[..len]) {
                Ok(_) => len,
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                Err(error) => return Err(anyhow!(error).context("invalid UTF-8 in local output")),
            };
            stdout.write_all(&bytes[..ready]).await?;
            stdout.flush().await?;
            bytes.copy_within(ready..len, 0);
            carried = len - ready;
        }
    };
    tokio::select! {
        result = display => result,
        result = keyboard(&mut write) => Ok(result?),
    }
}

async fn keyboard(write: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    let mut timer = tokio::time::interval(Duration::from_millis(15));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        for _ in 0..32 {
            if !event::poll(Duration::ZERO)? {
                break;
            }
            if let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
            {
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    return Ok(());
                }
                let mut bytes = [0; 4];
                write.write_all(encode_key(key, &mut bytes)).await?;
            }
        }
    }
}

fn encode_key(key: KeyEvent, buffer: &mut [u8; 4]) -> &[u8] {
    match key.code {
        KeyCode::Char(ch) if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let ch = ch.to_ascii_lowercase();
            if ch.is_ascii_lowercase() {
                buffer[0] = (ch as u8) - b'a' + 1;
                &buffer[..1]
            } else {
                b""
            }
        }
        KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::ALT) => {
            ch.encode_utf8(buffer).as_bytes()
        }
        KeyCode::Enter => b"\r",
        KeyCode::Backspace => b"\x08",
        KeyCode::Esc => b"\x1b",
        KeyCode::Tab => b"\t",
        KeyCode::BackTab => b"\x1b[Z",
        KeyCode::Up => b"\x1b[A",
        KeyCode::Down => b"\x1b[B",
        KeyCode::Right => b"\x1b[C",
        KeyCode::Left => b"\x1b[D",
        KeyCode::Home => b"\x1b[H",
        KeyCode::End => b"\x1b[F",
        KeyCode::Insert => b"\x1b[2~",
        KeyCode::Delete => b"\x1b[3~",
        KeyCode::PageUp => b"\x1b[5~",
        KeyCode::PageDown => b"\x1b[6~",
        KeyCode::F(number @ 1..=4) => {
            buffer[..3].copy_from_slice(&[0x1b, b'O', b'P' + number - 1]);
            &buffer[..3]
        }
        KeyCode::F(number @ 5..=12) => [
            b"\x1b[15~",
            b"\x1b[17~",
            b"\x1b[18~",
            b"\x1b[19~",
            b"\x1b[20~",
            b"\x1b[21~",
            b"\x1b[23~",
            b"\x1b[24~",
        ][usize::from(number - 5)],
        _ => b"",
    }
}
