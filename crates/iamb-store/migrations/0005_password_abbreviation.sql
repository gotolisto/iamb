-- Migration 5: a password's abbreviation (ADR-0032), typed in a password field to have the
-- password typed there. Optional; stored as written, and compared by its folding key, which is
-- unique among passwords.
ALTER TABLE password ADD COLUMN abbreviation TEXT
    CHECK (abbreviation IS NULL OR length(abbreviation) BETWEEN 1 AND 64);
ALTER TABLE password ADD COLUMN abbreviation_key TEXT;
CREATE UNIQUE INDEX password_abbreviation ON password (abbreviation_key)
    WHERE abbreviation_key IS NOT NULL;
