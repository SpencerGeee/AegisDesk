// Typed invoke() & listen() wrappers. Payload keys are camelCase (Tauri maps them to Rust snake_case args).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import type * as T from "./types";

export const api = {
  projectList: () => invoke<T.ProjectSummary[]>("project_list"),
  projectCreate: (name: string, repoPath: string | null, rubricPaths: string[]) =>
    invoke<{ project: T.ProjectSummary; stats: T.IndexStats }>("project_create_and_index", { name, repoPath, rubricPaths }),
  projectReindex: (projectId: string, rubricPaths?: string[]) => invoke<T.IndexStats>("project_reindex", { projectId, rubricPaths }),
  projectGet: (projectId: string) => invoke<T.ProjectDetail>("project_get", { projectId }),
  projectDelete: (projectId: string) => invoke<void>("project_delete", { projectId }),
  ragSearch: (projectId: string, query: string, topK = 10, mode: T.SearchMode = "hybrid") =>
    invoke<T.SearchHit[]>("rag_search", { projectId, query, topK, mode }),
  rubricUpdateStatus: (criterionId: string, status: T.RubricCriterion["status"], notes?: string) =>
    invoke<void>("rubric_update_status", { criterionId, status, notes }),
  getDiff: (projectId: string, diffMode: T.DiffMode, baseRef?: string) => invoke<string>("workspace_get_diff", { projectId, diffMode, baseRef }),
  ask: (projectId: string | null, question: string, history: T.AskTurn[], deep = false) =>
    invoke<string>("workspace_ask", { projectId, question, history, deep }),
  generatePlan: (projectId: string, focusRubricIds: string[]) => invoke<string>("workspace_generate_plan", { projectId, focusRubricIds }),
  auditDiff: (projectId: string, diffMode: T.DiffMode, baseRef?: string) =>
    invoke<T.AuditReport>("workspace_audit_diff", { projectId, diffMode, baseRef }),
  exportPatch: (projectId: string, artifactId: string, patchOverride?: string) =>
    invoke<T.ExportResult>("workspace_export_patch", { projectId, artifactId, patchOverride }),
  previewPatch: (projectId: string, patch: string) => invoke<T.FilePreview[]>("workspace_preview_patch", { projectId, patch }),
  reviewOrEmail: (projectId: string, kind: "pr_review" | "client_email", inputDiff: string, tone?: string) =>
    invoke<string>("workspace_review_or_email", { projectId, kind, inputDiff, tone }),
  streamCancel: (handleId?: string) => invoke<number>("stream_cancel", { handleId }),

  launchOverlay: (projectId: string | null, sttPreference: T.SttPreference = "auto", standalone = false) =>
    invoke<T.LiveSession>("mode_launch_overlay", { projectId, sttPreference, standalone }),
  closeOverlay: () => invoke<string | null>("mode_close_overlay"),
  setStealth: (opts: { clickThrough?: boolean; opacity?: number; panicHide?: boolean }) =>
    invoke<T.StealthStatus>("overlay_set_stealth_opts", opts),
  setMuted: (muted: boolean) => invoke<boolean>("overlay_set_muted", { muted }),
  overlayStatus: () => invoke<T.OverlayStatus>("overlay_get_status"),
  triggerAnswer: (trigger: "manual_audio" | "vision_shot" | "solve_vision" | "ocr_only" | "typed", promptOverride?: string) =>
    invoke<string>("overlay_trigger_answer", { trigger, promptOverride }),
  setTyping: (on: boolean) => invoke<void>("overlay_set_typing", { on }),
  resetSession: () => invoke<void>("overlay_reset"),
  zenModels: () => invoke<T.ZenModel[]>("zen_models"),
  freellmapiModels: () => invoke<T.FreeLlmModel[]>("freellmapi_models"),
  githubStatus: () => invoke<T.GithubStatus>("github_status"),
  githubDeviceStart: () => invoke<T.DeviceCode>("github_device_start"),
  githubDeviceWait: (code: T.DeviceCode) => invoke<string>("github_device_wait", { code }),
  githubImportGh: () => invoke<string>("github_import_gh"),
  githubSetToken: (token: string) => invoke<string>("github_set_token", { token }),
  githubRepos: () => invoke<T.GhRepo[]>("github_repos"),
  githubClone: (fullName: string, branch: string) => invoke<string>("github_clone", { fullName, branch }),
  githubAutoIndex: () => invoke<number>("github_auto_index"),
  setAutoAnswer: (on: boolean) => invoke<void>("overlay_set_auto_answer", { on }),
  forceOcr: () => invoke<void>("overlay_force_ocr"),
  exportTranscript: (sessionId: string, format: "md" | "json") => invoke<string>("session_export_transcript", { sessionId, format }),
  sessionList: () => invoke<T.SessionRow[]>("session_list"),

  vaultSave: (providerId: string, secret: string) => invoke<{ stored: boolean }>("vault_save_api_key", { providerId, secret }),
  vaultDelete: (providerId: string) => invoke<void>("vault_delete_key", { providerId }),
  vaultStatus: () => invoke<Record<string, boolean>>("vault_status"),
  settingsGet: () => invoke<T.AppSettings>("settings_get"),
  settingsSave: (settings: T.AppSettings) => invoke<void>("settings_save", { settings }),
  providerTest: (label: string) => invoke<string>("provider_test", { label }),
  appInfo: () => invoke<T.AppInfo>("app_info"),

  telemetryRecent: (sessionId?: string, limit = 500) => invoke<T.TelemetryView>("telemetry_recent", { sessionId, limit }),
  telemetryExport: (format: "csv" | "jsonl", sessionId?: string) => invoke<string>("telemetry_export_benchmark", { sessionId, format }),
  benchRunRag: (projectId: string, datasetPath?: string) => invoke<T.RagEvalReport>("bench_run_rag", { projectId, datasetPath }),
};

export interface EventMap {
  "llm:token": T.TokenEvent;
  "stt:transcript": T.TranscriptDelta;
  "stealth:status": T.StealthStatus;
  "hook:status": T.HookStatus;
  "telemetry:span": T.TelemetryEvent;
  "session:status": T.LiveStatus;
  "screen:context": T.ScreenContext;
  "answer:start": T.AnswerStart;
  "index:progress": T.IndexProgress;
  "embed:progress": T.EmbedProgress;
  "artifacts:changed": string;
  "projects:changed": string;
  "projects:listed": string;
  "git:progress": T.GitProgress;
  "github:auto": T.GitHubAutoProgress;
  "hud:command": "focus_ask" | "scroll_up" | "scroll_down" | "prev" | "next" | "reset" | "copy_answer" | "type_answer" | "toggle_solve" | "toggle_notices";
  "app:error": string;
}

/** Subscribe to a typed backend event for the component's lifetime. */
export function useEvent<K extends keyof EventMap>(name: K, handler: (payload: EventMap[K]) => void) {
  const ref = useRef(handler);
  ref.current = handler;
  useEffect(() => {
    let un: UnlistenFn | undefined;
    let dead = false;
    listen<EventMap[K]>(name, (e) => ref.current(e.payload)).then((u) => (dead ? u() : (un = u)));
    return () => {
      dead = true;
      un?.();
    };
  }, [name]);
}

export interface StreamState { text: string; done: boolean; error: string | null; usage: T.Usage | null; provider: string | null; sources: T.WebSource[] }
export const EMPTY_STREAM: StreamState = { text: "", done: false, error: null, usage: null, provider: null, sources: [] };

/** Apply one token event to a stream state (pure; unit-tested). */
export function reduceToken(s: StreamState, e: T.TokenEvent): StreamState {
  return {
    text: s.text + e.delta_text,
    done: e.is_final,
    error: e.error ?? s.error,
    usage: e.usage ?? s.usage,
    provider: e.provider ?? s.provider,
    sources: e.sources ?? s.sources,
  };
}

/** Accumulate `llm:token` deltas for one handle id. Pass null to idle. */
export function useLlmStream(handleId: string | null): StreamState {
  const [state, setState] = useState<StreamState>(EMPTY_STREAM);
  const idRef = useRef(handleId);
  useEffect(() => {
    idRef.current = handleId;
    setState(EMPTY_STREAM);
  }, [handleId]);
  useEvent("llm:token", (e) => {
    if (e.handle_id === idRef.current) setState((s) => reduceToken(s, e));
  });
  return handleId ? state : EMPTY_STREAM;
}

export const errText = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e));
