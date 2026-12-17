-- A waiting viewer is an owned run with its own lease, not a new assignment.
ALTER TABLE worker_info ADD COLUMN journal_digest TEXT;
ALTER TABLE deliveries ADD COLUMN session_id TEXT;

-- Older board tickets are recoverable only with one unambiguous primary session.
UPDATE deliveries AS d SET session_id=(
    SELECT CASE WHEN count(*)=1 THEN min(s.id) END
    FROM sessions s JOIN worker_info w ON w.run=s.run
    WHERE s.ticket_id=d.ticket AND w.source='boardWorker' AND w.submitted
) WHERE d.proof IS NULL AND d.id=(SELECT max(id) FROM deliveries WHERE ticket=d.ticket);

CREATE TABLE conversation_opens (
    run TEXT PRIMARY KEY REFERENCES runs(token),
    prior TEXT NOT NULL REFERENCES runs(token),
    session_id TEXT NOT NULL,
    delivery INTEGER REFERENCES deliveries(id),
    park TEXT REFERENCES session_parks(id),
    attached INTEGER NOT NULL DEFAULT 0,
    CHECK ((park IS NULL) <> (delivery IS NULL))
);

-- Keep references, not a second copy of terminal messages.
CREATE TABLE conversation_turns (
    ticket TEXT NOT NULL,
    session_id TEXT NOT NULL,
    instance TEXT NOT NULL,
    node TEXT NOT NULL,
    delivery INTEGER REFERENCES deliveries(id),
    question TEXT REFERENCES questions(id),
    version INTEGER,
    created INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(ticket,session_id,node),
    FOREIGN KEY(ticket,session_id) REFERENCES sessions(ticket_id,id)
);

-- Verified deliveries belong to the exact implementation that generated the evidence.
UPDATE deliveries AS d SET session_id=(
  SELECT s.id FROM ticket_verifications v JOIN sessions s ON s.run=v.implementation_run
  JOIN worker_info w ON w.run=s.run AND w.source='boardWorker'
  WHERE v.id=d.proof AND v.ticket_id=d.ticket AND s.ticket_id=d.ticket
) WHERE d.proof IS NOT NULL;
CREATE TRIGGER conversation_verification AFTER INSERT ON deliveries
WHEN new.proof IS NOT NULL
BEGIN
  UPDATE deliveries SET session_id=(
    SELECT s.id FROM ticket_verifications v JOIN sessions s ON s.run=v.implementation_run
    JOIN worker_info w ON w.run=s.run AND w.source='boardWorker'
    WHERE v.id=new.proof AND v.ticket_id=new.ticket AND s.ticket_id=new.ticket
  ) WHERE id=new.id;
END;
