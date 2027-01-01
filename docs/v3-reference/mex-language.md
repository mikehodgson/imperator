# MEX source language

Status: VERIFIED against the shipped Maximus source corpus.

Scope: syntax accepted by the Maximus MEX compiler. Sources consulted for
language facts: `mex/mex_tab.y` (grammar), `mex/mex_lex.c` and `mex/mex_lex.h`
(token spelling and directives), and the shipped `m/*.mex`, `m/*.mh`, and
`lang/english.mh` (usage). This page does not specify type checking or VM
emission; see [the VM reference](mex-vm.md) for the binary format.

To check the original source corpus locally, set `IMP_V3_MEX_SOURCE` to
the Maximus root containing `m` and `lang`, then run:

```text
cargo test -p imp-mex --test compiler_parser_corpus -- --ignored
```

The test parses all 25 shipped `.mex` files and `m/max.mh` without shipping
or rewriting them.

## Text and directives

- Keywords ignore ASCII case. Identifiers start with a letter or underscore
  and continue with letters, digits or underscores. Macro names are
  case-sensitive. Whitespace is insignificant except for the line ending of a
  directive or `//` comment. String and character payloads are bytes, not
  Unicode code points; the input can contain legacy single-byte text.
- Decimal and `0x` hexadecimal literals produce a 16-bit value unless the
  magnitude needs 32 bits or the suffix includes `L`. `U` is accepted but does
  not change the Maximus literal type. A character literal is one byte. Adjacent
  string literals concatenate. Both quoting styles accept `\n`, `\r`, `\t`,
  `\a`, `\b`, `\f`, and `\v`; other escaped characters generally mean the
  character itself. String literals additionally accept `\xHH` byte escapes.
- `#include` accepts `"path"` or `<path>`. Corpus includes are relative to the
  script/header directory, including a sibling `../lang` language tree. The Maximus
  compiler also consults its current directory and `MEX_INCLUDE`. Imperator instead
  tries the including file's directory and then the explicit system root,
  resolving both slash styles and ASCII case but never opening files outside
  that root. It does not consult the environment for include search paths.
- `#define NAME replacement` introduces an object macro. The replacement can
  be empty, a literal/name, or several tokens such as a function call. Maximus does
  not expand macros encountered inside a replacement. `#undef NAME` removes
  the definition. Identical repeated definitions are accepted.
- `#ifdef` and `#ifndef` select by existence of a macro, with optional
  `#elifdef` (also spelled `#elseifdef`) and `#else`, closed by `#endif`.
  Branches nest and at most one arm of each conditional is active; a skipped
  branch does not expand macros, load includes, or report its `#error`. An
  active `#error` reports the text following the directive. There are no
  parameterized macros or general `#if` expressions in this dialect.
- Imperator retains each token's originating file, one-based line, and byte column.
  Tokens expanded from macros are attributed to the use site. Inputs,
  preprocessing, and parsing are bounded. Conditional groups are local to
  their file, but macros are shared throughout the include tree.

## Declarations and statements

- A variable group is written `type: first, second;`. The Maximus grammar has no
  initializer in a declaration. The Imperator AST represents optional initializers
  for the `type: name := expression;` extension.
- Types are `char` (unsigned byte by default), `int` (16 bits), `long` (32
  bits), `string`, `void`, `struct Name`, or `array[lower..upper] of type`.
  `signed` and `unsigned` qualify the three integer types. Array bounds are
  word literals; omitting the upper bound denotes an open range. Types nest
  for multidimensional arrays. Maximus rejects descending or greater-than-32767
  bounds during compilation.
- `struct Name { declarations };` defines a named record. Functions use
  `type name(parameters)` (no colon after the return type) followed by a
  block or `;` for a prototype. Parameters are `type: name`, optionally
  prefixed with `ref`; `...` is the variadic marker.
- Blocks use braces, and their declarations precede statements. Statements
  include `if (expression) statement [else statement]`, `while (expression)
  statement`, `do statement while (expression);`, `for (init; test; step)
  statement` with each expression optional, `return [expression];`,
  `goto label;`, `label: statement`, expression statements, and empty `;`.
  `else` applies to the nearest pending `if`. Although `then` is reserved,
  it does not belong in the `if` syntax.

## Expressions

Calls start from a function name. Variable access may be followed by one or
more `.field` and `[index]` selections. Parentheses group expressions. A cast
is `(type) primary`, `sizeof(type)` takes a type, and unary `-` takes a primary.
Assignment requires variable access on the left.

Distinctive Maximus binary operator precedence, lowest first:

| Group | Operators | Associativity |
|---|---|---|
| Assignment | `:=` | Right |
| Logical | `and`, `or` | Left |
| Equality | `=`, `<>` | Left |
| Relational | `<`, `<=`, `>`, `>=` | Left |
| Shift and bitwise | `shl`, `shr`, `&`, `\|` | Left |
| Additive | `+`, `-` | Left |
| Multiplicative | `*`, `/`, `%` | Left |

These are not C operator spellings or precedence rules: `=` tests equality,
`and` and `or` share a level, and the shifts share a level with `&` and `|`.
