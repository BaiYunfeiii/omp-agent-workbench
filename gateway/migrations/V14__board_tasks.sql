-- Board preferences are local to this database. No other ingress reads them.
CREATE TABLE board_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    instance TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    cwd TEXT,
    location_key TEXT
);
INSERT INTO board_settings(singleton,instance) VALUES (1,lower(hex(randomblob(16))));

-- A submission is not a ticket. Several new instructions can belong to one ticket.
CREATE TABLE board_submissions (
    event_id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    response TEXT NOT NULL,
    ticket_id TEXT NOT NULL REFERENCES tickets(id)
);
CREATE TABLE board_targets (
    ticket_id TEXT PRIMARY KEY REFERENCES tickets(id),
    event_id TEXT NOT NULL UNIQUE REFERENCES board_submissions(event_id),
    cwd TEXT NOT NULL,
    location_key TEXT NOT NULL,
    config_key TEXT,
    resume_id TEXT UNIQUE,
    stamp TEXT,
    request_text TEXT NOT NULL,
    verification_required INTEGER NOT NULL DEFAULT 0,
    CHECK((resume_id IS NULL) = (stamp IS NULL))
);
CREATE TABLE board_claims (
    token TEXT PRIMARY KEY REFERENCES runs(token),
    claim TEXT NOT NULL UNIQUE
);
