-- 保存完整索引时间之前的归档结构。冻结的历史结构，不随当前 schema 更新。
CREATE TABLE usage_session_archive (
    archive_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, platform TEXT NOT NULL,
    title TEXT, cwd TEXT NOT NULL, file_path TEXT NOT NULL, file_hash TEXT,
    source_variant TEXT NOT NULL DEFAULT '', source_kind TEXT NOT NULL DEFAULT 'file',
    source_member_id TEXT NOT NULL DEFAULT '', source_size INTEGER, source_mtime_ns INTEGER,
    source_stat_hash TEXT, message_count INTEGER NOT NULL DEFAULT 0,
    user_message_count INTEGER NOT NULL DEFAULT 0,
    assistant_message_count INTEGER NOT NULL DEFAULT 0,
    tool_use_count INTEGER NOT NULL DEFAULT 0, source_fidelity TEXT NOT NULL DEFAULT 'full',
    created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
    source_state TEXT NOT NULL DEFAULT 'live', last_seen_at TEXT, raw_deleted_at TEXT,
    archived_at TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_usage_session_archive_source_identity
    ON usage_session_archive (platform, file_path, source_member_id);
CREATE TABLE usage_session_source_state (
    platform TEXT NOT NULL, source_path TEXT NOT NULL, source_kind TEXT NOT NULL,
    source_size INTEGER, source_mtime_ns INTEGER, source_stat_hash TEXT NOT NULL,
    last_success_at TEXT, last_error_code TEXT,
    PRIMARY KEY (platform, source_path, source_kind)
);
