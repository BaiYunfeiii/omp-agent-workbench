ALTER TABLE tickets ADD COLUMN profile_id TEXT;
ALTER TABLE tickets ADD COLUMN profile_pin TEXT
    CHECK ((profile_id IS NULL) = (profile_pin IS NULL));
