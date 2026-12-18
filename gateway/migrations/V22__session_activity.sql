-- Keep the existing foreign keys for views, turns and routes. A historical
-- judgment stays historical. New personal replies never acquire one.
DROP TRIGGER capture_delivery;
ALTER TABLE deliveries RENAME TO activities;
ALTER TABLE activities ADD COLUMN kind TEXT NOT NULL DEFAULT 'legacy'
    CHECK(kind IN ('legacy','reply','idle','release','external','verified','external_chat'));
ALTER TABLE activities ADD COLUMN event_id TEXT;
CREATE INDEX activity_by_event ON activities(ticket,event_id,id DESC);
-- Read-only projection for the standalone v0.1.17 diagnostic script.
CREATE VIEW deliveries AS SELECT id,ticket,session_id FROM activities;

-- One event is one authorization. Never transfer a verification, its evidence
-- or a previous interactive turn into a fresh assignment on the same card.
CREATE TRIGGER board_request_created AFTER INSERT ON board_targets
BEGIN
    UPDATE board_targets SET verification_required=COALESCE((
        SELECT json_extract(body,'$.independentVerification') IS 1
        FROM board_submissions WHERE event_id=new.event_id AND ticket_id=new.ticket_id
    ),0) WHERE ticket_id=new.ticket_id;
END;
CREATE TRIGGER board_request_changed AFTER UPDATE OF event_id ON board_targets
WHEN old.event_id<>new.event_id
BEGIN
    UPDATE board_targets SET verification_required=CASE
        WHEN json_extract(s.body,'$.clarify') IS NOT NULL THEN old.verification_required
        ELSE json_extract(s.body,'$.independentVerification') IS 1 END
    FROM board_submissions s WHERE board_targets.ticket_id=new.ticket_id
        AND s.event_id=new.event_id AND s.ticket_id=new.ticket_id;
    UPDATE ticket_verifications SET retired=1 WHERE ticket_id=new.ticket_id AND retired=0;
    UPDATE tickets SET turn_epoch=turn_epoch+1 WHERE id=new.ticket_id;
END;

-- 'delivered' is the existing wire name for a completed response. Only the
-- authorized source of that response may release the queue. Previous clients
-- also use 'deliver' for unclassified text, which must remain on hold.
CREATE TRIGGER capture_activity AFTER UPDATE OF state ON tickets
WHEN new.state='delivered' AND old.state<>'delivered' AND new.finished_at IS NULL
BEGIN
    INSERT INTO activities(ticket,submitted,decision_revision,proof,summary,event_id,kind,session_id)
    SELECT new.id,CAST(strftime('%s','now') AS INTEGER),new.decision_revision,
        v.id,new.execution,b.event_id,
        CASE WHEN v.id IS NOT NULL THEN 'verified'
             WHEN b.ticket_id IS NULL THEN 'external' ELSE 'reply' END,
        CASE WHEN b.ticket_id IS NOT NULL THEN
            (SELECT id FROM sessions WHERE ticket_id=new.id AND run=v.implementation_run) END
    FROM (SELECT 1) LEFT JOIN board_targets b ON b.ticket_id=new.id
    LEFT JOIN ticket_verifications v ON (new.scope='implement' OR b.verification_required=1)
        AND v.id=(SELECT max(id) FROM ticket_verifications WHERE ticket_id=new.id AND retired=0)
        AND v.basis=v.current_basis AND json_extract(v.assessment,'$.status')='verified'
        AND json_extract(v.basis,'$.decisionRevision')=new.decision_revision;
END;

CREATE TRIGGER no_reply_verdict BEFORE UPDATE OF disposition ON activities
WHEN old.kind IN ('reply','idle','release','external_chat') AND new.disposition IS NOT NULL
BEGIN
    SELECT RAISE(ABORT,'a turn is not an owner verdict');
END;

-- Only act on this exact saved question when the extension claims the
-- freshly checked journal. An aborted spawn must leave the checkpoint intact.
ALTER TABLE conversation_opens ADD COLUMN external_chat INTEGER NOT NULL DEFAULT 0;
