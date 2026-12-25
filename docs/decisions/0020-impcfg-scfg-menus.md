# ADR-0020: Edit configuration through SCFG-style menus

Status: Accepted

## Context

The first `impcfg` editors listed each control-file line as a row and edited
it as free text. Sysops still needed to know the control-file syntax and
which file held each setting. Synchronet's SCFG shows that a BBS's
configuration is easier to work with when it is organized by task, with
named settings and pick lists rather than file contents.

[ADR-0018](0018-impcfg-source-saves.md) defines how changes are validated
and published, and requires a confirmation for each source.

## Decision

`impcfg` presents nested pop-up menus organized by sysop task, not by file:
system, nodes and sessions, servers and security, users and access, message
areas and options, mail networks, file areas and options, doors and
external programs, events, and display, language and menus. Each item names
one setting and shows its current value. Its editor checks the setting's
type: text, number range, yes/no, choice, flags, path, access class,
duration, network address, or a masked secret. Repeated entries such as
areas, access classes, doors, and links are edited in lists with add, copy,
paste, and delete. Navigation follows SCFG conventions: arrows and paging,
Enter to open, Esc to go back, first-letter hotkeys, and F1 help for every
item. The display keeps the monochrome theme used by `impcon`, with
accents only for highlights and hotkeys.

Settings map to the existing sources through a typed model. Each setting
reads its value from the parsed configuration. Writing it produces the
smallest edit to the source text that holds the setting: changing its
arguments, inserting the directive in the right section or block, or
removing it. Edits continue through ADR-0018's pipeline. A section's
staged edits can span several files and SQLite. They are validated
together, including reference checks.

When the operator leaves a changed section or exits, `impcfg` asks once:
"Save changes?" This replaces ADR-0018's confirmation for each source. If
validation reports errors, it lists the affected settings and refuses to
save. Otherwise it publishes each changed source as ADR-0018 describes, and
reports what was saved, what failed, and whether `impd` must be restarted.

There is no raw-line editor. Directives without a menu item are kept on
disk byte for byte.

## Consequences

Each supported setting needs a typed definition and help text, and new
configuration keywords must be added to the menus. A coverage check
compares the menu tree with the configuration reference.

A single prompt can publish several sources. Sources are still published
independently with no cross-source rollback, so the result report must
make a partial save clear.

Sysops who need an unsupported directive edit the file directly. `impcfg`
then shows the change through the normal conflict and validation checks.
