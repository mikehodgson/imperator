# Message and file area control files

**Status: VERIFIED** by [`areas.rs`](../../crates/imp-config/tests/areas.rs). The descriptions below are based on the shipped
`msgarea.ctl` and `filearea.ctl` samples, plus the Maximus parsers
`util/s_marea.c`, `util/s_farea.c`, and `util/s_parse.c`. They describe the
input semantics, not the compiled `marea.dat` or `farea.dat` binary layouts.

Imperator parses both files into ordered area/division trees. Area names inside
divisions are qualified with parent names separated by periods
(`division.area`, or `parent.child.area` for nested divisions). A period is
reserved for qualification and is not allowed inside an individual area or
division name. Division begin directives take a name, ACS, display-file
path, and a description; their matching end directives close the innermost
division. Message and file divisions are independent.

Paths and ACS values are retained for later configuration/runtime consumers.
The area parser does not resolve paths or evaluate ACS strings. Unknown area
keywords and unrecognized style values are retained as source-located
warnings.

Maximus pointers: `util/s_marea.c`, `util/s_farea.c`, `util/s_parse.c`,
`util/s_misc.c`.

## Message areas

Each `MsgArea <name>` block may contain `ACS`, `Desc`/`Description`, `Path`,
`Tag`, `Style`, `Origin`, `Renum`, `AttachPath`, `MenuName`, `Override`,
`Barricade`, and SILT `App`/`Application` annotations.

`Style` values can be combined. Aliases in one row normalize to the same
setting. If no visibility option is present, the Maximus default is `Pub`;
the message-base format defaults to Squish.

| Style values | Meaning |
|---|---|
| `Squish` | Squish message base (default). |
| `*.MSG`, `SDM` | FidoNet `.MSG` message base. |
| `Local`, `Loc` | Local distribution; Maximus assigns no additional flag. |
| `Net`, `Matrix` | Netmail/Matrix distribution. |
| `Echo`, `EchoMail` | Echomail distribution. |
| `Conf`, `Conference` | Conference distribution. |
| `Pub`, `Public` | Permit public messages. |
| `Pvt`, `Private` | Permit private messages. |
| `ReadOnly` | Prevent ordinary posting. |
| `HiBit`, `HighBit` | Preserve high-bit text. |
| `Anon`, `Anonymous` | Permit anonymous messages. |
| `NoNameKludge` | Suppress the REALNAME kludge. |
| `RealName` | Force the user's real name. |
| `Alias` | Force the user's alias. |
| `Audit` | Enable message auditing. |
| `Hidden` | Omit the area from ordinary area lists. |
| `Attach` | Permit local file attachments. |
| `NoMailCheck` | Skip personal-mail checking in this area. |

`Origin <primary> <seen-by> [text...]` overrides the System addresses or
origin text. A `.` address means use the corresponding System address. When
text is omitted, the System name is used. `Renum Max <count>` and
`Renum Days <days>` set message-retention limits. `AttachPath <path>` sets
the area's attachment directory. `MenuName <old> <new>` substitutes an area
menu. `Override <menu> <command> <ACS> [hotkey]` changes one command's access
rule. `Barricade <menu> <file>` supplies an area-specific entry check.

The message-area selector accepts literal area names (including numeric
names) and names qualified by their divisions. Hidden areas are not listed
or visited by next/previous, but a caller who knows the name can enter if
the normal access checks succeed. Division access and area ACS are checked
before a barricade. A barricade data file accepts `!name` or `!ALL` entries,
or a password in the first column. The optional second column specifies a
temporary class and keys, or `NoAccess`. Spaces in real names are represented
by underscores in named entries. Password entries must not be tried during
an unattended traversal. Temporary grants are for the designated menu only;
they never change the caller's stored account. References: Maximus
`max/m_area.c`, `max/m_isval.c`, `max/max_bar.c`, and `max/max_sq.c`.

## File areas

Each `FileArea <name>` block may contain `ACS`, `Desc`/`Description`,
`Download`, `Upload`, `FileList`, `Type`, `MenuName`, `Override`,
`Barricade`, and SILT `App`/`Application` annotations. `FileList` sets the
FILES.BBS catalog path when it is not beside the downloadable files.

`Type` values can be combined:

| Value | Meaning |
|---|---|
| `Slow` | Assume files exist without checking the download path. |
| `Staged` | Copy downloads through the staging directory. |
| `NoNew` | Exclude the area from new-file scans. |
| `CD` | Combination of `Slow`, `Staged`, and `NoNew`. |
| `Hidden` | Omit the area from ordinary area lists. |
| `DateAuto` | Force automatic date handling. |
| `DateManual` | Force manual date handling. |
| `DateList` | Use list-date handling. |
| `FreeTime` | Downloads do not count against time limits. |
| `FreeSize`, `FreeBytes` | Downloads do not count against byte limits. |
| `Free` | Combination of `FreeTime` and `FreeBytes`. |
| `NoIndex` | Exclude the area from the global file index. |

`MenuName`, `Override`, and `Barricade` use the same forms as in message
areas. `Override` retains the menu, Maximus command name, ACS string, and optional
hotkey for the menu/configuration layer.

The file-area selector checks the enclosing divisions and area ACS before
admission. Named barricade entries can be checked without interaction;
password entries require an explicit selection. Next/previous traversal
does not prompt for passwords. A successful temporary grant belongs to the
selected area and its designated menu, rather than the stored account.
References: `max/f_area.c`, `max/m_isval.c`, and `max/max_bar.c`.

For file-area menu overrides, the optional letter selects which existing
option of the specified command is affected; it does not rename its key.
The first matching override supplies the option's ACS in place of its
normal ACS. `MenuName` replaces the named menu while that area is current,
and returning to another area restores the original menu.
Reference: `max/max_menu.c`.
