# User file: USER.BBS, USER.IDX, last-read

> **Status: VERIFIED** for USER.BBS, USER.IDX, the user hash and Squish `.SQL` last-read files, by `crates/imp-legacy/tests/users.rs` over the authentic `tests/fixtures/v3/data/dosbox-lab/` files. For the *.MSG `LASTREAD`/`LASTREAD.BBS` files the only authentic one is an empty `LASTREAD.BBS`, so their contents are checked only against synthetic fixtures.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `max/max_u.h` (the record), `slib/userapi.c` (the index and its hash), `max/m_lread.c` (last-read files).

## USER.BBS

USER.BBS is an array of fixed-size records with no file header. A record is **460 bytes**.

`struct_len` holds the record length divided by 20, so 23 for a 460-byte record. Maximus itself always steps through the file at a fixed 460-byte stride and does not consult `struct_len` when reading. Imperator does the same: it uses a 460-byte stride, warns about records whose `struct_len` is not 23, and treats a file whose length is not a multiple of 460 as having a truncated final record. Strings are NUL-padded CP437.

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 36 | str | name | real name |
| 36 | 36 | str | city | |
| 72 | 21 | str | alias | handle |
| 93 | 15 | str | phone | voice phone |
| 108 | 2 | u16 | lastread_ptr | slot in the last-read files (see below) |
| 110 | 2 | u16 | timeremaining | minutes left; only meaningful while passing the user to an external program |
| 112 | 16 | bytes | pwd | plaintext, NUL-padded; or a raw 16-byte MD5 digest when `bits` has 0x40 |
| 128 | 2 | u16 | times | total previous calls |
| 130 | 1 | u8 | help | help level |
| 131 | 2 | u16 | group | unused by Maximus |
| 133 | 1 | u8 | video | 0 TTY, 1 ANSI, 2 AVATAR, 3 RIP |
| 134 | 1 | u8 | nulls | NULs sent after CR |
| 135 | 1 | u8 | bits | flag set 1 (below) |
| 136 | 2 | u16 | dob_year | full year, e.g. 1970 |
| 138 | 2 | u16 | bits2 | flag set 2 (below) |
| 140 | 2 | u16 | max2priv | obsolete Max 2.x priv; ignore |
| 142 | 19 | str | dataphone | data/business phone |
| 161 | 1 | u8 | struct_len | record length ÷ 20 (23) |
| 162 | 2 | u16 | time | minutes online today |
| 164 | 2 | u16 | delflag | in USER.BBS: 0x01 deleted, 0x02 permanent (never purge) |
| 166 | 4 | u32 | msgs_posted | |
| 170 | 4 | u32 | msgs_read | |
| 174 | 1 | u8 | width | screen columns |
| 175 | 1 | u8 | len | screen rows |
| 176 | 2 | u16 | credit | NetMail credit, cents |
| 178 | 2 | u16 | debit | NetMail debit, cents |
| 180 | 2 | u16 | xp_priv | priv to demote to on expiry |
| 182 | 4 | stamp | xp_date | expiry date; zero = none |
| 186 | 4 | u32 | xp_mins | minutes until expiry |
| 190 | 1 | u8 | xp_flag | 0x01 by date, 0x02 by minutes, 0x04 demote, 0x08 hang up |
| 191 | 1 | u8 | sex | 0 unknown, 1 male, 2 female |
| 192 | 4 | stamp | ludate | last call |
| 196 | 4 | u32 | xkeys | keys; bit 0 = key 1 … bit 7 = key 8, bit 8 = A … bit 31 = X |
| 200 | 1 | u8 | lang | language index |
| 201 | 1 | i8 | def_proto | default protocol; negative = built-in / none |
| 202 | 4 | u32 | up | KB uploaded, all calls |
| 206 | 4 | u32 | down | KB downloaded, all calls |
| 210 | 4 | i32 | downtoday | KB downloaded today |
| 214 | 18 | bytes | reserved | preserve on rewrite |
| 232 | 2 | u16 | call | calls today |
| 234 | 1 | u8 | compress | default archiver index |
| 235 | 1 | u8 | df_save | holds the real delflag while in a door |
| 236 | 4 | u32 | extra | unused |
| 240 | 4 | stamp | date_1stcall | |
| 244 | 4 | stamp | date_pwd_chg | |
| 248 | 4 | u32 | nup | files uploaded |
| 252 | 4 | u32 | ndown | files downloaded |
| 256 | 4 | i32 | ndowntoday | files downloaded today |
| 260 | 2 | u16 | time_added | minutes credited today |
| 262 | 64 | str | msg | current message area name |
| 326 | 64 | str | files | current file area name |
| 390 | 1 | u8 | dob_day | |
| 391 | 1 | u8 | dob_month | |
| 392 | 4 | u32 | point_credit | |
| 396 | 4 | u32 | point_debit | |
| 400 | 4 | stamp | date_newfile | last new-files scan |
| 404 | 2 | u16 | priv | privilege level |
| 406 | 54 | bytes | reserved | preserve on rewrite |

Stamps use the layout in [stamp.md](stamp.md).

### `bits` (offset 135)

| Bit | Meaning |
|---|---|
| 0x01 | hotkeys |
| 0x02 | not available for chat |
| 0x04 | full-screen reader |
| 0x08 | "nerd": yells make no noise at the console |
| 0x10 | hidden from the user list |
| 0x20 | can receive raw tabs |
| 0x40 | `pwd` is an MD5 digest |
| 0x80 | RIP graphics |

### `bits2` (offset 138)

| Bit | Meaning |
|---|---|
| 0x0001 | last logon attempt failed |
| 0x0002 | can receive high-bit (IBM) characters |
| 0x0004 | obsolete (old AVATAR flag) |
| 0x0008 | uses the line editor rather than the full-screen editor |
| 0x0010 | wants "More?" prompts |
| 0x0020 | obsolete (old ANSI flag) |
| 0x0040 | has configured their profile |
| 0x0080 | send form feed / clear screen |
| 0x0100–0x8000 | obsolete; preserve |

### Deleted users

A deleted user keeps their slot. Bit 0x01 of `delflag` is set, and the record stays in place until a purge. A purge rewrites USER.BBS and USER.IDX together, renumbering the slots.

### Passwords

When `bits & 0x40` is set, `pwd` holds the 16-byte MD5 digest of the password, with no salt. Maximus lower-cases the password before hashing it.

Imperator wraps imported digests, and any remaining digests found when opening the database, in Argon2id with a random per-record salt. This adds a substantial per-guess cost and prevents reuse of precomputed unsalted-MD5 tables without requiring a password reset. Since the original password is unavailable, this wrapping cannot provide the same protection as hashing the original password directly. On successful login the exact supplied password is then hashed with Argon2id.

## USER.IDX

USER.IDX holds one 8-byte entry per USER.BBS record, in the same order:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | hash of `name` |
| 4 | 4 | hash of `alias` |

USER.IDX is only an accelerator. Maximus always reads the USER.BBS record to confirm a match, and rebuilds the index from USER.BBS when the two files' record counts disagree. Imperator may do the same. If an index entry and its record disagree, Imperator should trust USER.BBS.

### Hash function

Squish uses the same function for the `.SQI` To-hash and the area-name hashes. Call it the *Maximus hash*.

1. Start with a 32-bit accumulator of 0.
2. For each byte of the NUL-terminated string:
   1. Fold the byte to lower case. Only ASCII `A`–`Z` change; other bytes pass through.
   2. Shift the accumulator left by 4 bits, then add the folded byte, wrapping at 32 bits.
   3. Take the top nibble of the accumulator (bits 28–31). If it is non-zero, OR into the accumulator both that nibble shifted right by 24 bits and the nibble itself. The nibble is never cleared. This is unlike the classic ELF hash, which XORs the nibble in and then clears it.
3. Return the accumulator ANDed with `0x7FFFFFFF`.

An empty string hashes to 0.

**High-bit bytes.** The user-index variant processes the string through a *signed* character pointer, while the Squish variant uses the compiler's default `char`. For bytes ≥ 0x80 the two may disagree, and the user-index variant depends on undefined `tolower` behaviour for negative values.

Imperator uses the unsigned interpretation: add the byte value 0x80–0xFF. When the index lookup misses, Imperator falls back to a linear scan of USER.BBS, so a mismatch can never hide a user.

## Last-read pointers

Each user owns a slot number, `lastread_ptr`. Maximus allocates a new user the next unused slot number. Slots are per user, not per area: every message area has its own last-read file, and the user's value sits at `lastread_ptr × entry size`.

| Area type | File | Entry |
|---|---|---|
| Squish | `<base>.SQL` beside the `.SQD` | u32 UMSGID |
| *.MSG | `LASTREAD.BBS` in the area directory; the legacy single-user file `LASTREAD` (no extension) is used when `lastread_ptr` is 0 | u16 message number |

Maximus extends the files with zero entries as needed. A missing file, or an offset past the end, means "nothing read" (0).

## Imperator storage mapping

Imperator stores users in the SQLite `users` table (`crates/imp-store/migrations/0002_users.sql`, repository `imp_store::users`). The importer (M2-E03) maps each `_usr` field as follows.

| `_usr` field | Imperator column(s) | Notes |
|---|---|---|
| name | `name` | Unique, case-insensitive (ASCII), and shares one namespace with `alias` |
| city | `city` | |
| alias | `alias` | An empty string becomes NULL |
| phone | `voice_phone` | |
| lastread_ptr | `lastread_slot` | Kept so the importer can map the last-read files. NULL for users created in Imperator |
| timeremaining | — | Dropped; only meaningful while handing off to an external program |
| pwd + `bits` 0x40 | `password` | An MD5 digest is wrapped as `md5-argon2id:$argon2id$...` with a random salt at import; existing `md5:<hex>` rows are wrapped when the database opens. The exact supplied password is hashed to argon2id on next successful login, with no reset. Plaintext is hashed to argon2id at import and never stored |
| times | `times_called` | |
| help | `help_level` | |
| group | — | Dropped; unused by Maximus |
| video | `video` | |
| nulls | `nulls` | |
| bits 0x01/0x02/0x04/0x08/0x10/0x20/0x80 | `hotkeys`, `chat_unavailable`, `fs_reader`, `nerd`, `hidden`, `raw_tabs`, `rip` | One boolean column per bit |
| dob_year, dob_month, dob_day | `dob_year`, `dob_month`, `dob_day` | Zero becomes NULL (unknown) |
| bits2 0x0001/0x0002/0x0008/0x0010/0x0040/0x0080 | `last_logon_failed`, `ibm_chars`, `line_editor`, `more_prompt`, `configured`, `clear_screen` | |
| bits2 obsolete bits (0x0004, 0x0020, 0x0100–0x8000) | `legacy_bits2` | Preserved verbatim |
| max2priv | — | Dropped; obsolete |
| dataphone | `data_phone` | |
| struct_len | — | Dropped; a format detail |
| time | `minutes_today` | |
| delflag 0x01 / 0x02 | `deleted_at` / `permanent` | A deleted user gets `deleted_at` set to the import time |
| msgs_posted, msgs_read | `msgs_posted`, `msgs_read` | |
| width, len | `screen_width`, `screen_height` | |
| credit, debit | `netmail_credit`, `netmail_debit` | |
| xp_priv, xp_date, xp_mins, xp_flag | `expiry_priv`, `expiry_date`, `expiry_minutes`, `expiry_flags` | A zero date becomes NULL |
| sex | `sex` | |
| ludate | `last_call_at` | |
| xkeys | `keys` | Same bit layout |
| lang | `language` | |
| def_proto | `default_protocol` | Signed; negative means none / built-in |
| up, down, downtoday | `kb_uploaded`, `kb_downloaded`, `kb_downloaded_today` | A negative `downtoday` becomes 0 |
| call | `calls_today` | |
| compress | `archiver` | Maximus uses a one-based index; zero becomes an unset preference, and nonzero indices are decremented for Imperator |
| df_save, extra, reserved bytes | — | Dropped; door hand-off scratch, unused, and padding. Imperator has no Maximus exporter (ADR-0003) |
| date_1stcall | `first_call_at` | |
| date_pwd_chg | `password_changed_at` | |
| nup, ndown, ndowntoday | `files_uploaded`, `files_downloaded`, `files_downloaded_today` | A negative `ndowntoday` becomes 0 |
| time_added | `minutes_added_today` | |
| msg, files | `msg_area`, `file_area` | Area tags |
| point_credit, point_debit | `point_credit`, `point_debit` | |
| date_newfile | `new_files_since` | |
| priv | `priv` | |
| — | `id`, `created_at` | Imperator row id and creation (import) time |

Timestamps are stored as ISO 8601 local date-times (`2024-06-19T15:22:45`), the same local-time meaning as Maximus stamps.

Imperator checks legacy MD5 digests using ASCII-lowercased CP437 bytes. On a
successful login, it replaces the digest with a case-sensitive Argon2id hash
of the password as entered. Imported plaintext passwords are hashed with
their stored case during import.
