import { Github, Lock, Search } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api, errText, useEvent } from "../../shared/ipc";
import { useWorkspace } from "../../shared/stores/workspace";
import type { GhRepo, GitProgress } from "../../shared/types";
import { Badge, Button, Empty, inputCls, InlineError, Panel, Progress } from "./ui";

/** Repo path inside AegisDesk's GitHub cache → "owner/name", else null. */
export const cachedRepo = (path: string | null | undefined) => {
  const m = path?.match(/[\\/]AegisDesk[\\/]repos[\\/]([^\\/]+)[\\/]([^\\/]+)[\\/]?$/i);
  return m ? `${m[1]}/${m[2]}` : null;
};

export default function GitHubRepoPicker() {
  const { setError, projects } = useWorkspace();
  const [login, setLogin] = useState<string | null | undefined>(undefined);
  const [repos, setRepos] = useState<GhRepo[]>([]);
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [prog, setProg] = useState<GitProgress | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    api.githubStatus().then(
      (s) => {
        setLogin(s.login);
        if (s.login) api.githubRepos().then(setRepos, (e) => setErr(errText(e)));
      },
      () => setLogin(null),
    );
  }, []);
  useEvent("git:progress", setProg);

  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (t ? repos.filter((r) => r.full_name.toLowerCase().includes(t) || r.description?.toLowerCase().includes(t)) : repos).slice(0, 40);
  }, [repos, q]);

  const index = async (r: GhRepo) => {
    setBusy(r.full_name);
    setErr(null);
    setProg(null);
    try {
      const path = await api.githubClone(r.full_name, r.default_branch);
      setProg(null);
      // Same path again re-indexes the existing project (no duplicates); the sidebar updates via projects:changed.
      await api.projectCreate(r.full_name.split("/")[1] ?? r.full_name, path, []);
    } catch (e) {
      setErr(errText(e));
      setError(e);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Panel title="From GitHub" description="Pick a repository to clone (read-only, latest commit) and index." actions={<Github size={16} className="text-mute" />}>
      {login === undefined ? null : !login ? (
        <Empty icon={Github} title="Not signed in">Sign in under Settings → GitHub to list your repositories.</Empty>
      ) : (
        <div className="flex flex-col gap-2">
          <div className="relative">
            <Search size={13} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-mute" />
            <input className={`${inputCls} w-full pl-8`} value={q} onChange={(e) => setQ(e.target.value)} placeholder={`Search ${repos.length} repositories…`} aria-label="Search repositories" />
          </div>
          <ul className="flex max-h-72 flex-col overflow-y-auto scroll-thin">
            {shown.map((r) => {
              const indexed = projects.some((p) => cachedRepo(p.repo_path) === r.full_name);
              return (
              <li key={r.full_name} className="flex items-center gap-2 border-t border-hairline py-2 first:border-t-0">
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5 truncate text-[12.5px] text-zinc-100">
                    {r.private && <Lock size={11} className="shrink-0 text-mute" />}
                    {r.full_name}
                    {indexed && <Badge tone="ok" dot>Indexed</Badge>}
                    {r.fork && <Badge>fork</Badge>}
                  </div>
                  {r.description && <div className="truncate text-[11.5px] text-mute">{r.description}</div>}
                </div>
                <Button size="sm" disabled={!!busy} onClick={() => index(r)}>
                  {busy === r.full_name ? "Indexing…" : indexed ? "Sync + re-index" : "Index"}
                </Button>
              </li>
              );
            })}
          </ul>
          {busy && (
            <Progress
              value={prog?.total ? (100 * prog.received) / prog.total : null}
              label={prog ? `Cloning ${prog.received}/${prog.total} objects` : "Cloning…"}
            />
          )}
        </div>
      )}
      {err && <InlineError>{err}</InlineError>}
    </Panel>
  );
}
