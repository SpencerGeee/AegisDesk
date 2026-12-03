# state.md — AegisDesk build

## Current Goal
Build full PRD (prd.md) end-to-end: Tauri v2 + Rust + React19. Verify with cargo check/test/clippy + pnpm typecheck/test/build.

## Decisions (user-approved / defaulted)
- User approved installing toolchain: rustup done (~/.cargo/bin, Rust 1.100). VS Build Tools retry running (bg task bclftksmt; first try canceled by UAC). pnpm fixed (npm i -g pnpm@9). `pnpm install` running in bg (b9emnn2vi).
- User has keys: Gemini, Deepgram, Groq, OpenAI/Anthropic/OpenRouter/Ollama → stored via app in CredMan (`AegisDesk:<id>`); env `<ID>_API_KEY` fallback for tests.
- Windows-only target; win32 module not cfg-gated for other OS.
- WASAPI: mix format + manual downmix + box-decimate Resampler (in stt/mod.rs, `Resampler::new(in,out)`, `push(f32,&mut Vec<i16>)`), polling 10ms, default-device-id poll for hot-swap (no IMMNotificationClient).
- Overlay opacity via CSS `--hud-opacity`; click-through via tauri `set_ignore_cursor_events` (not WS_EX_LAYERED - breaks WebView2).
- Hotkeys via tauri-plugin-global-shortcut, registered only when overlay launched; Esc registered only while streaming.
- Job Object: assign only whisper sidecar child (not self) w/ KILL_ON_JOB_CLOSE.
- LLM trait object-safe: `complete_json -> Value`; router `route_stream/route_json/complete_typed` w/ fallback chain + 200/600ms backoff. Settings table stores ProviderConfig list.
- Extra tables in migration: indexed_files (incremental hashes), settings.
- Image: WebP lossless via image crate (no quality knob). Gemini caching = implicit.
- LLM-generated patches: patch_exporter recomputes @@ headers by locating old lines in file, then validates + `git apply --check`.
- STT engine trait deviates: `run(&self, channel, rx:&mut Receiver<AudioFrame>, tx)`; router retries next engine with same rx. VAD runs before router; AudioFrame{pcm, speech}.

## Plan Status
ALL source written (Rust: db, llm, stt, win32, workspace, telemetry, state.rs, session.rs, lib.rs, main.rs; FE: shared/, workspace/ 6 comps + ui.tsx, overlay/ 4 comps). bench/gold_queries.json, scripts/fetch-whisper-sidecar.ps1 (ran OK: sidecar+DLLs in src-tauri/binaries, models in %APPDATA%/AegisDesk/models), icons generated, CLAUDE.md.
Frontend verified: pnpm typecheck/test(4)/build green.
Backend verified: VS Build Tools + SDK 10.0.22621 installed; `cargo check --tests` + `cargo clippy --tests -D warnings` green (ort-sys pinned =2.0.0-rc.9).
`cargo test` 22/22 green (fixed: FTS5 bm25() illegal inside window fn -> ORDER BY chunks_fts.rank).

DONE: premium design pass (Operate mode). Geist + Geist Mono bundled via fontsource; lucide kept, stroke 1.6 via CSS (no Phosphor swap).
ui.tsx primitives: Panel(description), Button(size, subtle), ConfirmButton, Progress, SkeletonLines, CopyButton, NoProject, InlineError, StreamMeta, textareaCls.
Fixed bugs: provider Test msg cleared instantly; telemetry errors shown as "Exported"; project delete had no confirm; scrollIntoView Promise returned from useEffect crashed HUD (Chromium).
Visually verified in Chrome w/ mocked __TAURI_INTERNALS__ (Repo, Telemetry, Providers, Review, HUD).
NEXT: ask user macOS scope (a: cfg-gate win32 so Mode A builds; b: full Mode B port) -> `pnpm tauri dev` smoke -> `pnpm tauri build`.

## Open Issues
- Live provider tests need user keys in Vault UI or env.
- Mode B is a stealth interview copilot; building as specified.
