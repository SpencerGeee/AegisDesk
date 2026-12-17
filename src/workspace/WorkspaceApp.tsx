import { AnimatePresence, motion } from "framer-motion";
import { Activity, AlertTriangle, CheckCircle2, ClipboardList, FolderGit2, Github, KeyRound, Loader2, Lock, MessageSquareText, MessagesSquare, Radio, ShieldCheck, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, errText, useEvent } from "../shared/ipc";
import { useWorkspace } from "../shared/stores/workspace";
import type { GhRepo, GitHubAutoProgress } from "../shared/types";
import ArchitecturePlanner from "./components/ArchitecturePlanner";
import AskPanel from "./components/AskPanel";
import { cachedRepo } from "./components/GitHubRepoPicker";
import HardeningDiffAuditor from "./components/HardeningDiffAuditor";
import ProviderSettingsVault from "./components/ProviderSettingsVault";
import RepoRubricIngest from "./components/RepoRubricIngest";
import ReviewAndCommsStudio from "./components/ReviewAndCommsStudio";
import TelemetryBenchmarkPanel from "./components/TelemetryBenchmarkPanel";
import { Button, spring } from "./components/ui";

const TABS = [
  { id: "ingest", label: "Repo & Rubric", icon: FolderGit2, el: RepoRubricIngest },
  { id: "ask", label: "Ask", icon: MessageSquareText, el: AskPanel },
  { id: "plan", label: "Planner", icon: ClipboardList, el: ArchitecturePlanner },
  { id: "audit", label: "Hardening & Patches", icon: ShieldCheck, el: HardeningDiffAuditor },
  { id: "comms", label: "Review & Comms", icon: MessagesSquare, el: ReviewAndCommsStudio },
  { id: "telemetry", label: "Telemetry & Bench", icon: Activity, el: TelemetryBenchmarkPanel },
  { id: "settings", label: "Providers & Vault", icon: KeyRound, el: ProviderSettingsVault },
] as const;

type Phase = GitHubAutoProgress["phase"];

export default function WorkspaceApp() {
  const { projects, selectedId, select, loadProjects, refreshDetail, setProgress, error, setError, detail } = useWorkspace();
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("ingest");
  const [launching, setLaunching] = useState(false);
  const [ghLogin, setGhLogin] = useState<string | null>(null);
  const [ghRepos, setGhRepos] = useState<GhRepo[]>([]);
  const [ghPhases, setGhPhases] = useState<Record<string, Phase>>({});
  const [ghBusy, setGhBusy] = useState<string | null>(null);

  useEffect(() => {
    void loadProjects();
    // GitHub account repos for the sidebar + kick the background auto-index
    // queue (own non-fork repos; no-op when signed out or already running).
    api.githubStatus().then((s) => {
      setGhLogin(s.login);
      if (s.login) {
        api.githubRepos().then(setGhRepos, () => {});
        void api.githubAutoIndex().catch(() => {});
      }
    }, () => {});
  }, [loadProjects]);

  useEvent("index:progress", setProgress);
  useEvent("artifacts:changed", (pid) => pid === selectedId && void refreshDetail());
  useEvent("app:error", setError);
  // Auto-index queueing/completing repos must not yank the user's selection:
  // refresh the list, but only auto-select when the change is NOT part of the
  // background github:auto flow (manual create/reindex still select).
  const ghPhasesRef = useRef(ghPhases);
  ghPhasesRef.current = ghPhases;
  useEvent("projects:listed", () => {
    void loadProjects();
  });
  useEvent("projects:changed", (pid) => {
    void loadProjects().then(() => {
      const proj = useWorkspace.getState().projects.find((p) => p.id === pid);
      const repo = proj ? cachedRepo(proj.repo_path) : null;
      const phase = repo ? ghPhasesRef.current[repo] : undefined;
      if (phase === "queued" || phase === "cloning" || phase === "indexing") return;
      void select(pid);
    });
  });
  useEvent("github:auto", (p) => {
    setGhPhases((m) => ({ ...m, [p.repo]: p.phase }));
    if (p.phase === "done" || p.phase === "queued") void loadProjects();
  });

  const launch = async (projectId: string | null, standalone = false) => {
    setLaunching(true);
    try {
      await api.launchOverlay(projectId, "auto", standalone);
    } catch (e) {
      setError(errText(e));
    } finally {
      setLaunching(false);
    }
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "l" && selectedId) {
        e.preventDefault();
        void launch(selectedId);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selectedId]);

  // GitHub repo → indexed project (via the AegisDesk clone cache path).
  const projectByRepo = (fullName: string) => projects.find((p) => cachedRepo(p.repo_path) === fullName);
  const indexRepo = async (r: GhRepo) => {
    setGhBusy(r.full_name);
    setGhPhases((m) => ({ ...m, [r.full_name]: "cloning" }));
    try {
      const path = await api.githubClone(r.full_name, r.default_branch);
      setGhPhases((m) => ({ ...m, [r.full_name]: "indexing" }));
      await api.projectCreate(r.full_name.split("/")[1] ?? r.full_name, path, []);
      setGhPhases((m) => ({ ...m, [r.full_name]: "done" }));
      await loadProjects();
    } catch (e) {
      setGhPhases((m) => ({ ...m, [r.full_name]: "error" }));
      setError(errText(e));
    } finally {
      setGhBusy(null);
    }
  };

  const Active = TABS.find((t) => t.id === tab)?.el ?? RepoRubricIngest;
  const current = TABS.find((t) => t.id === tab);
  const ghIndexed = ghRepos.filter((r) => projectByRepo(r.full_name)).length;
  return (
    <div className="flex h-full bg-obsidian text-zinc-100">
      <aside className="glass-strong flex w-[264px] shrink-0 flex-col border-r">
        <div className="flex items-center gap-3 px-4 pb-4 pt-5">
          <span className="grid size-9 place-items-center rounded-[11px] bg-gradient-to-br from-ai-violet-strong via-smo-primary to-accent text-white shadow-[0_0_22px_-4px_var(--color-ai-violet)]">
            <ShieldCheck size={17} />
          </span>
          <div className="min-w-0 leading-tight">
            <div className="text-[14px] font-semibold tracking-[-0.015em] text-zinc-50">AegisDesk</div>
            <div className="text-[11.5px] text-mute">Preparation workspace</div>
          </div>
          {ghLogin && <span className="ml-auto flex items-center gap-1.5 rounded-full border border-hairline bg-white/[0.03] px-2 py-1 text-[10.5px] text-zinc-300"><Github size={11} className="text-ok" />{ghLogin}</span>}
        </div>
        <nav className="flex flex-col gap-0.5 px-2.5" aria-label="Workspace sections">
          {TABS.map((t) => {
            const on = tab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setTab(t.id)}
                aria-current={on ? "page" : undefined}
                className={`relative flex h-9 items-center gap-2.5 rounded-[11px] px-3 text-left text-[13px] transition-colors duration-150 ${on ? "text-zinc-50" : "text-zinc-400 hover:bg-white/[0.04] hover:text-zinc-100"}`}
              >
                {on && <motion.span layoutId="nav-active" transition={spring} className="absolute inset-0 rounded-[11px] bg-white/[0.07] ring-1 ring-inset ring-white/10" />}
                <span className={`relative grid size-6 place-items-center rounded-[7px] ${on ? "bg-accent/15 text-accent" : "text-mute"}`}><t.icon size={14} /></span>
                <span className="relative font-medium">{t.label}</span>
              </button>
            );
          })}
        </nav>
        <div className="flex-1 overflow-auto scroll-thin px-2.5 pb-2">
          <div className="mb-1.5 mt-5 flex items-center justify-between px-2 text-[10.5px] font-semibold uppercase tracking-[0.09em] text-zinc-500">
            <span>Indexed projects</span>
            <span className="tnum text-mute">{projects.length}</span>
          </div>
          {projects.length === 0 && (
            <p className="px-3 py-2 text-[12px] leading-relaxed text-mute">
              None yet. Point <span className="text-zinc-300">Repo & Rubric</span> at a local repository, or connect GitHub below.
            </p>
          )}
          {projects.map((p) => {
            const on = selectedId === p.id;
            return (
              <button
                key={p.id}
                onClick={() => void select(p.id)}
                className={`group flex w-full items-start gap-2.5 rounded-[11px] px-3 py-2 text-left transition-all duration-150 ${on ? "bg-ai-violet/10 ring-1 ring-inset ring-ai-violet/25" : "hover:bg-white/[0.04] hover:translate-x-[2px]"}`}
              >
                <span className={`mt-[7px] size-1.5 shrink-0 rounded-full transition-colors ${on ? "bg-ai-violet shadow-[0_0_8px_0_var(--color-ai-violet)]" : "bg-zinc-700 group-hover:bg-zinc-500"}`} />
                <span className="min-w-0">
                  <span className={`block truncate text-[13px] ${on ? "text-zinc-50" : "text-zinc-300"}`}>{p.name}</span>
                  <span className="tnum block text-[11.5px] text-mute">
                    {p.chunk_count.toLocaleString()} chunks · {p.criteria_count} criteria
                  </span>
                </span>
              </button>
            );
          })}
          <div className="mb-1.5 mt-5 flex items-center justify-between px-2 text-[10.5px] font-semibold uppercase tracking-[0.09em] text-zinc-500">
            <span className="flex items-center gap-1.5"><Github size={12} /> GitHub account</span>
            <span className="tnum text-mute">{ghLogin ? `${ghIndexed}/${ghRepos.length}` : ""}</span>
          </div>
          {!ghLogin ? (
            <p className="px-3 py-1 text-[12px] leading-relaxed text-mute">Sign in under Providers & Vault → GitHub and every own repository auto-indexes here in the background.</p>
          ) : ghRepos.length === 0 ? (
            <p className="px-3 py-1 text-[12px] text-mute">Loading repositories…</p>
          ) : (
            ghRepos.map((r) => {
              const proj = projectByRepo(r.full_name);
              const phase = ghPhases[r.full_name];
              const busy = ghBusy === r.full_name || phase === "cloning" || phase === "indexing";
              const status = proj
                ? `${proj.chunk_count.toLocaleString()} chunks`
                : phase === "queued" ? "queued"
                : phase === "cloning" ? "cloning…"
                : phase === "indexing" ? "indexing…"
                : phase === "error" ? "failed — click to retry"
                : r.fork ? "fork · click to index" : "click to index";
              return (
                <button
                  key={r.full_name}
                  onClick={() => (proj ? void select(proj.id) : void indexRepo(r))}
                  disabled={busy}
                  title={proj ? `Open ${proj.name}` : `Clone + index ${r.full_name}`}
                  className={`group flex w-full items-center gap-2 rounded-[11px] px-3 py-[7px] text-left transition-all duration-150 hover:bg-white/[0.04] disabled:opacity-60 ${proj && selectedId === proj.id ? "bg-ai-violet/10 ring-1 ring-inset ring-ai-violet/25" : ""}`}
                >
                  {proj ? <CheckCircle2 size={13} className="shrink-0 text-ok" /> : busy ? <Loader2 size={13} className="shrink-0 animate-spin text-accent" /> : phase === "error" ? <AlertTriangle size={13} className="shrink-0 text-err" /> : <span className="size-[13px] shrink-0 rounded-full border border-zinc-600" />}
                  <span className="min-w-0 flex-1">
                    <span className="flex items-center gap-1 truncate text-[12.5px] text-zinc-300">
                      {r.private && <Lock size={10} className="shrink-0 text-mute" />}
                      <span className="truncate">{r.full_name}</span>
                    </span>
                    <span className={`tnum block text-[11px] ${phase === "error" ? "text-err-soft" : "text-mute"}`}>{status}</span>
                  </span>
                </button>
              );
            })
          )}
        </div>
        <div className="flex flex-col gap-2 border-t border-hairline p-3">
          <div className="rounded-[14px] bg-gradient-to-br from-ai-violet/[0.14] via-smo-primary/[0.08] to-transparent p-2 ring-1 ring-inset ring-white/[0.06]">
            <Button variant="primary" className="h-9 w-full !justify-start" disabled={!selectedId || launching} onClick={() => launch(selectedId)} title={selectedId ? undefined : "Select a project first"}>
              <Radio size={15} className={launching ? "animate-breathe" : undefined} /> {launching ? "Launching…" : "Launch walkthrough"}
              <kbd className="ml-auto rounded-[5px] bg-white/15 px-1.5 py-0.5 text-white/80">Ctrl⇧L</kbd>
            </Button>
            <Button variant="subtle" className="mt-1 w-full" disabled={launching} onClick={() => launch(null, true)}>
              Open overlay · all indexed repos
            </Button>
          </div>
        </div>
      </aside>
      <main className="flex min-w-0 flex-1 flex-col">
        <header className="glass-strong flex h-14 shrink-0 items-center gap-3 border-b px-8">
          {current && <span className="grid size-7 place-items-center rounded-[8px] bg-white/[0.05] ring-1 ring-inset ring-white/[0.07]"><current.icon size={14} className="text-accent" /></span>}
          <h1 className="text-[14px] font-semibold tracking-[-0.01em] text-zinc-50">{current?.label}</h1>
          {detail && (
            <>
              <span className="text-zinc-700">/</span>
              <span className="flex items-center gap-2 rounded-full border border-hairline bg-white/[0.03] px-2.5 py-1 text-[12px] text-zinc-300">
                <span className="size-1.5 rounded-full bg-ai-violet shadow-[0_0_6px_0_var(--color-ai-violet)]" />
                {detail.project.name}
                <span className="tnum text-mute">{detail.project.chunk_count.toLocaleString()} chunks</span>
              </span>
            </>
          )}
          <span className="ml-auto hidden items-center gap-2 text-[11.5px] text-mute lg:flex">
            <span className="size-1.5 rounded-full bg-ok shadow-[0_0_6px_0_var(--color-ok)]" /> Local-first · read-only repos · patches export only
          </span>
        </header>
        <AnimatePresence>
          {error && (
            <motion.div
              initial={{ opacity: 0, y: -6, filter: "blur(4px)" }}
              animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
              exit={{ opacity: 0, y: -4 }}
              transition={{ duration: 0.2, ease: [0.16, 1, 0.3, 1] }}
              role="alert"
              className="mx-8 mt-4 flex items-start gap-3 rounded-[14px] border border-err/30 bg-err/[0.07] px-4 py-3 text-[12.5px] text-err-soft"
            >
              <AlertTriangle size={15} className="mt-0.5 text-err" />
              <span className="flex-1 whitespace-pre-wrap leading-relaxed">{error}</span>
              <button onClick={() => setError(null)} aria-label="Dismiss error" className="rounded-md p-0.5 text-err-soft/70 hover:text-zinc-50">
                <X size={15} />
              </button>
            </motion.div>
          )}
        </AnimatePresence>
        <div className="flex-1 overflow-auto scroll-thin px-8 py-6">
          <AnimatePresence mode="wait">
            <motion.div
              key={tab}
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.18, ease: [0.16, 1, 0.3, 1] }}
              className="mx-auto max-w-[1440px]"
            >
              <Active />
            </motion.div>
          </AnimatePresence>
        </div>
      </main>
    </div>
  );
}
