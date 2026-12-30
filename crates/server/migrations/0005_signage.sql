CREATE TABLE IF NOT EXISTS lockscreen_posters (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    file_name TEXT NOT NULL,
    stored_path TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    starts_at TEXT,
    ends_at TEXT,
    priority INTEGER NOT NULL DEFAULT 0,
    target_type TEXT NOT NULL DEFAULT 'all',
    target_id TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_lockscreen_posters_enabled ON lockscreen_posters (enabled, priority DESC, created_at DESC);

CREATE TABLE IF NOT EXISTS break_schedules (
    id TEXT PRIMARY KEY NOT NULL,
    label TEXT NOT NULL,
    days_mask INTEGER NOT NULL DEFAULT 31,
    start_time TEXT NOT NULL,
    end_time TEXT NOT NULL,
    target_type TEXT NOT NULL DEFAULT 'all',
    target_id TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_break_schedules_time ON break_schedules (start_time, end_time);

CREATE TABLE IF NOT EXISTS break_media (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    media_type TEXT NOT NULL,
    file_name TEXT NOT NULL,
    stored_path TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    duration_secs INTEGER NOT NULL DEFAULT 10,
    slide_count INTEGER NOT NULL DEFAULT 0,
    slides_json TEXT NOT NULL DEFAULT '[]',
    sort_order INTEGER NOT NULL DEFAULT 0,
    starts_at TEXT,
    ends_at TEXT,
    target_type TEXT NOT NULL DEFAULT 'all',
    target_id TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_break_media_order ON break_media (sort_order ASC, created_at ASC);

CREATE TABLE IF NOT EXISTS ticker_items (
    id TEXT PRIMARY KEY NOT NULL,
    text TEXT NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    starts_at TEXT,
    ends_at TEXT,
    target_type TEXT NOT NULL DEFAULT 'all',
    target_id TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ticker_items_priority ON ticker_items (priority DESC, created_at DESC);
