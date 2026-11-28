-- Migration 4: passwords (ADR-0032).
--
-- Device-local and never synced, exported or searched by value, like `usage` and `setting`.
-- A row names a password; its value is an entry of the system's secret store, under the id,
-- and is never in this database.
CREATE TABLE password (
    id         BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    label      TEXT    NOT NULL CHECK (length(trim(label)) > 0 AND length(label) <= 100),
    any_field  INTEGER NOT NULL DEFAULT 0 CHECK (any_field IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) WITHOUT ROWID;
