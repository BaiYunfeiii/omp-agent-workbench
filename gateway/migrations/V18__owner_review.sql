-- "delivered" is machine submission. Only a versioned owner decision closes it.
CREATE TABLE deliveries (
    id INTEGER PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
    submitted INTEGER, decision_revision INTEGER NOT NULL,
    proof INTEGER REFERENCES ticket_verifications(id), summary TEXT,
    disposition TEXT CHECK(disposition IN ('accept','revise','abandon')),
    feedback TEXT, feedback_revision INTEGER, decided INTEGER, needs_check INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX deliveries_by_ticket ON deliveries(ticket,id DESC);
INSERT INTO deliveries(ticket,decision_revision,proof,summary,needs_check)
SELECT t.id,t.decision_revision,
    (SELECT max(id) FROM ticket_verifications WHERE ticket_id=t.id),
    t.execution,EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
FROM tickets t WHERE state='delivered';

CREATE TRIGGER capture_delivery AFTER UPDATE OF state ON tickets
WHEN new.state='delivered' AND old.state<>'delivered'
BEGIN
    INSERT INTO deliveries(ticket,submitted,decision_revision,proof,summary)
    VALUES(new.id,CAST(strftime('%s','now') AS INTEGER),new.decision_revision,
        (SELECT max(id) FROM ticket_verifications WHERE ticket_id=new.id),new.execution);
END;

CREATE TABLE review_events (
    id TEXT PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
    request TEXT NOT NULL, settled INTEGER NOT NULL
);

-- Keys in this table are internal. No run credential goes to clients or logs.
CREATE TABLE worker_info (
    run TEXT PRIMARY KEY REFERENCES runs(token), source TEXT NOT NULL, config_key TEXT NOT NULL, submitted INTEGER NOT NULL DEFAULT 0,
    launched INTEGER NOT NULL DEFAULT 0, limited INTEGER NOT NULL, approval TEXT NOT NULL, instance TEXT,
    tools TEXT, activity TEXT, sampled INTEGER, request TEXT
);
CREATE TABLE route_rounds (
    id INTEGER PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
    run TEXT UNIQUE NOT NULL REFERENCES runs(token), started INTEGER NOT NULL,
    finished INTEGER, facts TEXT NOT NULL, proposal TEXT, reason TEXT,
    outcome TEXT, explanation TEXT, diagnostic_id TEXT
);
CREATE INDEX route_rounds_by_ticket ON route_rounds(ticket,id DESC);
