# ADR-0010: Fresh installation is the default; upgrading from Maximus is optional

- Status: Accepted
- Date: 2026-12-12

## Context

The first plan assumed every sysop starts from a Maximus system and upgrades it in place. Most new users will not have one. The Maximus sample configuration, display files, menus, and language file are GPL, so Imperator cannot ship them (ADR-0005).

## Decision

`impctl init` creates a fresh system by default, and the installers do the same. The content it installs (control files, menus, screens, help files, and an English language file) is written from scratch and licensed MIT. It keeps the Maximus directory layout, file formats, and string symbol names, so a fresh system and an upgraded one are configured the same way and Maximus content still drops in. When init finds a Maximus system, it never overwrites it and offers the upgrade path instead: add the Imperator keywords to `max.ctl` and run the importer (ADR-0003).

Native packages keep the board separate from package-owned executables.
They register but do not start the service, and they neither provision a
known default credential nor store a bootstrap password. The operator sets
the first password locally. Removing a package never removes a board.

## Consequences

The default content is real work, delivered as each engine arrives: the skeleton and accounts in M3-E04, language and screens in M4-E03, and menus and areas in M5-E03. The COMPAT requirements still apply, both to upgrades and to the formats a fresh system uses. The importer stays fully supported but is no longer on every sysop's path.
