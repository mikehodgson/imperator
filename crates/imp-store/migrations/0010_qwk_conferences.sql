-- A caller's previously advertised conference numbers are never recycled.
CREATE TABLE qwk_conferences (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    number  INTEGER NOT NULL CHECK (number BETWEEN 1 AND 254),
    area_id INTEGER REFERENCES msg_areas (id) ON DELETE SET NULL,
    PRIMARY KEY (user_id, number),
    UNIQUE (user_id, area_id)
) STRICT, WITHOUT ROWID;
