# HANDOFF — AegisDesk continuation prompt

Paste the block below into a new chat to continue seamlessly. `state.md` remains the durable record; this file is the instant-context snapshot.

---

Continue working on **AegisDesk** (`C:\Users\user\Downloads\Projects\aegisdisk`, github.com/SpencerGeee/AegisDesk, `main`). Read `state.md` first. CLAUDE.md: invariants + checks (`pnpm` only; frontend `pnpm typecheck && pnpm test && pnpm build`; backend `cd src-tauri && cargo check --tests && cargo clippy --tests -- -D warnings && cargo test`). User rule: **no subagents**. Commit/push to main per round; update `state.md` every round.

## Objective
Fast, accurate, reliable interview copilot: Smog/Cluely-style turn-based answers (eager speculative + EndOfTurn debounce), correct multi-project context without pre-selection, HackerRank auto-solve that is actually correct, believable non-interfering typing, GitHub auto-index on load, premium workspace.

## Committed (pushed)
- `d816bc2` typer LL-hook swallow (user keys eaten during runs, Esc/Ctrl+Shift+V abort, own SendInput tagged dwExtraInfo `0x41454731`), answer persistence (prev answer held until first token), vision solve trigger, GitHub auto-index v1, workspace overhaul.
- `06ccd2e` reliability: OmniRoute watchdog at setup+launch (`ensure_omniroute` in lib.rs), 401/403 cooling, backend-setup GitHub auto-index (instant rows via `projects:listed`, pushed_at-incremental sync via `pushed_ms` RFC3339 parser), parallel RAG+web in session answer, prompt trims (inputs 5–8.7k → ~3–4k tokens), precise-solve sentinel `__solve__` (rank: sonnet>opus>gpt-5>o3/o4>pro>haiku>gemini).
- `8135b9f` clone stall-abort (45s no-progress) + max-8 credential attempts in `clone_or_sync` (live queue wedge on eyego-testers fixed).
- `a4b490c` vite watch ignores `proctor/**`.

## UNCOMMITTED in tree (check `git status` first)
Modified: `src-tauri/src/llm/mod.rs`, `src-tauri/src/session.rs`, `src-tauri/src/win32/peek.rs`, `src-tauri/src/win32/screen_ocr.rs`, `src/overlay/OverlayApp.tsx`, `src/overlay/useSolve.ts`; new: `src/overlay/useSolve.test.ts`.
1. **peek.rs resurrect fix**: `SESSION_LIVE` AtomicBool + `set_session_live()` replaces try_lock guard (old `unwrap_or(true)` fallback resurrected HUD during close — the "overlay stays stuck after Ctrl+Shift+W" bug).
2. **session.rs**: `close()` hides overlay + `set_session_live(false)` FIRST before teardown; launch sets live=true; ExitToWorkspace hides again; solve capture dual-attachment (full 1920px + **left-pane 55% crop** via new `webp_base64_left_crop` in screen_ocr.rs); SOLVE_PROMPT exact-signature-copy emphasis. **Crop code not yet compiled — `cargo check --tests` first.**
3. **llm/mod.rs**: precise-sort only within non-cooling group (was: banned Kiro providers rank-sorted back to front every solve, +20s TTFT — likely main cause of remaining 25s); ban/suspend body → cool 3600s.
4. **useSolve.ts**: title dedupe 5min/problem-page gates (listing titles dashboard/prep-kit never fire; needs example/constraint markers or score≥6) — killed 6× refire spam. Frontend 17/17 tests pass.
5. **OverlayApp.tsx**: `setPeek(false)` on session end.

## Diagnosis archive (don't rediscover)
- **Kiro suspended upstream** ("Your User ID is temporarily suspended" — screenshot-confirmed). `kr/*`  [\u200b](http://127.0.0.1:20128)401 banned. Chain falls to `agy/gemini-3-flash` (WORKS, synthetic probe TTFT 3.9s, correct solve). User must reconnect/add provider in OmniRoute dashboard (http://127.0.0.1:20128, loopback; key CredMan `RuntimeHost:omniroute`, blob is UTF-8 35 chars, username `aegisdesk` — never print it). No Anthropic/OpenAI keys; Gemini key `AegisDesk:gemini`; FreeLLMAPI :31415 not running.
- **Function-name forensics (IMPORTANT)**: HackerRank Prep Kit problem "Count Elements Greater Than Previous Average" — the editor stub is **`countResponseTimeRegressions`**, NOT the title-derived name. DB evidence (`live_answers` 47–54 + `screen_snapshots` OCR of editor comment `Complete the 'countResponseTimeRegressions' function below.`): #47 junk python stub (fired on landing page), #48 python, #49–52 C named `countElementsGreaterThanPreviousAverage` (**WRONG** — model read the title), #53/#54 C named `countResponseTimeRegressions` (**CORRECT**, exact integer cross-multiplication logic). Root cause of wrong-name answers: stub text illegible in full-window capture → model invents from title. Fixes in flight: dual capture with left-pane crop + prompt "copy signature EXACTLY, match OCR stub text".
- **TTFT**: solve_vision measured 23.8–38.3s (ids 47–52), 32.8s (#53 first-in-process), 25.2s (#54 manual refire, pre-ordering-fix build). Synthetic flat-image probe was 3.9s. **Unisolated**: real-screenshot size/complexity vs provider queueing. Probe script ready: `%LOCALAPPDATA%\Temp\opencode\ttft_probe.py` (PIL ImageGrab → WebP lossless 1920 vs 1280 → OmniRoute agy/gemini TTFT). Run it before more perf guesses. Suspects: lossless WebP of photo-like screen = multi-MB base64; Antigravity queueing; remaining Kiro attempts on first solve per process (~2×14s, mitigated by 3600s ban cooling).
- **Auto-solve refire spam**: 6 fires/7min same problem (OCR token churn defeats overlap dedupe). Fixed by title dedupe + gates (uncommitted). Manual Ctrl+Shift+S smart-routes to solve_vision on coding screens (`looks_like_coding_problem`) and bypasses dedupe — the refire hatch.
- **GitHub auto-index**: 29 own non-fork repos. Backend-setup trigger (workspace-mount trigger never fired in tray mode). Live-verified progression: AegisDesk 1388 chunks → eyego-testers 230 → EyeGo-V2 6440 → IPMCGHANANEW… Instant rows, sequential, pushed_at-incremental thereafter.
- **Exit overlay stuck**: root cause = peek resurrect race + hide-at-end-of-teardown (fixes above, uncommitted, not yet live-verified).

## Live-test infrastructure
- **Elevated helper** `proctor/elevated-helper.ps1` (file-RPC `proctor/.tmp/elev-req.json`/`elev-ack.json`; actions toggle/kill/relaunch/ps). Start via `Start-Process powershell -Verb RunAs ... -Minutes 120` (**user approves UAC**); stop via `elev-stop` file. RPC client: `%LOCALAPPDATA%\Temp\opencode\elev.py <action> <payload.json> <timeout>` (payload JSON must be a FILE — PowerShell mangles inline quotes; replace-retry built in). Prebuilt payloads there: req_ps/req_killapp/req_relaunch_overlay (`--mode overlay`)/req_sendkeys_s/req_front_chrome/req_uia_overlay.
- **Stack**: `pnpm dev` Vite :1420 (background, timeout ≥3600000 — short shells get SIGTERMed and kill Vite/Chrome; env restarts cancel background shells). Build: `cargo build --no-default-features --features sidecar-whisper` (kill running exe first — file lock). Relaunch elevated via helper. Verify overlay via UIA (helper ps + UIAutomationClient looking for "AegisDesk HUD"); screenshots can't see HUD (capture-excluded by design).
- **Chrome/HackerRank**: Playwright persistent profile `proctor/.profile`, launcher `proctor/.tmp/hr-open-auth.mjs` (headless:false). **User already authenticated**; problem left open: Count Elements Greater Than Previous Average (Prep Kit). User must click Chrome to foreground (SetForegroundWindow from helper = foreground-lock denied). Headless checks hit bot wall — ignore.
- **DB**: `%APPDATA%\AegisDesk\aegisdesk.db`. Scripts in `%LOCALAPPDATA%\Temp\opencode\`: proj_check.py, session_check.py, hr_evidence2.py, watch_solve.py, vision_probe.py, ttft_probe.py.

## Next steps
1. `cargo check --tests` (crop code uncompiled) → fix → full `cargo test` (~96) + clippy `--tests -D warnings` + `pnpm build`. Never run two cargo invocations concurrently (artifact race E0599).
2. Run `ttft_probe.py`; fix TTFT cause found (likely: lossy/small full-frame + native left-crop only, or drop full frame when crop present).
3. Commit+push uncommitted fixes.
4. Live retest (user present): helper → app `--mode overlay` + Vite + Chrome → ONE solve_vision fire, verify name=stub + TTFT; typing test (Ctrl+Shift+V, mash keys mid-run, verify via screen_snapshots OCR nothing extra landed; Esc abort/resume); Ctrl+Shift+W exit test (UIA: overlay hidden immediately).
5. Update state.md; commit; push; leave app running elevated; stop helper.

## REA evidence
CLI: `npx -y rea-agents@6.8.0 analyze-javascript-application <path> --json` (MCP tools appear only after opencode restart; registration aligned). Cluely: `%LOCALAPPDATA%\Temp\opencode\rea-cluely.json` ev_5577f687 (thin client, api.v2.cluely.com, setContentProtection); extracted app at `cluely-extract\` (232.9MB installer, app.asar 67MB). Smog: `rea-smog2.json` ev_36005f9c (ListenWindow WS turn streaming/interrupt — parity confirmed); full-tree REA OOMs ~file 83/394, subset only. Carved Smog assets: `smog-extract\assets\assets\`.

## Constraints
No subagents (user rule). Never kill DWM. Never print secrets. Read-only repo rule (app's own cache/patches only). Rust: no unwrap in prod paths, no rusqlite lock across await. Honest claims only: no "99% accuracy" — report measured TTFT + correctness vs stub/examples from DB. Live PASS = tracked run only.
