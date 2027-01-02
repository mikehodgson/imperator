ALTER TABLE users
    ADD COLUMN archiver_set INTEGER NOT NULL DEFAULT 1 CHECK (archiver_set IN (0, 1));
