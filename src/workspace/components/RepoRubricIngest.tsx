import { open } from "@tauri-apps/plugin-dialog";
import { CheckCircle2, FolderGit2, FileText, FolderPlus, ListChecks, RefreshCw, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { api, errText, useEvent } from "../../shared/ipc";
import { useWorkspace } from "../../shared/stores/workspace";
import type { EmbedProgress, IndexStats, RubricCriterion, SearchHit, SearchMode } from "../../shared/types";
import { Badge, Button, ConfirmButton, Empty, Field, inputCls, Panel, Progress } from "./ui";
import GitHubRepoPicker, { cachedRepo } from "./GitHubRepoPicker";

export default function RepoRubricIngest() {
  const { detail, progress, loadProjects, select, refreshDetail, setError, selectedId } = useWorkspace();
  const [name, setName] = useState("");
  const [repo, setRepo] = useState<string | null>(null);
  const [rubrics, setRubrics] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [stats, setStats] = useState<IndexStats | null>(null);

  const pickRepo = async () => {
    const r = await open({ directory: true, title: "Select local Git repository (opened read-only)" });
    if (typeof r === "string") {
      setRepo(r);
      if (!name) setName(r.split(/[\\/]/).pop() ?? "project");
    }
  };
  const pickRubrics = async () => {
    const r = await open({ multiple: true, filters: [{ name: "Rubric", extensions: ["md", "txt", "pdf", "markdown"] }] });
    if (Array.isArray(r)) setRubrics(r);
  };
  const create = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await api.projectCreate(name || "Untitled", repo, rubrics);
      setStats(res.stats);
      setName("");
      setRepo(null);
      setRubrics([]);
      await loadProjects();
      await select(res.project.id);
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };
  const reindex = async () => {
    if (!selectedId) return;
    setBusy(true);
    try {
      // GitHub-cloned project: pull the latest commit into the cache first.
      const gh = cachedRepo(detail?.project.repo_path);
      if (gh) {
        const branch = (await api.githubRepos().catch(() => [])).find((r) => r.full_name === gh)?.default_branch ?? "main";
        await api.githubClone(gh, branch);
      }
      setStats(await api.projectReindex(selectedId, rubrics.length ? rubrics : undefined));
      setRubrics([]);
      await refreshDetail();
      await loadProjects();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid grid-cols-1 gap-5 xl:grid-cols-[380px_1fr]">
      <div className="flex flex-col gap-5">
        <Panel title="New project" description="Index a repository and its grading rubric into one searchable context.">
          <div className="mb-4 grid grid-cols-3 gap-2 text-center">
            {[["1", "Repository"], ["2", "Rubric"], ["3", "Index"]].map(([n, label], i) => (
              <div key={label} className={`rounded-[10px] border px-2 py-2 ${i === 0 ? "border-accent/30 bg-accent/[0.07]" : "border-hairline bg-white/[0.02]"}`}>
                <div className={`tnum text-[13px] font-semibold ${i === 0 ? "text-accent" : "text-zinc-400"}`}>{n}</div>
                <div className="text-[10.5px] uppercase tracking-[0.07em] text-mute">{label}</div>
              </div>
            ))}
          </div>
          <div className="flex flex-col gap-4">
            <Field label="Name">
              <input className={inputCls} value={name} onChange={(e) => setName(e.target.value)} placeholder="payments-service take-home" />
            </Field>
            <Field label="Repository (read-only)" hint="Never written to. Patches export to %APPDATA%\AegisDesk\patches.">
              <div className="flex gap-2">
                <input className={`${inputCls} flex-1`} value={repo ?? ""} onChange={(e) => setRepo(e.target.value || null)} placeholder="C:\repos\payments-service" />
                <Button onClick={pickRepo}>
                  <FolderGit2 size={14} /> Browse
                </Button>
              </div>
            </Field>
            <Field label="Rubrics (Markdown / text / PDF)">
              <div className="flex flex-col gap-1">
                <Button onClick={pickRubrics}>
                  <FileText size={14} /> {rubrics.length ? `${rubrics.length} rubric file${rubrics.length > 1 ? "s" : ""} selected` : "Choose rubric files"}
                </Button>
                {rubrics.map((r) => (
                  <span key={r} className="truncate font-mono text-[11px] text-mute">{r.split(/[\\/]/).pop()}</span>
                ))}
              </div>
            </Field>
            <Button variant="primary" className="h-9" disabled={busy || (!repo && !rubrics.length)} onClick={create}>
              <FolderPlus size={15} /> {busy ? "Indexing…" : "Create and index"}
            </Button>
            {busy && (
              <Progress
                value={progress?.total ? (100 * progress.done) / progress.total : null}
                label={progress ? <><span className="text-zinc-300">{progress.phase}</span> · {progress.message}</> : "Starting…"}
              />
            )}
          </div>
        </Panel>
        <GitHubRepoPicker />
        {stats && (
          <Panel title="Last index run">
            <dl className="grid grid-cols-[1fr_auto] gap-x-4 gap-y-2 text-[12.5px] text-mute [&_dd]:text-right [&_dd]:text-zinc-100">
              <dt>Files scanned</dt><dd className="text-zinc-200">{stats.files_scanned}</dd>
              <dt>Changed / removed</dt><dd className="text-zinc-200">{stats.files_changed} / {stats.files_removed}</dd>
              <dt>Chunks written</dt><dd className="text-zinc-200">{stats.chunks_written}</dd>
              <dt>Commits</dt><dd className="text-zinc-200">{stats.commits}</dd>
              <dt>Rubric criteria</dt><dd className="text-zinc-200">{stats.criteria}</dd>
              <dt>Embeddings</dt><dd>{stats.embedded ? <Badge tone="ok">bge-small 384d</Badge> : <Badge tone="warn">BM25 only</Badge>}</dd>
              <dt>Elapsed</dt><dd className="text-zinc-200">{(stats.elapsed_ms / 1000).toFixed(1)} s</dd>
            </dl>
          </Panel>
        )}
      </div>

      <div className="flex flex-col gap-4">
        {detail ? (
          <>
            <Panel
              title={detail.project.name}
              actions={
                <>
                  <Button onClick={pickRubrics}><FileText size={14} /> {rubrics.length ? `${rubrics.length} rubric${rubrics.length > 1 ? "s" : ""} queued` : "Add rubrics"}</Button>
                  <Button onClick={reindex} disabled={busy}><RefreshCw size={14} className={busy ? "animate-spin" : ""} /> {busy ? "Indexing…" : "Re-index"}</Button>
                  <ConfirmButton
                    label="Delete project?"
                    aria-label="Delete project"
                    onConfirm={async () => {
                      await api.projectDelete(detail.project.id).catch(setError);
                      await select(null);
                      await loadProjects();
                    }}
                  >
                    <Trash2 size={14} />
                  </ConfirmButton>
                </>
              }
            >
              {busy && progress && <div className="mb-4"><Progress value={progress.total ? (100 * progress.done) / progress.total : null} label={`${progress.phase} · ${progress.message}`} /></div>}
              <p className="mb-4 truncate font-mono text-[12px] text-zinc-400">{detail.project.repo_path ?? "Rubric-only project (no repository)"}</p>
              <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                <div className="rounded-[12px] border border-hairline bg-black/25 px-3.5 py-3">
                  <div className="tnum text-[19px] font-semibold leading-none text-zinc-50">{detail.project.chunk_count.toLocaleString()}</div>
                  <div className="mt-1.5 text-[10.5px] uppercase tracking-[0.07em] text-mute">Chunks indexed</div>
                </div>
                <div className="rounded-[12px] border border-hairline bg-black/25 px-3.5 py-3">
                  <div className="tnum text-[19px] font-semibold leading-none text-zinc-50">{detail.project.criteria_count}</div>
                  <div className="mt-1.5 text-[10.5px] uppercase tracking-[0.07em] text-mute">Rubric criteria</div>
                </div>
                <div className="rounded-[12px] border border-hairline bg-black/25 px-3.5 py-3">
                  <div className="tnum truncate font-mono text-[15px] font-semibold leading-[19px] text-accent">{detail.project.git_head_sha ? detail.project.git_head_sha.slice(0, 10) : "—"}</div>
                  <div className="mt-1.5 text-[10.5px] uppercase tracking-[0.07em] text-mute">Git HEAD</div>
                </div>
                <div className={`rounded-[12px] border px-3.5 py-3 ${detail.project.has_brief ? "border-ok/25 bg-ok/[0.06]" : "border-hairline bg-black/25"}`}>
                  <div className={`flex items-center gap-1.5 text-[13px] font-semibold leading-[19px] ${detail.project.has_brief ? "text-ok" : "text-zinc-400"}`}>{detail.project.has_brief && <CheckCircle2 size={14} />}{detail.project.has_brief ? "Frozen" : "Not frozen"}</div>
                  <div className="mt-1.5 text-[10.5px] uppercase tracking-[0.07em] text-mute">Project brief</div>
                </div>
              </div>
            </Panel>
            <CriteriaTable criteria={detail.criteria} onChange={refreshDetail} />
            <RagSearch projectId={detail.project.id} />
          </>
        ) : (
          <Empty icon={FolderGit2} title="No project selected">
            Create one on the left, or pick one from the sidebar. Its index, rubric requirements and a code search box appear here.
          </Empty>
        )}
      </div>
    </div>
  );
}

function CriteriaTable({ criteria, onChange }: { criteria: RubricCriterion[]; onChange: () => void }) {
  const counts = { met: 0, partial: 0, unmet: 0 };
  criteria.forEach((c) => counts[c.status]++);
  return (
    <Panel
      title="Rubric requirements"
      description="Mark each requirement as you satisfy it. The planner and auditor read this status."
      actions={
        <div className="flex gap-1.5">
          <Badge tone="ok">{counts.met} met</Badge>
          <Badge tone="warn">{counts.partial} partial</Badge>
          <Badge>{counts.unmet} unmet</Badge>
        </div>
      }
    >
      {criteria.length === 0 ? (
        <Empty icon={ListChecks} title="No rubric yet">Add Markdown, text or PDF rubric files, then re-index. Each requirement becomes a row you can track.</Empty>
      ) : (
        <div className="-mx-5 max-h-[26rem] overflow-auto scroll-thin px-5">
          <table className="w-full text-left text-[12.5px]">
            <thead className="sticky top-0 z-10 bg-panel text-[11.5px] text-mute [&_th]:pb-2 [&_th]:font-medium">
              <tr><th className="w-20">ID</th><th className="w-32">Category</th><th>Requirement</th><th className="w-14 text-right">Weight</th><th className="w-32 pl-4">Status</th></tr>
            </thead>
            <tbody>
              {criteria.map((c) => (
                <tr key={c.id} className="border-t border-hairline align-top transition-colors hover:bg-white/[0.02]">
                  <td className="py-3 pr-2 font-mono text-[11.5px] text-accent">{c.id}</td>
                  <td className="py-3 pr-3 text-zinc-400">{c.category}</td>
                  <td className="py-3 pr-3 leading-relaxed text-zinc-100">
                    {c.requirement_text}
                    <div className="mt-1 flex items-start gap-1.5 text-[12px] text-mute"><CheckCircle2 size={13} className="mt-[3px]" /> {c.acceptance_check}</div>
                    {c.evidence_notes && <div className="mt-1 text-[12px] text-warn/90">{c.evidence_notes}</div>}
                  </td>
                  <td className="py-3 text-right text-zinc-400">{c.weight}</td>
                  <td className="py-2.5 pl-4">
                    <select
                      className={`${inputCls} h-7 w-full text-[12px] ${c.status === "met" ? "!text-ok" : c.status === "partial" ? "!text-warn" : ""}`}
                      value={c.status}
                      onChange={async (e) => {
                        await api.rubricUpdateStatus(c.id, e.target.value as RubricCriterion["status"]);
                        onChange();
                      }}
                    >
                      <option value="unmet">Unmet</option>
                      <option value="partial">Partial</option>
                      <option value="met">Met</option>
                    </select>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}

function RagSearch({ projectId }: { projectId: string }) {
  const [q, setQ] = useState("");
  const [mode, setMode] = useState<SearchMode>("hybrid");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [took, setTook] = useState<number | null>(null);
  const [embed, setEmbed] = useState<EmbedProgress | null>(null);
  useEvent("embed:progress", setEmbed);
  const building = embed && !embed.error && embed.done < embed.total;
  const run = async () => {
    const t = performance.now();
    try {
      setHits(await api.ragSearch(projectId, q, 10, mode));
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
    setTook(performance.now() - t);
  };
  return (
    <Panel
      title="Search the repository"
      description={
        embed?.error
          ? `Semantic index unavailable (${embed.error}). Keyword search still works.`
          : building
            ? `Semantic index ${embed.paused ? "paused while the overlay is live" : "building in the background"}: ${embed.done.toLocaleString()} / ${embed.total.toLocaleString()} chunks. Keyword matches work now.`
            : "Hybrid ranking fuses BM25 keywords with vector similarity (RRF)."
      } actions={took != null && <span className="tnum text-[11.5px] text-mute">{hits.length} hits · {Math.round(took)} ms</span>}>
      <div className="mb-4 flex gap-2">
        <input className={`${inputCls} flex-1`} value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === "Enter" && run()} placeholder="How is webhook idempotency handled?" />
        <select className={inputCls} value={mode} onChange={(e) => setMode(e.target.value as SearchMode)}>
          <option value="hybrid">Hybrid RRF</option>
          <option value="bm25">BM25</option>
          <option value="vector">Vector</option>
        </select>
        <Button onClick={run} disabled={!q.trim()}><Search size={14} /> Search</Button>
      </div>
      {err && <div className="mb-3 rounded-[10px] border border-err/30 bg-err/[0.06] px-3 py-2 text-[12px] text-err-soft">{err}</div>}
      <div className="flex max-h-[28rem] flex-col gap-2 overflow-auto scroll-thin">
        {hits.map((h) => (
          <details key={h.chunk_uid} className="rounded-[10px] border border-hairline bg-black/25 px-3.5 py-2.5 transition-colors open:bg-black/40 hover:border-hairline-strong">
            <summary className="flex cursor-pointer list-none items-center gap-2 text-[12.5px]">
              <span className="truncate font-mono text-[12px] text-accent">{h.file_path}<span className="text-mute">:{h.start_line}–{h.end_line}</span></span>
              {h.symbol_name && <span className="truncate text-zinc-200">{h.symbol_name}</span>}
              <span className="ml-auto flex shrink-0 items-center gap-2"><Badge>{h.source_type}</Badge><span className="tnum font-mono text-[11px] text-mute">{h.score.toFixed(4)}</span></span>
            </summary>
            <pre className="mt-3 max-h-72 overflow-auto scroll-thin whitespace-pre-wrap border-t border-hairline pt-3 font-mono text-[11.5px] leading-relaxed text-zinc-300">{h.content}</pre>
          </details>
        ))}
        {!hits.length && took == null && <p className="py-6 text-center text-[12.5px] text-mute">Ask in plain language. Results show file, line range and the matching chunk.</p>}
        {!hits.length && took != null && !err && <p className="py-6 text-center text-[12.5px] text-mute">No matches. Try BM25 for exact identifiers, or re-index if the repo changed.</p>}
      </div>
    </Panel>
  );
}
