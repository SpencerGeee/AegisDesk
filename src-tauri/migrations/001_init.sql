CREATE TABLE IF NOT EXISTS projects (
    id              TEXT PRIMARY KEY,              -- UUIDv7
    name            TEXT NOT NULL,
    repo_path       TEXT,                          -- Local Git path (nullable for Mode B standalone)
    git_head_sha    TEXT,
    brief_markdown  TEXT,                          -- Frozen architectural summary for LLM prefix caching
    brief_hash      TEXT,                          -- Invalidates prompt cache when changed
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

-- 2. Assessment Rubrics & Atomic Criteria (Mode A)
CREATE TABLE IF NOT EXISTS rubric_criteria (
    id                TEXT PRIMARY KEY,
    project_id        TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_filename   TEXT NOT NULL,
    category          TEXT NOT NULL,               -- e.g., 'Architecture', 'Security', 'Testing'
    weight            REAL DEFAULT 1.0,
    requirement_text  TEXT NOT NULL,
    acceptance_check  TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('unmet', 'partial', 'met')) DEFAULT 'unmet',
    evidence_notes    TEXT
);

-- 3. AST-Aware Code & Document Chunks
CREATE TABLE IF NOT EXISTS chunks (
    rowid           INTEGER PRIMARY KEY AUTOINCREMENT,
    chunk_uid       TEXT UNIQUE NOT NULL,
    project_id      TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_type     TEXT NOT NULL CHECK (source_type IN ('code', 'commit', 'rubric', 'doc', 'audit')),
    file_path       TEXT NOT NULL,
    language        TEXT,                          -- 'typescript' | 'javascript' | 'python' | 'rust' | 'text'
    symbol_name     TEXT,                          -- e.g., 'WebhookHandler::process_event'
    symbol_kind     TEXT,                          -- 'function' | 'class' | 'struct' | 'impl' | 'window'
    start_line      INTEGER NOT NULL DEFAULT 1,
    end_line        INTEGER NOT NULL DEFAULT 1,
    content_hash    TEXT NOT NULL,                 -- SHA-256 for incremental diff re-indexing
    content         TEXT NOT NULL,
    token_estimate  INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_chunks_project_file ON chunks(project_id, file_path);
CREATE INDEX IF NOT EXISTS idx_chunks_hash ON chunks(content_hash);

-- 4. Full-Text Search (BM25 Lexical Index) synced via triggers
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
    symbol_name,
    file_path,
    content,
    content='chunks',
    content_rowid='rowid',
    tokenize='porter unicode61'
);

CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
    INSERT INTO chunks_fts(rowid, symbol_name, file_path, content)
    VALUES (new.rowid, new.symbol_name, new.file_path, new.content);
END;

CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, symbol_name, file_path, content)
    VALUES ('delete', old.rowid, old.symbol_name, old.file_path, old.content);
END;

CREATE TRIGGER IF NOT EXISTS chunks_au AFTER UPDATE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, symbol_name, file_path, content)
    VALUES ('delete', old.rowid, old.symbol_name, old.file_path, old.content);
    INSERT INTO chunks_fts(rowid, symbol_name, file_path, content)
    VALUES (new.rowid, new.symbol_name, new.file_path, new.content);
END;

-- 5. Dense Vector Index (sqlite-vec, 384-dim BAAI/bge-small-en-v1.5, cosine metric)
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vec USING vec0(
    chunk_rowid     INTEGER PRIMARY KEY,
    project_id      TEXT PARTITION KEY,
    embedding       FLOAT[384] distance_metric=cosine
);

-- 6. Mode A Exported Artifacts (Implementation Plans, Unified .patch Diffs, Reviews, Emails)
CREATE TABLE IF NOT EXISTS artifacts (
    id              TEXT PRIMARY KEY,
    project_id      TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    artifact_type   TEXT NOT NULL CHECK (artifact_type IN ('plan', 'hardening_audit', 'patch', 'pr_review', 'client_email')),
    title           TEXT NOT NULL,
    content         TEXT NOT NULL,                 -- Markdown or unified diff text
    metadata_json   TEXT,                          -- Linked rubric_ids, target files, severity counts
    created_at      INTEGER NOT NULL
);

-- 7. Mode B Live Sessions, Dual-Channel Transcripts & OCR Snapshots
CREATE TABLE IF NOT EXISTS live_sessions (
    id              TEXT PRIMARY KEY,
    project_id      TEXT REFERENCES projects(id) ON DELETE SET NULL, -- NULL in Mode B Standalone
    mode            TEXT NOT NULL CHECK (mode IN ('standalone', 'bound')),
    stt_backend     TEXT NOT NULL,                 -- 'deepgram' | 'groq' | 'whisper_sidecar'
    llm_provider    TEXT NOT NULL,
    llm_model       TEXT NOT NULL,
    started_at      INTEGER NOT NULL,
    ended_at        INTEGER
);

CREATE TABLE IF NOT EXISTS transcript_segments (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      TEXT NOT NULL REFERENCES live_sessions(id) ON DELETE CASCADE,
    speaker         TEXT NOT NULL CHECK (speaker IN ('interviewer', 'candidate')),
    text            TEXT NOT NULL,
    confidence      REAL,
    is_question     INTEGER NOT NULL DEFAULT 0,
    started_ms      INTEGER NOT NULL,
    ended_ms        INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS screen_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      TEXT NOT NULL REFERENCES live_sessions(id) ON DELETE CASCADE,
    capture_type    TEXT NOT NULL CHECK (capture_type IN ('local_ocr', 'vision_hotkey')),
    window_title    TEXT,
    ocr_text        TEXT,
    image_phash     TEXT,
    captured_at     INTEGER NOT NULL
);

-- 8. Academic Telemetry & Benchmarking Logs
CREATE TABLE IF NOT EXISTS telemetry_events (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id          TEXT REFERENCES live_sessions(id) ON DELETE CASCADE,
    project_id          TEXT REFERENCES projects(id) ON DELETE SET NULL,
    trigger_type        TEXT NOT NULL,             -- 'auto_q' | 'manual_hotkey' | 'vision_hotkey' | 'mode_a'
    audio_capture_ms    REAL,
    vad_ms              REAL,
    stt_ms              REAL,
    rag_embed_ms        REAL,
    rag_search_ms       REAL,
    llm_ttft_ms         REAL,
    llm_total_ms        REAL,
    end_to_end_ttft_ms  REAL,
    audio_jitter_ms     REAL,
    dropped_frames      INTEGER DEFAULT 0,
    input_tokens        INTEGER DEFAULT 0,
    cached_tokens       INTEGER DEFAULT 0,
    output_tokens       INTEGER DEFAULT 0,
    estimated_cost_usd  REAL DEFAULT 0.0,
    retrieved_chunk_ids TEXT,                      -- JSON array for Recall@k / MRR offline eval
    created_at          INTEGER NOT NULL
);

-- 9. Incremental re-index file hashes (FR-A1)
CREATE TABLE IF NOT EXISTS indexed_files (
    project_id      TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    file_path       TEXT NOT NULL,
    sha256          TEXT NOT NULL,
    PRIMARY KEY (project_id, file_path)
);

-- 10. Non-secret app settings (provider order, models, base URLs). Secrets live ONLY in Credential Manager.
CREATE TABLE IF NOT EXISTS settings (
    key             TEXT PRIMARY KEY,
    value_json      TEXT NOT NULL
);

-- 11. Mode B generated answers (for FR-B8 export)
CREATE TABLE IF NOT EXISTS live_answers (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      TEXT NOT NULL REFERENCES live_sessions(id) ON DELETE CASCADE,
    trigger_type    TEXT NOT NULL,
    question        TEXT NOT NULL,
    answer          TEXT NOT NULL,
    provider        TEXT,
    citations_json  TEXT,
    created_at      INTEGER NOT NULL
);
