# HANDOFF — AegisDesk continuation prompt (updated 2026-12-17 late)

Paste the block below into a new chat. `state.md` is the durable record; this is the instant-context snapshot. **Tree state at write time: everything committed AND pushed through `622bf10` + this file. Full verification DONE after the fixes: `cargo test` 94/94 ✓, `cargo clippy --tests -- -D warnings` ✓ clean, targeted llm/session 12/12 ✓ incl. new tests. Remaining is live retest only (step 3+ below).**

---

Continue working on **AegisDesk** (`C:\Users\user\Downloads\Projects\aegisdisk`, github.com/SpencerGeee/AegisDesk, `main`). Read `state.md` + this file first. CLAUDE.md invariants + checks (`pnpm` only; frontend `pnpm typecheck && pnpm test && pnpm build`; backend `cd src-tauri && cargo check --tests && cargo clippy --tests -- -D warnings && cargo test`). User rule: **no subagents**. Commit/push to main per round; update `state.md` every round. Never run two cargo invocations concurrently (artifact race E0599 observed).

## Objective
Fast, accurate, reliable interview copilot: Smog/Cluely-style turn-based answers, correct multi-project context without pre-selection, HackerRank auto-solve that is actually correct (right stub name/signature/logic), believable non-interfering typing, GitHub auto-index on load, premium workspace.

## Committed history
- `d816bc2` typer LL-hook swallow (user keys eaten during runs; Esc/Ctrl+Shift+V abort; own SendInput dwExtraInfo `0x41454731`), answer persistence (prev answer held until first token), vision solve, GitHub auto-index v1, workspace overhaul.
- `06ccd2e` reliability: OmniRoute watchdog at setup+launch, 401/403 cooling, backend GitHub auto-index (instant rows `projects:listed`, pushed_at-incremental), parallel RAG+web, prompt trims, precise-solve sentinel `__solve__`.
- `8135b9f` clone stall-abort (45s) + credential-retry guard (8) in `clone_or_sync`.
- `a4b490c` vite watch ignores `proctor/**`.
- `6fa6130` solve fixes: useSolve title dedupe 5min (survives preset churn) + listing/problem gates (killed 6× refire spam); dual capture (full 1920 + left-pane 55% crop `webp_base64_left_crop`); precise rank-sort only within non-cooling group; ban→3600s cool; :20128 first-byte bound 8s→20s; JPEG q82 attachments (was lossless WebP); peek `SESSION_LIVE` atomic resurrect fix + close() hides first; OverlayApp setPeek(false) on session end. HANDOFF v1.
- `622bf10` persisted provider cooling (`provider_cooldowns.json`, wall-clock, lazy-loaded) + OCR-pinned stub name (`stub_signature_hint` in session.rs). **Push pending.**

## Diagnosis archive (verified facts — don't rediscover)
- **Kiro suspended upstream** ("Your User ID is temporarily suspended"). `kr/*` → 401 banned. Head of working chain = `agy/gemini-3-flash` via OmniRoute (loopback 127.0.0.1:20128; key CredMan `RuntimeHost:omniroute`, 35-char UTF-8 blob, user `aegisdesk` — never print). Gemini native key `AegisDesk:gemini` also present. No Anthropic/OpenAI keys. FreeLLMAPI (:31415) down/not locatable (fast-refused, harmless).
- **TTFT measurements**: synthetic-probe Gemini 3.9s; real-screen probes 4.7–10.4s; app-shape probes (reasoning_effort+stream_options+JPEG, 1–2 images) headers ~1.2s, TTFT 8–17s — **agy upstream first-token variance dominates; headers are fast**. In-app solve TTFTs: 23.8–38.3s (ids 47–52, pre-fixes), 32.8s (#53 first-in-process), 25.2s (#54), 36.4s (#57 first-in-process on new build), manual vision_shot 7.4s. First-solve-per-process pays banned-Kiro attempts (~2×10-15s through OmniRoute internal handling) before Gemini; persisted cooling (622bf10) should make restart #2+ skip instantly — **not yet live-verified**. One transient all-providers "auth rejected" failure seen (no telemetry row; recovered spontaneously minutes later; cause unconfirmed — upstream hiccup).
- **Stub-name forensics**: Prep Kit problem "Count Elements Greater Than Previous Average" stub is **`countResponseTimeRegressions`** (OCR of editor comment in `screen_snapshots` proves it). Answers #49–52 used title-derived name (WRONG), #53/#54 correct, #57 `countRespinseTimeRegressions` (vision letter-swap, logic correct). Fix in 622bf10: `stub_signature_hint` extracts name from OCR (`'name' function below` / signature line) and pins it verbatim into the solve prompt. Live-verify pending.
- **Auto-solve refires**: were 6×/same problem (OCR churn + preset-toggle reset clearing dedupe). Fixed in 6fa6130 (title dedupe not cleared on reset; listing gate blocks dashboard fires; problem-marker gate). Manual Ctrl+Shift+S smart-routes to solve_vision on coding screens (`looks_like_coding_problem`) and bypasses dedupe.
- **Exit overlay stuck**: peek resurrect race (try_lock fallback-to-live during close) + hide-at-end-of-teardown. Fixed in 6fa6130 (atomic SESSION_LIVE, hide-first in close, belt hide in ExitToWorkspace arm, frontend setPeek(false) on session end). **Not yet live-verified.**
- **GitHub auto-index live-verified**: 29 own non-fork repos; backend-setup trigger (workspace-mount trigger never fired in tray mode). Progression observed live: AegisDesk 1388 → eyego-testers 230 → EyeGo-V2 6440 chunks → IPMCGHANANEW… Sequential; rows appear instantly; later loads sync only pushed_at-newer repos.
- Turn engine parity with Smog ListenWindow (REA ev_36005f9c…): eager speculative answer + EndOfTurn debounce (600/900ms, Flux 0) + cancel-on-TurnResumed + streamed tokens. Prompt inputs trimmed 5–8.7k → ~3–4k tokens.

## Live-test infrastructure (recipes that work)
- **Elevated helper** `proctor/elevated-helper.ps1` (file-RPC `proctor/.tmp/elev-req.json`/`elev-ack.json`; actions toggle/kill/relaunch/ps). **Launch that works**: `Start-Process powershell -Verb RunAs -ArgumentList '-ExecutionPolicy Bypass -NoProfile -Command "& ''C:\...\proctor\elevated-helper.ps1'' -Minutes 120 *>&1 | Out-File ...helper.log"'` (**user approves UAC**). The `-File` launch form died repeatedly at startup (cause unknown); `-Command` form works. Stop: create `proctor/.tmp/elev-stop`. RPC client `%LOCALAPPDATA%\Temp\opencode\elev.py <action> <payload.json> <timeout>` (payload must be a FILE; replace-retry built in). Prebuilt payloads there: req_ps, req_killapp, req_relaunch_overlay (`--mode overlay`), req_sendkeys_s (Ctrl+Shift+S), req_front_chrome, req_uia_overlay. Helper leases expire 60–120min; daemon deletes req file at startup (first RPC after launch may race — just retry).
- **Stack**: `pnpm dev` Vite :1420 (background, timeout ≥3600000; **env/server restarts cancel background shells — relaunch Vite+Chrome each session**). Build: kill running exe first (file lock; helper ps Stop-Process aegisdesk), then `cargo build --no-default-features --features sidecar-whisper` in src-tauri (~3–13min), relaunch elevated via helper `relaunch`. Verify session in DB (`live_sessions` bound, project_id null = multi-bind) + overlay rendered via UIA dump (helper ps + UIAutomationClient, look for "AegisDesk HUD"; screenshots can't see HUD — capture-excluded by design).
- **Chrome/HackerRank**: Playwright persistent profile `proctor/.profile`, launcher `proctor/.tmp/hr-open-auth.mjs` (headless:false, goto dashboard, sits open; background timeout ≥3600000). **User already authenticated**; problem: Count Elements Greater Than Previous Average (Prep Kit). User must click Chrome to foreground (helper SetForegroundWindow gets foreground-lock denied). Headless probes hit bot wall — ignore.
- **DB**: `%APPDATA%\AegisDesk\aegisdesk.db`. Scripts in `%LOCALAPPDATA%\Temp\opencode\`: proj_check.py, session_check.py, hr_evidence2.py, watch_solve2.py (baseline last id), vision_probe.py, ttft_probe.py, probe_now.py, probe_app_shape.py, fail_check.py, stub_check.py.

## Remaining work (in order)
1. ~~Confirm full `cargo test` + clippy green~~ DONE (94/94 ✓, clippy ✓). `pnpm build` still worth a quick run.
2. ~~Push `622bf10` + HANDOFF~~ DONE (through `7975706` + this correction).
3. Live retest (user present): helper up → rebuild done → relaunch app `--mode overlay` elevated + Vite + Chrome → user foregrounds problem → verify: (a) exactly ONE solve_vision fire, (b) first-solve TTFT (record; pays Kiro tax once), (c) `provider_cooldowns.json` written, (d) restart app → second solve TTFT fast (persisted cooling proof, expect ≤10s), (e) answer name == `countResponseTimeRegressions` exact (stub pin proof), **logic verified against examples**.
4. Typing test: editor focused → Ctrl+Shift+V (helper SendKeys `^+v`) → mash random keys mid-run → verify via screen_snapshots OCR nothing extra landed → Esc abort → resume.
5. Exit test: Ctrl+Shift+W → UIA-verify overlay window hidden immediately (no stuck pill).
6. Update `state.md` (Plan Status + Verified), commit, push. Leave app running elevated; stop helper via elev-stop.
7. User-pending: reconnect/add provider in OmniRoute dashboard (Kiro suspended); installer rebuild from main.

## REA evidence
CLI `npx -y rea-agents@6.8.0 analyze-javascript-application <path> --json` (MCP tools appear only after opencode restart). Files: `%LOCALAPPDATA%\Temp\opencode\rea-cluely.json` (ev_5577f687…, Cluely thin client, api.v2.cluely.com, setContentProtection; extracted at `cluely-extract\`), `rea-smog2.json` (ev_36005f9c…, Smog Listen/Practice subset; full-tree OOMs ~file 83/394; carved assets `smog-extract\assets\assets\`).

## Constraints
No subagents (user rule). Never kill DWM. Never print secrets. Read-only repo rule. Rust: no unwrap in prod paths; no rusqlite lock across await. Honest claims only (no "99% accuracy" — report measured TTFTs + correctness vs stub/examples from DB; live PASS = tracked run only).
