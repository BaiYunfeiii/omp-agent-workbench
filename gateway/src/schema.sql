CREATE TABLE IF NOT EXISTS tickets (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    tags TEXT NOT NULL,
    state TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    execution TEXT,
    waiting TEXT
);
CREATE TABLE IF NOT EXISTS receipts (
    event_id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    id TEXT NOT NULL UNIQUE,
    ticket_id TEXT NOT NULL UNIQUE REFERENCES tickets(id),
    response TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS runs (
    token TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    role TEXT NOT NULL,
    state TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    id TEXT NOT NULL,
    cwd TEXT NOT NULL,
    file TEXT,
    instance TEXT NOT NULL,
    activation TEXT,
    run TEXT REFERENCES runs(token),
    seen INTEGER NOT NULL,
    execution TEXT,
    waiting TEXT,
    PRIMARY KEY(ticket_id, id)
);
CREATE TABLE IF NOT EXISTS questions (
    id TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL,
    origin TEXT NOT NULL,
    session_id TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 1,
    node TEXT,
    origin_node TEXT,
    summary TEXT NOT NULL,
    kind TEXT NOT NULL,
    pending INTEGER NOT NULL DEFAULT 1,
    field_count INTEGER,
    outcome TEXT,
    FOREIGN KEY(ticket_id, origin) REFERENCES sessions(ticket_id, id),
    FOREIGN KEY(ticket_id, session_id) REFERENCES sessions(ticket_id, id)
);
