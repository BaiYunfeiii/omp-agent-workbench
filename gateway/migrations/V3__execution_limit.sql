CREATE TABLE execution_limit (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    maximum INTEGER NOT NULL CHECK (maximum BETWEEN 1 AND 4294967295),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0)
);
