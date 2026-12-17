-- A recommendation is not a ticket. A retry of the same message must not
-- re-rank another target or reserve a Worker before the owner has chosen.
CREATE TABLE route_offers (
    event_id TEXT PRIMARY KEY, nonce TEXT NOT NULL UNIQUE,
    request TEXT NOT NULL, ticket TEXT NOT NULL REFERENCES tickets(id),
    location_key TEXT NOT NULL, decision_revision INTEGER NOT NULL,
    move_seq INTEGER, reason TEXT NOT NULL, accepted INTEGER
);

-- Structured references are issued by authenticated ingress, never parsed
-- from task text or derived from a label.
CREATE TABLE work_item_routes (
    source TEXT NOT NULL, project TEXT NOT NULL, item TEXT NOT NULL,
    ticket TEXT NOT NULL REFERENCES tickets(id),
    PRIMARY KEY (source,project,item)
);
CREATE INDEX work_item_ticket ON work_item_routes(ticket);

-- The initial receipt and the current execution target retain their original
-- uniqueness. Every additional delivery is independently deduplicated.
CREATE TABLE ticket_routes (
    seq INTEGER PRIMARY KEY, ticket TEXT NOT NULL REFERENCES tickets(id),
    actor TEXT NOT NULL, event_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('current','queued','past','recorded','cancelled')),
    reason TEXT NOT NULL, created INTEGER NOT NULL, decision_revision INTEGER NOT NULL,
    config TEXT, request TEXT, response TEXT, receipt_id TEXT UNIQUE, resume_id TEXT, stamp TEXT,
    prior_delivery INTEGER REFERENCES deliveries(id), started_revision INTEGER,
    UNIQUE(actor,event_id)
);
CREATE INDEX ticket_route_order ON ticket_routes(ticket,state,seq);
CREATE UNIQUE INDEX reserved_route_session ON ticket_routes(resume_id) WHERE state='queued';
CREATE INDEX ticket_route_wait ON ticket_routes(state,seq);
CREATE UNIQUE INDEX ticket_current_route ON ticket_routes(ticket) WHERE state='current';

CREATE TRIGGER cancel_queued_routes AFTER UPDATE OF state ON tickets
WHEN new.state='stopped'
BEGIN
    UPDATE ticket_routes SET state='cancelled' WHERE ticket=new.id AND state='queued';
END;

CREATE TABLE session_subjects (
    ticket TEXT NOT NULL, session_id TEXT NOT NULL, subject TEXT NOT NULL,
    PRIMARY KEY(ticket,session_id),
    FOREIGN KEY(ticket,session_id) REFERENCES sessions(ticket_id,id)
);
