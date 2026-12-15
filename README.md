# Maximus v4

[![CI](https://github.com/mikehodgson/maximus4/actions/workflows/ci.yml/badge.svg)](https://github.com/mikehodgson/maximus4/actions/workflows/ci.yml)

A from-scratch Rust re-creation of the **Maximus BBS** (v3.02), targeting 64-bit
Windows and Linux. Callers connect over **Telnet, RLogin, and SSH**, not
physical modems or FOSSIL drivers. M10 plans DOSBox support for 16-bit doors
that expect a serial port or FOSSIL driver inside DOS.

A **fresh installation** is the default. `maxctl init` creates a runnable
system with original menus, screens, language files, and starter areas
in the familiar v3 layout.

**Upgrading from v3** is an option. A sysop points v4 at an existing v3 system
directory, keeps their `.CTL` configuration, display files, menus, language
files, and MEX scripts, and runs a one-time importer. The importer moves users,
message areas, file areas, and statistics into v4's SQLite database.

Callers get TTY, ANSI, AVATAR, and **RIPscrip** graphics, plus **256-colour and
24-bit ANSI colour** and modern terminal extensions where the terminal supports
them.

> Status: callers can register, sign in, use the starter menus, and leave
> private comments. General message reading and posting and file transfers
> are still on the [roadmap](docs/roadmap.md).

## Try the current server

```text
maxctl init my-bbs
maxd --system my-bbs
```

Setup creates the directory, original starter configuration, database, and
sysop account. For scripted setup see [configuration](docs/configuration.md#create-a-system).
If you already run Maximus v3, see the [guided upgrade](docs/migration-guide.md#guided-upgrade-with-maxctl-init)
instead.

## Documents

| Document | Purpose |
|---|---|
| [AGENTS.md](AGENTS.md) | Rules and workflow for AI agents and contributors |
| [docs/requirements.md](docs/requirements.md) | Functional and non-functional requirements (`REQ-*` IDs) |
| [docs/architecture.md](docs/architecture.md) | Crate layout, runtime model, storage, and key flows |
| [docs/compatibility.md](docs/compatibility.md) | Every v3 artefact and how v4 treats it |
| [docs/terminal.md](docs/terminal.md) | The terminal layer: video modes, colour, paging, capabilities, RIP, and extensions |
| [docs/network.md](docs/network.md) | Network transports: Telnet, RLogin, SSH, nodes, bans, and `maxd` |
| [docs/admin-protocol.md](docs/admin-protocol.md) | Local admin endpoint, protocol framing, permissions, and `maxctl` commands |
| [docs/migration-guide.md](docs/migration-guide.md) | Optional: guided upgrade with `maxctl init --upgrade` or manual import with `max-import` |
| [docs/decisions/](docs/decisions/) | Architecture decision records (ADRs) |
| [docs/v3-reference/](docs/v3-reference/) | Notes on v3 formats and behaviour, verified against fixtures |
| [docs/roadmap.md](docs/roadmap.md) | Milestones, epics, and stories (generated from `roadmap/*.toml` by `scripts/sync_issues.py`) |

## Layout

```text
v4/
  crates/          Rust workspace members (see docs/architecture.md)
  docs/            Requirements, architecture, ADRs, v3 reference notes
  roadmap/         Milestones/epics/stories (source of the GitHub issues)
  scripts/         Tooling (roadmap -> GitHub issues sync)
  tests/fixtures/  v3 sample systems and golden files
```

The original v3 source lives beside this repository in `../v3`. It is a
read-only reference; see the clean-room rule in [AGENTS.md](AGENTS.md).

## License

MIT; see [LICENSE](LICENSE).
