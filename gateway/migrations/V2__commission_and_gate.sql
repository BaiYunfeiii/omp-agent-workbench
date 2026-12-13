ALTER TABLE tickets ADD COLUMN scope TEXT NOT NULL DEFAULT 'manual'
    CHECK (scope IN ('manual', 'research', 'implement'));
ALTER TABLE tickets ADD COLUMN paused INTEGER NOT NULL DEFAULT 0
    CHECK (paused IN (0, 1));
ALTER TABLE tickets ADD COLUMN worker_scope TEXT
    CHECK (worker_scope IN ('research', 'implement'));
ALTER TABLE tickets ADD COLUMN tags_revision INTEGER NOT NULL DEFAULT 1;

UPDATE tickets SET scope='research' WHERE id IN (SELECT ticket_id FROM receipts);

CREATE TABLE intake_receipts (
    actor TEXT NOT NULL CHECK (actor IN ('listener', 'owner')),
    event_id TEXT NOT NULL,
    body TEXT NOT NULL,
    id TEXT NOT NULL UNIQUE,
    ticket_id TEXT NOT NULL UNIQUE REFERENCES tickets(id),
    response TEXT NOT NULL,
    PRIMARY KEY(actor, event_id)
);
INSERT INTO intake_receipts(actor,event_id,body,id,ticket_id,response)
SELECT 'listener',event_id,body,id,ticket_id,response FROM receipts;
DROP TABLE receipts;
ALTER TABLE intake_receipts RENAME TO receipts;
