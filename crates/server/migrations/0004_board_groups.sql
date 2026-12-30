CREATE TABLE IF NOT EXISTS board_groups (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color TEXT NOT NULL DEFAULT '#2563eb',
    created_at TEXT NOT NULL
);

ALTER TABLE boards ADD COLUMN group_id TEXT REFERENCES board_groups(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS idx_boards_group_id ON boards (group_id);
