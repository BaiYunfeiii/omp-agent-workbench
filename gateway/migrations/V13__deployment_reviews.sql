CREATE TABLE deployment_reviews (
    verification_id INTEGER PRIMARY KEY REFERENCES deployment_waits(verification_id),
    deadline_ms INTEGER NOT NULL CHECK (deadline_ms >= 0),
    reviewed_at_ms INTEGER,
    state TEXT CHECK (state IN ('still_waiting', 'satisfied', 'retired')),
    CHECK ((reviewed_at_ms IS NULL) = (state IS NULL)),
    CHECK (reviewed_at_ms IS NULL OR reviewed_at_ms >= deadline_ms)
);

CREATE INDEX deployment_reviews_due ON deployment_reviews(deadline_ms)
    WHERE reviewed_at_ms IS NULL;
