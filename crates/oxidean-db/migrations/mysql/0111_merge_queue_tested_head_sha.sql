ALTER TABLE merge_queue_entries
  ADD COLUMN tested_head_sha CHAR(40) NOT NULL DEFAULT '';
