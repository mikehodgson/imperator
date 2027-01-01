# Language files (`language.ctl`, `.mad`, `.ltf`)

**Status: VERIFIED.** Checked by [`language.rs`](../../crates/imp-config/tests/language.rs), including that the shipped source and the table compiled by the original MAID give the same strings.

Maximus keeps every user-visible prompt in a language file. Sysops edit a MAID source (`.mad`) and compile it with MAID into a binary language table (`.ltf`). MAID also generates C and MEX headers. Imperator reads both forms. If both exist, they must produce the same string table.

The implementation lives in [`imp-config`](../../crates/imp-config/src/language.rs).

## `language.ctl`

```text
Language Section
    Language English
End Language Section
```

Each `Language` line names a language file stem, which resolves to `Lang\<name>.ltf` or `.mad`. The first entry is the system default. The language menu offers at most 8 entries. Imperator keeps any extra entries and warns that Maximus ignores them.

## MAID source (`.mad`)

MAID reads the source one line at a time:

1. Leading spaces and tabs are removed. Blank lines and lines starting with `;` are skipped.
2. Platform prefixes are processed while the line starts with `@`:
   - `@DOS`, `@OS2`, and `@NT` restrict the line to one platform build. Lines for other platforms are dropped. Imperator uses the NT (Win32) rules by default; `V3Platform` selects another.
   - `@RIP` and `@ALT` make the string an *alternate* (RIP) form of the most recent primary string. An alternate does not get its own string number.
   - `@MEX` exports the string to the MEX header (`.mh`).
3. Lines not starting with `#`, `:`, or `=` continue until a physical line ends in `;`. Each continuation is appended after a single space.
4. Line types:

| Form | Meaning |
|---|---|
| `:name` | Starts a heap. Heaps are numbered from 0, and heap *n* numbers its strings from `n × 256`. |
| `=name` | Starts a *user* heap. All its strings are exported to MEX, accessed as `hstr(lh_name, index)`, and excluded from the `.lth` header and `n_lang_ptrs`. |
| `#define NAME text` | Defines a symbol whose value is the rest of the line, inserted verbatim. Names are case-insensitive. |
| `#include "file"` / `<file>` | Includes a file relative to the including file's directory. The default extension is `.mi`; nesting is limited to 8 levels. |
| `name = contents;` | Defines a string. Strings before the first heap are ignored. |

String names use letters, digits, `_`, `-`, and `'`:
- A trailing `$` marks the string as numeric; the `.lth` header also gets an `n_name` constant.
- A trailing `#` disables run-length encoding.

The contents of a string are quoted segments and `#define` names concatenated up to the `;`. Whitespace between segments is dropped. Inside quotes, a backslash protects the next character. After concatenation, MAID processes escapes:

| Escape | Byte |
|---|---|
| `\xHH` | Hex byte (up to two digits) |
| `\r`, `\n`, `\a` | CR, LF, BEL |
| `\c` (any other) | `c` itself |

Every other byte, including CP437 graphics and AVATAR control codes, is kept as is. Strings are stored as C strings, so a `\x00` ends the string.

### Run-length encoding

Primary strings without `#` are run-length encoded: a run of four or more identical bytes ≥ `0x20` becomes `0x19, byte, count`. Alternate strings are never encoded. `expand_rle` reverses the encoding.

### Alternates

Each heap has an alternate array parallel to its primary strings. When an `@RIP` string is added for primary *i*, any unfilled slots before *i* are backfilled with their primary strings. Primary strings after the last alternate have no alternate slot.

### Generated headers

- `.lth`: `#define name s_ret(0xN)` for every primary string in a non-user heap. It also has `hunk_<heap>`/`n_hunk_<heap>` heap constants and the final `n_lang_ptrs` count.
- `.mh`: `#define str_name lstr(N)` for `@MEX` strings, or `hstr(lh_<heap>, N % 256)` for user-heap strings.

Imperator does not write these headers. Its tests compare the compiled symbol table with the shipped `english.lth` and `english.mh`.

## Compiled language table (`.ltf`)

All integers are little-endian, and structures are packed with no padding. `LtfFile` checks every offset and length against the file before using it.

### Header (`_gheapinf`, 44 bytes)

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 32 | `language` | NUL-padded language name: the source file stem, or MAID's `-n` override |
| 32 | 1 | `n_heap` | Number of heaps |
| 33 | 1 | `rsvd1` | Reserved |
| 34 | 2 | `max_gptrs_len` | Largest pointer table (`(primaries + alternates) × 2`) among heaps 2 and later |
| 36 | 2 | `max_gheap_len` | Largest heap data block among heaps 2 and later |
| 38 | 2 | `file_ptrs` | Primary strings in non-user heaps (`n_lang_ptrs`) |
| 40 | 2 | `user_ptrs` | Primary strings in user heaps |
| 42 | 2 | `hn_len` | Length of the heap-name block |

Heaps 0 (`global`) and 1 (`sysop`) stay loaded in Maximus, so they are left out of the two `max_*` sizes.

### Heap names

`hn_len` bytes follow the header: each heap name, NUL-terminated, in heap order (at most 256 bytes in total).

### Heap directory (`_heapdata`, 14 bytes × `n_heap`)

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `start_ofs` | File offset of the heap's pointer table (signed) |
| 4 | 2 | `heapname` | Offset of the heap's name within the heap-name block |
| 6 | 2 | `start_num` | String number of the heap's first string (heap index × 256) |
| 8 | 2 | `ndefs` | Number of primary strings |
| 10 | 2 | `adefs` | Number of alternate (RIP) strings |
| 12 | 2 | `hlen` | Length of the heap's string data |

### Heap body

At `start_ofs`:
- `ndefs + adefs` signed 16-bit offsets: the primary strings, then the alternates. Each offset is relative to the start of the string data.
- `hlen` bytes of string data: NUL-terminated strings in source order, with primaries and alternates interleaved.

Primary strings keep MAID run-length encoding (see above); the display layer expands it.

String number *N* is in the heap where `start_num ≤ N < start_num + ndefs`, at index `N − start_num`. If that index is below `adefs`, the string's RIP alternate is at the same index in the alternate table.

### Equivalence

`english.ltf` from the Maximus distribution was compiled by the Win32 (NT) MAID. Its string table is identical to Imperator's compile of `english.mad` with `V3Platform::Nt`: the same heaps, numbers, primary bytes, and alternate bytes. Imperator prefers the `.mad` source when it exists and falls back to the `.ltf`.
## Session string lookup and formatting

The generated Maximus `.lth` header binds symbolic names to 16-bit string
numbers. A `.mad` source retains its symbols; a `.ltf` table has only
the numeric slots. A session uses the selected language and then the
default if the symbol is missing. In each table, a RIP alternate takes
precedence over that table's primary string only for RIP callers.

Language strings carry AVATAR commands and a C-style positional argument
list (`%s`, `%c`, `%d`, `%u`, `%x`, etc.). Width and precision are byte
counts in the Maximus CP437 representation; `*` takes a preceding integer.
Format parsing operates on display text, not on AVATAR operand bytes.
Date format patterns are separate inputs to date formatting, not printf
templates.