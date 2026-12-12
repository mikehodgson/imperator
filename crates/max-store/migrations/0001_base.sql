-- 0001: store bookkeeping.
--
-- Key/value facts the store keeps about itself, such as import provenance.
CREATE TABLE store_meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT;
