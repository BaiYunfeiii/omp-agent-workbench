-- A terminal ticket remains a ticket when it leaves the board. Keep its receipts.
ALTER TABLE tickets ADD COLUMN visibility TEXT NOT NULL DEFAULT 'board'
    CHECK(visibility IN ('board','archived','trash'));
ALTER TABLE tickets ADD COLUMN moved_at INTEGER;
ALTER TABLE tickets ADD COLUMN trash_origin TEXT CHECK(trash_origin IN ('board','archived'));
ALTER TABLE tickets ADD COLUMN move_seq INTEGER NOT NULL DEFAULT 0;
CREATE INDEX tickets_location ON tickets(visibility,move_seq);
CREATE INDEX runs_by_ticket_state ON runs(ticket_id,state);
CREATE INDEX questions_by_ticket_pending ON questions(ticket_id,pending);
CREATE TABLE card_moves (
    sequence INTEGER PRIMARY KEY,
    event_id TEXT NOT NULL UNIQUE,
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    action TEXT NOT NULL,
    revision INTEGER NOT NULL,
    previous TEXT NOT NULL,
    destination TEXT NOT NULL,
    moved_at INTEGER NOT NULL
);
