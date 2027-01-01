# MEX compiler output

**Status: VERIFIED** with the Imperator VM loader, original source fixtures, and the
[local Maximus/Imperator script corpus](mex-corpus.md).

The compiler emits the packed [Maximus VM image](mex-vm.md), not host-native
machine code. All symbols, relocations and instruction fields use that wire
format. Initialized numeric globals store their packed bytes; string literals
are anonymous globals with a two-byte byte count. Writes to relocated globals
use an operand slot (not a result slot, which has no relocation records).

A function reserves local bytes on entry. Its first parameter starts eight
bytes above the frame base; parameters are packed without alignment padding.
Argument expressions are evaluated in source order. The resulting operands
are then pushed in reverse parameter order. References carry a six-byte
address, and both value and reference arguments occupy their ABI widths.
Explicit casts run while evaluating their operand. Implicit conversions run
when the operator consumes the operands or when the argument is pushed; a
later operand can therefore change a variable before it is implicitly widened.
Explicit returns place the value in the first register of its width bank
before releasing the frame. Falling off the end, or returning without a
value, leaves the return registers unchanged. Logical `and` and `or`
evaluate both operands.

These call, logical and return rules were checked with an original probe
compiled using Win32 MEX 3.01 quad listing mode, and agree with the packed
call ABI described in [the VM reference](mex-vm.md#function-abi).
The Imperator emitter uses frame-local temporaries rather than reproducing the Maximus
register allocator. Consequently instruction sequences and `.VM` bytes can
differ even when script behavior is identical.

The original compiler's `-q` lists quads instead of creating a file; `-a`
uses encoded addresses in that listing. `-h` and `-s` set heap and stack
bytes (Maximus defaults: 8192 and 2048). Imperator uses `--heap-size` instead of `-h`
because `-h` is help. `-s`, `-q` and `-a` keep their meanings. The
`--disasm` form still reads existing images. References: `v3/mex/mex_main.c`,
`v3/mex/mex.h`, and `v3/mex/sem_vm.c`.

## Compiling a script

```text
imp-tools mex M/stats.mex --root .
imp-tools mex -q -a -s4096 --heap-size 16384 M/stats.mex --root .
imp-tools mex --disasm M/stats.vm
```

By default the `.vm` image is written beside the source. Use `-o` to select
another destination. The source directory is the default include tree; pass
`--root` when a script uses includes elsewhere in the BBS tree (for example
`M/language.mh` including a file in `Lang`). The Imperator extension declarations
are [available in `maxv4.mh`](../mex-extensions.md) on fresh installations.
