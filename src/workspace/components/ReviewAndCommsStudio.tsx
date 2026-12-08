import { FileUp, GitBranch, GitCompare, History, Mail, MessageSquareCode, Sparkles, Square } from "lucide-react";
import { useState } from "react";
import { api, useLlmStream } from "../../shared/ipc";
import { ago } from "../../shared/format";
import { useWorkspace } from "../../shared/stores/workspace";
import { Button, CopyButton, Empty, Field, InlineError, inputCls, Markdown, NoProject, Panel, SkeletonLines, StreamMeta, textareaCls } from "./ui";

const TONES = ["Executive Summary", "Risk Escalation", "Release Readiness"];
const KINDS = [
  { id: "pr_review", label: "PR review", icon: MessageSquareCode },
  { id: "client_email", label: "Client email", icon: Mail },
] as const;

export default function ReviewAndCommsStudio() {
  const { detail, setError } = useWorkspace();
  const [kind, setKind] = useState<"pr_review" | "client_email">("pr_review");
  const [tone, setTone] = useState(TONES[0]);
  const [diff, setDiff] = useState("");
  const [base, setBase] = useState("main");
  const [handle, setHandle] = useState<string | null>(null);
  const stream = useLlmStream(handle);
  const [viewId, setViewId] = useState<string | null>(null);
  if (!detail) return <NoProject />;
  const pid = detail.project.id;
  const history = detail.artifacts.filter((a) => a.artifact_type === "pr_review" || a.artifact_type === "client_email");
  const viewing = history.find((h) => h.id === viewId);
  const streaming = !!handle && !stream.done;
  const lines = diff ? diff.split("\n").length : 0;

  const load = async (mode: "working" | "branch") => {
    try {
      setDiff(await api.getDiff(pid, mode, mode === "branch" ? base : undefined));
    } catch (e) {
      setError(e);
    }
  };
  const run = async () => {
    setViewId(null);
    try {
      setHandle(await api.reviewOrEmail(pid, kind, diff, kind === "client_email" ? tone : undefined));
    } catch (e) {
      setError(e);
    }
  };

  return (
    <div className="grid grid-cols-1 gap-5 xl:grid-cols-2">
      <div className="flex flex-col gap-5">
        <Panel
          title="Input"
          description={kind === "pr_review" ? "Inline review comments on a unified diff." : "A stakeholder update written from the diff and project context."}
          actions={
            <div role="tablist" className="flex rounded-[10px] border border-hairline bg-black/30 p-0.5">
              {KINDS.map((k) => (
                <button
                  key={k.id}
                  role="tab"
                  aria-selected={kind === k.id}
                  onClick={() => setKind(k.id)}
                  className={`inline-flex h-7 items-center gap-1.5 rounded-[8px] px-3 text-[12px] font-medium transition-colors duration-150 ${kind === k.id ? "bg-white/[0.09] text-zinc-50 shadow-[inset_0_1px_0_rgb(255_255_255/0.06)]" : "text-mute hover:text-zinc-200"}`}
                >
                  <k.icon size={13} className={kind === k.id ? "text-accent" : ""} /> {k.label}
                </button>
              ))}
            </div>
          }
        >
          <div className="mb-3 flex flex-wrap items-center gap-2">
            <Button size="sm" onClick={() => load("working")}><GitCompare size={13} /> Working diff</Button>
            <div className="flex items-center">
              <input aria-label="Base branch" className={`${inputCls} !h-7 w-24 rounded-r-none font-mono !text-[12px]`} value={base} onChange={(e) => setBase(e.target.value)} />
              <Button size="sm" className="rounded-l-none border-l-0" onClick={() => load("branch")}><GitBranch size={13} /> <span className="font-mono">{base}..HEAD</span></Button>
            </div>
            <label className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-[8px] border border-hairline bg-white/[0.04] px-2.5 text-[12px] font-medium text-zinc-200 transition-colors hover:border-hairline-strong hover:bg-white/[0.08] focus-within:outline-2 focus-within:outline-accent/70">
              <FileUp size={13} /> Open .diff
              <input type="file" accept=".diff,.patch,.txt" className="sr-only" onChange={async (e) => { const f = e.target.files?.[0]; if (f) setDiff(await f.text()); }} />
            </label>
            {lines > 0 && <span className="tnum ml-auto text-[11.5px] text-mute">{lines.toLocaleString()} lines</span>}
          </div>
          <textarea aria-label="Unified diff" className={`${textareaCls} h-72 w-full font-mono text-[11.5px]`} value={diff} onChange={(e) => setDiff(e.target.value)} placeholder="Paste a unified diff, or load one above…" spellCheck={false} />
          {kind === "client_email" && (
            <div className="mt-4">
              <Field label="Tone">
                <select className={inputCls} value={tone} onChange={(e) => setTone(e.target.value)}>
                  {TONES.map((t) => <option key={t}>{t}</option>)}
                </select>
              </Field>
            </div>
          )}
          <div className="mt-4 flex gap-2 border-t border-hairline pt-4">
            <Button variant="primary" className="flex-1" onClick={run} disabled={streaming || (kind === "pr_review" && !diff.trim())}>
              <Sparkles size={15} /> {streaming ? "Writing…" : kind === "pr_review" ? "Generate review" : "Draft email"}
            </Button>
            {streaming && <Button variant="danger" onClick={() => handle && api.streamCancel(handle)}><Square size={12} /> Stop</Button>}
          </div>
        </Panel>
        <Panel title="History">
          {history.length === 0 ? (
            <p className="text-[12.5px] text-mute">Reviews and emails you generate are saved here.</p>
          ) : (
            <div className="-mx-2 flex flex-col">
              {history.map((h) => (
                <button
                  key={h.id}
                  onClick={() => { setViewId(h.id); setHandle(null); }}
                  className={`flex items-center gap-2.5 rounded-[8px] px-2 py-2 text-left text-[12.5px] transition-colors ${viewId === h.id ? "bg-white/[0.06] text-zinc-50" : "text-zinc-300 hover:bg-white/[0.03]"}`}
                >
                  {h.artifact_type === "client_email" ? <Mail size={14} className="text-mute" /> : <History size={14} className="text-mute" />}
                  <span className="min-w-0 flex-1 truncate">{h.title}</span>
                  <span className="tnum shrink-0 text-[11.5px] text-mute">{ago(h.created_at)}</span>
                </button>
              ))}
            </div>
          )}
        </Panel>
      </div>
      <Panel
        title={viewing ? viewing.title : kind === "pr_review" ? "Review comments" : "Stakeholder email"}
        description={viewing ? `Saved ${ago(viewing.created_at)}` : "Formatted to paste straight into GitHub or your mail client."}
        actions={
          <>
            {!viewing && <StreamMeta stream={stream} live={streaming} />}
            <CopyButton text={viewing?.content ?? stream.text} />
          </>
        }
        className="min-h-[28rem]"
      >
        {stream.error && !viewing && <InlineError>{stream.error}</InlineError>}
        {viewing ? (
          <Markdown text={viewing.content} />
        ) : stream.text ? (
          <div className={streaming ? "caret-blink" : ""}><Markdown text={stream.text} /></div>
        ) : streaming ? (
          <SkeletonLines lines={6} />
        ) : (
          <Empty icon={kind === "pr_review" ? MessageSquareCode : Mail} title="Nothing generated yet">
            {kind === "pr_review" ? "Load or paste a diff, then generate. Comments cite file and line." : "Pick a tone and draft. A diff is optional but makes the email concrete."}
          </Empty>
        )}
      </Panel>
    </div>
  );
}
