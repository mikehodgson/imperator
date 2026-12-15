//! A small, original console door for runner integration tests.

use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use max_door::runner::{CONSOLE_CHILD, console_child};

#[path = "testdriver/socket_fixture.rs"]
mod socket_fixture;

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
        Some(CONSOLE_CHILD) => std::process::exit(console_child(args)?.code().unwrap_or(1)),
        Some("descendant") => {
            let file = std::fs::File::create_new(args.next().ok_or_else(missing_arg)?)?;
            file.lock()?;
            (&file).write_all(b"locked")?;
            std::thread::sleep(Duration::from_secs(30));
        }
        Some("tree") => {
            let mut process = Command::new(std::env::current_exe()?)
                .arg("descendant")
                .arg(args.next().ok_or_else(missing_arg)?)
                .spawn()?;
            println!("spawned {}", process.id());
            io::stdout().flush()?;
            process.wait()?;
        }
        Some("terminal") => {
            if !io::stdin().is_terminal()
                || !io::stdout().is_terminal()
                || io::stderr().is_terminal()
            {
                return Err(io::Error::other("incorrect console attachments"));
            }
            let path = std::env::var_os("BBSDEV_DRP").ok_or_else(missing_arg)?;
            if Some(path.as_os_str()) != args.next().as_deref() {
                return Err(io::Error::other("drop-file environment and argv disagree"));
            }
            if args.next().is_none_or(|arg| arg != "quote \" and slash\\") {
                return Err(io::Error::other("quoted argument did not round-trip"));
            }
            let dropfile = std::fs::read_to_string(Path::new(&path))?;
            let mode = dropfile.lines().nth(1).ok_or_else(missing_arg)?;
            eprintln!("PRIVATE stderr");
            println!("ready {mode}");
            io::stdout().flush()?;
            let mut key = [0];
            io::stdin().read_exact(&mut key)?;
            println!("read {}", key[0]);
        }
        Some("socket") => socket_fixture::run(&mut args)?,
        Some("-conf") => {
            // Stand in for a live emulator stalled before connecting its serial port.
            let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
            std::fs::write("STALLED.PORT", listener.local_addr()?.port().to_string())?;
            std::thread::sleep(Duration::from_secs(30));
        }
        Some("menu-line") => {
            let args = args.collect::<Vec<_>>();
            println!("door argv: {args:?}");
        }
        _ => return Err(missing_arg()),
    }
    Ok(())
}

fn missing_arg() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected test driver mode or argument",
    )
}
