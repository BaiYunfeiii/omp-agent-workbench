ALTER TABLE runs ADD COLUMN console_job TEXT;
CREATE UNIQUE INDEX runs_console_job ON runs(console_job) WHERE console_job IS NOT NULL;
