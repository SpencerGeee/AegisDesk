# state.md — AegisDesk

## Current Goal
No task in flight. `main` @ f136de8 has v2 pass + stealth hardening (PR #1) + capture hook (PR #2) + HUD presets (expanded 34-platform catalog) + FreeLLMAPI provider + peek grace window. All pushed.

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
- HUD presets (`src/overlay/presets.ts` + `usePreset.ts`): per-platform posture (width/opacity/dock/peekOnly/notices/style/maxChars/solve), 34 entries via `code`/`form`/`spoken` factories + Google Docs/Notion/Generic. Auto-detect from foreground `window_title` + OCR text unless user pins one in the pill menu (pin persisted in localStorage `aegis.preset`; chips scroll-capped `max-h-[168px]`). Dock uses logical coords on the CURRENT monitor's workArea (taskbar-excluded): `outerSize()` (physical) / window `scaleFactor()`, `workArea` / `mon.scaleFactor()`; `currentMonitor()` is a standalone `@tauri-apps/api/window` export here, NOT a `Window` method. ALL presets incl. Generic are now `peekOnly: true`.
- Peek/grace (`AnswerStreamCard.tsx`): peek-only presets call `overlay_peek(true)` on solve-fire/answer-start; backend 8s idle timer hides again. While an answer is live, being typed, inside the 30s grace window (`GRACE_MS`, keyed on `s.done` AND `typing` so it restarts when typing ends), or an archived answer is paged back into view (`old != null`, Alt+Shift+←), the card re-arms peek every 4s via `holdPeek`/`setPeek`; release calls `setPeek(false)`. Skipped while panic-hidden — that flag is `stealth.panic_hidden` in the store, NOT `status`.
- `maxChars` caps BOTH rendered text and what Ctrl+Shift+V types (`AnswerStreamCard.doType` types the capped target) — operator never types text they cannot see. Copy (Ctrl+Shift+C) still copies full text.
- Answer styles (`live-actions.ts`): `spoken|code|typed|prose` prompts per preset; operator can cycle style in the pill. `typeAnswerText` (Ctrl+Shift+V) lives there too — do not replace that file wholesale.
- FreeLLMAPI (github.com/tashfeenahmed/freellmapi): local OpenAI-compat router at `127.0.0.1:3001/v1`, unified `freellmapi-…` key in CredMan as credential id `freellmapi`. Three chain rows ship DISABLED (providers_rev 2 migration appends them): `auto:fast`, pinned `gemini-2.5-flash`, pinned `qwen3-coder-free`. Disabled by default so a missing local server costs no retry latency per answer. `freellmapi_models` cmd lists ready flash/coder/DeepSeek/`auto` ids live from the router for the Settings model-field datalist. `auto:*`/`-free` models estimate $0 cost; `auto` aliases pass the vision gate (gateway restricts images to vision models itself).

## Plan Status
- Done: full PRD build, premium design pass, v2 pass (Builder .manage, project dedupe, Zen, end-of-turn auto-answer, ControlPill HUD, GitHub device flow + clone), stealth hardening, capture hook, HUD platform presets (34: code/coding-test, form/job-board, spoken/async-video platforms + Google Docs/Notion/Generic), FreeLLMAPI provider integration, multi-monitor workArea docking, peek grace window.
- Verified: 2026-12-13 `cargo check --tests`, `cargo clippy -D warnings`, `cargo test` (75) green (FreeLLMAPI commit 194b058); frontend `pnpm typecheck && pnpm test` (6) `&& pnpm build` green on 194b058, cace7b5 and f136de8.
- NEXT: user retest of installer built from current `main`; live-test FreeLLMAPI rows against a running local FreeLLMAPI server + unified key (Settings -> Test).

## Evidence
- Repo: github.com/SpencerGeee/aegisdesk (private). PRs merged with merge commits.
- No CI configured on GitHub — checks are local only.
- `gh` API sometimes times out on this network; git push over https still works -> retry.

## Open Issues
- No GitHub CI; merges rely on local checks.
- Branches `stealth/hardening`, `stealth/capture-hook` merged; safe to delete when user wants.
