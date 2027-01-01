# Caller login

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a running Maximus.

The Maximus login sequence in `max/max_log.c` accepts a complete name or an existing
single-word handle at the first prompt. Otherwise it asks for the last name,
unless `Single` is configured. The user file treats names and aliases as one
login namespace. The password prompt masks its input. After five failed checks,
Maximus marks the unsuccessful logon and disconnects. Imperator never includes a password
or a password hash in either log.

In `baduser.bbs`, blank lines and lines beginning with `;` are ignored. A
normal entry matches a whole name or a word in it; `~` introduces a
case-insensitive substring. Maximus checks this list when considering a new account.
`names.max` is actually a message-address book (`max/m_header.c`), not a
credential store: its comma-delimited first field is a shorthand, `*` marks a
sysop-only entry, and `end` terminates the list. To avoid a collision with
legacy shorthands, Imperator checks that first field when accepting a new name or
alias. Neither file grants access to an existing account.

Login prompts reuse the named MAID entries and corresponding legacy LTF slots
when configured. Imperator supplies original built-in wording for a missing prompt.
The system log uses the existing Maximus formatter and honours `Log Mode`; a
configured language's calling and login failure messages are used when present.

## New accounts

Maximus takes a new user's privilege from `Logon Level`. `Logon Preregistered`
instead shows the application information without creating an account.
The application collects a location, optionally asks for an alias or real
name and phone based on the `Ask` directives, then stores a confirmed password.
`Uses Application`, `Uses NewUser1`, and `Uses NewUser2` control the artwork
at those stages. `:script` references use the display-engine MEX hook; the
MEX runtime is a separate milestone.

Imperator accepts longer passwords, masks both entries, and stores Argon2id for
new accounts. Video, charset, and colour choices offer the negotiated
defaults; explicit charset and colour settings are persisted separately from
Maximus user flags. A saved RIP preference does not enable graphics unless the
current terminal answers the RIP probe and accepts the offer.

## Call limits

The class at or immediately below the user's privilege sets `Time`, `Cume`,
and `Calls`. With no classes configured, the defaults are 45 minutes per
call, 60 minutes per day, and no daily call-count limit. Completed minutes
and calls are charged to the local date the caller signed in, as in Maximus.
One account may be online on only one node at a time.

The next `exit=` event in the configured task's `events%02x.bbs` caps the call;
yell windows do not, and this does not execute the event. `Uses DayLimit` is
shown when the daily allowance is exhausted. `Uses TimeWarn` is shown within
five minutes of the live deadline, including for short calls.

A subscription deadline can be an expiry date/time or a remaining minute
balance, whichever is earlier. At expiry, the demotion flag changes the
account's level and recalculates its allowance. The hang-up flag ends the
call and soft-deletes the account, matching the legacy expiry flag.

## Logoff

Until the menu engine is available, a key at the signed-in prompt offers
logoff. Yes shows `Uses ByeBye` and ends the call; no returns to the
signed-in prompt. RIP is reset on a writable connection after the goodbye
display. Completed logons appear in the caller log even if the connection
drops before confirmation. The caller record, per-node totals and last caller,
user counters, and removal from the online list are saved together.

## Transport identities and imported passwords

Telnet and SSH guests enter credentials at the BBS prompt. RLogin's
server-user field pre-fills the editable name; only an explicitly trusted
RLogin listener auto-logs in that account. An SSH password or a registered
key can authenticate a BBS account without prompting twice.

In Imperator, rejected SSH passwords and verified public keys count toward the
same per-IP temporary-ban threshold as BBS password failures on Telnet,
RLogin and SSH. Successful SSH credential authentication clears previous
failures; a credential-free guest or authentication-method probe does not.
Operational errors during credential verification do not count as failures.

Imported Maximus plaintext is converted to case-sensitive Argon2id during import,
using the case stored in the Maximus record; it is never stored as plaintext in
Imperator. An imported Maximus MD5 digest is checked with ASCII case-folding and upgraded
to a case-sensitive Argon2id hash of the password as entered after a
successful password check in either the BBS or SSH login. This upgrade does
not change the recorded password-change date.

Earlier Imperator releases hashed ASCII-lowercased passwords without marking the
hashes. These accounts must enter their password with ASCII letters in lower
case, then change it, or have an administrator reset it. Old and new Argon2id
hashes cannot be distinguished, so there is no case-insensitive fallback.
