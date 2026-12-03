# AegisDesk

Desktop engineering copilot (Tauri v2 · Rust · React 19). Two modes:

- **Workspace (Mode A):** index a local repo + grading rubric, then plan, audit diffs, export validated `.patch` files, draft PR reviews / emails. Your repo is opened read-only.
- **Live overlay (Mode B):** capture-excluded HUD with live transcription, screen OCR and streamed answers.

Spec: [`prd.md`](prd.md). Engineering rules: [`CLAUDE.md`](CLAUDE.md).

## Platform status

| | Windows 10 2004+ / 11 | macOS |
|---|---|---|
| Workspace | ✅ | 🚧 port in progress |
| Live overlay | ✅ | 🚧 port in progress |

## Build on Windows

Prereqs: Rust (MSVC), VS 2022 Build Tools (C++ workload + Windows SDK), Node 20+, pnpm 9.

```powershell
pnpm install
powershell -ExecutionPolicy Bypass -File scripts/fetch-whisper-sidecar.ps1   # required before any build
pnpm tauri dev      # run
pnpm tauri build    # installers -> src-tauri/target/release/bundle/{msi,nsis}
```

API keys are entered in the app (**Providers & Vault**) and stored only in the OS credential store. Never commit keys.

## Checks

```sh
pnpm typecheck && pnpm test && pnpm build
cd src-tauri && cargo clippy --tests -- -D warnings && cargo test
```
