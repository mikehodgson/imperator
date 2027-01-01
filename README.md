# Imperator

[![CI](https://github.com/mikehodgson/imperator/actions/workflows/ci.yml/badge.svg)](https://github.com/mikehodgson/imperator/actions/workflows/ci.yml)

A from-scratch Rust re-implementation of Maximus BBS 3.02, targeting 64-bit
Windows and Linux under the new product name Imperator. Callers connect over
**Telnet, RLogin, and SSH**, not physical modems or host FOSSIL drivers.
[16-bit DOS doors](docs/dosbox-doors.md) can use a virtual COM port or a guest
FOSSIL driver under DOSBox-X.

A **fresh installation** is the default. `impctl init` creates a runnable
system with original menus, MECCA screens and help, RIP art, English language
source, MEX source and compiled scripts, and starter areas in the familiar
Maximus layout. These defaults are bundled in `impctl` and require no Maximus files.
Follow the [fresh installation guide](docs/installation-guide.md) for a
package or archive walkthrough.

**Upgrading from Maximus 3.02** is an option. A sysop points Imperator at an existing Maximus system
directory, keeps their `.CTL` configuration, display files, menus, language
files, and MEX scripts, and runs a one-time importer. The importer moves users,
message areas, file areas, and statistics into Imperator's SQLite database.

Callers get TTY, ANSI, AVATAR, and **RIPscrip** graphics, plus **256-colour and
24-bit ANSI colour** and modern terminal extensions where the terminal supports
them.

> Status: the starter system supports registration, sign-in, local messages,
> file transfers, and chat. See the [roadmap](docs/roadmap.md) for the remaining
> Maximus compatibility and platform installer work.

## Try the current server

```text
impctl init
impd
```

Setup creates the directory, original starter configuration, database, and
sysop account in `data`, relative to the current directory. Use `--system` to
select another system; existing files are not overwritten. For scripted setup see
[configuration](docs/configuration.md#create-a-system).
If you already run Maximus 3.02, see the [migration guide](docs/migration-guide.md)
for the guided upgrade, manual import, and cut-over checks.

### Configure an installed system

The packages include `impcfg`, an offline keyboard-driven editor. Back up
the board and database first. For a native installation, stop the service and
launch the editor in an interactive terminal with access to the board:

```powershell
# Windows: elevated PowerShell
Stop-Service Imperator
$bin = Join-Path $env:ProgramFiles Imperator
& "$bin\impcfg.exe" --system "$bin\Board"
```

```sh
# Linux
sudo systemctl stop imperator.service
sudo -u imperator /usr/bin/impcfg --system /var/lib/imperator
```

For an archive, run its `impcfg` executable instead and specify your board
directory or entry `.ctl` file with `--system` (default: `data` in the
current directory). From source, use `cargo run -p impcfg -- --system data`.
The editor does not require the daemon. Stop it and close other database clients
before editing FTN links or subscriptions.

Use arrows and Enter to navigate, Esc to go back, and F1 for help. In a text
field Ctrl+U clears the value. For example:

1. Open **System**, change **BBS name**, then Esc and choose **Yes** to save.
2. Open **Mail Networks** and add your assigned local FTN address under
   **Addresses**. Under **Squish configuration**, use Ins to enter `Address`,
   `NetFile` and `Outbound` statements for your site; provision the inbound
   and outbound directories with board-owner access. Add FTN links and, if
   used, echo subscriptions and AreaFix policy for your network.
3. In the same menu set **Binkp Squish file** and **Binkp listener** (or `off`).
   Under **Binkp peers**, Ins adds an address and `host:port` (or `-` for
   inbound-only); select the peer and press **p** to set its separate session
   password. A new peer is unsecured until a password is set. Use real
   addresses, paths and credentials supplied for your network.
4. Return to the top-level menu. The save prompt offers **Yes** (save),
   **No** (discard) and **Cancel** (continue editing). Open **Configuration
   Check** to review errors and warnings; correct errors before saving.

The editor validates changes and checks binkp spool routes before saving.
It reports the private backup directory for each replaced file; keep backups
restricted because they may contain credentials. If a save fails, read the
error and list of files already saved: multi-file saves are not atomic. Fix
permissions or other reported problems and retry. If another editor changed a
source, reopen the system and review its current contents first. To undo a
completed save, stop the daemon, check for intervening edits, and restore the
reported backup to its original path. SQLite changes are a separate transaction.

Start or restart the service after saving control-file changes:
`Start-Service Imperator` on Windows or `sudo systemctl start imperator.service`
on Linux. If it was left running, use `Restart-Service Imperator` or
`sudo systemctl restart imperator.service`. `impctl reload` only records a
request; it does not apply the configuration. Saved FTN links and subscriptions
in SQLite do not require a restart. The existing CLI remains available, for
example `impctl --system <board> config check` and `impctl --system <board>
area-fix list`; use the installed executable path and board-owner permissions.
See [editing offline](docs/configuration.md#edit-configuration-offline) for
the full reference.

## Build and check a distribution archive

Build the native binaries, then package them with Python 3. Use a static
MSVC runtime for the Windows archive so installation requires no separate
Visual C++ redistributable.

```powershell
# Windows
cargo build --locked --release -p impctl -p impd -p imp-import -p imp-tools -p impcon -p impcfg `
    --target x86_64-pc-windows-msvc `
    --config 'target.x86_64-pc-windows-msvc.rustflags = ["-C", "target-feature=+crt-static"]'
python scripts\package_release.py target\x86_64-pc-windows-msvc\release target\dist\imperator-windows.zip
```

```sh
# Linux
cargo build --locked --release -p impctl -p impd -p imp-import -p imp-tools -p impcon -p impcfg
python3 scripts/package_release.py target/release target/dist/imperator-linux.tar.gz
```

The packager extracts the archive into a temporary directory, runs the
packaged `impctl init` and checks the result, rebuilds an installed MECCA
screen and MEX script with `imp-tools`, and starts and stops the packaged
server. It writes the named archive only after those checks pass. To use it,
extract the archive and run `impctl init` with a separate system directory.
The archives do not include test fixtures, Maximus files, or a pre-created board.
The first Imperator release will use the `v1.0.0` tag. Release tags run the
test suite and archive smoke test on Windows x64 (MSVC) and Linux x86-64 (GNU
and musl). Once all builds pass, the release workflow publishes the archives
and a `SHA256SUMS` manifest. For a rehearsal, push a `dry-run-v1.0.0-<suffix>`
tag instead: the same builds produce
downloadable Actions artifacts and checksums without publishing a release.

## Install a native package

Install the matching MSI, DEB, or RPM from the release. Each creates a new board
with the same defaults as `impctl init` and registers, but does not start, its
service. There is no default Sysop password. Set one before starting the service:

**Windows (elevated PowerShell):**

```powershell
$imperator = Join-Path $env:ProgramFiles Imperator
& "$imperator\impctl.exe" --system "$imperator\Board" set-password Sysop
Start-Service Imperator
```

**Linux (systemd):**

```sh
sudo -u imperator /usr/bin/impctl --system /var/lib/imperator set-password Sysop
sudo systemctl enable --now imperator.service
```

Connect locally over Telnet on port 2323 or SSH on port 2222. The installers
preserve the board and its database on removal. If the destination contains a
Maximus board, the installer stops without changing it and directs you to the archive
tools for an explicit upgrade preview. See [configuration](docs/configuration.md)
for service and migration details.

## Documents

| Document | Purpose |
|---|---|
| [AGENTS.md](AGENTS.md) | Rules and workflow for AI agents and contributors |
| [docs/requirements.md](docs/requirements.md) | Functional and non-functional requirements (`REQ-*` IDs) |
| [docs/architecture.md](docs/architecture.md) | Crate layout, runtime model, storage, and key flows |
| [docs/compatibility.md](docs/compatibility.md) | Every Maximus artefact and how Imperator treats it |
| [docs/terminal.md](docs/terminal.md) | The terminal layer: video modes, colour, paging, capabilities, RIP, and extensions |
| [docs/network.md](docs/network.md) | Network transports: Telnet, RLogin, SSH, nodes, bans, and `impd` |
| [docs/installation-guide.md](docs/installation-guide.md) | Fresh installation, first sign-in, and customization |
| [docs/dosbox-doors.md](docs/dosbox-doors.md) | Install and troubleshoot DOSBox-X doors using virtual COM or FOSSIL |
| [docs/admin-protocol.md](docs/admin-protocol.md) | Local admin endpoint, protocol framing, permissions, and `impctl` commands |
| [docs/migration-guide.md](docs/migration-guide.md) | Optional: guided upgrade with `impctl init --upgrade` or manual import with `imp-import` |
| [docs/decisions/](docs/decisions/) | Architecture decision records (ADRs) |
| [docs/v3-reference/](docs/v3-reference/) | Notes on Maximus formats and behaviour, verified against fixtures |
| [docs/roadmap.md](docs/roadmap.md) | Milestones, epics, and stories (generated from `roadmap/*.toml` by `scripts/sync_issues.py`) |

## Layout

```text
imperator/
  crates/          Rust workspace members (see docs/architecture.md)
  docs/            Requirements, architecture, ADRs, Maximus reference notes
  roadmap/         Milestones/epics/stories (source of the GitHub issues)
  scripts/         Tooling (roadmap -> GitHub issues sync)
  tests/fixtures/  Maximus sample systems and golden files
```

## License

MIT; see [LICENSE](LICENSE).
