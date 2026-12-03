# CLAUDE.md — AegisDesk Engineering Contract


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

## Setup
- Toolchain: Rust (MSVC host) + VS 2022 Build Tools (C++ workload + Windows SDK), Node 20+, pnpm 9.
- `powershell -ExecutionPolicy Bypass -File scripts/fetch-whisper-sidecar.ps1` — sidecar binary is REQUIRED before any `cargo`/`tauri` build (externalBin is checked at build time); also fetches ggml + Silero models into `%APPDATA%\AegisDesk\models`.
- Evaluation: `cargo test --release --features bench-harness replay_wer -- --nocapture` with `AEGIS_BENCH_WAV`, `AEGIS_BENCH_REF`, `GROQ_API_KEY`; RAG gold set in `bench/gold_queries.json` (run from the Telemetry tab).

## Layout notes
- `src-tauri/src/session.rs` owns all Mode B runtime; `workspace/engine.rs` owns Mode A orchestration; `state.rs` is the only shared surface.
- Secrets: Credential Manager target `AegisDesk:<provider>`; `<PROVIDER>_API_KEY` env vars are a dev/test fallback only.
