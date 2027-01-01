# ADR-0009: Database access strategy

- Status: Accepted
- Date: 2026-12-11 (proposed); accepted in M2-E01-S01

## Context

Sessions are async (ADR-0002), but rusqlite is synchronous: every call blocks the calling thread on disk I/O. SQLite in WAL mode allows many readers alongside one writer. Writers in different connections, whether in this process or in another (for example `impctl` running while the server is up), serialise on the database write lock.

## Decision

`imp_store::Database` is the only way Imperator code touches the database. It is a cheaply cloned handle over:

- **One writer connection behind a mutex.** `Database::write(|tx| ...)` runs the closure in a `BEGIN IMMEDIATE` transaction. It commits on `Ok` and rolls back on `Err` or panic. Taking the write lock at `BEGIN` means a transaction never fails half-way through with `SQLITE_BUSY` on its first write.
- **A small pool of reader connections.** `Database::read(|conn| ...)` runs the closure in a read transaction, so it sees one consistent snapshot. Readers are `query_only`. The pool keeps up to four idle connections and opens more on demand.
- **Async bridges.** `read_async` and `write_async` run the same closures through `tokio::task::spawn_blocking`. Session code awaits them and never blocks a runtime worker. Closures must be `Send + 'static`, so callers move owned arguments in and return owned results.
- **Connection settings.** Every connection uses `journal_mode=WAL`, `foreign_keys=ON`, and `synchronous=FULL` (user and message data must survive a power cut). It also has a 5-second busy timeout, which covers writers in other processes.
- **Repositories as free functions.** Repository modules (`users`, `messages`, `files`, `callers`, ...) take a `&Connection`. A `Transaction` dereferences to a `Connection`, so a caller can compose several repository calls in one transaction.
- **Migrations.** These are SQL scripts embedded in the binary, versioned by `PRAGMA user_version`, and applied in one `BEGIN IMMEDIATE` transaction when the database is opened. A file with a newer version than the binary knows is refused with `Error::SchemaTooNew`: no downgrades, and no writes to a schema this build does not understand.

## Consequences

- A slow write transaction delays every other writer, so write closures must stay short. In particular, do expensive work such as argon2 hashing before entering `write`.
- The single in-process writer means write throughput is bounded by one connection. That is ample for a BBS; message tossing batches many inserts into one transaction.
- Tests cover two processes writing concurrently (busy handling), migration idempotence, downgrade refusal, and rollback when an async closure panics.
- If profiling ever shows `spawn_blocking` overhead mattering, a dedicated writer thread with a channel can replace the mutex without changing the closure-based API.