# Privilege levels, classes, keys, and ACS

> **Status: SURVEYED.** The rules below are derived from the v3 access evaluator and the shipped `access.ctl`, `menus.ctl`, and area files. v4's independent tests cover the described behavior; it has not been checked against a running v3 system.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/uclass.h`, `max/max_clss.c`, `max/max_accs.c`, `ctl/access.ctl`.

- A user has a 16-bit numeric privilege (`priv`) and a 32-bit key mask (`xkeys`). Bits 0–7 are keys `1`–`8`; bits 8–31 are keys `A`–`X`. Each required key must be set, and each `/!key` must be clear.
- `access.ctl` defines a named class and numeric level, plus limits, flags, aliases, and other policy. The shipped file defines `Normal` at level 30 and `Sysop` at level 100. Class names and aliases are matched without regard to ASCII case.
- An ACS is a sequence of terms separated by `,`, `&`, or `|`. Comma and ampersand connect with AND; vertical bar connects with OR. v3 evaluates from left to right and short-circuits according to each term's following separator; there is no grouping syntax.
- A term may be a numeric level or class name. With no operator, the comparison is `current privilege >= requested level`. Supported comparisons are `>`, `>=`, `<`, `<=`, `=`, `==`, `!=`, and `<>`. Prefixing the comparison target with `@` compares the user's real/original privilege instead.
- A `/` suffix specifies keys. For example, the shipped `menus.ctl` documents `Normal/1C`: at least Normal privilege and both keys `1` and `C`. `/!B` forbids key B. The `!` and `!=` privilege operators both mean “not equal.”
- `name=value` and `alias=value` compare the corresponding user field case-insensitively; underscores in the expected value stand for spaces. The shipped `filearea.ctl` uses `ACS Sysop`, while `msgarea.ctl` includes `ACS Transient` and `ACS Demoted`.
- v4 reports unknown classes and malformed key expressions as errors instead of granting access. The `AccessEvaluator` receives classes from the config layer and an explicit user context; loading `access.ctl` and applying ACS to menus/areas remain configuration/session stories.
- The compiled ACCESS.DAT (header signature `0x8F7C9321`) is ignored by v4.
