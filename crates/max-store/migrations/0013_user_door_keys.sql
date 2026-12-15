CREATE TABLE user_door_keys (
    key INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE
);

INSERT INTO user_door_keys (user_id) SELECT id FROM users ORDER BY id;

CREATE TRIGGER allocate_user_door_key AFTER INSERT ON users
BEGIN
    INSERT INTO user_door_keys (user_id) VALUES (NEW.id);
END;
