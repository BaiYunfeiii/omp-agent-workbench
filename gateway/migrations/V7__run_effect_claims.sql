CREATE TABLE run_effect_claims (
    namespace TEXT NOT NULL CHECK (namespace IN ('worktree', 'integration', 'environment')),
    resource_key TEXT NOT NULL CHECK (length(resource_key) > 0),
    run_token TEXT NOT NULL REFERENCES runs(token),
    state TEXT NOT NULL DEFAULT 'held' CHECK (state IN ('held', 'uncertain')),
    PRIMARY KEY(namespace, resource_key)
);

CREATE INDEX run_effect_claims_owner ON run_effect_claims(run_token);

CREATE TABLE effect_reconciliations (
    ticket_id TEXT NOT NULL REFERENCES tickets(id),
    ticket_revision INTEGER NOT NULL,
    evidence TEXT NOT NULL,
    PRIMARY KEY(ticket_id, ticket_revision)
);
