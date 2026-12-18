//! Fresh installation for `impctl init`.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal as _, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use clap::Args;
use imp_mex::compiler;
use imp_paths::SysPath;
use imp_store::Database;
use imp_store::password::PasswordHash;
use imp_store::users::{self, User};

#[path = "display_content.rs"]
mod display_content;
#[path = "language_content.rs"]
mod language_content;
mod upgrade;

const DATABASE: &str = "Imperator.db";
const HOST_KEY: &str = r"Keys\ssh_host_ed25519_key";
const SYSOP_LEVEL: u16 = 100;
const DIRECTORIES: &[&str] = &[
    "Misc",
    "Hlp",
    "Lang",
    "M",
    "Rip",
    "Menus",
    "Temp",
    "IPC",
    "Stage",
    "Olr",
    "Msg",
    "MsgText",
    "File",
    "File/Uploads",
];
const CONTROL_FILES: &[(&str, &str)] = &[
    ("M/impv4.mh", imp_mex::V4_HEADER),
    ("access.ctl", include_str!("templates/access.ctl")),
    ("msgarea.ctl", include_str!("templates/msgarea.ctl")),
    ("filearea.ctl", include_str!("templates/filearea.ctl")),
    ("menus.ctl", include_str!("templates/menus.ctl")),
    ("language.ctl", include_str!("templates/language.ctl")),
    ("protocol.ctl", include_str!("templates/protocol.ctl")),
];

#[derive(Args)]
#[expect(clippy::struct_excessive_bools, reason = "independent clap switches")]
pub(crate) struct Init {
    /// System directory (defaults to --system, or data).
    #[arg(conflicts_with = "upgrade")]
    directory: Option<PathBuf>,
    /// Explicitly upgrade an existing v3 system directory.
    #[arg(long, value_name = "DIRECTORY")]
    upgrade: Option<PathBuf>,
    /// Preview the configuration and run the importer without changing the system.
    #[arg(long, requires = "upgrade")]
    dry_run: bool,
    /// Map an additional DOS prefix to a native path during upgrade. Repeat as needed.
    #[arg(long, requires = "upgrade", num_args = 2, value_names = ["DOS_PREFIX", "NATIVE_PATH"])]
    path_remap: Vec<String>,
    /// Use flags and defaults instead of prompting.
    #[arg(long)]
    non_interactive: bool,
    /// Initialize a native package without an initial login password.
    #[arg(long, hide = true, requires = "non_interactive",
        conflicts_with_all = ["upgrade", "password_stdin", "sysop_password"])]
    package: bool,
    /// Name displayed to callers.
    #[arg(long, conflicts_with = "upgrade")]
    name: Option<String>,
    /// Sysop account name.
    #[arg(long, conflicts_with = "upgrade")]
    sysop: Option<String>,
    /// Sysop password; prefer --password-stdin to keep it out of process arguments.
    #[arg(long, conflicts_with_all = ["password_stdin", "upgrade"])]
    sysop_password: Option<String>,
    /// Read one line from standard input for the sysop password.
    #[arg(long, conflicts_with = "upgrade")]
    password_stdin: bool,
    /// Maximum number of simultaneous callers (default 32).
    #[arg(long, conflicts_with = "upgrade", value_parser = clap::value_parser!(u16).range(1..))]
    nodes: Option<u16>,
    #[command(flatten)]
    listeners: Listeners,
}

#[derive(Args)]
struct Listeners {
    /// Telnet IP:port or off (default 127.0.0.1:2323).
    #[arg(long)]
    telnet: Option<String>,
    /// RLogin IP:port or off (default 127.0.0.1:5130).
    #[arg(long)]
    rlogin: Option<String>,
    /// SSH IP:port or off (default 127.0.0.1:2222).
    #[arg(long)]
    ssh: Option<String>,
}

impl Listeners {
    fn directives(self, interactive: bool) -> Result<String> {
        let mut lines = String::new();
        let mut enabled = false;
        for (transport, value, default) in [
            ("Telnet", self.telnet, "127.0.0.1:2323"),
            ("RLogin", self.rlogin, "127.0.0.1:5130"),
            ("SSH", self.ssh, "127.0.0.1:2222"),
        ] {
            let value = answer(
                value,
                interactive,
                &format!("{transport} IP:port or off"),
                default,
            )?;
            if value.eq_ignore_ascii_case("off") {
                writeln!(lines, "Listen {transport} off")?;
            } else {
                let address: SocketAddr = value
                    .parse()
                    .with_context(|| format!("{transport} requires an IP:port or off"))?;
                writeln!(lines, "Listen {transport} {address}")?;
                enabled = true;
                if transport == "SSH" {
                    writeln!(lines, "SSH HostKey {HOST_KEY}")?;
                    writeln!(lines, "SSH Guest new")?;
                }
            }
        }
        ensure!(enabled, "enable at least one listener");
        Ok(lines)
    }
}

pub(crate) fn run(system: &Path, options: Init) -> Result<()> {
    if let Some(directory) = options.upgrade {
        return upgrade::run(
            &directory,
            options.dry_run,
            options.listeners,
            &options.path_remap,
        );
    }
    let directory = options.directory.as_deref().unwrap_or(system);
    let allow_nonempty = options.directory.is_none()
        && (system == Path::new(imp_core::DEFAULT_SYSTEM_DIRECTORY) || system == Path::new("."));
    if keep_existing(directory, options.package, allow_nonempty)? {
        println!("Keeping the existing system in {}", directory.display());
        return Ok(());
    }
    if allow_nonempty && directory.try_exists()? {
        check_install_paths(directory)?;
    }

    let interactive = !options.non_interactive;
    ensure!(
        !interactive || io::stdin().is_terminal(),
        "use --non-interactive when standard input is not a terminal"
    );
    let name = answer(options.name, interactive, "BBS name", "Imperator")?;
    let sysop = answer(options.sysop, interactive, "Sysop name", "Sysop")?;
    let quoted_name = config_value(&name)?;
    let quoted_sysop = config_value(&sysop)?;
    let nodes = answer(
        options.nodes.map(|n| n.to_string()),
        interactive,
        "Nodes",
        "32",
    )?
    .parse::<u16>()
    .context("nodes must be a number from 1 to 65535")?;
    ensure!(nodes != 0, "nodes must be greater than zero");
    let listeners = options.listeners.directives(interactive)?;
    let hash = if options.package {
        package_password()?
    } else {
        PasswordHash::hash(&password(
            options.sysop_password,
            options.password_stdin,
            interactive,
        )?)?
    };
    let mut user = User::new(sysop, hash, jiff::ZonedDateTime::now().datetime());
    user.priv_level = SYSOP_LEVEL;
    user.permanent = true;

    let config = format!(
        include_str!("templates/max.ctl"),
        name = quoted_name,
        sysop = quoted_sysop,
        nodes = nodes,
        listeners = listeners.trim_end().replace('\n', "\n    "),
        database = DATABASE,
    );
    fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    for subdir in DIRECTORIES {
        let path = directory.join(subdir);
        if allow_nonempty {
            fs::create_dir_all(&path)
        } else {
            fs::create_dir(&path)
        }
        .with_context(|| format!("cannot create {}", path.display()))?;
    }
    language_content::install(directory)?;
    display_content::install(directory)?;
    for &(file, text) in CONTROL_FILES {
        write_new(&directory.join(file), text.as_bytes())?;
    }
    let mex_directory = directory.join("M");
    let source = mex_directory.join("Class.mex");
    write_new(&source, include_bytes!("content/M/Class.mex"))?;
    let image = compiler::compile(&source, &mex_directory, compiler::Options::default())
        .with_context(|| format!("could not compile default MEX script {}", source.display()))?;
    write_new(&source.with_extension("vm"), &image)?;
    let database = directory.join(DATABASE);
    write_new(&database, b"")?;
    let db = Database::open(database)?;
    db.write(|tx| {
        users::insert(tx, &user)?;
        imp_store::messages::create_area(tx, "GENERAL")?;
        imp_store::messages::create_area(tx, "SYSOP")?;
        imp_store::files::create_area(tx, "UPLOADS")?;
        Ok(())
    })?;
    write_new(
        &directory.join("max.ctl"),
        format!("\u{feff}{config}").as_bytes(),
    )?;
    println!("Installed Imperator in {}", directory.display());
    Ok(())
}

fn keep_existing(directory: &Path, packaged: bool, allow_nonempty: bool) -> Result<bool> {
    let mut entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot list {}", directory.display()));
        }
    };
    if let Some(entry) = upgrade::legacy_entry(directory)? {
        if packaged
            && entry
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("max.ctl"))
            && directory.join(DATABASE).is_file()
        {
            return Ok(true);
        }
        bail!(
            "{} contains an existing system (max.ctl or max.prm); no files were changed.\n\
             Choose a new or empty directory for a fresh install, or use \
             `impctl init --upgrade <directory> --dry-run` to preview a v3 upgrade.",
            directory.display()
        );
    }
    ensure!(
        allow_nonempty || entries.next().transpose()?.is_none(),
        "{} is not empty; choose a new or empty directory",
        directory.display()
    );
    Ok(false)
}

fn check_install_paths(directory: &Path) -> Result<()> {
    let paths = SysPath::new(directory)?;
    for subdir in DIRECTORIES {
        let path = paths.resolve(subdir)?;
        match fs::symlink_metadata(&path) {
            Ok(metadata) => ensure!(
                metadata.is_dir() && path == paths.system_root().join(subdir),
                "installation directory conflicts with existing path: {}",
                path.display()
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
            }
        }
    }
    let files = CONTROL_FILES
        .iter()
        .map(|(name, _)| PathBuf::from(name))
        .chain(display_content::output_paths())
        .chain([
            PathBuf::from(language_content::ENGLISH_PATH),
            PathBuf::from("M/Class.mex"),
            PathBuf::from("M/Class.vm"),
            PathBuf::from(DATABASE),
            PathBuf::from("max.ctl"),
        ]);
    for file in files {
        let name = file.to_str().context("invalid installation path")?;
        let path = paths.resolve(name)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => bail!("installation file already exists: {}", path.display()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
            }
        }
    }
    Ok(())
}

fn package_password() -> Result<PasswordHash> {
    use rand::{TryRng, rngs::SysRng};

    // Discard the random password; the operator sets one locally after installation.
    let mut secret = [0u8; 32];
    SysRng.try_fill_bytes(&mut secret)?;
    Ok(PasswordHash::hash(&format!("{secret:02x?}"))?)
}

pub(crate) fn set_password(system: &Path, user: &str, password_stdin: bool) -> Result<()> {
    let db = super::system_database(system)?;
    let hash = PasswordHash::hash(&password(None, password_stdin, !password_stdin)?)?;
    db.write(|tx| {
        let user = users::find_by_name(tx, user)?
            .filter(|user| !user.is_deleted())
            .ok_or(imp_store::Error::NotFound("active BBS account"))?;
        users::set_password(tx, user.id, &hash, jiff::ZonedDateTime::now().datetime())
    })?;
    println!("Updated the password for {user}.");
    Ok(())
}

fn write_new(path: &Path, contents: &[u8]) -> Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(contents))
        .with_context(|| format!("cannot create {}", path.display()))
}

fn config_value(value: &str) -> Result<String> {
    ensure!(
        !value.trim().is_empty() && !value.contains('"') && !value.chars().any(char::is_control),
        "configuration values cannot be blank or contain quotes or control characters"
    );
    Ok(format!("\"{value}\""))
}

fn answer(value: Option<String>, interactive: bool, prompt: &str, default: &str) -> Result<String> {
    if let Some(value) = value {
        return Ok(value);
    }
    if !interactive {
        return Ok(default.to_owned());
    }
    eprint!("{prompt} [{default}]: ");
    io::stderr().flush()?;
    let line = read_line()?;
    let line = line.trim();
    Ok(if line.is_empty() { default } else { line }.to_owned())
}

fn read_line() -> Result<String> {
    let mut line = String::new();
    ensure!(
        io::stdin().read_line(&mut line)? != 0,
        "unexpected end of input"
    );
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    Ok(line)
}

fn password(value: Option<String>, from_stdin: bool, interactive: bool) -> Result<String> {
    let password = if let Some(value) = value {
        value
    } else if from_stdin {
        read_line()?
    } else if interactive {
        let first = rpassword::prompt_password("Sysop password: ")?;
        let confirmation = rpassword::prompt_password("Confirm sysop password: ")?;
        ensure!(first == confirmation, "passwords do not match");
        first
    } else {
        bail!("provide --password-stdin or --sysop-password for non-interactive setup");
    };
    ensure!(!password.is_empty(), "the sysop password must not be empty");
    Ok(password)
}
