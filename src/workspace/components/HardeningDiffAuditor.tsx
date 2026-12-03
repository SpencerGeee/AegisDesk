import { CheckCircle2, Copy, Download, Eye, FileDiff, GitCompare, ShieldAlert, Wrench, XCircle } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api, errText } from "../../shared/ipc";
import { sideBySide, splitPatch } from "../../shared/format";
import { useWorkspace } from "../../shared/stores/workspace";
import type { AuditReport, DiffMode, ExportResult, FilePreview } from "../../shared/types";
import { Badge, Button, copy, Empty, inputCls, Markdown, NoProject, Panel, severityTone, SkeletonLines, textareaCls } from "./ui";

export default function HardeningDiffAuditor() {
  const { detail, setError, refreshDetail } = useWorkspace();
  const [mode, setMode] = useState<DiffMode>("working");
  const [base, setBase] = useState("main");
  const [diff, setDiff] = useState("");
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<AuditReport | null>(null);
  const [patchId, setPatchId] = useState<string | null>(null);
  const [patchText, setPatchText] = useState("");
  const [preview, setPreview] = useState<FilePreview[] | null>(null);
  const [exported, setExported] = useState<ExportResult | null>(null);
  const patches = useMemo(() => detail?.artifacts.filter((a) => a.artifact_type === "patch") ?? [], [detail]);
  const audits = detail?.artifacts.filter((a) => a.artifact_type === "hardening_audit") ?? [];

  useEffect(() => {
    const p = patches.find((x) => x.id === patchId);
    setPatchText(p?.content ?? "");
    setPreview(null);
    setExported(null);
  }, [patchId, patches]);

  if (!detail) return <NoProject />;
  const pid = detail.project.id;

  const loadDiff = async () => {
    try {
      setDiff(await api.getDiff(pid, mode, mode === "branch" ? base : undefined));
    } catch (e) {
      setError(e);
    }
  };
  const audit = async () => {
    setBusy(true);
    try {
      const r = await api.auditDiff(pid, mode, mode === "branch" ? base : undefined);
      setReport(r);
      setDiff(r.diff_text);
      await refreshDetail();
      if (r.patch_artifact_id) setPatchId(r.patch_artifact_id);
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-5">
      <Panel
        title="Diff source"
        description="Read from git without touching the repository. No diff? The audit reviews the most relevant code instead."
        actions={
          <>
            <select className={inputCls} value={mode} onChange={(e) => setMode(e.target.value as DiffMode)}>
              <option value="working">Working tree (unstaged + staged)</option>
              <option value="staged">Staged only</option>
              <option value="branch">Branch base..HEAD</option>
            </select>
            {mode === "branch" && <input aria-label="Base branch" className={`${inputCls} w-28 font-mono`} value={base} onChange={(e) => setBase(e.target.value)} />}
            <Button onClick={loadDiff}><GitCompare size={14} /> Load diff</Button>
            <Button variant="primary" onClick={audit} disabled={busy}><ShieldAlert size={14} /> {busy ? "Auditing…" : "Run hardening audit"}</Button>
          </>
        }
      >
        {diff ? (
          <pre className="max-h-80 overflow-auto scroll-thin rounded-[10px] border border-hairline bg-black/40 py-3 font-mono text-[11.5px] leading-5">
            {diff.split("\n").map((l, i) => (
              <div key={i} className={`px-3 ${l.startsWith("+") && !l.startsWith("+++") ? "bg-emerald/[0.07] text-emerald" : l.startsWith("-") && !l.startsWith("---") ? "bg-crimson/[0.07] text-[#f87171]" : l.startsWith("@@") ? "text-cyan/80" : l.startsWith("diff ") ? "mt-2 border-t border-hairline pt-2 text-zinc-200" : "text-zinc-400"}`}>
                {l || " "}
              </div>
            ))}
          </pre>
        ) : (
          busy ? <SkeletonLines lines={5} /> : (
          <Empty icon={FileDiff} title="No diff loaded">
            Choose a source and load the diff to review it here, or run the audit directly. Findings map to rubric criteria.
          </Empty>
          )
        )}
      </Panel>

      {report && (
        <Panel title="Audit findings" actions={<><Badge>{report.findings.length} findings</Badge><Badge tone="cyan">{report.rubric_updates.length} rubric updates</Badge></>}>
          <p className="mb-4 max-w-[75ch] text-[13.5px] leading-relaxed text-zinc-200">{report.summary}</p>
          <div className="flex flex-col gap-2">
            {report.findings.map((f, i) => (
              <div key={i} className="rounded-[10px] border border-hairline bg-black/25 p-4 text-[12.5px]">
                <div className="mb-2 flex flex-wrap items-center gap-2">
                  <Badge tone={severityTone(f.severity)} dot>{f.severity}</Badge>
                  <Badge>{f.category}</Badge>
                  <span className="font-mono text-[12px] text-cyan">{f.file}{f.line ? <span className="text-mute">:{f.line}</span> : ""}</span>
                  {f.rubric_ids.map((r) => <Badge key={r} tone="cyan">{r}</Badge>)}
                </div>
                <div className="text-[13px] font-medium text-white">{f.title}</div>
                <div className="mt-1 max-w-[80ch] leading-relaxed text-zinc-400">{f.detail}</div>
              </div>
            ))}
          </div>
        </Panel>
      )}
      {!report && audits[0] && (
        <Panel title="Latest audit"><Markdown text={audits[0].content} /></Panel>
      )}

      <Panel
        title="Patch exporter"
        description="Patches are validated with git apply --check and saved outside your repository."
        actions={
          <select className={inputCls} value={patchId ?? ""} onChange={(e) => setPatchId(e.target.value || null)}>
            <option value="">Select patch artifact…</option>
            {patches.map((p) => <option key={p.id} value={p.id}>{p.title} · {new Date(p.created_at).toLocaleString()}</option>)}
          </select>
        }
      >
        {!patchId ? (
          <Empty icon={Wrench} title={patches.length ? "Select a patch" : "No patches yet"}>{patches.length ? "Pick a patch from the menu above to edit, preview and export it." : "When an audit proposes fixes, each one becomes a patch here. Review it side by side, then export."}</Empty>
        ) : (
          <div className="flex flex-col gap-3">
            <textarea aria-label="Patch text" className={`${textareaCls} h-60 font-mono text-[11.5px]`} value={patchText} onChange={(e) => setPatchText(e.target.value)} spellCheck={false} />
            <div className="flex flex-wrap gap-2">
              <Button onClick={async () => { try { setPreview(await api.previewPatch(pid, patchText)); } catch (e) { setError(errText(e)); } }}><Eye size={14} /> Side-by-side preview</Button>
              <Button variant="primary" onClick={async () => { try { setExported(await api.exportPatch(pid, patchId, patchText)); } catch (e) { setError(e); } }}><Download size={14} /> Validate & export .patch</Button>
              {splitPatch(patchText).map((p) => (
                <Button key={p.file} onClick={() => copy(p.body)}><Copy size={12} /> <span className="max-w-48 truncate font-mono text-[11.5px]">{p.file || "hunk"}</span></Button>
              ))}
            </div>
            {exported && (
              <div role="status" className={`rounded-[10px] border p-4 text-[12.5px] ${exported.git_apply_valid ? "border-emerald/30 bg-emerald/[0.06]" : "border-crimson/30 bg-crimson/[0.06]"}`}>
                <div className={`flex items-center gap-2 font-medium ${exported.git_apply_valid ? "text-emerald" : "text-[#f87171]"}`}>
                  {exported.git_apply_valid ? <CheckCircle2 size={15} /> : <XCircle size={15} />}
                  {exported.git_apply_valid ? "Patch passes git apply --check" : "Patch failed validation"}
                </div>
                <div className="mt-1 truncate font-mono text-[11.5px] text-zinc-400">{exported.saved_path}</div>
                {exported.validation.issues.length > 0 && (
                  <ul className="mt-2 list-disc pl-5 text-zinc-300">
                    {exported.validation.issues.map((i) => <li key={i}>{i}</li>)}
                  </ul>
                )}
                {exported.git_output && <pre className="mt-2 whitespace-pre-wrap font-mono text-[11.5px] text-zinc-400">{exported.git_output}</pre>}
                <div className="mt-3 flex items-center gap-2 text-zinc-400">
                  To apply it yourself:
                  <code className="rounded-[6px] bg-black/40 px-2 py-0.5 font-mono text-[11.5px] text-zinc-200">git apply "{exported.saved_path}"</code>
                  <Button size="sm" variant="subtle" onClick={() => copy(`git apply "${exported.saved_path}"`)}><Copy size={12} /></Button>
                </div>
              </div>
            )}
            {preview?.map((f) => <SideBySide key={f.path} file={f} />)}
          </div>
        )}
      </Panel>
    </div>
  );
}

function SideBySide({ file }: { file: FilePreview }) {
  const rows = useMemo(() => (file.after == null ? [] : sideBySide(file.before, file.after)), [file]);
  const changed = rows.map((r, i) => (r.kind !== "same" ? i : -1)).filter((i) => i >= 0);
  const visible = rows.filter((_, i) => changed.some((c) => Math.abs(c - i) <= 3));
  return (
    <div className="overflow-hidden rounded-[10px] border border-hairline bg-black/25">
      <div className="border-b border-hairline bg-white/[0.02] px-3 py-2 font-mono text-[12px] text-cyan">{file.path}</div>
      {file.error ? (
        <div className="p-3 text-[12.5px] text-[#f87171]">{file.error}</div>
      ) : (
        <div className="grid max-h-96 grid-cols-2 divide-x divide-hairline overflow-auto scroll-thin font-mono text-[11.5px] leading-5">
          {visible.map((r, i) => (
            <div key={i} className="contents">
              <div className={`whitespace-pre px-2 ${r.kind === "del" ? "bg-crimson/[0.08] text-[#f87171]" : "text-zinc-400"}`}>{r.left ?? ""}</div>
              <div className={`whitespace-pre px-2 ${r.kind === "add" ? "bg-emerald/[0.08] text-emerald" : "text-zinc-400"}`}>{r.right ?? ""}</div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
