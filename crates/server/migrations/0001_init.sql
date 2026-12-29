CREATE TABLE IF NOT EXISTS boards (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    hostname TEXT NOT NULL,
    ip TEXT NOT NULL,
    active_user TEXT,
    is_locked INTEGER NOT NULL DEFAULT 0,
    online INTEGER NOT NULL DEFAULT 0,
    last_seen_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_boards_online_name
    ON boards (online DESC, name ASC);

CREATE TABLE IF NOT EXISTS announcements (
    id TEXT PRIMARY KEY NOT NULL,
    body TEXT NOT NULL,
    reply_type TEXT NOT NULL,
    important INTEGER NOT NULL DEFAULT 0,
    quick_replies_json TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_announcements_created_at
    ON announcements (created_at DESC);

CREATE TABLE IF NOT EXISTS deliveries (
    announcement_id TEXT NOT NULL REFERENCES announcements(id),
    board_id TEXT NOT NULL,
    board_name_snapshot TEXT NOT NULL,
    teacher_name TEXT,
    status TEXT NOT NULL,
    reply_text TEXT,
    sent_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (announcement_id, board_id)
);

CREATE INDEX IF NOT EXISTS idx_deliveries_announcement_id
    ON deliveries (announcement_id);

CREATE INDEX IF NOT EXISTS idx_deliveries_status
    ON deliveries (status);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL
);

INSERT OR IGNORE INTO settings (key, value_json)
VALUES ('quick_replies', '["Tamam","Geliyorum","Ders bitince","Müsait değilim"]');
