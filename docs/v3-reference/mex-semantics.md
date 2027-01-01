# MEX source semantics

**Status: VERIFIED** for the scalar, declaration, and control-flow rules below,
from the Maximus source and targeted Win32 MEX 3.01 quad listings (`mexn -q`). See
[MEX VM images](mex-vm.md) for the execution and packed operand formats.

## Declarations and storage

- Names are case-sensitive. File declarations become visible in order; a call
  must see a definition or prototype already, even if the body comes later.
  Functions can recur. A prototype with no definition can describe a host
  import; the checker does not require the host to be present while compiling.
- Each braced statement opens a lexical scope. A declaration hides an outer
  declaration of the same name; two declarations in one scope collide. The
  function's parameters and outermost body declarations share a scope. Struct
  fields have their own namespace, and a struct is identified by its
  declaration, not by the shape of its fields.
- `char` (also `byte`) defaults to unsigned, `int` (`word`) to signed and
  `long` (`dword`) to signed. These occupy 1, 2 and 4 bytes, respectively; the
  VM stores a `string` in a six-byte descriptor. Layout is packed, without
  alignment: fields and array elements occupy consecutive byte ranges in
  declaration/subscript order.
- Array bounds are inclusive, from 0 through 32767, with the upper bound at
  least the lower bound. Open upper bounds are permitted for parameters,
  not storage. For an open-bound parameter only the upper bound is a
  wildcard; lower bound and element type still match. Array addressing
  subtracts the lower bound before applying the element stride. The original
  default compiler does not reject a constant out-of-range subscript. A
  string index is a separate, one-based operation that produces a signed
  `char`; reads and writes have different VM operations.
- At calls, scalars and strings are normally passed by value (a string
  parameter is independent of its caller's string). Arrays and structs are
  passed by address even without `ref`. A `ref` parameter requires an
  addressable argument of the matching type; `ref void` is an opaque
  catch-all address, not an ordinary `void` value. A string character read
  is a value, not a valid reference argument. A cast changing only integer
  signedness preserves the original storage location.

## Values and execution order

- Character literals are bytes, signed below `0x80`. Integer literals below
  `65536` are words unless suffixed `L`; word literals at least `32768` are
  unsigned. Larger or explicitly long literals are dwords. The Win32
  compiler treats even high-bit dword literals as signed, as observed by
  their print dispatch. `U` alone does not force unsigned interpretation.
  Unary negation keeps the width but produces a signed result.
- Numeric assignment, explicit casts, value arguments, and returns can
  change width and signedness. Widening uses the source sign, narrowing
  drops high bits, and same-width signedness changes leave the bits alone.
  Binary operations first widen the narrower operand to the wider operand's
  type; for equal widths, signed wins. Comparisons and logical operators
  yield signed word 0 or 1. Strings support concatenation (`+`), comparison,
  and assignment but do not mix with numbers. `sizeof(type)` yields a signed
  word; `sizeof(void)` is zero, and an open array has no size.
- `:=` performs assignment and has the destination as its result; `=` is
  equality. A control predicate must be an integer. Logical `and` and `or`
  are eager. Nested operations and calls emit in source order. The value in a
  direct variable operand is read when the consuming quad executes: in
  `state + bump()` the call can change `state` before the addition reads it.
  Computed call arguments finish in source order before their values are
  passed in reverse stack order. A width-changing explicit cast executes at
  its source position, while binary operand coercion occurs after both
  operands have been evaluated and argument coercion occurs when passing
  the value. Same-width integer casts emit no quad and do not read storage
  early, including when they change signedness.
- An ellipsis-only prototype such as `print(...)` dispatches each argument
  to a typed single-argument function. Its name is `__`, the original
  function name, and the argument's uppercased type spelling with spaces
  and array punctuation changed to underscores. For example, an unsigned
  word selects `__printUNSIGNED_INT`, and a named structure `card` selects
  `__printSTRUCT_CARD`. The original compiler computes all argument
  expressions before invoking the typed functions in source order. It
  determines each argument's reference or value passing independently,
  and a non-void dispatch reads its declared result register after the last
  call. `max.mh` declares the scalar/string print overloads; scripts can
  supply their own aggregate overloads.

## Control flow and diagnostics

- `if`/`else`, pre-test and post-test loops, and `for` use integer conditions.
  A missing `for` test means no conditional exit.
- Labels are scoped names, not fresh variables or global functions. A goto
  can go forward within its block or go out to an enclosing block; it cannot
  reach into a nested or sibling block. Pending references are resolved when
  scopes close. Labels and variables cannot share a name in the same scope.
- Imperator validates all parts of a repeated signature, including result type and
  parameter count. Win32 MEX accepts some mismatches by retaining the first
  return type and may overlook changes to an empty parameter list. Imperator
  diagnoses these instead of relying on an ambiguous calling convention.
  Aggregate operators and aggregate return values are not supported by the
  Imperator compiler: the original frontend sometimes emits those despite having
  no general aggregate-value operation in the VM.

Sources: Maximus `mex/sem_decl.c`, `mex/sem_expr.c`, `mex/sem_scop.c`,
`mex/sem_func.c`, `mex/sem_goto.c`, `mex/sem_flow.c`, `mex/mex_lex.c`,
`mex/mex_misc.c`, `mex/mex_tab.y`, and `m/max.mh`. Reproduce the ordering
probe with a global integer, a function that changes it, and expressions
`0 and bump()`, `1 or bump()`, `state + bump()`, and `print(state, bump())`.
