# Maximus v4

[![CI](https://github.com/mikehodgson/maximus4/actions/workflows/ci.yml/badge.svg)](https://github.com/mikehodgson/maximus4/actions/workflows/ci.yml)

A from-scratch Rust re-creation of the **Maximus BBS** (v3.02), targeting 64-bit
Windows and Linux. Callers connect over **Telnet, RLogin, and SSH**. Modems and
FOSSIL drivers are not supported.

A **fresh installation** is the default. `maxctl init` (or the Windows installer
and the Linux packages) creates a working system with v4's own configuration,
menus, screens, and language file, in the familiar v3 layout and formats.

**Upgrading from v3** is an option. A sysop points v4 at an existing v3 system
directory, keeps their `.CTL` configuration, display files, menus, language
files, and MEX scripts, and runs a one-time importer. The importer moves users,
message areas, file areas, and statistics into v4's SQLite database.

Callers get TTY, ANSI, AVATAR, and **RIPscrip** graphics, plus **256-colour and
24-bit ANSI colour** and modern terminal extensions where the terminal supports
them.

> Status: planning. See [docs/roadmap.md](docs/roadmap.md) and the GitHub
> issues for the work breakdown.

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
| [docs/migration-guide.md](docs/migration-guide.md) | Optional: upgrading a v3 system to v4 with `max-import` (draft) |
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
