# MEX file intrinsics

Status: VERIFIED by `crates/imp-session/tests/mex_files.rs` (synthetic VM imports).
Scope: M9-E02-S03 / #117. Facts were read from `v3/max/mexfile.c`,
`v3/max/mexffind.c`, `v3/max/mexp.h`, `v3/m/max.mh`, and the Windows
attribute-selection contract in `v3/slib/ffind.c`. This is an independent
behavioural description, not a source translation.

## Calling convention and results

Arguments below are in declaration order. Handles, lengths, modes, and flags
are words; positions/sizes are dwords preserving signed 32-bit bit patterns.
Strings contain bytes, including embedded zeroes for binary reads/writes.

| Import | Arguments | Result |
|---|---|---|
| `open` | path string, mode | word handle; `0xffff` on OS failure/resource exhaustion |
| `read` | handle, string reference, length | word bytes read; zero at EOF, `0xffff` on failure; replaces destination |
| `readln` | handle, string reference | word payload length; `0xffff` on EOF/error; replaces destination |
| `write` | handle, string reference, length | word bytes written (limited to string length); `0xffff` on failure |
| `writeln` | handle, value string | word payload bytes written, excluding appended CRLF; `0xffff` on failure |
| `seek` | handle, signed offset dword, origin word | resulting absolute dword offset; `0xffffffff` on failure |
| `tell` | handle | absolute dword offset; `0xffffffff` on failure |
| `close` | handle | word one when closed |
| `rename`, `filecopy` | source string, destination string | word boolean |
| `remove`, `fileexists` | path string | word boolean |
| `filesize` | path string | dword byte size; `0xffffffff` on failure |
| `filedate` | path string, stamp reference | word boolean; stamp unchanged on failure |
| `filefindfirst` | find-record reference, filespec string, attributes word | word one for first match, zero otherwise |
| `filefindnext` | find-record reference | word one for next match, zero at exhaustion |
| `filefindclose` | find-record reference | zero; clears opaque search token |

Open mode bits: create/truncate `0x01`, read `0x02`, write `0x04`, append
`0x08`, binary `0x80`. Read plus write enables both; absent access bits means
read. Append does not implicitly create a missing file. Seek origins are
start/current/end (`0/1/2`); negative offsets are signed dword values.
There are at most 16 live file handles (the Maximus limit), with a separate
16-entry search limit. Resources belong to the host instance and close on drop.
Create/truncate requires write access; read-only create returns failure.

`readln` consumes at most 512 payload bytes, strips LF or CRLF, and leaves
the cursor at the next unread byte. Empty lines succeed with zero; a final
unterminated line succeeds before the next call reports EOF. Legacy C-string
handling of embedded zeroes and uninitialized EOF buffers is not reproduced.
All Imperator files are byte streams on both operating systems; binary mode is
accepted, but the platform-dependent CRT text-mode translation is not.
`writeln` always emits exactly one explicit CRLF.

## Packed records

The six-byte `_stamp` contains day, month, year minus 1980, hour, minute,
and **two-second units** (the DOS timestamp field, not civil seconds).
File modification time is converted to the host local timezone; dates outside
the DOS range 1980–2107 fail rather than wrapping.

The 22-byte `_ffind` is packed without native alignment:

| Offset | Size | Meaning |
|---|---|---|
| 0 | 4 | opaque search token, never a pointer or OS descriptor |
| 4 | 6 | VM string descriptor for the basename |
| 10 | 4 | unsigned byte size |
| 14 | 6 | modification `_stamp` |
| 20 | 2 | DOS attributes |

Filespec wildcards (`*`, `?`) are supported only in the final component,
case-insensitively; `*.*` also matches extensionless files. Directory order
is unspecified. Read-only/hidden/system/directory/archive bits are
`1/2/4/16/32`; hidden, system, and directory entries require the corresponding
requested bit. On Unix, dot names are hidden, regular files get the archive
bit, and permission metadata supplies read-only. Volume labels are not files.
Escaping symlink/reparse entries are rejected. No-match is normal, not
an error. A search remains closeable after exhaustion; close is idempotent.

## Imperator confinement and error policy

Every path uses `SysPath` for separator conversion, drive/path remaps, and
case-insensitive lookup. The **actual system root**, not a remappable spelling
of `.`, is the only allowed tree: additional `SysPath::allow_root` area roots
do not grant MEX access. Both operands of rename/copy are checked. Parent
components, unmapped drives, outside absolute/remapped paths, symlink/reparse
targets, Windows device/UNC namespaces, reserved device basenames,
alternate streams, and ambiguous trailing-dot/space names are rejected.
New files require an existing confined parent. Only regular files can be
opened, copied, removed, or sized; copy-to-self is refused.

Invalid argument widths/references return checked VM errors before I/O.
Unknown file handles, invalid nonzero search handles, and sandbox violations return
`VmError::Host`, never native descriptors. Ordinary filesystem failures
produce the legacy failure result with a `tracing` warning. A missing file
is therefore false/-1, whereas a forbidden path is a VM error.

Confinement assumes the trusted sysop does not concurrently replace directory
components or introduce hard links to private files. Portable safe `std::fs`
cannot make validation and opening atomic against a hostile local filesystem
writer. Links still visible after `SysPath` resolution are denied; Windows
resolution may already have collapsed an in-tree link to its confined target.
No native handles or unsafe platform APIs are exposed.
