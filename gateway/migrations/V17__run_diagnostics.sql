-- One immutable, redacted failure per attempt. No session or execution credentials.
CREATE TABLE run_diagnostics (
    seq INTEGER PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    ticket_revision INTEGER NOT NULL,
    diagnostic_id TEXT NOT NULL UNIQUE,
    summary TEXT NOT NULL,
    report TEXT NOT NULL
);
CREATE INDEX diagnostics_for_ticket ON run_diagnostics(ticket_id,seq DESC);
