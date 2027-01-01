# MEX user, area, class, queue and language services

Status: VERIFIED by independently authored VM imports and seeded SQLite tests.
Scope: M9-E02-S04, REQ-MEX-02. Packed records use [mex-vm.md](mex-vm.md).

## Observable Maximus contract

References inspected: `m/max.mh`, `max/mexuser.c`, `max/mexmarea.c`,
`max/mexfarea.c`, `max/mexclass.c`, `max/max_clss.c`, `max/uclass.h`,
`max/mextag.c`, `max/f_queue.c`, `max/mexlang.c`, `max/mexint.c`,
and the import names in `max/mex.c`. This description records behavior,
not an implementation derived from the old routines.

* `userfindopen(name, alias, ref user)` starts a user search; empty filters
  enumerate all records. `userfindnext/prev(ref user)` move the cursor;
  `userfindclose()` releases it. `userfindseek(dword index, ref user)` reads
  a zero-based record independently of the search. `userfilesize()` returns
  a dword record count. Successful record operations return word one,
  failure zero. `userupdate(ref user, name, alias)`, `usercreate(ref user)`,
  and `userremove(ref user)` address user records; removal cannot remove
  the current caller. A name and alias supplied together match both.
* `msgareafindfirst(ref area, name, flags)` and its `filearea` equivalent
  find the first accessible, non-hidden matching area. An empty name starts
  at the beginning. After the first result, next/previous visit neighboring
  visible areas, not just areas matching the initial name. Exhaustion closes
  the cursor. `AFFO_DIV=1` requests division entries; zero requests areas.
  `*areaselect(name)` selects an accessible area, trying a name relative to
  the current division after an unsuccessful absolute lookup. Results use
  the packed area layouts. The composite host must route interactive
  `msg_area`/`file_area` calls to normal terminal/menu handling before service
  dispatch. The standalone DB host recognizes them but returns an explicit
  missing-interactive-host error rather than silently pretending to select.
* `class_info(word privilege, word query)` returns a dword. Query 65535 is
  the number of classes. Otherwise the privilege selects the greatest
  class level not exceeding it (falling back to the first class).
  Query bit 32768 instead interprets the first argument as a class index.
  Queries 0–15 are daily minutes, per-call minutes, download KB, ratio,
  minimum logon baud, minimum transfer baud, calls/day, free-ratio KB,
  upload reward, access flags, mail flags, user flags, level, class key,
  class index and old privilege. Unknown queries return zero.
  `class_abbrev/name/loginfile` return the class abbreviation, description
  and login file. `class_to_priv(string)` resolves names/aliases and numeric
  values through the class table (unknown: 65535).
  `privok(string)` evaluates an ACS against the caller.
* `tag_queue_file(name, flags)` adds a file; `tag_dequeue_file(word index)`
  removes an entry. Queue indices are zero-based. `tag_get_name(index,
  ref flags, ref name)` returns one and fills both outputs, or zero with
  empty outputs. `tag_queue_size()` returns a word count. Queuing adds
  the Maximus tagged/verified bits, 0x0001 and 0x0040.
* `language_num_to_name(byte)` returns a configured language filename,
  falling back to entry zero. The separate miscellaneous host implements
  `protocol_num_to_name(byte)` and `compressor_num_to_name(byte)`.
  `prm_string(word)` indexes configuration strings; `lstr(word)` indexes
  the active language, and `hstr(heap, word)` indexes a named language heap.
  Missing strings return empty.
* There are **no dedicated message read/write imports** in the Maximus table.
  Scripts invoke normal message commands through `menu_cmd`; that path
  retains message privacy, read tracking, editor and posting authorization.
  Generic `read`/`write` imports are file I/O, not message APIs.

## Imperator binding and authorization

`imp_session::mex::services::Services` runs on the synchronous VM worker.
It calls `Database::read/write` directly; it never blocks an async runtime.
Its `dispatch` returns false only for an unrecognized import, allowing the
composite host to try terminal, scalar and file handlers.

Settings explicitly contain **already-authorized** message/file area lists.
The caller must validate parent divisions, external-only rules and barricades
before supplying them; empty lists expose nothing. Services additionally
filters hidden areas and evaluates ACS. Flat lists contain actual areas,
not synthetic divisions; accepting flag 1 cannot expose omitted entries.
Selection immediately updates any declared `marea`/`farea`, `msg` and `usr`
area-name fields. Public selected-area/message state lets the session runtime
synchronize its own active areas. Absent globals are allowed; incorrectly
sized globals fail rather than overwriting neighboring memory.
`refresh_selection` reloads the caller's persisted area names after a normal
interactive menu command, applying the same authorization checks; empty
selections clear the corresponding VM globals.

User search is ordered by database ID; seek uses that order, including
soft-deleted records, rather than treating a SQLite ID as a legacy index.
Passwords/digests are never exported. Updates reuse the existing `usr`
profile validation and allowlist. Ordinary scripts can edit only their own
profile. An explicit trusted-host administrative capability permits editing
another profile and administrative name/alias changes, creating users, and
soft-removing other users. It never permits privilege, keys or password
mutation through the packed record. New accounts are created with zero
privilege and a host-generated unknown password, for later administrative
enrollment. The packed password must be empty.

The DOB string has an asymmetric round trip: `max/mex.c` exports zero-padded
`YYYY.MM.DD`, but the shipped `m/chgdob.mex` joins decimal components without
padding. January 2, 1980 therefore returns as `1980.1.2`. The Maximus host accepts
numeric dot-separated fields on import. Imperator keeps the padded export (scripts
also read fixed positions), while accepting one- or two-digit month/day
components on write and still validating the complete calendar date.

Queue operations address catalogued files in authorized file areas only;
arbitrary disk paths, file passwords, unavailable/deleted records, and
failing per-file ACS are rejected. The SQLite download queue persists;
caller flags are invocation-local metadata, never download authorization
or a way to waive transfer accounting. Queue reads also filter inaccessible
entries. Transfer-time checks still belong to the normal download path.

Invalid names, unauthorized operations, missing lookups and unsupported
query values return legacy failure/empty results with a tracing warning.
Malformed VM references remain VM errors. Storage conflicts/validation
failures are legacy failures; actual database faults are `VmError::Host`.
