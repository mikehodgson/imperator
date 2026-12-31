# ARCmail bundles

**Status: VERIFIED.** Checked by [`bundle.rs`](../../crates/imp-ftn/tests/bundle.rs) with synthetic bundles; not exchanged with another mailer.

ARCmail filenames end in a day and sequence extension (`.MO0` through
`.SUZ`, case-insensitive, using MO/TU/WE/TH/FR/SA/SU). The suffix is not
the compression format. ZIP is recognized by its signature and needs no
external software; other formats match the `Ident` entries in
[`compress.cfg`](transfer-config.md), last matching entry first.

A bundle contains flat `.PKT` files with unique names (ignoring case).
The reader does not extract ZIP paths to the filesystem. Nested and
non-regular entries and duplicate packet names are rejected; non-packet
files in the root are ignored. A bundle is limited to 1024 packet files
and 64 MiB total packet data, as well as 64 MiB of compressed input.

Non-ZIP packing and unpacking run the configured `Add` or `Extract`
command without a shell, in a fresh temporary directory. `%a` is a staged
archive filename and `%f` is the list of staged packet filenames or
`*.pkt` for extraction. Keep the packing `%f` unquoted so each filename
becomes a separate argument. The archiver must handle its own wildcards;
the shell is not used.
Use trusted native archivers that prevent writes outside their extraction
directory, and enable external archivers only for trusted peers. Staging
is not an OS sandbox and does not limit the child process's disk writes.

Verification: built-in ZIP round trips and rejection cases, plus a native
`tar` round trip through `compress.cfg` (`cargo test -p imp-ftn --test bundle
-- --include-ignored`).
