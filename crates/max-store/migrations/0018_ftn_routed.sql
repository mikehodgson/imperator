ALTER TABLE ftn_netmail_delivery ADD COLUMN routed INTEGER NOT NULL DEFAULT 0
    CHECK (routed IN (0, 1));
