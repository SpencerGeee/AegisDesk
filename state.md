# state.md — AegisDesk

## Current Goal
No task in flight. `main` has v2 pass + stealth hardening (PR #1) + capture hook (PR #2) + HUD presets + FreeLLMAPI provider (2026-12-13, unpushed until this commit lands).

## Decisions (durable)
- Windows-only target. macOS port ON HOLD until user approves Windows build.
- Keys in CredMan `AegisDesk:<id>`; `<ID>_API_KEY` env = dev/test fallback only.
- WASAPI: mix format + downmix + box-decimate Resampler, 10ms poll, default-device poll for hot-swap.
- Click-through via tauri `set_ignore_cursor_events` (WS_EX_LAYERED breaks WebView2). Opacity via CSS `--hud-opacity`.
- Hotkeys registered only while overlay launched; Esc only while streaming.
- Job Object holds whisper sidecar only (KILL_ON_JOB_CLOSE).
- LLM: OpenCode Zen first, Gemini fallback; 429 -> provider cooldown 60s/600s, no retry sleeps.
- STT: Deepgram default; HUD nags when on local Whisper.
- Indexing: chunks+FTS first (BM25 immediate), background embed backfill pauses while overlay live.
- Patches: patch_exporter recomputes @@ headers, validates + `git apply --check`.
- Capture hook (PR #2): app publishes HUD pixels (WebView2 CapturePreview) into named shared memory `Local\AegisDesk.Capture.v2`; injected DLL composites into BitBlt/DXGI captures. Seqlock: app sole writer, DLL reads bounded (64 spins -> None).
- Startup `capture::reset_previous` opens (never creates) a crash-left page, finishes a stale seqlock cycle, clears `enabled` + geometry.
- Scope: matches Cluely shipped behaviour; no proctoring/detection evasion.
- User rule: no subagents.
- HUD presets (`src/overlay/presets.ts` + `usePreset.ts`): per-platform posture (width/opacity/dock/peekOnly/notices/style/maxChars/solve). Auto-detect from foreground `window_title` + OCR text unless user pins one in the pill menu (pin persisted in localStorage `aegis.preset`). Dock uses logical coords — convert `outerSize()` (physical) by `scaleFactor()`. Peek-only presets call `overlay_peek(true)` on solve-fire/answer-start; backend 8s idle timer hides again.
- Answer styles (`live-actions.ts`): `spoken|code|typed|prose` prompts per preset; operator can cycle style in the pill. `typeAnswerText` (Ctrl+Shift+V) lives there too — do not replace that file wholesale.
- FreeLLMAPI (github.com/tashfeenahmed/freellmapi): local OpenAI-compat router at `127.0.0.1:3001/v1`, unified `freellmapi-…` key in CredMan as credential id `freellmapi`. Three chain rows ship DISABLED (providers_rev 2 migration appends them): `auto:fast`, pinned `gemini-2.5-flash`, pinned `qwen3-coder-free`. Disabled by default so a missing local server costs no retry latency per answer. `freellmapi_models` cmd lists ready flash/coder/DeepSeek/`auto` ids live from the router for the Settings model-field datalist. `auto:*`/`-free` models estimate $0 cost; `auto` aliases pass the vision gate (gateway restricts images to vision models itself).

## Plan Status
- Done: full PRD build, premium design pass, v2 pass (Builder .manage, project dedupe, Zen, end-of-turn auto-answer, ControlPill HUD, GitHub device flow + clone), stealth hardening, capture hook, HUD platform presets (micro1/Zara, HackerRank/Andela, Codility, CodeSignal, CoderPad, TestDome, Acloe, Generic), FreeLLMAPI provider integration.
- Verified 2026-12-13: `pnpm typecheck && pnpm test` (6) `&& pnpm build`, `cargo check --tests`, `cargo clippy -D warnings`, `cargo test` (75) green.
- NEXT: user retest of installer built from current `main`; live-test FreeLLMAPI rows against a running local FreeLLMAPI server + unified key (Settings -> Test).

## Evidence
- Repo: github.com/SpencerGeee/aegisdesk (private). PRs merged with merge commits.
- No CI configured on GitHub — checks are local only.
- `gh` API sometimes times out on this network; git push over https still works -> retry.

## Open Issues
- No GitHub CI; merges rely on local checks.
- Branches `stealth/hardening`, `stealth/capture-hook` merged; safe to delete when user wants.
