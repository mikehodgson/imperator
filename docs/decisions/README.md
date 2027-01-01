# Architecture Decision Records

Each ADR records one decision. To supersede a decision, add a new ADR that references the old one; don't rewrite history.

| ADR | Title | Status |
|---|---|---|
| [ADR-0001](0001-rust-cargo-workspace.md) | Rust Cargo workspace with focused crates | Accepted |
| [ADR-0002](0002-single-tokio-server.md) | A single tokio server process hosting all nodes | Accepted |
| [ADR-0003](0003-sqlite-with-v3-importer.md) | SQLite storage with a one-time Maximus importer | Accepted |
| [ADR-0004](0004-ctl-config-with-v4-keywords.md) | Parse .CTL files directly; Imperator settings are new max.ctl keywords | Accepted |
| [ADR-0005](0005-clean-room-mit.md) | Clean-room implementation under the MIT licence | Accepted |
| [ADR-0006](0006-tools-binary.md) | One imp-tools binary for Maximus-style utilities | Accepted |
| [ADR-0007](0007-mex-vm-and-compiler.md) | Run Maximus .VM files and provide a Rust MEX compiler | Accepted |
| [ADR-0008](0008-utf8-internal-cp437-edge.md) | UTF-8 internally, CP437 at the edges | Accepted |
| [ADR-0009](0009-db-access-strategy.md) | Database access strategy | Accepted |
| [ADR-0010](0010-fresh-install-default.md) | Fresh installation is the default; upgrading from Maximus is optional | Accepted |
| [ADR-0011](0011-extended-colour-and-rip.md) | Extended colour model and first-class RIPscrip | Accepted |
| [ADR-0012](0012-local-message-attachments.md) | Store bounded local message attachments in SQLite | Accepted |
| [ADR-0013](0013-file-catalog-authority.md) | Make SQLite authoritative for file catalogues | Accepted |
| [ADR-0014](0014-named-scheduled-actions.md) | Map scheduled errorlevels to named actions | Accepted |
| [ADR-0015](0015-dosbox-client-serial.md) | Run DOS doors through DOSBox-X client-mode serial | Accepted |
| [ADR-0016](0016-binkp-bso-mailer.md) | Exchange FidoNet mail through an optional BSO mailer | Accepted |
| [ADR-0017](0017-areafix-area-authority.md) | Make SQLite authoritative for AreaFix state | Accepted |
| [ADR-0018](0018-impcfg-source-saves.md) | Save each impcfg configuration source independently | Accepted |
| [ADR-0019](0019-binkp-automatic-mail-jobs.md) | Run mail processing around built-in binkp calls | Accepted |
| [ADR-0020](0020-impcfg-scfg-menus.md) | Edit configuration through SCFG-style menus | Accepted |
| [ADR-0021](0021-impcfg-live-database.md) | Read live SQLite settings in impcfg | Accepted |

Template: copy any ADR and set its fields: Status (Proposed, Accepted, or Superseded by ADR-xxxx), Context, Decision, and Consequences.
