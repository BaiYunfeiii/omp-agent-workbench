-- Time belongs to a pending item, not to a poll or to the last heartbeat.
ALTER TABLE questions ADD COLUMN opened_at INTEGER;
CREATE TRIGGER question_open_time AFTER INSERT ON questions
BEGIN UPDATE questions SET opened_at=unixepoch() WHERE id=NEW.id; END;

CREATE TABLE session_parks (
    id TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    run TEXT NOT NULL REFERENCES runs(token),
    session_id TEXT NOT NULL,
    instance TEXT NOT NULL,
    file TEXT NOT NULL,
    question TEXT NOT NULL REFERENCES questions(id),
    version INTEGER NOT NULL,
    node TEXT NOT NULL,
    decision_revision INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('saving','saved','queued','opening','delivering','resumed','cancelled','failed')),
    digest TEXT,
    reply_id TEXT UNIQUE,
    answer TEXT,
    resume_run TEXT UNIQUE REFERENCES runs(token),
    saved_at INTEGER,
    FOREIGN KEY(ticket_id,session_id) REFERENCES sessions(ticket_id,id)
);
CREATE UNIQUE INDEX one_park_per_ticket ON session_parks(ticket_id)
    WHERE status IN ('saving','saved','queued','opening','delivering');
CREATE INDEX park_run ON session_parks(run, status);
