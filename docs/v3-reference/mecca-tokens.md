# Compiled MECCA tokens

Status: VERIFIED for the reference compiler probe and display fixtures;
the less common commands are taken from the Maximus 3.02 display code only.

Sources for the format: Maximus `max/displayp.h`, `max/display.c`,
`max/disp_dat.c`, `max/disp_max.c`, `max/disp_qu.c`, and `util/mecca.c`.
There is no header. Offsets are physical byte offsets from the beginning
of the file; the format is the same in `.bbs`, `.gbs`, and `.rbs`.

| Leading byte (hex) | Interpretation |
|---|---|
| `01` | Pause for Enter. |
| `02`, `03` | Disable or enable checking for abort while writing. |
| `04`, `05`, `0b` | Explicit More prompt; enable or disable automatic paging. |
| `06` | Data substitution; one selector byte from the data list below. |
| `07`, `08`, `09`, `0a`, `0d` | Bell, backspace, tab, LF, CR. |
| `0c` | Clear the screen. |
| `0f` | Questionnaire/file control family. |
| `10` | Privilege or access guard family (DLE). |
| `16` | [AVATAR](avatar.md) operation. `01` has one attribute byte, or two with initial DLE; `08` has two operands; `0a` and `0b` have five; `0c` has three; `0d` has four; `19` has a length, that many bytes, and a count. Other AVATAR selectors have no operands. |
| `17` | Maximus extension family. |
| `19` | Repeat literal byte: one byte to output, followed by the unsigned count. Not recursive. |
| `1a` | Stop processing the file (DOS EOF). |
| Other | Literal CP437 text/control. In particular, `1b` may begin an ANSI escape. |

Operands described as *word* consume a terminating blank/control byte
(and LF if it follows CR); words can contain encoded repeats. *Line* consumes
through LF (or physical EOF), expanding repeats. Guards normally skip the
rest of the physical line including its newline on failure.

## Data (`06`)

Selectors in hex, no operands:

| Selector | Value or operation |
|---|---|
| `01`, `02`, `03`, `04`, `05`, `06`, `07` | Random quote, caller name, city, current date, call ordinal, first name, short timed pause. |
| `0b`, `0c`, `0e`, `0f`, `10`, `11`, `12`, `14` | Daily minutes, current duration, disconnect, remaining minutes, cutoff time, system call ordinal, net downloads, current time. |
| `15`, `16`, `17`, `18`, `19` | Require answers, make answers optional, upload count, download count, transfer ratio. |

## Questionnaire/file flow (`0f`)

| ASCII selector | Operands | Function |
|---|---|---|
| `G`, `H`, `I` | none | Begin RIP-only or non-RIP section, end section. |
| `E`, `^`, `e` | none | Begin graphics-only or TTY-only section, end section. |
| `C` | line | Legacy outside command. |
| `D`, `F`, `S` | word | Working directory, on-exit display, replace current display. |
| `M`, `N`, `O`, `o`, `R` | word | Record last choice, request line input, open answer file, open answer file, request menu choice. |
| `L`, `P`, `Q`, `T` | none | Change language, write caller header, quit file, rewind file. |
| `U` | 1 | Guard on last choice. |
| `V` | word | Jump to decimal byte offset, normally five digits. |

## Access (`10`)

`a` and `f` take a word (access expression); failure skips the line or file,
respectively. `L`, `B`, `Q`, `X` take a class key and compare `>=`, `<=`,
`==`, `!=`. For `Q` and `X`, an operand `1`–`8` instead tests the presence or
absence of a numbered key. `F` takes a class key and guards the whole file.
A bare class key is the historic shorthand for the whole-file guard.

## Maximus extensions (`17`)

ASCII selectors unless hexadecimal notation is used. A subselector is one
byte; it is counted in the operand column.

| Selector | Operands | Function |
|---|---|---|
| `01`, `03`, `04`, `05`, `07`, `0b`, `10`, `12` | none | Last call time, BBS name, sysop, last input, local bell, last caller, phone, real name. |
| `02`, `0e` | 1 | Baud guard; credit/debit/balance (`C`/`D`/`B`). |
| `06` | 1 | File area: leaf `d`, full tag `A`, parent `D`, description `N`. |
| `0d` | 1, plus 1 for `B`, `n`, `i`, `a` | Message area: count `#`, leaf `d`, tag `A`, parent `D`, description `N`, reader/editor suitability `R`/`E`, current/highest number `L`/`H`, attachments `F`; attribute `B`, number checks `n`, scan direction `i`, type `a` take another byte. |
| `8`, `^`, `d`, `G`, `h`, `m`, `q`, `Q`, `S` | none | Guards: width, tagged files, IBM characters, pending key, hotkeys, magnet, permanent user, first call today, empty line buffer. |
| `c`, `H`, `I`, `l`, `p`, `s`, `T`, `y` | 1 | Chat availability, help level, local/remote, area list, privilege metadata/adjustment, new privilege, toggle key, expiry date/minutes. |
| `b`, `B`, `D`, `e`, `f`, `i`, `J`, `L`, `M`, `R`, `U`, `u`, `x`, `Y`, `Z`, `z` | word | Guard task/language, delete file, compare last response, guard file date/existence, tag file, link display, menu path, guard city, RIP path, tune, expiry guard, check remote RIP file, save/restore tags. |
| `a`, `A`, `n`, `P`, `V`, `v`, `W` | line | Bulletin, log, MEX invocation, append line buffer, RIP send/display, write answer. |
| `C`, `E`, `F`, `K`, `O`, `w` | none | Check mail, exit, new-file scan, comment, clear line buffer, who is online. |
| `g`, `t` | 2 / 3 | Set terminal size; compare time (operator 1–6: `>`, `<`, `=`, `!=`, `>=`, `<=`; hour and minute stored plus one). |
| `j` | subselector | `N`: node number; `D`: line with node and display; `O`/`A`: word with node for online/available guard. |
| `k` | subselector, word | `I`/`N`: require keys set/clear; `O`/`F`: set/clear keys. |
| `r` | 2, line | Big-endian menu operation number and its argument. |
| `X` | 1, line | Outside action type then command/argument. |

Unknown selectors are surfaced separately; the decoder cannot infer operands
for an unknown opcode. Outside commands are never executed by the decoder.

The interpreter executes control flow and translates terminal primitives.
The session supplies the caller's access profile and class keys, resolves
files, and implements questionnaire, menu, and MEX hooks. Legacy shell
commands, directory changes, and file deletions are not exposed as hooks.
Unimplemented opcodes are reported once per display invocation.

## Verification

The `imp-legacy` integration test `mecca` embeds independently compiled
bytes from an original probe, produced using the Win32 3.01 `meccan.exe`
from the lab. For a bulk check, compile the checked-in `.mec` files under
`Hlp`, `Misc`, and `Rip` in a scratch directory with that tool and run
`cargo test -p imp-legacy --test mecca decodes_lab_displays -- --ignored`
with `MAX_MECCA_REFERENCE` pointing to the scratch directory. The compiled
legacy assets are not redistributed. The 3.01 compiler is an independent
oracle for these files, not a claim of parity with every 3.02 command.
