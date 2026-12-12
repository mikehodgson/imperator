# Language files (`language.ctl`, `.mad`, `.ltf`)

v3 keeps every user-visible prompt in a language file. Sysops edit a MAID source (`.mad`) and compile it with MAID into a binary language table (`.ltf`). MAID also generates C and MEX headers. v4 reads both forms. If both exist, they must produce the same string table.

The implementation lives in [`max-config`](../../crates/max-config/src/language.rs).

## `language.ctl`

```text
Language Section
    Language English
End Language Section
```

Each `Language` line names a language file stem, which resolves to `Lang\<name>.ltf` or `.mad`. The first entry is the system default. The language menu offers at most 8 entries. v4 keeps any extra entries and warns that v3 ignores them.

## MAID source (`.mad`)

MAID reads the source one line at a time:

1. Leading spaces and tabs are removed. Blank lines and lines starting with `;` are skipped.
2. Platform prefixes are processed while the line starts with `@`:
   - `@DOS`, `@OS2`, and `@NT` restrict the line to one platform build. Lines for other platforms are dropped. v4 uses the NT (Win32) rules by default; `MaidPlatform` selects another.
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

v4 does not write these headers. Its tests compare the compiled symbol table with the shipped `english.lth` and `english.mh`.
