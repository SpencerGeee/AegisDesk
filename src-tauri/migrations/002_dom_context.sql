-- 002: allow 'dom_context' snapshots (exact browser DOM extraction). SQLite
-- cannot alter a CHECK constraint in place, so rebuild the table once.
-- Runs only when the live schema lacks 'dom_context' (guarded in db::open_database).
BEGIN;
CREATE TABLE screen_snapshots_v2 (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      TEXT NOT NULL REFERENCES live_sessions(id) ON DELETE CASCADE,
    capture_type    TEXT NOT NULL CHECK (capture_type IN ('local_ocr', 'vision_hotkey', 'dom_context')),
    window_title    TEXT,
    ocr_text        TEXT,
    image_phash     TEXT,
    captured_at     INTEGER NOT NULL
);
INSERT INTO screen_snapshots_v2 (id, session_id, capture_type, window_title, ocr_text, image_phash, captured_at)
    SELECT id, session_id, capture_type, window_title, ocr_text, image_phash, captured_at FROM screen_snapshots;
DROP TABLE screen_snapshots;
ALTER TABLE screen_snapshots_v2 RENAME TO screen_snapshots;
COMMIT;
