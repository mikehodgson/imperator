CREATE TABLE ftn_netmail_delivery (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    routing_pending INTEGER NOT NULL CHECK (routing_pending IN (0, 1))
) STRICT;

CREATE INDEX ftn_netmail_pending ON ftn_netmail_delivery (message_id) WHERE routing_pending = 1;
