# Migrating from Maximus 3.02 to Imperator

Upgrading is optional. A new BBS starts with a fresh Imperator installation (`impctl init`,
or the installer). Imperator is a separate product, not a new version of Maximus. The
Maximus 3.02 system directory, data, and compatibility filenames remain usable.
The product and its tools use the Imperator name and `imp` short form: for
example, `impd` runs the server, `impctl` administers it, and `imp-import`
imports Maximus data. These new tool names do not require renaming the existing
Maximus files or directories.

Imperator runs from your existing Maximus system directory. It reads your `.CTL` control
files, menus, language files, and display files where they are, in their Maximus formats.
Your binary data (users, message bases, file listings, and caller statistics) is imported
once into a single SQLite database. The importer only **reads** Maximus files; it never
changes them.

What is read live and what is imported is listed artifact by artifact in the
[compatibility matrix](compatibility.md). Review its unsupported and not-yet-imported
items before cut-over, particularly legacy local file attachments.

The examples use `C:\Max` as the system directory. Substitute the actual directory in
every command; on Linux, use its native path (for example `/opt/max`). Run the tools on
the machine hosting the copy, with permission to read the board and write its database.
Keep Maximus and all other writers stopped until the cut-over or rollback is complete.

## 1. Stop Maximus and back up

1. Stop every Maximus node, plus any tosser, scanner, mailer, or other utility that
   writes to the message bases or file areas. Squish locks its bases while it writes,
   and a base being written during the import may be read half-updated.
2. Back up the whole system directory, including message-base and file-area directories
   that live outside it, door data, mail configuration and spools. Secure the backup:
   it can contain passwords and personal data. Verify that it can be restored.
3. If moving machines, copy the complete system and external data to the new host.
   Keep the original backup separate and work on the copy.

DOS paths in the control files (`C:\Max\Msg\Muffin`) are resolved through `Path System`
and `Path Remap`; see [configuration](configuration.md). Lookups are case-insensitive
on Linux. The importer can read existing paths outside the system tree, but the
server's confined resolver may reject them: remaps do not by themselves authorize
paths outside configured roots. Verify external paths in the running server as well
as in the import report.

## 2. Choose an upgrade path

Use the guided upgrade unless you need a custom database location or want to manage
the configuration and import separately. Both paths need `max.ctl` and its included
source files; `max.prm` alone is not enough. Restore the sources from backup if needed.
Without explicit `--upgrade`, setup refuses to modify a directory containing `max.ctl`
or `max.prm`.

## Guided upgrade with `impctl init`

```text
impctl init --upgrade C:\Max --dry-run
impctl init --upgrade C:\Max
```

The preview validates the proposed control file and runs the import into a temporary
database outside the system directory. It prints the proposed settings and the import
report without modifying the Maximus tree. Resolve errors and review warnings and skipped
items before proceeding. A real upgrade saves a byte-for-byte `max.ctl.v3.bak`, adds
Imperator settings at the end of `max.ctl`, and publishes the verified `Imperator.db`.
All other Maximus files remain unchanged. Setup refuses to overwrite
an existing backup or database; use the manual workflow below if you already have
a custom `Path Database`.

The guided defaults enable Telnet, RLogin, and SSH on loopback only; SSH also enables
the `new` guest name. Pass `--telnet`, `--rlogin`, and `--ssh` with an `IP:port` or
`off` to change them; use the same flags in the preview and in the real upgrade. At
least one listener must remain enabled. Setup maps an unmapped DOS `Path System` to
the current system directory. Repeat `--path-remap <DOS-prefix> <native-path>` for
other legacy directories, quoting arguments in your shell as needed. Review the report
again after the real upgrade, then continue with [configuration](#3-configure-imperator).

## Manual upgrade with `imp-import`

First add or adjust the Imperator settings and path remaps described in
[step 3](#3-configure-imperator). Unlike the guided path, manual import does not add
them for you. In particular, add remaps for moved message and file areas **before**
checking or importing, and set `Path Database` to the intended destination. Then run:

```text
impctl config check C:\Max
imp-import C:\Max --dry-run
imp-import C:\Max --report import-report.json
```

The check reads the control files without writing data. Fix errors and review warnings
and ignored features. It parses area definitions but does not check every area's files
on disk. The dry run imports into a temporary database and discards it; review its
area counts, warnings and skips before the real import. The JSON report may contain
sensitive information: keep it in a protected location outside any public file area.

| Option | Meaning |
|---|---|
| `<system>` | The Maximus system directory, or its `max.ctl`. Defaults to `data` in the current directory. |
| `--db <file>` | Where to create the Imperator database. Default: `Path Database` from `max.ctl`, or `Imperator.db` in the system directory. |
| `--dry-run` | Import into a temporary database and discard it. |
| `--report <file>` | Also write the report as JSON. |
| `--force` | Replace an existing Imperator database. Without it, the importer refuses to overwrite one. |

The importer builds the new database as `<db>.importing` and renames it into place only
when every step has finished, so an interrupted import never leaves a half-written
database. It refuses to write to a path that looks like a Maximus data or control file.
If `--db` is used, set `Path Database` to the same location before starting the server:
the CLI path is relative to the current directory, while the configured path is resolved
through the system's path rules.

The import runs these steps in order:

1. **users**: `USER.BBS` (named by `File Password`). `USER.IDX` is only checked; Imperator keeps
   its own index.
2. **messages**: every area in `msgarea.ctl`, Squish or `*.MSG`, with the users'
   last-read pointers.
3. **files**: every area in `filearea.ctl`: `FILES.BBS` merged with the `FILES.DAT`
   index (download counts, uploaders, dates).
4. **callers**: `CALLERS.BBS` (named by `File Callers`), and `BBSTATnn.BBS` per node.
5. **verify**: the invariant check below.

## Read the import report

The report lists each step's counts, then every **warning** (imported, but something needed
attention) and every **skipped** item (not imported). For example:

```text
Users: 2 read, 2 imported (0 deleted, 0 renamed), 0 skipped

Message areas: 4
  1                squish 1/1 messages, high water 0, 0 last-read pointers
  MUF              squish 2/2 messages, high water 0, 1 last-read pointers
...
Callers: 4 read, 4 imported, 0 skipped
  node 1   4 callers, 5 messages written, last user Cora Bradley

Warnings: 1
  [files] 3: no FILES.BBS; the area was created empty
```

Things to look for:

- **Users.** Deleted Maximus users are imported as deleted, so their names stay reserved. Names
  and aliases must be unique in Imperator: a user whose name is already taken is imported as
  `Name (v3 #n)`, and an alias that clashes with another user's name or alias is dropped.
  Both are reported, and you can rename them in Imperator. Imported plaintext passwords are
  hashed immediately and must be entered with the case stored in Maximus. Imported MD5
  passwords accept ASCII case variations until the first successful login, after which
  the password is case-sensitive and must match the case entered on that login.
  Accounts created or upgraded by earlier Imperator versions must enter their password with
  ASCII letters lowercased and then change it. If that is not possible, stop the service
  and reset the password with `impctl --system <board> set-password <user>`; the command
  prompts without echoing. Earlier hashes have no marker that permits automatic migration.
- **Message areas.** Each area shows `imported/source` messages. Messages keep their Squish
  UMSGIDs (or `*.MSG` numbers) as ids, so reply chains, last-read pointers, and the echomail
  high-water mark carry over. Out-of-order ids are renumbered and reported. An area
  configured as Squish but holding `*.MSG` files (or the reverse) is imported from what is
  on disk, with a warning. An area with no base on disk is created empty.
- **File areas.** `source` says where the listing came from (`files.bbs+files.dat`,
  `files.bbs`, `files.dat`, or `none`). A listing entry whose file is not on disk is
  imported but marked offline, and is listed under `missing on disk`. If `FILES.DAT` no
  longer matches `FILES.BBS` (the listing was edited after FB last ran), records are matched
  by name and a warning suggests running FB. If only `FILES.DAT` exists, the listing is
  rebuilt from it.
- **Callers.** Each node's statistics come from its `BBSTATnn.BBS`. A `LASTUSnn.BBS` that
  disagrees with them is reported.
- **Invariant check.** If the report ends with `Invariant check FAILED`, the database does
  not agree with the report: counts differ, a link points at a message the area never had,
  or SQLite's own integrity or foreign-key check failed. `imp-import` exits with a non-zero
  status in this case. Keep the report and the Maximus backup, and do not start Imperator on that
  database. Please report it as a bug.

## 3. Configure Imperator

After a guided upgrade, review the appended settings; do not add duplicate listener
lines. For a manual upgrade, add settings to `System Section` in `max.ctl`. This
example confines connections to the local machine while testing and maps the old
system root on Linux:

```text
Listen Telnet 127.0.0.1:2323
Listen RLogin off
Listen SSH 127.0.0.1:2222
SSH HostKey Keys\ssh_host_ed25519_key
Path Remap C:\Max\ /opt/max
Path Database Imperator.db
```

Replace `/opt/max` with the actual board directory and add remaps for other moved
paths. An enabled SSH listener requires `SSH HostKey`; Imperator generates a missing
key at that path. Protect existing keys and restrict listeners and firewall access
before exposing the system. For listener defaults, guest login, remap confinement,
and other `max.ctl` options, see [configuration](configuration.md#imperator-additions-to-maxctl)
and [network security](network.md).

### Displays and menus

Keep the Maximus directory layout or update `Path Misc`, `Uses` display references,
area paths, and remaps to the new locations. Check that the selected compiled `.bbs`,
`.gbs` or `.rbs` displays and MEX `.vm` files exist; source `.mec` and `.mex` files can
be rebuilt with `imp-tools mecca` and `imp-tools mex`. Imperator reads `menus.ctl`
and language sources directly, not SILT's compiled `.mnu` menus. Review menu entries
and `MenuPath` references, especially external programs, against the
[compatibility matrix](compatibility.md) and [display lookup](v3-reference/mecca.md#display-lookup).
Test your own screens rather than assuming a fresh-install menu replaces them.

### Doors and scheduled events

Review each external menu command. Native programs can use a `Door Profile` and an
`Xtern_Run @profile` menu entry; DOS doors need a configured DOSBox-X profile rather
than a direct DOS executable. Choose the correct drop-file format, persistent game
directory, and only the caller information the door needs. Follow the
[native door configuration](configuration.md#native-doors) or
[DOSBox door guide](dosbox-doors.md), then test entry, interaction, saving and return
to the menu. There is no implicit shell or DOS batch restart for inline commands.
Map legacy event exit levels to [scheduled actions](configuration.md#scheduled-events)
and disable old schedulers to avoid duplicate jobs.

### FidoNet

If used, review `squish.cfg`, `Matrix` addresses, area tags, inbound and outbound
paths, packet passwords, and link configuration. Configure `Path Remap` for moved
paths and use [FidoNet mail jobs](configuration.md#fidonet-mail-jobs) to set up
`imp-tools imptoss` and scheduled actions. Optionally configure the
[binkp mailer](configuration.md#optional-binkp-mailer). Protect credentials and
spools; avoid running the old and new tossers or mailers against the same live
data at once. Test with controlled mail before enabling schedules or external peers.

## 4. Verify and cut over

1. Run `impctl config check C:\Max` again. Fix errors and investigate warnings and
   ignored features. Compare imported counts, missing files, skips and invariant
   results with the source and resolve discrepancies before accepting callers.
2. Start `impd --system C:\Max` with test listeners. Connect as an imported user
   and sysop; check login, access, menus, display variants, message history and
   last-read pointers, file listings and downloads. Test configured doors and
   FidoNet with safe test data, and inspect logs for errors.
3. Once satisfied, configure the intended listener addresses and firewall, restart
   the service, and enable the intended mail jobs. Keep Maximus writers stopped.
   Back up the Imperator database, control files and external data regularly. For a
   consistent SQLite backup, stop the daemon and other database clients first, or
   use SQLite's online backup facilities; do not discard journal or WAL files.

## Rollback and re-import

Stop Imperator and its mail jobs. Preserve the Imperator database and changed data
before restoring the Maximus backup, including the original control files and external
data. Imperator may also have changed shared control files, uploaded files, message
text files or mail spools; restoring the backup can overwrite those changes. Reconcile
or preserve them separately before restoring. For the guided path, restore the original
`max.ctl` from `max.ctl.v3.bak` after saving any later edits you need.

Maximus will not see users, messages, file catalogue changes or other work made only
in Imperator. Reconcile or preserve that work separately before resuming Maximus. A
new guided upgrade refuses existing `max.ctl.v3.bak`, `Imperator.db` or its SQLite
sidecars; after stopping all database clients, preserve and move these aside before
trying again.

To re-import a refreshed Maximus copy, stop all writers and back up the existing
Imperator database first. `imp-import <system> --force` **replaces** it; it does not
merge changes made in Imperator. Review the new report before restarting.

## Fixture walkthrough

For an independent review, use a disposable Linux copy of the repository fixture.
The fixture sources are for compatibility testing, not redistribution as Imperator
content. From the repository root, assemble the same lab data used by the upgrade test:

```sh
work="$(mktemp -d)"
board="$work/max"
cp -R tests/fixtures/v3/system "$board"
lab=tests/fixtures/v3/data/dosbox-lab
cp "$lab"/USER.BBS "$lab"/USER.IDX "$lab"/CALLERS.BBS \
   "$lab"/BBSTAT01.BBS "$lab"/LASTUS01.BBS "$board/"
cp "$lab"/MSG/*.* "$board/Msg/"
cp -R "$lab/MSG/SDM" "$board/Msg/Sdm"
cp -R "$lab/FILE/UTIL/." "$board/File/Util/"
printf '\nMsgArea SDM\n  Desc *.MSG test area\n  Style *.MSG Local Pub\n  Path Msg\\Sdm\nEnd MsgArea\n' >> "$board/msgarea.ctl"
```

With the binaries installed or built, follow the guided preview and upgrade above
using `"$board"` in place of `C:\Max`; use `--telnet 127.0.0.1:2323 --rlogin off
--ssh off` for both runs. Check that the preview leaves the copy unchanged, the real
run saves `max.ctl.v3.bak`, reports two imported users, four callers, and two SDM
messages, and `impctl config check "$board"` succeeds. The fixture report also warns
about empty file areas and a listed file missing on disk. Start `impd --system "$board"`
and connect to the test Telnet port to reach the login prompt; stop it afterwards.
The fixture does not contain all compiled Maximus displays or door and FidoNet setups,
so those parts of the cut-over checklist require a separately provisioned test system.
Record the reviewer, date, results and any deviations in the review, rather than
assuming automated tests substitute for an independent walkthrough.
