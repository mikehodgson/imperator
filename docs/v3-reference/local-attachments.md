# Local message attachment database

**Status: VERIFIED** by the synthetic record fixture in
[`attachments.rs`](../../crates/imp-legacy/src/attachments.rs). The layout is
described from Maximus `max/l_attach.h`, `max/l_attach.c`, and the shared
database reader in `btree/dbase.h` and `btree/dbase.cc`; the importer reads
the data file without modifying it.

`Attach Base <root>` names a Maximus database root. Its fixed-record data is
`<root>.db`; `.i00` and any other `.iNN` files are B-tree lookup indexes. The
data file begins with a 276-byte header whose first little-endian `u32` is the
head of the free-record chain. Following it are fixed 276-byte records,
addressed from 1. A freed record's first `u32` points to the next free record.
Readers enumerate the record blocks and exclude that chain; the B-tree index
is not needed for a read-only sequential import.

| Offset | Size | Field |
|---:|---:|---|
| 0 | 4 | Attachment ID (`u32`, little-endian) |
| 4 | 36 | Recipient (NUL-terminated CP437) |
| 40 | 64 | Message-area name (NUL-terminated CP437) |
| 104 | 4 | Message UID (`u32`, little-endian) |
| 108 | 36 | Sender (NUL-terminated CP437) |
| 144 | 120 | Stored filename/path (NUL-terminated CP437) |
| 264 | 4 | LFA attributes (`u32`, little-endian) |
| 268 | 4 | DOS attachment timestamp (`SCOMBO`) |
| 272 | 4 | DOS received timestamp (`SCOMBO`) |

The LFA attributes include `FILE_PATH` (`0x1000`), which marks a fully
qualified stored filename, and `AREA_OVERRIDE` (`0x2000`), which marks use of
the area's `AttachPath`. The importer associates a record by area, UID, and
recipient. It resolves a stored file only beneath the applicable configured
attachment roots (`Attach Path` or the area's `AttachPath`); paths escaping
those roots are rejected. It never uses a message subject as a local path.
Imported files are copied into SQLite and the Maximus database and file are
left untouched. FTN subject-based file attaches are a separate delivery
mechanism and are not imported as local attachments.
