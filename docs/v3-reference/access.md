# Privilege levels, classes, keys, and ACS

> **Status: VERIFIED.** The rules below are derived from the Maximus access evaluator and the shipped `access.ctl`, `menus.ctl`, and area files. Imperator's [tests](../../crates/imp-config/tests/access.rs) cover the described behavior; it has not been checked against a running Maximus system.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `max/uclass.h`, `max/max_clss.c`, `max/max_accs.c`, `ctl/access.ctl`.

- `access.ctl` class records are now parsed into typed [`AccessDefinitions`](../../crates/imp-config/src/access.rs) from each `Access <name>` block. The parser retains fields and source locations; runtime policy enforcement remains separate.
- Defaults follow the Maximus class initializer: level 10, key from the uppercased first class-name character, description equal to the class name, 45 minutes per call, 60 minutes cumulative per day, unlimited calls, 300 baud minimums, a 1000 KB file limit, and zero ratio/reward/flags. `Oldpriv -1` means no legacy mapping; `Calls -1` means unlimited.
- Baud settings are stored by Maximus in hundreds of baud. Imperator accepts the configured baud value and retains the Maximus truncation to a multiple of 100. `FileLimit` is a 32-bit kilobyte value; other numeric class limits use the Maximus 16-bit range.
- Imperator adds optional `FileCountLimit <n>` for the maximum number of downloads per day. Omit it for no count limit; zero disallows downloads. Free-size downloads still count as files. `NoFileLimit` bypasses both daily limits and the ratio.
- `LoginFile`/`File` names a file shown after login. A filename without a directory is relative to the configured Misc path; the parser retains the configured value for path resolution by the system loader.
- Class aliases and descriptions may contain multiple words. A later assignment to a scalar field replaces the earlier value; repeated `Flags` and `MailFlags` entries accumulate.
- Unknown flag names produce located warnings and are ignored. Duplicate class names are errors; repeated levels or nonzero key letters produce warnings, matching the legacy distinction.
- `UserFlags` accepts decimal values and hexadecimal values prefixed by `$`, `0x`, or `x` (case-insensitive). Access and mail flag masks retain their Maximus numeric values:

| `Flags` name | Typed flag | Mask |
|---|---|---:|
| `UploadAny` | `AccessFlag::UploadAny` | `0x00000001` |
| `DloadHidden` | `AccessFlag::DownloadHidden` | `0x00000002` |
| `ShowAllFiles` | `AccessFlag::ShowAllFiles` | `0x00000004` |
| `ShowHidden` | `AccessFlag::ShowHidden` | `0x00000008` |
| `Hide` | `AccessFlag::Hide` | `0x00000010` |
| `Hangup` | `AccessFlag::Hangup` | `0x00000020` |
| `NoFileLimit` | `AccessFlag::NoFileLimit` | `0x00000040` |
| `NoTimeLimit` | `AccessFlag::NoTimeLimit` | `0x00000080` |
| `NoLimits` | Both limit flags | `0x000000C0` |

| `MailFlags` name | Typed flag | Mask |
|---|---|---:|
| `ShowPvt` | `MailFlag::ShowPrivate` | `0x01000000` |
| `Editor` | `MailFlag::Editor` | `0x02000000` |
| `LocalEditor` | `MailFlag::LocalEditor` | `0x04000000` |
| `NetFree` | `MailFlag::NetFree` | `0x08000000` |
| `MsgAttrAny` | `MailFlag::MessageAttributeAny` | `0x10000000` |
| `WriteRdOnly` | `MailFlag::WriteReadOnly` | `0x40000000` |
| `NoRealName` | `MailFlag::NoRealName` | `0x80000000` |

- A user has a 16-bit numeric privilege (`priv`) and a 32-bit key mask (`xkeys`). Bits 0–7 are keys `1`–`8`; bits 8–31 are keys `A`–`X`. Each required key must be set, and each `/!key` must be clear.
- `access.ctl` defines a named class and numeric level, plus limits, flags, aliases, and other policy. The shipped file defines `Normal` at level 30 and `Sysop` at level 100. Class names and aliases are matched without regard to ASCII case.
- An ACS is a sequence of terms separated by `,`, `&`, or `|`. Comma and ampersand connect with AND; vertical bar connects with OR. Maximus evaluates from left to right and short-circuits according to each term's following separator; there is no grouping syntax.
- A term may be a numeric level or class name. With no operator, the comparison is `current privilege >= requested level`. Supported comparisons are `>`, `>=`, `<`, `<=`, `=`, `==`, `!=`, and `<>`. Prefixing the comparison target with `@` compares the user's real/original privilege instead.
- A `/` suffix specifies keys. For example, the shipped `menus.ctl` documents `Normal/1C`: at least Normal privilege and both keys `1` and `C`. `/!B` forbids key B. The `!` and `!=` privilege operators both mean “not equal.”
- `name=value` and `alias=value` compare the corresponding user field case-insensitively; underscores in the expected value stand for spaces. The shipped `filearea.ctl` uses `ACS Sysop`, while `msgarea.ctl` includes `ACS Transient` and `ACS Demoted`.
- Imperator reports unknown classes and malformed key expressions as errors instead of granting access. The `AccessEvaluator` receives classes from the config layer and an explicit user context; loading `access.ctl` and applying ACS to menus/areas remain configuration/session stories.
- The compiled ACCESS.DAT (header signature `0x8F7C9321`) is ignored by Imperator.
