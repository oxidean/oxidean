CREATE TABLE pull_merge_publications (
    claim_id TEXT PRIMARY KEY,
    pull_id TEXT NOT NULL UNIQUE,
    repository_id TEXT NOT NULL,
    base_ref TEXT NOT NULL,
    base_sha TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    merge_method TEXT NOT NULL,
    merged_by TEXT NOT NULL,
    actor_login TEXT NOT NULL,
    commit_message TEXT NOT NULL,
    delete_branch INTEGER NOT NULL,
    auto_merge INTEGER NOT NULL DEFAULT 0,
    merge_sha TEXT,
    merged_at TEXT NOT NULL,
    last_activity_at TEXT NOT NULL,
    FOREIGN KEY (pull_id) REFERENCES pull_requests(id) ON DELETE CASCADE
);
