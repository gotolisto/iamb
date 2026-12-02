-- Migration 6: a snippet whose case mode is `exact` claims its own spelling of the abbreviation.
--
-- Until now every snippet claimed the case-folded abbreviation, so `Tyy` and `tyy` could not both
-- exist even when both were `exact` and could only ever fire on their own spelling.
-- `Abbreviation::claim_key` now gives an `exact` snippet the key U+0001 followed by the
-- abbreviation as written (U+0001 is a control character, which an abbreviation never contains,
-- so no folded key starts with it); the other case modes keep the folded key and need no change.
--
-- Two rows cannot end up with the same new key unless they spell the abbreviation the same way,
-- and then they already shared a folded key. Rows that already did (a stale pair that
-- migration 2 left behind) stay a pair that library health reports.

UPDATE snippet
SET abbreviation_key = char(1) || abbreviation
WHERE case_mode = 'exact';
