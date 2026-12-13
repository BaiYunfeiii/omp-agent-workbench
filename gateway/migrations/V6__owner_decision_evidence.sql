ALTER TABLE tickets ADD COLUMN decision_revision INTEGER NOT NULL DEFAULT 0
    CHECK (decision_revision >= 0);

CREATE TABLE ticket_decisions (
    ticket_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    subject TEXT NOT NULL,
    quote TEXT NOT NULL,
    session_id TEXT NOT NULL,
    node_id TEXT NOT NULL,
    PRIMARY KEY(ticket_id, revision),
    UNIQUE(ticket_id, session_id, node_id, subject),
    FOREIGN KEY(ticket_id, session_id) REFERENCES sessions(ticket_id, id)
);
CREATE INDEX ticket_decisions_subject ON ticket_decisions(ticket_id, subject, revision);
