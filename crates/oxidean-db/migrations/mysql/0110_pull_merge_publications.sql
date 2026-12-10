CREATE TABLE pull_merge_publications (
    claim_id CHAR(36) PRIMARY KEY,
    pull_id CHAR(36) NOT NULL UNIQUE,
    repository_id CHAR(36) NOT NULL,
    base_ref VARCHAR(255) NOT NULL,
    base_sha CHAR(40) NOT NULL,
    head_sha CHAR(40) NOT NULL,
    merge_method VARCHAR(16) NOT NULL,
    merged_by CHAR(36) NOT NULL,
    actor_login VARCHAR(255) NOT NULL,
    commit_message TEXT NOT NULL,
    delete_branch BOOLEAN NOT NULL,
    auto_merge BOOLEAN NOT NULL DEFAULT FALSE,
    merge_sha CHAR(40),
    merged_at VARCHAR(40) NOT NULL,
    last_activity_at VARCHAR(40) NOT NULL,
    CONSTRAINT fk_pull_merge_publications_pull
        FOREIGN KEY (pull_id) REFERENCES pull_requests(id) ON DELETE CASCADE
) ENGINE=InnoDB;
