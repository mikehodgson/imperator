# MEX .VM image format and runtime model

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `mex/vm.h`, `mex/vm_read.c`, `mex/vm_run.c`, `mex/mex.h` (quad ops), `max/mex.c` (the intrinsic table), `m/max.mh` (the global struct layouts).

To document in M9-E01-S01:

- The file header (magic/version, sizes of the global data, code, and string segments, function and import counts).
- The global data segment and initialisers.
- The function table (name, entry quad, frame size).
- The import table (intrinsic names, resolved at load time by name).
- The quad encoding (opcode, operand addressing modes, operand sizes).
- The runtime model: data segment, stack frames, the heap for strings and dynamic arrays, string descriptors, and by-reference arguments.
- The globals `usr`, `marea`, `farea`, `msg`, `id`, `sys`, and `input`: their layouts from `max.mh` and which fields are writable.
