CREATE TABLE question_notifications (
    question_id TEXT NOT NULL REFERENCES questions(id),
    version INTEGER NOT NULL,
    due_ms INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued','attempted','submitted','unavailable','covered','retired')),
    PRIMARY KEY(question_id, version)
);
CREATE INDEX question_notifications_due ON question_notifications(status, due_ms);
