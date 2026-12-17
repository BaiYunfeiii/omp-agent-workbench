-- The scheduler and the board use the same stable order. Archive order is independent.
ALTER TABLE board_settings ADD COLUMN idle_minutes INTEGER NOT NULL DEFAULT 10 CHECK(idle_minutes BETWEEN 0 AND 1440);
ALTER TABLE board_settings ADD COLUMN queue_revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE tickets ADD COLUMN queue_pos INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tickets ADD COLUMN queue_mode TEXT NOT NULL DEFAULT 'normal' CHECK(queue_mode IN ('normal','auto','manual','waiting'));
ALTER TABLE tickets ADD COLUMN finished_at INTEGER;
ALTER TABLE tickets ADD COLUMN turn_epoch INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversation_turns ADD COLUMN turn_epoch INTEGER NOT NULL DEFAULT 0;
CREATE TRIGGER invalidate_old_turns AFTER UPDATE OF finished_at ON tickets
WHEN (old.finished_at IS NULL)<>(new.finished_at IS NULL)
BEGIN
    UPDATE tickets SET turn_epoch=turn_epoch+1 WHERE id=new.id;
END;
UPDATE tickets SET queue_pos=rowid;
CREATE INDEX ticket_queue_order ON tickets(queue_pos);
CREATE TRIGGER queue_append AFTER INSERT ON tickets BEGIN
    UPDATE tickets SET queue_pos=(SELECT max(queue_pos)+1 FROM tickets) WHERE id=new.id;
END;
CREATE TRIGGER queue_changed AFTER UPDATE OF queue_pos,queue_mode,state,finished_at,visibility ON tickets
WHEN new.queue_pos<>old.queue_pos OR new.queue_mode<>old.queue_mode OR new.state<>old.state
  OR new.finished_at IS NOT old.finished_at OR new.visibility<>old.visibility
BEGIN
    UPDATE board_settings SET queue_revision=queue_revision+1 WHERE singleton=1;
END;

-- A new question during a safe drain always takes priority over a return preference.
CREATE TRIGGER queue_question AFTER INSERT ON questions WHEN new.pending=1 BEGIN
    UPDATE tickets SET queue_mode='waiting' WHERE id=new.ticket_id AND queue_mode IN ('auto','manual');
END;
CREATE TRIGGER queue_attention AFTER UPDATE OF state ON tickets
WHEN new.state IN ('delivered','clarify','review','unknown','failed','parked') AND new.queue_mode IN ('auto','manual')
BEGIN
    UPDATE tickets SET queue_mode='waiting' WHERE id=new.id;
END;
CREATE TABLE ticket_endings (
    seq INTEGER PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
    ended INTEGER NOT NULL, revision INTEGER NOT NULL, previous TEXT NOT NULL,
    UNIQUE(ticket,revision)
);
CREATE TABLE next_requests (
    ticket TEXT PRIMARY KEY REFERENCES tickets(id),
    event_id TEXT NOT NULL UNIQUE REFERENCES board_submissions(event_id),
    config TEXT NOT NULL, body TEXT NOT NULL, cwd TEXT NOT NULL, location TEXT NOT NULL
);
-- An ended task may have a verified journal even if it never submitted a delivery.
ALTER TABLE conversation_opens RENAME TO previous_opens;
CREATE TABLE conversation_opens (
    run TEXT PRIMARY KEY REFERENCES runs(token),
    prior TEXT NOT NULL REFERENCES runs(token),
    session_id TEXT NOT NULL,
    delivery INTEGER REFERENCES deliveries(id),
    park TEXT REFERENCES session_parks(id),
    attached INTEGER NOT NULL DEFAULT 0,
    ending INTEGER REFERENCES ticket_endings(seq),
    CHECK ((park IS NOT NULL)+(delivery IS NOT NULL)+(ending IS NOT NULL)=1)
);
INSERT INTO conversation_opens(run,prior,session_id,delivery,park,attached) SELECT * FROM previous_opens;
DROP TABLE previous_opens;

-- Preserve the old evidence, but do not attach it to a new delivery.
ALTER TABLE ticket_verifications ADD COLUMN retired INTEGER NOT NULL DEFAULT 0;
DROP TRIGGER capture_delivery;
CREATE TRIGGER capture_delivery AFTER UPDATE OF state ON tickets
WHEN new.state='delivered' AND old.state<>'delivered' AND new.finished_at IS NULL
BEGIN
    INSERT INTO deliveries(ticket,submitted,decision_revision,proof,summary)
    VALUES(new.id,CAST(strftime('%s','now') AS INTEGER),new.decision_revision,
        (SELECT max(id) FROM ticket_verifications WHERE ticket_id=new.id AND retired=0),new.execution);
END;
CREATE TRIGGER retire_verification AFTER UPDATE OF finished_at ON tickets
WHEN old.finished_at IS NOT NULL AND new.finished_at IS NULL
BEGIN
    UPDATE ticket_verifications SET retired=1 WHERE ticket_id=new.id;
END;
