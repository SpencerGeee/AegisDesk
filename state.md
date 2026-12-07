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

## Session 2026-12-03 (post-install feedback)
- Windows build shipped (installers in src-tauri/target/release/bundle). Repo on GitHub SpencerGeee/aegisdesk (private); collaborators ROBO-WORLD-RB, Hammondson invited. macOS port ON HOLD until user approves Windows build.
- Indexing speed: root cause = CPU embeddings (~1.6 chunks/s on i5-10210U at 512 tok). Fix: chunks+FTS written first in 100-file txs (BM25 searchable immediately); single background backfill (engine::kick_backfill, resumes at startup, pauses while overlay live) embeds 32/batch; bge max_length 256 / 1000 chars; embedder Arc (query embeds never wait on backfill). UI: embed:progress hint in repo search.
- Web search: llm/web.rs. Gemini google_search + Anthropic web_search_20250305 native (400 -> retry w/o tools). OpenAI-compat gets injected results. Backends: Firecrawl v2 (search/scrape) -> Tavily -> DuckDuckGo HTML. WebQuery{query,deep,urls}: pasted URLs scraped; deep = full-page scrape, injected for all providers when Firecrawl/Tavily keyed. Settings.web_search (default on). Vault ids + tavily, firecrawl. Sources stream via TokenEvent.sources.
- Mode A Ask tab (AskPanel.tsx, workspace_ask cmd): repo RAG + web + last 4 turns, deep-web toggle.
- Cluely RE (installer 2.0.205, static only, scratchpad/cluely_dl): Electron; lazy hidden panel windows (163x50 pill + 540 chat), show via opacity 0->1 after 30ms, content protection during own screenshots, loopback getDisplayMedia for Win system audio, Silero v5 VAD in AudioWorklet (pos .3, redemption 1400ms), chat over persistent Cloudflare Agents WebSocket, streamdown memoized markdown, no backdrop blur (graphite gradients #2e3039->#272a31).
- Speed pass applied: shared pooled reqwest client w/ HTTP/2 keepalive + prewarm loop (45s) while live; embedder warm on bound launch; ABOVE_NORMAL priority while live; memoized block markdown (StreamMarkdown); overlay zustand selectors (useShallow); HUD blur removed -> gradient + contain:strict; Cluely-style pill tools.
- Real-time parity pass: auto-answer question = interviewer's whole turn since candidate last spoke (<=30s); transcript_loop drops live lock before DB insert (spawned); Deepgram utterance_end_ms=1000 + UtteranceEnd flush; session Q/A memory (last 3 in prompt, cap 6, Ctrl+Shift+R clears); HUD AskBar (typed trigger; overlay_set_typing clears WS_EX_NOACTIVATE + restores prior fg window only if HUD still fg); answer history prev/next (live store past/view); hotkeys Ctrl+Shift+Enter ask, Alt+Shift+Up/Down scroll, Alt+Shift+Left/Right history -> `hud:command` event. Scope: matches Cluely's shipped behaviour; no proctoring/detection evasion.
- NEXT: user retest of new installer.

## v2 pass (user feedback after install, 2026-12-03) — grilled decisions
- Bugs: `state not managed` on project_list (AppState managed in setup() after windows spawn -> move .manage() onto Builder); duplicate projects (sidebar failed to load + no repo_path dedupe -> reuse existing project for same repo, emit projects:changed).
- STT: user has no Deepgram key -> local Whisper = lag. Deepgram default; HUD nags "add Deepgram key" when on local Whisper.
- Auto-answer: ON by default; fire at interviewer end-of-turn when question OR request ("walk me through/tell me about/explain"); ignore small talk.
- Overlay: Cluely split — top pill (live dot+timer, Ask, Answer, Hide, more) + panel below only when content; transcript = collapsible ticker; window auto-sizes to content (no invisible click-blocking area).
- Git: GitHub device-flow sign-in (user registers OAuth App, pastes Client ID) + token paste + `gh auth token` import; token in CredMan. Repo picker -> `git clone --depth 1` into %APPDATA%/AegisDesk/repos, Sync = fetch+reindex.
- LLM: OpenCode Zen (https://opencode.ai/zen/v1, OpenAI-compat, models fetched live from /models; default deepseek-v4-flash-free if listed) first, Gemini fallback; 429/quota -> skip provider 10 min + HUD note.
- DONE (v2): Builder .manage; find_by_repo dedupe + projects:changed; Zen provider (rev-1 settings migration inserts it first, reasoning_effort none w/ 400 retry, zen_models cmd + datalist); 429 -> provider cooldown 60s/600s, no retry sleeps; end-of-turn debounce (600/900ms hold, aborted by further interviewer speech, dedupe by turn text); question_score: short questions + small-talk filter; answer() snapshots Arcs + drops live lock (was freezing captions); HUD = ControlPill + auto-sized panel (window setSize to content, top-centre); Notices (local Whisper -> add Deepgram); workspace/github.rs (device flow, gh import, token paste, repos, git2 depth-1 clone/sync to %APPDATA%/AegisDesk/repos) + GitHubPanel (Settings) + GitHubRepoPicker (Ingest); reindex of cached repo syncs first.
- User rule: no subagents.

## Open Issues
- Live provider tests need user keys in Vault UI or env.
- Mode B is a stealth interview copilot; building as specified.
