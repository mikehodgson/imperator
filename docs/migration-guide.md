# Migrating from Maximus 3.02 to Imperator

> **Status: draft.** The guided upgrade and importer are available. The full cut-over
> checklist for the finished server is planned for M12-E03-S01.

Upgrading is optional. A new BBS starts with a fresh Imperator installation (`impctl init`,
or the installer). The product branding and v4 tool names have changed; the Maximus 3.02
system directory, data, and compatibility filenames remain usable and are not renamed.

Imperator runs from your existing v3 system directory. It reads your `.CTL` control files,
menus, language files, and display files where they are, in their v3 formats. Your binary
data (users, message bases, file listings, and caller statistics) is imported once into a
single SQLite database. The importer only **reads** v3 files; it never changes them.

What is read live and what is imported is listed artifact by artifact in the
[compatibility matrix](compatibility.md).

## 1. Stop v3 and back up

1. Stop every v3 node, plus any tosser, scanner, or other utility that writes to the message
   bases or file areas. Squish locks its bases while it writes, and a base being written
   during the import may be read half-updated.
2. Back up the whole system directory, including message-base and file-area directories
   that live outside it. The importer does not modify them, but a backup also lets you go
   back to v3 later.

If v4 runs on a different machine or on Linux, copy the system across first. DOS paths in
the control files (`C:\Max\Msg\Muffin`) are resolved through `Path System` and `Path Remap`
exactly as the server resolves them; see [configuration](configuration.md). File names are
matched case-insensitively, so an upper-case DOS tree works on Linux unchanged.

## 2. Check the configuration

```text
impctl config check C:\Max
```

This loads `max.ctl` and everything it includes without changing anything. Fix any errors
before importing. The importer uses the same control files to find areas, so an area that
`config check` cannot resolve cannot be imported either.

## Guided upgrade with `impctl init`

```text
impctl init --upgrade C:\Max --dry-run
impctl init --upgrade C:\Max
impd --system C:\Max
```

Without explicit `--upgrade`, setup refuses to modify a directory containing `max.ctl`
or `max.prm`. A compiled `max.prm` alone is not enough: restore the original `max.ctl`
and its includes first. Keep v3 and other editors stopped throughout the upgrade.

The preview validates the proposed control file and runs the import into a temporary
database outside the system directory. It prints the proposed settings and the import
report without modifying the v3 tree. A real upgrade saves a byte-for-byte
`max.ctl.v3.bak`, adds the v4 settings at the end of `max.ctl`, and publishes the
verified `Imperator.db`. All other v3 files remain unchanged. Setup refuses to overwrite
an existing backup or database; use the manual workflow below if you already have
a custom `Path Database`.

The default listener addresses are loopback-only. Pass `--telnet`, `--rlogin`, and
`--ssh` with an `IP:port` or `off` to change them; use the same flags in the preview
and in the real upgrade. Setup maps an unmapped DOS `Path System` to the current
system directory. Repeat `--path-remap <DOS-prefix> <native-path>` for other legacy
directories. After upgrading, review the report below before starting `impd`.
To return to v3, stop `impd` and restore the original control file from its backup.

The following steps describe the alternative manual import and the report shared
by both workflows.

## 3. Dry run

```text
imp-import C:\Max --dry-run
```

A dry run performs the whole import into a temporary database, prints the report, and then
deletes the database. Nothing is written next to your system. Read the report (see below)
and fix anything you do not expect. You can re-run the dry run as often as you like.

## 4. Import

```text
imp-import C:\Max --report import-report.json
```

| Option | Meaning |
|---|---|
| `<system>` | The v3 system directory, or its `max.ctl`. Defaults to `data` in the current directory. |
| `--db <file>` | Where to create the Imperator database. Default: `Path Database` from `max.ctl`, or `Imperator.db` in the system directory. |
| `--dry-run` | Import into a temporary database and discard it. |
| `--report <file>` | Also write the report as JSON. |
| `--force` | Replace an existing v4 database. Without it, the importer refuses to overwrite one. |

The importer builds the new database as `<db>.importing` and renames it into place only when
every step has finished, so an interrupted import never leaves a half-written database. It
refuses to write to a path that looks like a v3 data or control file.

The import runs these steps in order:

1. **users**: `USER.BBS` (named by `File Password`). `USER.IDX` is only checked; v4 keeps
   its own index.
2. **messages**: every area in `msgarea.ctl`, Squish or `*.MSG`, with the users'
   last-read pointers.
3. **files**: every area in `filearea.ctl`: `FILES.BBS` merged with the `FILES.DAT`
   index (download counts, uploaders, dates).
4. **callers**: `CALLERS.BBS` (named by `File Callers`), and `BBSTATnn.BBS` per node.
5. **verify**: the invariant check below.

## 5. Read the report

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

- **Users.** Deleted v3 users are imported as deleted, so their names stay reserved. Names
  and aliases must be unique in v4: a user whose name is already taken is imported as
  `Name (v3 #n)`, and an alias that clashes with another user's name or alias is dropped.
  Both are reported, and you can rename them in v4. Imported plaintext passwords are
  hashed immediately and must be entered with the case stored in v3. Imported MD5
  passwords accept ASCII case variations until the first successful login, after which
  the password is case-sensitive and must match the case entered on that login.
  Accounts created or upgraded by earlier v4 versions must enter their password with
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
  status in this case. Keep the report and the v3 backup, and do not start v4 on that
  database. Please report it as a bug.

## 6. Start v4

The v4 server opens the database named by `Path Database`, so importing to the default
location needs no change. If you imported with `--db`, point `Path Database` at that file. Add the v4 settings you need to `max.ctl`
(`Listen Telnet`, `Listen SSH`, and so on; see [configuration](configuration.md)), then
start `impd --system <system>`.

After the switch, v4 no longer reads the imported v3 files. Keep them with your backup. To
import again, for example after testing v4 while v3 kept running, stop v3, restore or
refresh the copy, and run `imp-import <system> --force`.
