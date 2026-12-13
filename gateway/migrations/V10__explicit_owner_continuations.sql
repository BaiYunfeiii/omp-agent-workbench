CREATE TABLE ticket_continuations (
    ticket_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    ticket_revision INTEGER NOT NULL,
    decision_revision INTEGER NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY(ticket_id, event_id),
    FOREIGN KEY(ticket_id, session_id) REFERENCES sessions(ticket_id, id)
);
