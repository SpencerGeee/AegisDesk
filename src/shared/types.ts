// Mirrors Rust serde structs (src-tauri/src). Keep in sync.
export type SpeakerChannel = "interviewer" | "candidate";
export type SttPreference = "auto" | "cloud" | "local";
export type SearchMode = "hybrid" | "bm25" | "vector";
export type DiffMode = "working" | "staged" | "branch";
export type ProviderKind = "openai_compat" | "gemini" | "anthropic";
export type Mode = "idle_tray" | "mode_a" | "mode_b_standalone" | "mode_b_bound";

export interface ProjectSummary {
  id: string; name: string; repo_path: string | null; git_head_sha: string | null;
  chunk_count: number; criteria_count: number; has_brief: boolean; updated_at: number;
}
export interface RubricCriterion {
  id: string; project_id: string; source_filename: string; category: string; weight: number;
  requirement_text: string; acceptance_check: string; status: "unmet" | "partial" | "met"; evidence_notes: string | null;
}
export interface Artifact {
  id: string; project_id: string;
  artifact_type: "plan" | "hardening_audit" | "patch" | "pr_review" | "client_email";
  title: string; content: string; metadata_json: string | null; created_at: number;
}
export interface ProjectDetail { project: ProjectSummary; criteria: RubricCriterion[]; artifacts: Artifact[] }
export interface IndexStats {
  files_scanned: number; files_changed: number; files_removed: number; chunks_written: number;
  embedded: boolean; commits: number; criteria: number; elapsed_ms: number;
}
export interface IndexProgress { project_id: string; phase: string; done: number; total: number; message: string }
export interface SearchHit {
  rowid: number; chunk_uid: string; source_type: string; file_path: string; symbol_name: string | null;
  start_line: number; end_line: number; content: string; score: number;
  project_id?: string; project_name?: string;
}
export interface AuditFinding {
  severity: "blocker" | "major" | "minor" | "nit"; category: string; file: string; line: number | null;
  title: string; detail: string; rubric_ids: string[]; suggested_patch: string | null;
}
export interface ValidationReport { valid: boolean; normalized_patch: string; issues: string[]; files: string[] }
export interface AuditReport {
  summary: string; findings: AuditFinding[]; rubric_updates: { id: string; status: string; evidence: string | null }[];
  artifact_id: string | null; patch_artifact_id: string | null; patch_validation: ValidationReport | null; diff_text: string;
}
export interface ExportResult { saved_path: string; git_apply_valid: boolean; validation: ValidationReport; git_output: string }
export interface FilePreview { path: string; before: string; after: string | null; error: string | null }

export interface Usage { input_tokens: number; cached_tokens: number; output_tokens: number; cost_usd: number }
export interface TokenEvent {
  handle_id: string; delta_text: string; is_final: boolean; usage: Usage | null; error: string | null; provider: string | null;
  sources?: WebSource[];
}
export interface WebSource { title: string; url: string }
export interface EmbedProgress { done: number; total: number; paused: boolean; error: string | null }
export interface AskTurn { question: string; answer: string }

export interface ProviderConfig { label: string; kind: ProviderKind; base_url: string; model: string; credential_id: string | null; enabled: boolean }
export interface AppSettings {
  providers: ProviderConfig[]; stt_preference: SttPreference; auto_answer: boolean; hud_opacity: number;
  whisper_model: string; ocr_enabled: boolean; safety_autohide: boolean; capture_candidate_mic: boolean;
  web_search: boolean;
  providers_rev: number;
  github_client_id: string;
}
export interface AppInfo { mode: Mode; data_dir: string; patches_dir: string; silero_vad: boolean; whisper_model: boolean; whisper_sidecar: boolean }

export interface StealthStatus {
  excluded_from_capture: boolean; click_through_enabled: boolean; panic_hidden: boolean; opacity: number;
  last_verified_unix_ms: number; dwm_recovery_count: number;
}
/** Result of `stealth_type`, mirrored from `stealth::typer::Report`. */
export interface StealthTypeReport { keystrokes: number; chars: number; ms: number; aborted: boolean; reason: string | null }
/** Capture-hook state mirrored from `win32::inject::HookStatus`. */
export interface HookStatus {
  injected: number[];
  skipped_elevated: number[];
  needs_elevation: boolean;
  app_elevated: boolean;
  dll_present: boolean;
  faults: number;
  mapped: number;
  unlinked: number;
}
export interface LiveSession {
  id: string; project_id: string | null; mode: "standalone" | "bound"; stt_backend: string;
  llm_provider: string; llm_model: string; started_at: number; brief_hash: string | null;
}
export interface LiveStatus {
  session: LiveSession | null; stt_backend: Record<string, string>; stt_error: string | null; vad: string; ocr: string;
  screen_title: string | null; screen_chars: number; auto_answer: boolean; hotkey_errors: string[];
  dropped_frames: number; audio_recoveries: number; jitter_ms: number; answering: boolean; last_question: string | null;
  project_name: string | null; mic_muted: boolean;
}
export interface OverlayStatus { stealth: StealthStatus; live: LiveStatus; hook: HookStatus }
export interface TranscriptDelta {
  speaker: SpeakerChannel; text: string; is_final: boolean; confidence: number; audio_latency_ms: number; timestamp_ms: number; engine: string; eager: boolean;
}
export interface ScreenContext { window_title: string; text: string; captured_at: number; phash: number; ocr_ms: number; url?: string; source?: string; editor?: string; editor_kind?: string }
export interface AnswerStart { question: string; trigger: string; citations: string[]; handle_id: string }

export interface TelemetryEvent {
  id: number | null; session_id: string | null; project_id: string | null; trigger_type: string;
  audio_capture_ms: number | null; vad_ms: number | null; stt_ms: number | null; rag_embed_ms: number | null;
  rag_search_ms: number | null; llm_ttft_ms: number | null; llm_total_ms: number | null; end_to_end_ttft_ms: number | null;
  audio_jitter_ms: number | null; dropped_frames: number; input_tokens: number; cached_tokens: number; output_tokens: number;
  estimated_cost_usd: number; retrieved_chunk_ids: string | null; created_at: number;
}
export interface Percentiles { n: number; p50: number; p95: number; p99: number }
export interface TelemetrySummary {
  ttft: Percentiles; llm_ttft: Percentiles; total_cost_usd: number; input_tokens: number; cached_tokens: number;
  cache_savings_pct: number; mean_jitter_ms: number; dropped_frames: number;
}
export interface TelemetryView { events: TelemetryEvent[]; summary: TelemetrySummary }
export interface ModeScore { mode: string; recall_at_5: number; mrr: number; ndcg_at_5: number; mean_search_ms: number }
export interface RagEvalReport { queries: number; scores: ModeScore[] }
export interface SessionRow { id: string; project_id: string | null; mode: string; stt_backend: string; llm_model: string; started_at: number; ended_at: number | null }

export interface ZenModel { id: string; name: string; free: boolean }
export interface FreeLlmModel { id: string }
export interface GithubStatus { login: string | null; client_id_set: boolean }
export interface DeviceCode { device_code: string; user_code: string; verification_uri: string; interval: number; expires_in: number }
export interface GhRepo { full_name: string; default_branch: string; private: boolean; description: string | null; pushed_at: string | null; fork: boolean; is_owner: boolean }
export interface GitProgress { repo: string; received: number; total: number }
export interface GitHubAutoProgress { repo: string; phase: "queued" | "cloning" | "indexing" | "done" | "error"; message: string }
