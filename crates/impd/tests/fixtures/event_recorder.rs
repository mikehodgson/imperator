use std::{fs::OpenOptions, io::Write as _};

fn main() -> std::io::Result<()> {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open("scheduled-actions.log")?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    writeln!(log, "{}", args.join("\t"))
}
