-- A merge claim serializes publication against pull state changes. Claims
-- are released on completion or error; a crashed merge may require recovery.
ALTER TABLE pull_requests ADD COLUMN merge_claim_id CHAR(36) NULL;
