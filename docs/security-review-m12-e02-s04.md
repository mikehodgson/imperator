# M12-E02-S04 security review

**Date:** 2026-12-29
**Scope:** Authentication, path handling, door spawning, SFTP, MEX sandboxing,
and admin socket permissions.

The review was a static source inspection. It covered RLogin and SSH account
resolution, password hashing and verification, SFTP/SCP path confinement,
native and DOSBox door process spawning, MEX execution limits and filesystem
access, and Unix socket/Windows named-pipe admin endpoint permissions.

## Findings

### High (confidence 10/10): unauthenticated RLogin auto-login

When `RLogin AutoLogin on` was configured, the server-user field supplied by
the RLogin client selected an existing account without proving that the
client was that user. The vulnerable account lookup was in
`crates/impd/src/login.rs` (before this fix, lines 143–149). RLogin does not
carry an authenticated identity.

**Status:** Fixed in this PR. RLogin names now only prefill the interactive
login prompt, which always requires a password. The legacy setting is
retained for parsing but ignored with a startup warning.

### Medium (confidence 9/10): legacy unsalted MD5 password hashes

Imported `md5:<digest>` credentials remain in the database until the user next
successfully logs in. If the database is obtained, unsalted MD5 permits
offline dictionary or brute-force recovery. The legacy verification path is
in `crates/imp-store/src/password.rs` (before this fix, lines 106–113).

**Status:** Addressed without requiring password resets. Imported MD5 digests
and pre-existing `md5:<digest>` rows are wrapped in per-record salted Argon2id
when imported or when the database opens. The next successful login upgrades
the hash to one derived directly from the supplied password. Because the
original password is unavailable during the wrapping step, this reduces
offline guessing throughput but does not provide the same protection as a
direct Argon2id hash of the original password.

### Medium (confidence 9/10): Imperator password hashes are case-insensitive

New Argon2id hashes currently use an ASCII-lowercased password, so changing
letter case does not change the credential. The normalization helper is in
`crates/imp-store/src/password.rs` (before this fix, lines 166–168). This
reduces the effective password keyspace.

**Follow-up:** [Issue #323](https://github.com/mikehodgson/imperator/issues/323)
tracks preserving case for current Imperator password hashes while retaining the
legacy comparison behavior needed to upgrade imported accounts.

## Findings filed

- [Issue #321](https://github.com/mikehodgson/imperator/issues/321) tracks the
  RLogin authentication bypass fixed in this PR.
- [Issue #322](https://github.com/mikehodgson/imperator/issues/322) tracks
  migration of remaining legacy MD5 hashes (addressed by this change).
- [Issue #323](https://github.com/mikehodgson/imperator/issues/323) tracks
  case-sensitive Imperator password verification.

## Limitations

This was a static review; network listeners and filesystem permissions were
not exercised at runtime. No third-party MEX images or deployment-specific
door/SFTP configuration were available for targeted testing.
