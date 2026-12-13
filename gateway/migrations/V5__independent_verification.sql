CREATE TABLE ticket_verifications (
    id INTEGER PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    basis TEXT NOT NULL,
    current_basis TEXT NOT NULL,
    integration TEXT NOT NULL,
    implementation_run TEXT NOT NULL REFERENCES runs(token),
    verifier_run TEXT UNIQUE REFERENCES runs(token),
    assessment TEXT,
    report TEXT,
    CHECK (report IS NULL OR (verifier_run IS NOT NULL AND assessment IS NOT NULL)),
    CHECK (verifier_run IS NULL OR verifier_run <> implementation_run)
);

CREATE UNIQUE INDEX ticket_verification_in_progress
    ON ticket_verifications(ticket_id) WHERE assessment IS NULL;

CREATE INDEX ticket_verification_history ON ticket_verifications(ticket_id, id);
