# MEX `.VM` images

**Status: VERIFIED** for the packed file layout. The Imperator CLI loaded and
disassembled all 25 shipped `.mex` programs compiled with Win32 MEX 3.01,
and a matching DOS MEX 3.01 build of `chgdob.mex`.

Sources for the wire layout: Maximus `mex/vm.h`, `mex/mex.h`, `mex/sem_vm.c`,
`mex/vm_read.c`, and `binb/watcom.mk`. All integers are unsigned
little-endian unless otherwise noted. The writer used packed records;
the file has no host pointers, alignment gaps, or version number.

## Header and sections

| Offset | Size | Meaning |
|---:|---:|---|
| 0 | 20 | ASCII `MEX Virtual Machine` followed by byte `1a` |
| 20 | 4 | Quad count |
| 24 | 4 | Global record count |
| 28 | 4 | Defined function count |
| 32 | 4 | Function call-group count |
| 36 | 4 | Runtime heap size |
| 40 | 4 | Runtime stack size |
| 44 | 4 | Sum of global record sizes |

The file then contains the quads, global records (each with its own
initializer and patches), function definitions, and call groups, in that
order. There is no separate on-disk string pool: a constant is an anonymous
initialized global, with a two-byte length followed by exactly that many
bytes. These bytes are legacy text, not UTF-8 or NUL-terminated text.

## Quads

A quad is 22 bytes: opcode, form, flags, reserved byte, two six-byte
operands, and one six-byte result. The form byte specifies byte (0),
word (1), dword (2), string (3), array (4), struct (5), address (6),
void (7), or ellipsis (8). The form controls the source width; conversions
and comparisons can write a different width.

The flag byte describes operands 1 and 2: bits 0/2 mark literals, bits
1/3 say the instruction consumes an address, and bits 4/5 mark signed
operands. Integer literals occupy the first 1, 2 or 4 bytes. An address
uses byte 0 for the segment (0 global, 1 frame, 2 register), byte 1 for
indirection, and bytes 2–5 for its offset or register number. String
literals contain an address in the same format. A result can be an
address or a four-byte index/frame size, depending on the opcode.

| Opcodes | Wire order |
|---|---|
| 0–5 | historical add alias, add, subtract, multiply, divide, remainder |
| 6–13 | less/equal, less, equal, not equal, greater/equal, greater, logical or, logical and |
| 14–20 | assign, byte→word, byte→dword, word→byte, word→dword, dword→byte, dword→word |
| 21–26 | jump if zero, jump if nonzero, jump, function entry, function return, start-call marker (not emitted) |
| 27–32 | value argument, reference argument, function jump, push, pop, range marker |
| 33–37 | shift right, shift left, bitwise and, bitwise or, no-op |
| 38–48 | concatenate, string ≤, <, =, ≠, ≥, >, string copy, release, character lvalue, character rvalue |

## Globals and relocations

Each global record has a 32-byte name (NUL-terminated; empty means anonymous),
a four-byte size, a one-byte export flag, a one-byte initializer flag,
and a four-byte patch count. If the initializer flag is set, `size` bytes
follow; otherwise storage starts zeroed. The patches follow the initializer.
Each is a two-byte operand number (1 or 2) and a four-byte zero-based quad
index. At link time, add the allocated global's base to the selected
operand's address offset. This is 32-bit addition: the compiler sometimes
emits a negative bias, encoded as an unsigned offset, for one-based arrays.
The linker's empty string is at address 0 (two bytes of zero length).

## Defined and imported functions

A definition has a 32-byte NUL-terminated name and a four-byte entry
quad index. The frame size is in that quad's result, not in the table.
A call group has the name in the same format, a four-byte count,
and that many four-byte indices of call quads. These references include
functions defined by the script and imports supplied by the host.
An on-disk call result is a placeholder. Link by name, preferring a local
definition to a host intrinsic; retain external names in offline output.

## Verifying the layout

Use the Maximus MEX compiler in a local scratch copy of `v3/m` with `v3/lang`
as its sibling (for include files). Compile all `*.mex` there. Invoke
`imp-tools mex --disasm <image>` for each generated file. Do not check in
the locally compiled copies of Maximus programs.

## Scalar execution

The VM has byte (8-bit), word (16-bit `int`) and dword (32-bit `long`)
values. Arithmetic stores the low bits of the result at the destination
width. Signed division and remainder interpret both inputs as signed when
either operand is marked signed, and truncate toward zero. Comparisons
use the same signedness rule and return a **word** 0 or 1; logical tests
use nonzero truth. Right shift sign-extends only when the left operand
is signed. Widening conversions use operand 1's sign flag. As on Win32
x86, shifts use the low five count bits; narrow results truncate.

`ASSIGN` writes operand 1 into the location in operand 2. Conditional
jumps test operand 1 at its declared width. The descending stack saves
each value at its encoded width, including six-byte descriptors. Frame
addresses are signed displacements from the base pointer. There are
100 registers per width; encoded register ranges start at 1000, 2000,
4000 and 6000 for 1, 2, 4 and 6 bytes. Word register 2000 is the
program's integer result. `RANGE` and the unused start-call marker
do not change runtime state; memory access is still checked.

References: Maximus `mex/vm_run.c`, `mex/vm_opmth.c`, `mex/vm_opcvt.c`,
`mex/vm_opflo.c`, and `mex/vm_opstk.c`.

## Strings and indexed addresses

String variables are six-byte descriptors pointing to a length word
and byte payload. A zero descriptor is the immutable empty string.
Concatenation and copying produce independently writable values. Imperator
shares immutable payloads with reference counts and detaches on character
mutation. Dead payloads return their space to the bounded string heap.
String comparisons use unsigned byte order, stopping at a shared NUL like
the legacy comparison, then compare lengths if the prefixes match.

Character subscripts are one-based, with accepted indices 1–65000.
Reads past the end return ASCII space; a write extends the string with
spaces before placing the byte. Fixed arrays are inline storage. The
compiler scales their indices and adds/subtracts the resulting offset to
an address; even a dword displacement uses only its low word in Maximus.
The image contains no runtime array-length table. Imperator checks resolved
addresses against allocated VM storage and rejects invalid indirection.

References: Maximus `mex/vm_opstr.c`, `mex/vm_heap.c`, `mex/vm_opmth.c`,
and `mex/sem_expr.c`.

## Function ABI

Entry is the function named `main`. Its optional `string` argument is
the entire invocation text, not a split argument list; Maximus puts this
descriptor on the stack even when `main` has no parameters. The exit status
is the signed word in register 2000.

Arguments occupy packed bytes on the descending stack, with the last
push nearest the callee's base pointer. There are eight bytes between
that pointer and the first stack argument. `FUNCSTART` reserves and zeros
the local bytes below the pointer. `FUNCRET` carries both the local byte
count and the argument byte count. A reference is a six-byte address;
stack-relative references are resolved before changing the base pointer.
Return values use register 0 of the width-specific bank. The compiler can
save a string temporary using the address form of `PUSH` and `POP`.

Call fixups identify a function by name. Imperator prefers a script definition
and dispatches remaining names to an explicitly supplied host. It keeps
return addresses and saved frame pointers outside script-writable memory.
The run limits count dispatched instructions, bound nested script calls,
and check wall time between instructions and around host calls. Host
callbacks are trusted code and must cooperate with the deadline; the VM
cannot interrupt a synchronous callback.

References: Maximus `mex/vm_run.c`, `mex/vm_opfun.c`, `mex/vm_ifc.h`,
and `mex/sem_func.c`.

Verified with the shipped `regress.mex` compiled by Win32 MEX 3.01:
all 28 checks passed in each of its 20 iterations with a test host for
the three external print/substring imports. A separately authored probe
also verified nested references, string return values, and host writes.

## Session globals

The globals advertised by `m/max.mh` are packed, little-endian, and
contain no native pointers. Strings are six-byte VM descriptors. The
table lists field offsets in decimal; sizes match Win32 MEX images.

| Global (bytes) | Fields and offsets |
| --- | --- |
| `usr` (181) | String descriptors: name 0, city 6, alias 12, phone 18, pwd 26, dataphone 53, xkeys 100, msg 120, files 126, dob 133. Words: lastread_ptr 24, times 32, priv 51, time 59, credit 73, debit 75, xp_priv 77, time_added 163, call 179. Dwords: msgs_posted 63, msgs_read 67, xp_mins 85, up 108, down 112, downtoday 116, nup 151, ndown 155, ndowntoday 159, point_credit 165, point_debit 169. Six-byte dates: xp_date 79, ludate 94, date_1stcall 139, date_pwd_chg 145, date_newfile 173. Bytes: help/video/nulls 34–36, hotkeys/notavail/fsr/nerd/noulist/tabs/encrypted/rip/badlogon/ibmchars/bored/more/configured/cls 37–50, deleted/permanent 61–62, width/len 71–72, expdate/expmins/expdemote/expaxe/sex 89–93, lang/def_proto 106–107, compress 132. |
| `marea` (42) | Descriptors 0–30 in order: name, description, path, echo tag, attachment path, barricade. Words: division 36, source format 38 (1 SDM, 2 Squish), attributes 40. |
| `farea` (40) | Descriptors 0–30 in order: name, description, download path, upload path, file list, barricade. Words: division 36, attributes 38. |
| `msg` (14) | Dwords: current message 0, high message 4, count 8. Word: forward direction 12. |
| `id` (18) | Words: instant video 0, node 2, local 4, port 6; speed dword 8; alias system 12, ask real name 14, stable message IDs 16. |
| `sys` (6) | Words: cursor row 0, cursor column 2, paging line count 4. |
| `input` (6) | Descriptor of the pending input text. |

Dates are day, month, year minus 1980, hour, minute, and a two-second
tick. The DOB string is `YYYY.MM.DD`; access keys are printed in
`1`–`8`, `A`–`X` order. Imperator projects UTF-8 text to CP437, using `?` for
unrepresentable characters; an unchanged projection is never saved back.
Unknown dates use zeroes, wide counters saturate at the destination
width, and the modem port and speed are zero for network sessions.

On a successful run Imperator accepts changed city, phone numbers, sex, date of
birth, and terminal preferences (help, video/RIP, null padding, screen
dimensions, hotkeys, chat availability, full-screen reader, tabs, IBM
characters, line editor, paging and clear screen). It also takes changes
to the current message position and direction, and to stacked input.
Profile fields are validated and merged onto the latest user row in one
transaction. An invalid edit or VM error leaves the profile and session
state unchanged. Unlike Maximus, Imperator never exports a password or digest and
does not write back identity, privilege, keys, accounting, area selections,
runtime terminal counters, or descriptive area metadata. Area selection
needs normal authorization and is not a raw global write. Standalone
scripts can omit globals; a declared global with a wrong size fails.

References: Maximus `m/max.mh`, `max/mex.c`, `max/max_u.h`, and `max/newarea.h`.
