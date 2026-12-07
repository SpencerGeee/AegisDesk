## 2026-12-07 [saved]
Goal: Finish DeepSeek's capture-hook seqlock fix, merge PRs to main.
Decisions:
- `reset_previous` finishes a stale seqlock cycle before clearing; crash mid-update otherwise leaves seq odd, all DLL reads fail.
- Merge PRs with merge commits (matches #1); local cargo checks are the gate.
Rejected:
- Creating the capture page at startup — 75 MB mapping on workspace-only runs.
Open:
- No GitHub CI configured.
