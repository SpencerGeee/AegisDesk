# state.md — AegisDesk

## Current Goal
No task in flight. `main` @ b12ed5b has v2 pass + stealth hardening (PR #1) + capture hook (PR #2).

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

## Plan Status
- Done: full PRD build, premium design pass, v2 pass (Builder .manage, project dedupe, Zen, end-of-turn auto-answer, ControlPill HUD, GitHub device flow + clone), stealth hardening, capture hook.
- Verified 2026-12-07: `cargo check --tests`, `cargo clippy -D warnings`, `cargo test` (37) green.
- NEXT: user retest of installer built from current `main`.

## Evidence
- Repo: github.com/SpencerGeee/aegisdesk (private). PRs merged with merge commits.
- No CI configured on GitHub — checks are local only.
- `gh` API sometimes times out on this network; git push over https still works -> retry.

## Open Issues
- No GitHub CI; merges rely on local checks.
- Branches `stealth/hardening`, `stealth/capture-hook` merged; safe to delete when user wants.
