-- Fixture rows valid at schema version 6. Never edit this file once released.
--
-- Ids: X'01900000000070008000000000000fNN'. Two `exact` snippets of one profile whose
-- abbreviations differ only in case, each claiming its own spelling (U+0001 and the abbreviation
-- as written), and a case-ignoring snippet that claims the folded key.

INSERT INTO snippet (id, created_at, updated_at, updated_by, rev, deleted_at, folder_id, profile_id,
                     abbreviation, abbreviation_key, label, kind, body, trigger_mode, case_mode,
                     word_start, enabled)
VALUES (X'01900000000070008000000000000f20', 5000, 5000, NULL, 1, NULL,
        X'01900000000070008000000000000a10', X'01900000000070008000000000000a01',
        'Tyy', char(1) || 'Tyy', '', 'plain', 'Thank you', 'immediate', 'exact', 0, 1),
       (X'01900000000070008000000000000f21', 5000, 5000, NULL, 1, NULL,
        X'01900000000070008000000000000a10', X'01900000000070008000000000000a01',
        'tyy', char(1) || 'tyy', '', 'plain', 'thank you', 'immediate', 'exact', 0, 1),
       (X'01900000000070008000000000000f22', 5000, 5000, NULL, 1, NULL,
        X'01900000000070008000000000000a10', X'01900000000070008000000000000a01',
        'Okk', 'okk', '', 'plain', 'Okay', 'immediate', 'adaptive', 0, 1);
