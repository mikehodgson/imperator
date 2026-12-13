# Caller login

The v3 login sequence in `max/max_log.c` accepts a complete name or an existing
single-word handle at the first prompt. Otherwise it asks for the last name,
unless `Single` is configured. The user file treats names and aliases as one
login namespace. The password prompt masks its input. After five failed checks,
v3 marks the unsuccessful logon and disconnects. v4 never includes a password
or a password hash in either log.

In `baduser.bbs`, blank lines and lines beginning with `;` are ignored. A
normal entry matches a whole name or a word in it; `~` introduces a
case-insensitive substring. v3 checks this list when considering a new account.
`names.max` is actually a message-address book (`max/m_header.c`), not a
credential store: its comma-delimited first field is a shorthand, `*` marks a
sysop-only entry, and `end` terminates the list. To avoid a collision with
legacy shorthands, v4 checks that first field when accepting a new name or
alias. Neither file grants access to an existing account.

Login prompts reuse the named MAID entries and corresponding legacy LTF slots
when configured. v4 supplies original built-in wording for a missing prompt.
The system log uses the existing v3 formatter and honours `Log Mode`; a
configured language's calling and login failure messages are used when present.
