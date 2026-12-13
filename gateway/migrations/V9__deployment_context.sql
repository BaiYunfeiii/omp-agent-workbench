CREATE TABLE deployment_receipts (
    event_id TEXT PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    body TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('observed', 'verification_ready'))
);

CREATE TABLE deployment_waits (
    verification_id INTEGER PRIMARY KEY REFERENCES ticket_verifications(id),
    receipt_id TEXT UNIQUE REFERENCES deployment_receipts(id)
);
