CREATE TABLE ticket_children (
    id TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    request_id TEXT NOT NULL,
    objective TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('research', 'implement')),
    decision_revision INTEGER NOT NULL CHECK (decision_revision >= 0),
    profile_id TEXT,
    profile_pin TEXT,
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'running', 'reported', 'completed', 'unknown', 'stopped')),
    result TEXT,
    run_token TEXT UNIQUE REFERENCES runs(token),
    UNIQUE(ticket_id, request_id),
    CHECK ((profile_id IS NULL) = (profile_pin IS NULL)),
    CHECK (state <> 'queued' OR (run_token IS NULL AND result IS NULL)),
    CHECK (state NOT IN ('running', 'reported', 'completed', 'unknown') OR run_token IS NOT NULL),
    CHECK (state NOT IN ('reported', 'completed') OR result IS NOT NULL)
);
CREATE INDEX ticket_children_for_card ON ticket_children(ticket_id);

ALTER TABLE tickets ADD COLUMN yielding_run TEXT REFERENCES runs(token);
