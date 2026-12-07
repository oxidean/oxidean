ALTER TABLE merge_queue_entries
  ADD COLUMN tested_head_sha TEXT NOT NULL DEFAULT '';
