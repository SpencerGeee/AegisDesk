AegisDesk — Product Requirements Document (PRD) & Technical Architecture SpecificationDocument Version: 1.0 (Build-Ready for Claude Code)Target Platform: Windows 10 (Version 2004 / Build 19041+) & Windows 11 (x86_64)Architecture Classification: Modular Dual-Mode Desktop AI Engineering & Real-Time Walkthrough CopilotAcademic Scope: Master's Final-Year Capstone Project & Commercial-Grade Systems Reference1. Executive Summary & Competitive DifferentiationAegisDesk is a native Windows desktop application built on Tauri v2 (Rust core + React 19 / TypeScript / Tailwind CSS) that unifies two historically fragmented engineering workflows over a single local-first, privacy-preserving ProjectContext store:Mode A (Async Engineering Workspace): A strictly read-only take-home assessment, architectural hardening, code review, and client-communication workbench. It ingests rubrics (PDF/Markdown/text) and local Git repositories via Tree-sitter AST chunking (TypeScript/JavaScript, Python, Rust), indexes them into SQLite (FTS5 + sqlite-vec) with local ONNX embeddings, audits diffs against rubric criteria, and exports reviewable unified diffs (.patch files) without mutating working trees.Mode B (Real-Time Live Walkthrough & Interview Overlay): A dedicated, hardware-composited second native window rendered invisible to screen-capture pipelines via Win32 SetWindowDisplayAffinity (WDA_EXCLUDEFROMCAPTURE). It captures dual-channel Windows Core Audio (WASAPI loopback for system output + WASAPI microphone for user speech), performs hybrid streaming Speech-to-Text (Deepgram Nova-3 primary + Groq Whisper fallback + bundled whisper.cpp sidecar offline engine), fuses live Windows.Media.Ocr and hotkey Vision snapshots with Mode A's indexed codebase knowledge, and streams technical defense answers in under 1.5 seconds Time-To-First-Token (TTFT).Both modes are completely decoupled: Mode A operates standalone without initializing audio or overlay hooks; Mode B operates standalone on any arbitrary repository or active screen without prior Mode A setup; and transitioning from Mode A to Mode B passes only a project_id pointer into the shared local SQLite store.Competitive Differentiation MatrixCapabilityCluelyParakeet AIFinal Round AIAegisDesk (This System)Pre-Call Repo & Rubric WorkspaceNoneNoneResume/JD upload onlyFull AST-indexed Git workspace, rubric mapper, PR auditor & .patch exporterShared Persistent Codebase MemoryEphemeral screen contextEphemeral transcriptEphemeral sessionPersistent local SQLite + sqlite-vec hybrid BM25/Vector ProjectContextScreen-Capture ExclusionBasic window hidingBrowser/overlayBrowser-basedDedicated Win32 HWND + WDA_EXCLUDEFROMCAPTURE + WM_DWMCOMPOSITIONCHANGED self-healingDual-Channel Audio SeparationSystem audioMixed/diarizedBrowser tab audioNative Rust WASAPI Loopback (Interviewer) + Mic (Candidate) with zero-copy ring buffersOffline & Zero-Cost FallbackCloud-onlyCloud-onlyCloud-onlyBundled whisper.cpp sidecar + local ONNX embeddings + Ollama/vLLM local LLMsScreen AwarenessVision screenshotsNoneLimitedContinuous zero-cost WinRT Windows.Media.Ocr + Hotkey Vision LLM snapshotsProvider & Auth PortabilityLocked SaaSLocked SaaSLocked SaaSBYOK: OpenAI-compat (OpenAI/OpenRouter/Ollama/vLLM), Google Gemini, Anthropic + CredManAcademic Telemetry & ReproducibilityNoneNoneNoneBuilt-in TTFT, Recall@k, MRR, Audio Jitter, WER & Token Cost Benchmarking Suite2. User Personas & Interchangeable Workflow ScenariosTarget PersonasP1 — Senior / Staff Engineering Candidate: Completes 4–8 hour take-home engineering assessments and defends architectural decisions live in 60-minute technical walkthroughs over Zoom, Microsoft Teams, or Google Meet.P2 — Technical Consultant / Solution Architect: Audits client repositories, drafts PR review comments and non-jargon stakeholder status emails, and needs live architecture recall during client Q&A calls.P3 — Capstone Evaluator / Systems Researcher: Runs repeatable benchmark suites measuring RAG retrieval precision, streaming audio pipeline jitter, STT Word Error Rate (WER), and end-to-end TTFT latency across cloud and local inference backends.Three Interchangeable Workflow ScenariosScenario 1: Mode A Standalone (Async Take-Home & Engineering Workbench)User launches the primary workspace window and creates a ProjectContext pointing to a local Git repo (e.g., C:\repos\payments-service) and uploads a Markdown/PDF assessment rubric.Rust backend parses the repository read-only via git2 + tree-sitter (TS/JS, Python, Rust), generates 384-dim BAAI/bge-small-en-v1.5 embeddings via fastembed, and populates chunks_fts + chunks_vec.User generates a Rubric-Mapped Implementation Plan, runs an Edge-Case Hardening Audit (concurrency, rate limits, idempotency, error boundaries, auth), exports a unified .patch file to apply manually via git apply, reviews a colleague's diff, and exports a stakeholder readiness email.Isolation guarantee: Mode B's overlay window is never created, WASAPI endpoints are never opened, and global stealth hotkeys remain unregistered.Scenario 2: Mode B Standalone (Zero-Prep Live Call Copilot)User launches directly into Mode B (via tray menu, CLI flag --mode overlay, or hotkey) during an unscheduled architecture review or live coding interview without creating a Mode A project.Backend spawns the borderless overlay window, applies WDA_EXCLUDEFROMCAPTURE + WS_EX_TOOLWINDOW + WS_EX_NOACTIVATE, initializes dual-channel WASAPI capture, and attaches a lightweight ephemeral SessionContext (project_id = NULL).Screen context is pulled continuously via local Windows.Media.Ocr on the foreground window (zero token cost) or on-demand via hotkey (Ctrl+Shift+S) to a Vision-capable LLM (Gemini 2.5 / GPT-4o / Claude).Audio questions are detected either automatically via VAD end-of-utterance + classifier OR manually via hotkey (Ctrl+Shift+Space) reading the last 15 seconds of the Interviewer rolling buffer.Scenario 3: Combined End-to-End Flow (Mode A to Mode B Seamless Handoff)After completing Mode A hardening and rubric auditing, the user clicks Launch Live Walkthrough (Ctrl+Shift+L).workspace emits mode:handoff { project_id } to the Rust AppState coordinator.The backend freezes a compressed Architectural Brief (rubric checklist, key git commit diffs, identified trade-offs, and top symbols) into project_briefs, caches it as the LLM system prompt prefix (enabling prompt caching on Gemini/Anthropic/OpenAI), hides workspace to the system tray, and spawns overlay bound to project_id.During the live call, interviewer questions automatically trigger hybrid RAG over the exact commits and design decisions produced in Mode A, streaming concise grounded talking points with file/line citations in under 1.5s TTFT.Decoupled Lifecycle State MachineCode snippetstateDiagram-v2
    [*] --> IdleTray : App Boot (Rust Core + SQLite Init)

    IdleTray --> ModeA_Active : Open Workspace Window
    IdleTray --> ModeB_Standalone : Launch Overlay (project_id = NULL)

    state ModeA_Active {
        [*] --> RepoIdle
        RepoIdle --> Indexing : Ingest Repo + Rubric (Read-Only)
        Indexing --> Ready : AST + FTS5 + sqlite-vec Committed
        Ready --> GeneratingPlan : Rubric Plan / Hardening Audit
        Ready --> GeneratingReview : PR Diff Review / Client Email
        GeneratingPlan --> PatchExported : Emit Unified .patch Artifact
        GeneratingReview --> Ready
        PatchExported --> Ready
    }

    ModeA_Active --> ModeB_Bound : Handoff(project_id) + Freeze Brief
    ModeB_Bound --> ModeA_Active : Close Overlay + Restore Workspace
    ModeB_Standalone --> IdleTray : Close Overlay (Export Transcript)
    ModeB_Bound --> IdleTray : End Session + Save Telemetry

    state ModeB_Bound {
        [*] --> StealthInit
        StealthInit --> Listening : WDA_EXCLUDEFROMCAPTURE Verified + WASAPI Up
        Listening --> PanicHidden : Hotkey Ctrl+Shift+H (Hide + Mute Triggers)
        PanicHidden --> Listening : Hotkey Ctrl+Shift+H (Re-verify Affinity)
        Listening --> SpeculativeRAG : Partial STT / Auto-Q / Manual Hotkey / Vision Shot
        SpeculativeRAG --> StreamingHUD : First Token < 1500ms
        StreamingHUD --> Listening : Stream Complete + Log Telemetry
        Listening --> DeviceRecovery : WASAPI Device Lost / DWM Reset
        DeviceRecovery --> Listening : Rebind Endpoint / Re-apply Affinity
    }
3. Functional Requirements3.1 Mode A — Async Engineering Workspace (workspace Window)Req IDFeatureDetailed Technical SpecificationFR-A1Read-Only Repo IngestionOpens any local Git repo via git2::Repository::open strictly read-only. Respects .gitignore, skips binaries/files over 512 KB, tracks file SHA-256 hashes for incremental re-indexing, and extracts the last 50 commits (git_commits table) with diff summaries. Never writes to the target repository directory.FR-A2AST-Aware Code ChunkingUses tree-sitter grammars for TypeScript/TSX (tree-sitter-typescript), JavaScript (tree-sitter-javascript), Python (tree-sitter-python), and Rust (tree-sitter-rust). Extracts top-level functions, classes, structs, traits, impl blocks, React components, and exported constants with exact start_line, end_line, symbol signature, and parent scope metadata. Falls back to 120-line sliding windows (20-line overlap) for unsupported config/docs files (.json, .yaml, .md, .sql).FR-A3Rubric Ingestion & Requirement GraphParses Markdown, plain text, and PDF rubrics (pure-Rust pdf-extract / lopdf). Runs a structured JSON LLM extraction pass to decompose prose rubrics into atomic rubric_criteria records (id, category, weight, requirement_text, acceptance_check, `status: unmetFR-A4Rubric-Mapped Implementation PlannerGiven rubric_criteria + top-K AST chunks, produces an ordered architectural plan mapping every planned module change explicitly to rubric IDs, highlighting dependencies and trade-offs.FR-A5Production Hardening & Diff AuditorReads git diff (staged, unstaged, or base..HEAD) read-only and evaluates against: (a) rubric coverage gaps, (b) concurrency/race conditions, (c) rate-limiting & retry idempotency, (d) error boundaries & resource leaks, and (e) OWASP/input validation flaws.FR-A6Unified Diff / .patch ExportGenerates standard Git-compatible unified diffs (--- a/path, +++ b/path, @@ -l,s +l,s @@) validated for syntactic hunk alignment against current read-only disk state. Users can copy hunks, preview side-by-side diffs in React, or save .patch files to an app-managed export directory (%APPDATA%\AegisDesk\patches\) for manual git apply --check.FR-A7Code Review EngineAccepts a pasted diff, local branch comparison (main..feature), or .diff file. Outputs severity-tagged (blocker, major, nit, praise) line-anchored review comments formatted for direct paste into GitHub/GitLab PR reviews.FR-A8Client Communication GeneratorConverts technical diff audits, open risks, and rubric status into concise, jargon-free client/stakeholder emails (selectable tone: Executive Summary, Risk Escalation, Release Readiness) with explicit trade-off summaries.3.2 Mode B — Real-Time Live Walkthrough & Stealth Overlay (overlay Window)Req IDFeatureDetailed Technical SpecificationFR-B1Dedicated Native Stealth WindowSeparate Tauri v2 window labeled overlay (decorations: false, transparent: true, alwaysOnTop: true, skipTaskbar: true, shadow: false). Immediately post-creation, Rust acquires the top-level Win32 HWND and calls SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) (0x00000011), verifying success with GetWindowDisplayAffinity.FR-B2Click-Through, Focus-Free & Opacity ControlsUses SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ...) to apply `WS_EX_LAYEREDFR-B3Global Low-Level Hotkeys & Panic-HideRegistered via Win32 RegisterHotKey (tauri-plugin-global-shortcut with raw Win32 fallback):• Ctrl+Shift+H — Panic-Hide: Instantly hides overlay (SW_HIDE), pauses active auto-triggers, and clears transient screen highlights without dropping audio recording unless configured.• Ctrl+Shift+T — Toggle click-through (WS_EX_TRANSPARENT).• Ctrl+Shift+Space — Manual Answer Trigger: Force-generates an answer from the last 15s of Interviewer audio + current screen context.• Ctrl+Shift+S — Vision Snapshot Trigger: Captures active monitor/foreground window (excluding overlay), compresses to WebP (max_width: 1280px, quality: 75), and dispatches to Vision LLM.• Ctrl+Shift+O — Force fresh local Windows.Media.Ocr pass on foreground window.• Ctrl+Shift+ArrowKeys — Nudge overlay position without taking window focus.FR-B4Dual-Channel WASAPI Audio PipelineOpens two independent IAudioClient streams on dedicated OS audio threads (MMCSS "Pro Audio" priority):• Channel 0 (interviewer): Default render endpoint via AUDCLNT_STREAMFLAGS_LOOPBACK.• Channel 1 (candidate): Default capture endpoint (microphone).Both streams resample to 16kHz, 16-bit signed PCM, mono, write into lock-free SPSC ring buffers (ringbuf, 30-second rolling capacity per channel), and pass through frame-level Silero VAD (32ms frames, 512 samples).FR-B5Hybrid STT Engine (Cloud Primary + Local Sidecar)Implements a unified SttEngine trait with automatic failover:• Tier 1 (Cloud Streaming Primary): Deepgram Nova-3 WebSocket (wss://[api.deepgram.com/v1/listen](https://api.deepgram.com/v1/listen)) utilizing Deepgram's $200 no-expiration free credit (~700+ hours of Nova-3 monolingual streaming at $0.0048/min). Streams dual channels independently with interim_results=true&endpointing=300 for sub-300ms partial transcripts.• Tier 2 (Cloud Utterance Fallback): Groq Whisper Large v3 Turbo ([https://api.groq.com/openai/v1/audio/transcriptions](https://api.groq.com/openai/v1/audio/transcriptions)), free tier (no credit card: 20 RPM, 2,000 RPD, 7,200 audio sec/hr), dispatched on VAD utterance completion.• Tier 3 (Local-First Prebuilt Sidecar): Bundled whisper-server-x86_64-pc-windows-msvc.exe spawned by Tauri v2 externalBin bound to 127.0.0.1:<ephemeral_port>. Accepts VAD-segmented WAV buffers at POST /inference with response_format=json. Supports selectable GGUF models (ggml-tiny.en-q5_1, ggml-base.en-q5_1, ggml-small.en-q5_1) with Vulkan/CUDA acceleration binaries or CPU fallback. Optional Cargo feature native-whisper exposes direct whisper-rs binding when CMake/LLVM toolchains exist.FR-B6Auto-Question Detection + Manual TriggerOn every finalized interviewer utterance (greater than 4 words): a sub-5ms local heuristic + fast classifier checks interrogative intent (question syntax, imperative prompts like "Walk me through...", "Why did you choose...", "How would this scale..."). When confidence exceeds 0.72 (debounced by 2.5s cooldown), auto-triggers RAG + LLM answer generation. User can override or cancel at any time via Ctrl+Shift+Space or Esc.FR-B7Dual Screen-Awareness (Local OCR + Vision LLM)• Continuous Zero-Cost OCR: Every 3 seconds (or on EVENT_SYSTEM_FOREGROUND change via SetWinEventHook), captures the foreground window bitmap, diffs perceptual hash (pHash) to skip static frames, and runs Windows native WinRT Windows.Media.Ocr.OcrEngine locally (~35–80ms, zero API cost). Stores latest extracted screen text (e.g., visible IDE code, terminal stack trace, architecture diagram labels) in ScreenContextRing.• On-Demand Vision Snapshot (Ctrl+Shift+S): Captures foreground window/monitor as WebP base64 and sends alongside the last 30s transcript and RAG snippets to the configured multimodal LLM (Gemini / GPT-4o / Claude).FR-B8Transcript & Session ExportExports complete speaker-labeled ([Interviewer] / [Candidate]) timestamped transcripts, generated AI answers, screen OCR snapshots, and telemetry logs as Markdown (.md) or JSON (.json).3.3 Visual Design System & HUD ErgonomicsAesthetic Direction: High-contrast dark minimalism engineered for zero eye fatigue during long coding sessions and rapid peripheral glancing in HUD mode.Color Tokens:Primary Workspace Canvas: #050505 (True Obsidian) with #0E0E12 elevated panels and 1px solid rgba(255, 255, 255, 0.08) hairline borders.Overlay HUD Surface: rgba(8, 8, 11, var(--hud-opacity)) with backdrop-filter: blur(14px) and high-contrast #F4F4F6 primary text.Semantic Accents: Cyan (#22D3EE) for active streaming/RAG hits, Amber (#F59E0B) for stealth/click-through warnings and hardening edge cases, Emerald (#10B981) for verified WDA_EXCLUDEFROMCAPTURE stealth lock, Crimson (#EF4444) for affinity loss or rate-limit alerts.Motion: Hardware-accelerated Framer Motion spring transitions (stiffness: 420, damping: 32) on workspace panels; zero layout shift and 60fps virtualized token streaming in the Mode B HUD so reading speed never stutters.4. System Architecture & Data Flow Diagrams4.1 High-Level Tauri v2 Dual-Window & Rust Core ArchitectureCode snippetflowchart TB
    subgraph Frontend["React 19 + TypeScript + Tailwind CSS (WebView2)"]
        W1["Window 1: Workspace (Mode A)<br/>Rubric Mapper | Repo Explorer | Diff Auditor | Patch Exporter | Telemetry"]
        W2["Window 2: Overlay HUD (Mode B)<br/>Live Transcript | Streamed Answer Card | OCR/Vision Pill | Stealth Badge"]
    end

    subgraph IPC["Tauri v2 IPC Bridge (invoke Commands + Event Emitter)"]
        CMD["Typed Commands (serde JSON)"]
        EVT["Push Streams (llm:token, stt:partial, stealth:status, telemetry:tick)"]
    end

    subgraph RustCore["Rust Backend Core (Tokio Async Runtime)"]
        COORD["AppState & Mode Coordinator"]
        
        subgraph Win32Layer["OS-Level Windows Layer (windows-rs)"]
            STEALTH["StealthWindowController<br/>SetWindowDisplayAffinity + Subclass Hook"]
            HOTKEY["Global Hotkey Manager<br/>RegisterHotKey"]
            WASAPI["Dual-Channel WASAPI Capture<br/>Loopback + Mic + IMMNotificationClient"]
            OCR["WinRT Screen & OCR Engine<br/>Windows.Media.Ocr + BitBlt/WGC"]
            CRED["CredentialVault<br/>CredWriteW / CredReadW"]
        end

        subgraph EngineLayer["AI & Retrieval Engines"]
            AST["Tree-sitter AST Parser<br/>TS/JS, Python, Rust + git2"]
            EMBED["FastEmbed ONNX<br/>bge-small-en-v1.5 (384-d)"]
            RAG["Hybrid RAG Engine<br/>FTS5 BM25 + sqlite-vec + RRF"]
            VAD["Silero VAD + Q-Detector"]
            STT["SttRouter<br/>Deepgram WS | Groq | whisper-server"]
            LLM["LLMProvider Router<br/>OpenAI-Compat | Gemini | Anthropic"]
            BENCH["Telemetry & Benchmark Collector"]
        end
    end

    subgraph Storage["Local Persistence & Sidecars"]
        DB[("SQLite + FTS5 + sqlite-vec<br/>aegisdesk.db (WAL Mode)")]
        SIDECAR["Tauri Sidecar (externalBin)<br/>whisper-server.exe (127.0.0.1:ephemeral)"]
    end

    W1 <--> CMD
    W2 <--> CMD
    EVT --> W1
    EVT --> W2
    CMD <--> COORD

    COORD --> STEALTH & HOTKEY & WASAPI & OCR & CRED
    COORD --> AST & RAG & LLM & BENCH
    AST --> EMBED --> DB
    RAG <--> DB
    WASAPI --> VAD --> STT
    STT <--> SIDECAR
    STT --> RAG
    OCR --> RAG
    RAG --> LLM --> EVT
    BENCH --> DB
4.2 Real-Time Audio, Speculative RAG & Streaming Answer Pipeline (Mode B)Code snippetsequenceDiagram
    autonumber
    participant SysAudio as WASAPI Loopback (Interviewer)
    participant VAD as Silero VAD + RingBuffer
    participant STT as Deepgram Nova-3 WS (or whisper-server)
    participant QDet as Question Detector
    participant RAG as Hybrid RAG (FTS5 + sqlite-vec)
    participant LLM as LLMProvider (Cached Prefix)
    participant HUD as Overlay HUD (WebView2)

    SysAudio->>VAD: 10ms PCM frames (48kHz -> 16kHz mono)
    VAD->>STT: Stream active speech frames (continuous WS)
    STT-->>HUD: stt:partial ("How did you handle idempotency...") [~180ms]
    
    Note over STT,RAG: Speculative Pre-Retrieval on stable partial (every 1.2s)
    STT->>RAG: Speculative embed + hybrid search (async, cancelable)
    RAG-->>RAG: Warm top-6 AST chunks + commit diffs in L1 HashMap cache

    STT->>QDet: stt:final ("How did you handle idempotency in the webhook?") [+250ms]
    QDet->>RAG: Confirm/refine cached retrieval + attach latest Windows.Media.Ocr text [~35ms]
    RAG->>LLM: Prompt (Cached Project Brief + Top-K Code + OCR + Transcript)
    LLM-->>HUD: llm:token (First SSE delta) [TTFT target: < 1.5s total]
    loop Streaming Tokens
        LLM-->>HUD: llm:token (batched at 16ms / 60fps)
    end
    LLM->>HUD: llm:done + Telemetry Span (TTFT, tokens, cost)
4.3 Win32 Stealth Protection & DWM Recovery LifecycleCode snippetstateDiagram-v2
    [*] --> WindowCreated : Tauri WebviewWindowBuilder::build("overlay")
    WindowCreated --> ExtractHWND : window.hwnd() -> Top-Level HWND
    ExtractHWND --> ApplyStyles : SetWindowLongPtrW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
    ApplyStyles --> ApplyAffinity : SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)
    ApplyAffinity --> VerifyAffinity : GetWindowDisplayAffinity(hwnd, &out)
    
    VerifyAffinity --> StealthLocked : out == 0x00000011 (Emit Emerald Badge)
    VerifyAffinity --> StealthDegraded : out != 0x00000011 (Emit Crimson Alert + Auto-Hide Option)

    StealthLocked --> SubclassWatch : SetWindowSubclass() listening to Win32 WndProc
    SubclassWatch --> ReassertAffinity : WM_DWMCOMPOSITIONCHANGED / WM_DISPLAYCHANGE / DPICHANGE
    ReassertAffinity --> VerifyAffinity : Retry up to 3x with 50ms backoff
    StealthDegraded --> ReassertAffinity : User clicks "Re-Lock Stealth" or 5s watchdog
5. Database Schema (SQLite + sqlite-vec) & Rust Core Interfaces5.1 SQLite Initialization & Extension Registration (Rust)All connections open in WAL mode (PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;). Before opening the first rusqlite::Connection, the sqlite-vec static C extension is registered globally once via std::sync::Once:Rustuse rusqlite::{ffi::sqlite3_auto_extension, Connection, Result};
use sqlite_vec::sqlite3_vec_init;
use std::sync::Once;

static REGISTER_VEC: Once = Once::new();

pub fn open_database(path: &std::path::Path) -> Result<Connection> {
    REGISTER_VEC.call_once(|| unsafe {
        sqlite3_auto_extension(Some(std::mem::transmute(
            sqlite3_vec_init as *const (),
        )));
    });
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(conn)
}
5.2 Complete SQL DDL (migrations/001_init.sql)SQL-- 1. Unified Project Context (Shared across Mode A and Mode B)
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
5.3 Hybrid Search Query (BM25 + sqlite-vec Reciprocal Rank Fusion)SQLWITH vec_matches AS (
    SELECT
        chunk_rowid AS rowid,
        ROW_NUMBER() OVER (ORDER BY distance ASC) AS vec_rank,
        distance
    FROM chunks_vec
    WHERE project_id = :project_id
      AND embedding MATCH :query_embedding_bytes
      AND k = 20
),
fts_matches AS (
    SELECT
        c.rowid,
        ROW_NUMBER() OVER (ORDER BY bm25(chunks_fts) ASC) AS fts_rank
    FROM chunks_fts
    JOIN chunks c ON c.rowid = chunks_fts.rowid
    WHERE c.project_id = :project_id
      AND chunks_fts MATCH :fts_query
    LIMIT 20
),
combined AS (
    SELECT
        COALESCE(v.rowid, f.rowid) AS rowid,
        COALESCE(1.0 / (60.0 + v.vec_rank), 0.0) +
        COALESCE(1.0 / (60.0 + f.fts_rank), 0.0) AS rrf_score
    FROM vec_matches v
    FULL OUTER JOIN fts_matches f ON v.rowid = f.rowid
)
SELECT
    c.chunk_uid, c.source_type, c.file_path, c.symbol_name,
    c.start_line, c.end_line, c.content, combined.rrf_score
FROM combined
JOIN chunks c ON c.rowid = combined.rowid
ORDER BY combined.rrf_score DESC
LIMIT :top_k;
5.4 Core Rust Traits & InterfacesPluggable LLMProvider & AuthCredentialProviderAnthropic Authentication Note: Anthropic's claude setup-token OAuth tokens are strictly scoped to the official Claude Code CLI environment and must not be assumed portable to third-party desktop applications. AegisDesk cleanly separates credential resolution via AuthCredentialProvider: standard API keys (OPENAI_API_KEY, OPENROUTER_API_KEY, GEMINI_API_KEY, ANTHROPIC_API_KEY) stored in Windows Credential Manager (CredWriteW/CredReadW), zero-auth local OpenAI-compatible endpoints (Ollama/vLLM), and an extensible OAuthAdapter slot for future officially supported third-party OAuth scopes.Rustuse async_trait::async_trait;
use futures::Stream;
use serde::{Deserialize, Serialize};
use std::pin::Pin;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthCredential {
    ApiKey { secret: String },
    BearerToken { token: String, expires_at_unix: Option<i64> },
    None, // Local Ollama / vLLM
}

#[async_trait]
pub trait AuthCredentialProvider: Send + Sync {
    async fn resolve(&self, provider_id: &str) -> anyhow::Result<AuthCredential>;
    async fn store_secret(&self, provider_id: &str, secret: &str) -> anyhow::Result<()>;
    async fn delete_secret(&self, provider_id: &str) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAttachment {
    pub mime_type: String,     // "image/webp" | "image/png"
    pub base64_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,          // "system" | "user" | "assistant"
    pub content: String,
    pub cache_control: bool,   // Maps to Anthropic ephemeral cache / Gemini context cache
    pub attachments: Vec<MediaAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: f32,
    pub max_tokens: u32,
    pub json_schema: Option<serde_json::Value>, // Structured JSON outputs for Mode A rubrics
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamChunk {
    pub delta_text: String,
    pub input_tokens: Option<u32>,
    pub cached_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub is_final: bool,
}

pub type TokenStream = Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>;

#[async_trait]
pub trait LLMProvider: Send + Sync {
    fn provider_id(&self) -> &'static str; // "openai_compat" | "gemini" | "anthropic"
    fn supports_vision(&self, model: &str) -> bool;
    fn supports_prompt_caching(&self, model: &str) -> bool;
    async fn stream_completion(&self, req: CompletionRequest) -> anyhow::Result<TokenStream>;
    async fn complete_json<T: for<'de> Deserialize<'de> + Send>(
        &self,
        req: CompletionRequest,
    ) -> anyhow::Result<T>;
}
Unified SttEngine & StealthWindowControllerRust#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerChannel {
    Interviewer, // WASAPI Loopback
    Candidate,   // WASAPI Microphone
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptDelta {
    pub speaker: SpeakerChannel,
    pub text: String,
    pub is_final: bool,
    pub confidence: f32,
    pub audio_latency_ms: f64,
    pub timestamp_ms: i64,
}

#[async_trait]
pub trait SttEngine: Send + Sync {
    fn engine_name(&self) -> &'static str; // "deepgram_nova3" | "groq_whisper" | "whisper_sidecar"
    async fn start_stream(
        &self,
        channel: SpeakerChannel,
        pcm_rx: tokio::sync::mpsc::Receiver<Vec<i16>>,
        out_tx: tokio::sync::mpsc::Sender<TranscriptDelta>,
    ) -> anyhow::Result<()>;
    async fn health_check(&self) -> bool;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StealthStatus {
    pub excluded_from_capture: bool,
    pub click_through_enabled: bool,
    pub panic_hidden: bool,
    pub opacity: f32,
    pub last_verified_unix_ms: i64,
    pub dwm_recovery_count: u32,
}
Tauri v2 IPC Command & Event SurfaceDirectionChannel NamePayload / Return ContractInvoke (Mode A)project_create_and_index{ name, repo_path, rubric_paths[] } -> ProjectSummaryInvoke (Mode A)workspace_generate_plan{ project_id, focus_rubric_ids[] } -> StreamHandleIdInvoke (Mode A)workspace_audit_diff{ project_id, diff_mode: "working" | "branch", base_ref? } -> AuditReportInvoke (Mode A)workspace_export_patch{ project_id, artifact_id } -> { saved_path, git_apply_valid: bool }Invoke (Mode A)workspace_review_or_email{ project_id, kind: "pr_review" | "client_email", input_diff, tone? } -> StreamHandleIdInvoke (Bridge)mode_launch_overlay{ project_id: Option<String>, stt_preference: "auto" | "cloud" | "local" } -> LiveSessionInvoke (Mode B)overlay_set_stealth_opts{ click_through?: bool, opacity?: f32, panic_hide?: bool } -> StealthStatusInvoke (Mode B)overlay_trigger_answer{ session_id, trigger: "manual_audio" | "vision_shot" | "ocr_only", prompt_override? } -> StreamHandleIdInvoke (Auth)vault_save_api_key{ provider_id, secret } -> { stored: bool } (writes to Windows Credential Manager)Invoke (Eval)telemetry_export_benchmark{ session_id?, format: "csv" | "jsonl" } -> String (file path)Event (Push)llm:token{ handle_id, delta_text, is_final, usage? }Event (Push)stt:transcriptTranscriptDeltaEvent (Push)stealth:statusStealthStatusEvent (Push)telemetry:spanTelemetryEvent (real-time latency waterfall update)6. Non-Functional Requirements, Security & Latency SLAs6.1 End-to-End Sub-1.5s TTFT Latency Budget (Mode B Live Defense)Pipeline StageCloud Primary Budget (Deepgram Nova-3 + Gemini Flash / Claude Haiku / GPT-4o-mini)Local Sidecar Budget (whisper-server small.en-q5_1 Vulkan + Local/Cloud LLM)Optimization Strategy1. WASAPI Capture + Resample20 ms20 ms10ms IAudioClient event-driven buffer + zero-alloc ringbuf SPSC transfer2. Silero VAD Endpointing250 ms300 msAggressive 250ms silence tail detection; partial frames stream continuously3. Speech-to-Text Finalization180 ms (Deepgram WS delta)380 ms (GPU) / 650 ms (CPU)Persistent WebSocket eliminates TLS handshake; local sidecar preloads weights into RAM/VRAM at session start4. Question Intent Classifier5 ms5 msZero-LLM deterministic regex + lightweight keyword/prosody heuristic5. Hybrid RAG (Embed + SQLite)35 ms (0 ms on speculative hit)35 msSpeculative retrieval fires on partial transcript at t = -800ms; L1 in-memory cache hits in under 1ms6. Screen Context Fusion0 ms (async background)0 ms (async background)Windows.Media.Ocr runs asynchronously every 3s into an Arc<RwLock<ScreenContext>>7. LLM Provider TTFT450 – 750 ms450 – 750 ms (Cloud) / 250 ms (Local vLLM)Prompt caching freezes System Prompt + Mode A Project Brief; HTTP/2 persistent reqwest connection pool8. IPC Emit + React Render15 ms15 ms16ms rAF token batching; zero virtual DOM thrash via ref-buffered markdown rendererTotal P50 End-to-End TTFT~955 ms (Target: under 1,500 ms)~1,205 ms GPU / ~1,475 ms CPUMeets sub-1.5s SLA with 300–545ms headroom on Cloud Primary6.2 Security & Privacy ArchitectureZero Plaintext Secrets: All API keys (OpenAI, OpenRouter, Gemini, Anthropic, Deepgram, Groq) are written exclusively to the Windows Credential Manager via CredWriteW (CRED_TYPE_GENERIC, CRED_PERSIST_LOCAL_MACHINE / CRED_PERSIST_ENTERPRISE, target prefix AegisDesk:) and retrieved into zeroize::Zeroizing<String> memory buffers. Never logged to disk, stdout, or SQLite.Read-Only Repository Guarantee (Mode A): The Rust workspace indexer opens repository files exclusively with OpenOptions::new().read(true). All .patch files write solely inside %APPDATA%\AegisDesk\patches\.Tauri v2 Principle of Least Privilege: Separate capability manifests (capabilities/workspace.json and capabilities/overlay.json) restrict shell:allow-execute strictly to the bundled whisper-server sidecar binary with regex-validated CLI arguments.Local Loopback Binding: The whisper-server sidecar binds strictly to 127.0.0.1 on an OS-assigned ephemeral port with a per-session random bearer/header check or isolated parent lifecycle (auto-killed via Windows Job Object JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE if the parent crashes).6.3 Failure Modes & Resilience MatrixFailure ModeDetection MechanismAutomated Recovery & Graceful DegradationDWM Composition Reset / Display Mode SwitchSubclassed WndProc intercepts WM_DWMCOMPOSITIONCHANGED (0x031E), WM_DISPLAYCHANGE (0x007E), plus a 5s GetWindowDisplayAffinity watchdogImmediately re-invokes SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) up to 3x (50ms backoff). If verification still fails, auto-triggers SW_HIDE (optional safety lock) and emits a Crimson stealth:status alert.Mid-Call Audio Device Hot-Swap (e.g., Bluetooth headset disconnects)IMMNotificationClient::OnDefaultDeviceChanged + AUDCLNT_E_DEVICE_INVALIDATED error code from IAudioCaptureClient::GetBufferCaptures error on audio thread without panicking, tears down stale IAudioClient, re-enumerates default endpoint within 150ms, seamlessly resumes writing into the same ringbuf, and logs a recovery marker in telemetry_events.Deepgram WebSocket Drop or Free Credit ExhaustedWebSocket close frame / HTTP 401/402/429 / 2s heartbeat timeoutSttRouter immediately fails over mid-session without dropping audio: first to Groq Whisper (if key configured and under 20 RPM), then to local whisper-server sidecar (spawning on demand if dormant). Displays non-intrusive Amber pill (STT: Local Whisper).LLM Rate Limit (HTTP 429) or Offline Networkreqwest status 429/503 or DNS/socket errorRespects Retry-After header with exponential backoff (200ms -> 600ms), then cascades through user-configured fallback chain (e.g., Gemini -> OpenRouter -> local Ollama endpoint). Mode A AST search, diff viewing, and Mode B local OCR + whisper-server remain 100% functional offline.Windows OCR Language Pack MissingOcrEngine::TryCreateFromUserProfileLanguages() returns NoneGracefully disables continuous OCR with a single setup link to Windows Language Settings; keeps Hotkey Vision Snapshot (Ctrl+Shift+S) active.whisper-server Sidecar CrashCommandEvent::Terminated from Tauri shell supervisorRestarts sidecar with exponential backoff (max 3 restarts/minute), polls GET /health until HTTP 200 {"status": "ok"}, and queues buffered VAD audio up to 10s.7. Academic Evaluation & Benchmarking HarnessTo satisfy Master's capstone defense and empirical rigor, AegisDesk ships with a built-in Telemetry & Benchmarking Suite accessible as a dedicated tab in Mode A and a collapsible mini-drawer in Mode B.7.1 Quantitative Metrics LoggedMetric CategoryFormula / Measurement MethodTarget BenchmarkEnd-to-End TTFT (P50 / P95 / P99)$t_{\text{first\_hud\_paint}} - t_{\text{vad\_speech\_end}}$ measured via std::time::Instant monotonic clockP50 under 1,000 ms; P95 under 1,500 ms (Cloud Primary)RAG Retrieval Quality (Recall@5, MRR, NDCG@5)Evaluated against a bundled 50-query gold dataset (3 open-source repos in TS, Python, Rust) comparing AST Hybrid RRF vs. BM25-only vs. Fixed-Window Vector-onlyHybrid AST RRF Recall@5 at least 0.88 (+15% over fixed-window baseline)STT Accuracy (WER) & LatencyReplay harness feeding standard LibriSpeech + technical software-engineering audio fixtures (acronyms like WASAPI, OAuth, idempotency) through Deepgram Nova-3, Groq Whisper, and whisper-serverTechnical-term WER under 8% (Cloud), under 14% (Local small.en-q5_1)Audio Pipeline Jitter & Drop RateStandard deviation of inter-packet GetBuffer arrival intervals ($\Delta t_i - 10\text{ ms}$) and count of ring-buffer overwrites over a 60-minute soak testJitter under 2.5 ms; Dropped frames equal to 0%Resource OverheadProcess private working set (RAM), CPU % during active Mode B session (excluding local LLM), and GPU VRAM usageIdle RAM under 120 MB; Active Mode B RAM under 350 MB (cloud STT) / under 1.2 GB (local Whisper); CPU under 8%Session EconomicsExact token ledger (input_tokens, cached_tokens, output_tokens) + Deepgram audio-minute meter + cache hit savings %Prompt caching reduces recurring input token cost by at least 60% per 45-min walkthrough7.2 Reproducible Capstone Test Harness (cargo test --release --features bench-harness)Deterministic Audio Replay Mode: Accepts pre-recorded dual-channel .wav fixtures (interviewer.wav + candidate.wav) injected directly into the ringbuf abstraction, allowing examiners to reproduce exact TTFT, VAD trigger accuracy, and WER tables without live microphones.One-Click Academic Export: Exports benchmark_run_<timestamp>.csv and benchmark_summary.json directly ready for LaTeX tables and Python/matplotlib thesis charts.8. Phased Implementation RoadmapMilestoneScope & DeliverablesConcrete Exit Criteria (Claude Code Verification Gate)M0: Foundation & Dual-Window Shell (Week 1)Tauri v2 workspace scaffold (pnpm + Rust workspace), workspace & overlay dual windows, SQLite + sqlite-vec migrations, Windows Credential Manager vault (CredWriteW/CredReadW), CLAUDE.md CI scripts.cargo check & pnpm build succeed cleanly; unit test writes/reads/deletes test secret in CredMan; sqlite-vec returns cosine search results in memory.M1: Mode A — Read-Only AST Workspace (Weeks 2–3)git2 read-only scanner, tree-sitter chunker (TS/JS, Python, Rust), fastembed 384-d ONNX embeddings, Hybrid BM25 + sqlite-vec RRF search, Rubric PDF/MD parser, OpenAI-compat + Gemini + Anthropic streaming LLMProviders, Hardening Auditor, .patch validator/exporter, PR Review & Client Email views.Indexes a 500-file repo in under 15s; git apply --check validates generated .patch files; zero writes occur inside target repo folder; Mode A runs with zero Mode B Win32/audio hooks active.M2: Mode B — Stealth HUD & Screen Awareness (Weeks 4–5)Win32 SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE), WS_EX_TRANSPARENT click-through toggle, SetWindowSubclass DWM recovery, global hotkeys (Panic-Hide, Vision Shot, OCR, Manual Trigger), WinRT Windows.Media.Ocr background loop, WebP Vision snapshot pipeline.OBS Studio & Windows Snipping Tool confirm overlay is 100% invisible while visible on monitor; simulating display resolution change auto-recovers affinity within 100ms; local OCR extracts IDE code in under 100ms.M3: Dual-Channel Audio & Hybrid STT (Weeks 6–7)Dual WASAPI capture (Loopback + Mic) + IMMNotificationClient hot-swap recovery, ringbuf + Silero VAD, Deepgram Nova-3 streaming WS client, Groq Whisper fallback, Tauri externalBin whisper-server sidecar lifecycle + /inference client, Auto-Question Detector, Speculative RAG cache, Mode A -> Mode B handoff with prompt-cached Project Brief.60-minute audio soak test records 0 dropped frames; unplugging headset recovers audio stream in under 300ms; disabling Wi-Fi mid-session fails over from Deepgram to local whisper-server seamlessly; P50 TTFT measures under 1,200ms.M4: Telemetry, Benchmark Harness & Polish (Week 8)Live Telemetry Waterfall panel, deterministic WAV replay harness, 50-query RAG gold-dataset evaluator (Recall@5 / MRR), CSV/JSONL thesis export, MSI/NSIS Windows installer bundle via Tauri bundler.All automated Rust & Vitest suites pass; reproducible benchmark report generated; clean Windows 11 MSI installation tested on a fresh profile.9. Claude Code Execution PackDrop the structure, dependency manifests, Tauri configuration, and CLAUDE.md below directly into your project root to begin building immediately with Claude Code.9.1 Recommended Repository TreePlaintextaegisdesk/
├── CLAUDE.md                                # Claude Code build, test & safety contract
├── package.json                             # pnpm frontend scripts & React 19 deps
├── pnpm-lock.yaml
├── vite.config.ts                           # Multi-entry Vite config (workspace.html + overlay.html)
├── tailwind.config.ts
├── tsconfig.json
├── index.html                               # Entry for Mode A (workspace)
├── overlay.html                             # Entry for Mode B (overlay HUD)
├── src/                                     # React 19 + TypeScript Frontend
│   ├── shared/
│   │   ├── ipc.ts                           # Typed invoke() & listen() wrappers
│   │   ├── types.ts                         # Mirrors Rust serde structs
│   │   └── stores/                          # Zustand state stores (project, session, stealth, telemetry)
│   ├── workspace/                           # Mode A UI
│   │   ├── main.tsx
│   │   ├── WorkspaceApp.tsx
│   │   ├── components/
│   │   │   ├── RepoRubricIngest.tsx
│   │   │   ├── ArchitecturePlanner.tsx
│   │   │   ├── HardeningDiffAuditor.tsx     # Side-by-side diff + .patch export
│   │   │   ├── ReviewAndCommsStudio.tsx
│   │   │   ├── ProviderSettingsVault.tsx
│   │   │   └── TelemetryBenchmarkPanel.tsx
│   └── overlay/                             # Mode B HUD UI
│       ├── main.tsx
│       ├── OverlayApp.tsx
│       └── components/
│           ├── StealthHeaderBar.tsx         # Affinity lock badge, opacity, click-through pill
│           ├── LiveTranscriptStrip.tsx      # Dual-channel Interviewer vs Candidate stream
│           ├── AnswerStreamCard.tsx         # Zero-jank streaming markdown + file citations
│           └── ScreenContextPill.tsx        # Active OCR / Vision thumbnail status
├── src-tauri/
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json                      # Dual-window + externalBin sidecar config
│   ├── capabilities/
│   │   ├── workspace.json                   # Least-privilege perms for Mode A
│   │   └── overlay.json                     # Least-privilege perms for Mode B
│   ├── binaries/                            # Prebuilt sidecars (gitignored, fetched via setup script)
│   │   └── whisper-server-x86_64-pc-windows-msvc.exe
│   ├── migrations/
│   │   └── 001_init.sql
│   └── src/
│       ├── main.rs                          # Tauri entry, AppState init, Job Object guard
│       ├── lib.rs                           # Command registry & window orchestration
│       ├── state.rs                         # Decoupled AppState + Mode Coordinator
│       ├── db/
│       │   ├── mod.rs                       # sqlite-vec registration + WAL pool
│       │   ├── project_repo.rs
│       │   └── hybrid_rag.rs                # FTS5 + sqlite-vec RRF + speculative cache
│       ├── workspace/                       # Mode A Rust Engine
│       │   ├── git_reader.rs                # Read-only git2 inspector
│       │   ├── ast_chunker.rs               # tree-sitter (TS/JS, Python, Rust)
│       │   ├── rubric_parser.rs             # PDF + Markdown extractor
│       │   ├── embedder.rs                  # fastembed ONNX wrapper (384-d)
│       │   └── patch_exporter.rs            # Unified diff validator & exporter
│       ├── win32/                           # Windows OS Integrations (cfg(windows))
│       │   ├── stealth.rs                   # SetWindowDisplayAffinity + Subclass DWM hook
│       │   ├── hotkeys.rs                   # Global hotkeys & panic-hide
│       │   ├── cred_vault.rs                # CredWriteW / CredReadW / CredDeleteW
│       │   ├── wasapi.rs                    # Loopback + Mic + IMMNotificationClient
│       │   └── screen_ocr.rs                # WinRT Windows.Media.Ocr + WebP capture
│       ├── stt/
│       │   ├── mod.rs                       # SttEngine trait + SttRouter failover
│       │   ├── vad.rs                       # Silero VAD (ort) + Question Detector
│       │   ├── deepgram.rs                  # Nova-3 WebSocket streaming client
│       │   ├── groq.rs                      # Whisper Large v3 Turbo HTTP client
│       │   └── whisper_sidecar.rs           # Tauri externalBin supervisor + /inference
│       ├── llm/
│       │   ├── mod.rs                       # LLMProvider trait + AuthCredentialProvider
│       │   ├── openai_compat.rs             # OpenAI, OpenRouter, Ollama, vLLM
│       │   ├── gemini.rs                    # Native Gemini SSE + Context Caching
│       │   └── anthropic.rs                 # Native Anthropic SSE + Prompt Caching
│       └── telemetry/
│           ├── collector.rs                 # Monotonic timing & token cost ledger
│           └── benchmark_runner.rs          # Deterministic WAV & RAG Recall@k harness
└── scripts/
    └── fetch-whisper-sidecar.ps1            # Downloads official Windows whisper-server binary + ggml model
9.2 Rust Dependencies (src-tauri/Cargo.toml)Ini, TOML[package]
name = "aegisdesk"
version = "0.1.0"
edition = "2021"

[lib]
name = "aegisdesk_lib"
crate-type = ["staticlib", "cdylib", "rlib"]

[features]
default = ["sidecar-whisper"]
sidecar-whisper = []
native-whisper = ["dep:whisper-rs"] # Optional: requires LLVM/CMake/Vulkan on host
bench-harness = []

[build-dependencies]
tauri-build = { version = "2", features = [] }

[dependencies]
tauri = { version = "2", features = ["tray-icon"] }
tauri-plugin-shell = "2"
tauri-plugin-global-shortcut = "2"
tauri-plugin-dialog = "2"

# Async & Networking
tokio = { version = "1.43", features = ["full"] }
tokio-tungstenite = { version = "0.26", features = ["rustls-tls-webpki-roots"] }
reqwest = { version = "0.12", default-features = false, features = ["json", "stream", "multipart", "rustls-tls"] }
futures = "0.3"
async-trait = "0.1"
eventsource-stream = "0.2"

# Serialization, Errors & Security
serde = { version = "1", features = ["derive"] }
serde_json = "1"
anyhow = "1"
thiserror = "2"
uuid = { version = "1", features = ["v7"] }
chrono = { version = "0.4", features = ["serde"] }
sha2 = "0.10"
base64 = "0.22"
zeroize = { version = "1.8", features = ["derive"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }

# Database, Vector Search & Local Embeddings
rusqlite = { version = "0.32", features = ["bundled"] }
sqlite-vec = "0.1"
zerocopy = { version = "0.8", features = ["derive"] }
fastembed = "4" # Local ONNX BAAI/bge-small-en-v1.5 (384 dims)

# Mode A: Read-Only Git, AST Parsing & PDF Rubrics
git2 = "0.20"
ignore = "0.4"
tree-sitter = "0.24"
tree-sitter-typescript = "0.23"
tree-sitter-javascript = "0.23"
tree-sitter-python = "0.23"
tree-sitter-rust = "0.23"
lopdf = "0.34"

# Mode B: Audio Buffers, Resampling, VAD & Image Compression
ringbuf = "0.4"
rubato = "0.16"
hound = "3.5"
ort = { version = "2.0.0-rc.9", default-features = false, features = ["download-binaries"] }
image = { version = "0.25", default-features = false, features = ["webp", "png"] }
whisper-rs = { version = "0.13", optional = true }

# Windows Native Win32 & WinRT APIs
[target.'cfg(windows)'.dependencies]
windows = { version = "0.58", features = [
    "Win32_Foundation",
    "Win32_UI_WindowsAndMessaging",
    "Win32_UI_Shell",
    "Win32_Graphics_Dwm",
    "Win32_Graphics_Gdi",
    "Win32_Media_Audio",
    "Win32_Media_Audio_Endpoints",
    "Win32_System_Com",
    "Win32_System_Com_StructuredStorage",
    "Win32_System_Threading",
    "Win32_System_JobObjects",
    "Win32_Security_Credentials",
    "Media_Ocr",
    "Graphics_Imaging",
    "Storage_Streams",
    "Globalization",
] }
9.3 Frontend Dependencies (package.json)JSON{
  "name": "aegisdesk",
  "version": "0.1.0",
  "private": true,
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc && vite build",
    "tauri": "tauri",
    "test": "vitest run",
    "typecheck": "tsc --noEmit"
  },
  "dependencies": {
    "@tauri-apps/api": "^2.2.0",
    "@tauri-apps/plugin-dialog": "^2.2.0",
    "@tauri-apps/plugin-global-shortcut": "^2.2.0",
    "@tauri-apps/plugin-shell": "^2.2.0",
    "framer-motion": "^12.0.0",
    "lucide-react": "^0.475.0",
    "react": "^19.0.0",
    "react-dom": "^19.0.0",
    "react-markdown": "^9.0.1",
    "recharts": "^2.15.0",
    "zustand": "^5.0.3"
  },
  "devDependencies": {
    "@tailwindcss/vite": "^4.0.0",
    "@tauri-apps/cli": "^2.2.0",
    "@types/react": "^19.0.0",
    "@types/react-dom": "^19.0.0",
    "@vitejs/plugin-react": "^4.3.4",
    "tailwindcss": "^4.0.0",
    "typescript": "^5.7.3",
    "vite": "^6.1.0",
    "vitest": "^3.0.5"
  }
}
9.4 Tauri v2 Dual-Window & Sidecar Config (src-tauri/tauri.conf.json)JSON{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "AegisDesk",
  "version": "0.1.0",
  "identifier": "com.aegisdesk.app",
  "build": {
    "beforeDevCommand": "pnpm dev",
    "devUrl": "http://localhost:1420",
    "beforeBuildCommand": "pnpm build",
    "frontendDist": "../dist"
  },
  "app": {
    "withGlobalTauri": false,
    "windows": [
      {
        "label": "workspace",
        "title": "AegisDesk — Engineering Workspace",
        "url": "index.html",
        "width": 1360,
        "height": 860,
        "minWidth": 1024,
        "minHeight": 700,
        "decorations": true,
        "transparent": false,
        "visible": true
      },
      {
        "label": "overlay",
        "title": "AegisDesk HUD",
        "url": "overlay.html",
        "width": 480,
        "height": 640,
        "decorations": false,
        "transparent": true,
        "alwaysOnTop": true,
        "skipTaskbar": true,
        "shadow": false,
        "focus": false,
        "visible": false
      }
    ],
    "security": {
      "csp": "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost"
    }
  },
  "bundle": {
    "active": true,
    "targets": ["msi", "nsis"],
    "externalBin": ["binaries/whisper-server"]
  }
}
Tauri v2 Sidecar Rule: On Windows x86_64, place the prebuilt binary at src-tauri/binaries/whisper-server-x86_64-pc-windows-msvc.exe. Invoke from Rust via app.shell().sidecar("whisper-server") and grant scoped permissions in src-tauri/capabilities/overlay.json (shell:allow-spawn / shell:allow-execute strictly on "binaries/whisper-server" with sidecar: true).9.5 Ready-to-Drop CLAUDE.md ContractMarkdown# CLAUDE.md — AegisDesk Engineering Contract

## Architecture Invariants (NEVER VIOLATE)
1. **Strict Mode Decoupling:** Mode A (`workspace` window) and Mode B (`overlay` window) MUST share state ONLY through `AppState` and SQLite (`projects.id`). Mode A must run without initializing WASAPI, global hotkeys, or the overlay HWND. Mode B must run standalone with `project_id = None`.
2. **Read-Only Repository Rule:** Never write, stage, commit, or mutate files inside a user's indexed Git repository. Export all generated code changes exclusively as validated unified `.patch` files under `%APPDATA%/AegisDesk/patches/`.
3. **Win32 Stealth Verification:** Every call to `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` MUST target the top-level window HWND (never a child WebView2 HWND) and MUST immediately verify via `GetWindowDisplayAffinity`. Subclass `WndProc` to re-apply on `WM_DWMCOMPOSITIONCHANGED` and `WM_DISPLAYCHANGE`.
4. **Zero Plaintext Secrets:** Never store API keys in SQLite, JSON config files, or logs. Use `win32::cred_vault` (`CredWriteW`/`CredReadW`) wrapped in `Zeroizing<String>`.
5. **No CMake/LLVM Build Breakage:** Keep `whisper-rs` behind the optional `native-whisper` Cargo feature. Default builds use the Tauri `externalBin` `whisper-server` sidecar so `cargo build` succeeds with standard MSVC Build Tools alone.
6. **Anthropic Auth Boundary:** Use standard `ANTHROPIC_API_KEY` via Windows Credential Manager and keep an extensible `AuthCredentialProvider` trait. Do not attempt to reuse Claude Code CLI's `claude setup-token` OAuth tokens.

## Toolchain & Verification Commands
- Package Manager: `pnpm` (never `npm` or `yarn`).
- Frontend Check: `pnpm typecheck && pnpm test && pnpm build`
- Backend Check: `cd src-tauri && cargo check --tests && cargo clippy -- -D warnings && cargo test`
- Full Dev Run: `pnpm tauri dev`

## Coding Standards
- Rust: No `.unwrap()` in production code paths (especially WASAPI audio callbacks and Win32 hooks); propagate errors with `thiserror`/`anyhow` and emit structured events to the UI.
- Concurrency: Never hold a `rusqlite::Connection` mutex across an `.await` point. Use `tokio::task::spawn_blocking` for SQLite, `fastembed`, `tree-sitter`, and `Windows.Media.Ocr` work.
- Frontend: Strict TypeScript (`noImplicitAny`, `strictNullChecks`). All IPC payloads must match Rust `serde` structs defined in `src/shared/types.ts`.
