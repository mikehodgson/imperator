# binkp mail exchange

Status: VERIFIED against binkd on Linux in both connection directions.

Implemented independently from [FTS-1026](https://defsol.com/files/ftsc/fts-1026.001)
and the [CRAM and multiple-batch extensions](https://www.ritlabs.com/binkp/).
No Maximus or binkd implementation code is used.

- TCP frames start with a big-endian 16-bit word. The high bit marks a command
  and the low 15 bits count payload bytes. A command's first payload byte is its
  opcode. Both sides send `VER ... binkp/1.1` and `ADR` during setup.
- The listener advertises `OPT CRAM-MD5-<hex nonce>` before `ADR`. The caller
  answers with `PWD CRAM-MD5-<hex HMAC-MD5>`. The bytes of the decoded nonce
  are the HMAC message and the case-sensitive session password is its key.
  Only explicitly configured peers are accepted. Plaintext password fallback
  is not offered. CRAM protects the password in transit but does not encrypt
  mail or authenticate the listener to the caller; use a trusted link or
  private tunnel.
- A peer configured with a `-` password is unsecured: both sides exchange
  `PWD -` and `OK non-secure` instead of CRAM. The address must still match a
  configured unsecured peer. Secured peers never accept a non-secure session.
- `FILE` declares name, length, Unix timestamp, and offset. `GOT`/`SKIP` refer
  to the first three fields. `GET` requests a new offset; incoming interrupted
  transfers restart from zero rather than keeping partial files across sessions.
  Names must be portable, flat filenames; both standard `\xHH` and legacy `\HH`
  filename escapes are recognized. Receives are staged under a non-mail
  extension and published without overwriting existing files. An identical
  file already present can be acknowledged without storing it twice.
- Both sides may send concurrently. With binkp/1.1 multiple batches, a batch
  that contained commands is followed by another `EOB` exchange. Maximus
  offers its queue snapshot in the first batch and also accepts later inbound
  batches. It does not implement FREQ processing, compression, or binkd's
  optional transport encryption extensions.
- Each session owns the configured peer's BSO `.bsy` flag. Even when a caller
  advertises additional AKAs, the authenticated peer only gets its own queue.
  Loose netmail is presented as `.pkt`; flow entries are consumed only after
  a matching `GOT`, applying keep/delete/truncate as requested. Skipped and
  unacknowledged files remain queued. `.hut`/`.hlo` mail waits for inbound
  pickup. The built-in mailer can [run the tosser automatically](../configuration.md#optional-binkp-mailer);
  this does not change the wire exchange or require support from the peer.

The Linux CI test runs the CLI and daemon against a separately installed
`binkd`: `cargo test --locked -p imp-tools --test binkp binkd_interoperability -- --ignored`.

The Imperator offline editor's Mail Networks menu configures the optional
listener and peer endpoints. Session passwords are entered separately and
masked; they are not Squish packet or AreaFix passwords. The editor validates
the selected Squish main file (including staged bytes), referenced sidecars,
and peer spool destinations before publishing changes. It does not schedule
polls: a dial-out session is initiated by the CLI.
