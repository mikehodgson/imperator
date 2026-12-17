CREATE TABLE event_runs (
    task INTEGER NOT NULL,
    event_index INTEGER NOT NULL,
    local_day TEXT NOT NULL,
    PRIMARY KEY (task, event_index, local_day)
) WITHOUT ROWID, STRICT;
