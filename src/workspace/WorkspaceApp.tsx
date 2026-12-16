import { AnimatePresence, motion } from "framer-motion";
import { Activity, AlertTriangle, ClipboardList, FolderGit2, KeyRound, MessageSquareText, MessagesSquare, Radio, ShieldCheck, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api, errText, useEvent } from "../shared/ipc";
import { useWorkspace } from "../shared/stores/workspace";
import ArchitecturePlanner from "./components/ArchitecturePlanner";
import AskPanel from "./components/AskPanel";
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

export default function WorkspaceApp() {
  const { projects, selectedId, select, loadProjects, refreshDetail, setProgress, error, setError, detail } = useWorkspace();
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("ingest");
  const [launching, setLaunching] = useState(false);

  useEffect(() => {
    void loadProjects();
  }, [loadProjects]);
  useEvent("index:progress", setProgress);
  useEvent("artifacts:changed", (pid) => pid === selectedId && void refreshDetail());
  useEvent("app:error", setError);
  useEvent("projects:changed", (pid) => {
    void loadProjects().then(() => select(pid));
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

  const Active = TABS.find((t) => t.id === tab)?.el ?? RepoRubricIngest;
  const current = TABS.find((t) => t.id === tab);
  return (
    <div className="flex h-full bg-obsidian text-zinc-100">
      <aside className="glass-strong flex w-[248px] shrink-0 flex-col border-r">
        <div className="flex items-center gap-3 px-4 pb-5 pt-5">
          <span className="grid size-7 place-items-center rounded-[8px] bg-gradient-to-br from-ai-violet-strong to-smo-primary text-white shadow-[0_0_16px_-4px_var(--color-ai-violet)]">
            <ShieldCheck size={15} />
          </span>
          <div className="leading-tight">
            <div className="text-[13.5px] font-semibold tracking-[-0.01em] text-zinc-50">AegisDesk</div>
            <div className="text-[11.5px] text-mute">Preparation workspace</div>
          </div>
        </div>
        <nav className="flex flex-col gap-0.5 px-2.5" aria-label="Workspace sections">
          {TABS.map((t) => {
            const on = tab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setTab(t.id)}
                aria-current={on ? "page" : undefined}
                className={`relative flex h-9 items-center gap-2.5 rounded-[10px] px-3 text-left text-[13px] transition-colors duration-150 ${on ? "text-zinc-50" : "text-zinc-400 hover:bg-raised hover:text-zinc-100"}`}
              >
                {on && <motion.span layoutId="nav-active" transition={spring} className="absolute inset-0 rounded-[10px] bg-raised" />}
                <t.icon size={16} className={`relative ${on ? "text-accent" : ""}`} />
                <span className="relative">{t.label}</span>
              </button>
            );
          })}
        </nav>
        <div className="mt-6 flex items-center justify-between px-5 pb-2 text-[11px] font-medium uppercase tracking-[0.08em] text-zinc-500">
          <span>Projects</span>
          <span className="tnum text-mute">{projects.length}</span>
        </div>
        <div className="flex-1 overflow-auto scroll-thin px-2.5 pb-2">
          {projects.length === 0 && (
            <p className="px-3 py-2 text-[12px] leading-relaxed text-mute">
              None yet. Point <span className="text-zinc-300">Repo & Rubric</span> at a local repository to create one.
            </p>
          )}
          {projects.map((p) => {
            const on = selectedId === p.id;
            return (
              <button
                key={p.id}
                onClick={() => void select(p.id)}
                className={`group flex w-full items-start gap-2.5 rounded-[10px] px-3 py-2 text-left transition-all duration-150 ${on ? "bg-ai-violet/10 ring-1 ring-inset ring-ai-violet/25" : "hover:bg-white/[0.04] hover:translate-x-[2px]"}`}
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
        </div>
        <div className="flex flex-col gap-2 border-t border-hairline p-3">
          <Button variant="primary" className="h-9 w-full !justify-start" disabled={!selectedId || launching} onClick={() => launch(selectedId)} title={selectedId ? undefined : "Select a project first"}>
            <Radio size={15} className={launching ? "animate-breathe" : undefined} /> {launching ? "Launching…" : "Launch walkthrough"}
            <kbd className="ml-auto rounded-[5px] bg-on-accent/10 px-1.5 py-0.5 text-on-accent/70">Ctrl⇧L</kbd>
          </Button>
          <Button variant="subtle" className="w-full" disabled={launching} onClick={() => launch(null, true)}>
            Open overlay without a project
          </Button>
        </div>
      </aside>
      <main className="flex min-w-0 flex-1 flex-col">
        <header className="glass-strong flex h-12 shrink-0 items-center gap-3 border-b px-8">
          {current && <current.icon size={16} className="text-mute" />}
          <h1 className="text-[13.5px] font-medium text-zinc-50">{current?.label}</h1>
          {detail && (
            <>
              <span className="text-zinc-700">/</span>
              <span className="truncate text-[13px] text-zinc-400">{detail.project.name}</span>
            </>
          )}
        </header>
        <AnimatePresence>
          {error && (
            <motion.div
              initial={{ opacity: 0, y: -6, filter: "blur(4px)" }}
              animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
              exit={{ opacity: 0, y: -4 }}
              transition={{ duration: 0.2, ease: [0.16, 1, 0.3, 1] }}
              role="alert"
              className="mx-8 mt-4 flex items-start gap-3 rounded-[12px] border border-err/30 bg-err/[0.07] px-4 py-3 text-[12.5px] text-err-soft"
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
