import { ClipboardList, History, Sparkles, Square } from "lucide-react";
import { useState } from "react";
import { api, useLlmStream } from "../../shared/ipc";
import { useWorkspace } from "../../shared/stores/workspace";
import { ago } from "../../shared/format";
import { Button, CopyButton, Empty, InlineError, Markdown, NoProject, Panel, SkeletonLines, StreamMeta } from "./ui";

export default function ArchitecturePlanner() {
  const { detail, setError } = useWorkspace();
  const [focus, setFocus] = useState<string[]>([]);
  const [handle, setHandle] = useState<string | null>(null);
  const stream = useLlmStream(handle);
  const [viewId, setViewId] = useState<string | null>(null);
  if (!detail) return <NoProject />;
  const plans = detail.artifacts.filter((a) => a.artifact_type === "plan");
  const viewing = plans.find((p) => p.id === viewId);
  const streaming = !!handle && !stream.done;

  const generate = async () => {
    setViewId(null);
    try {
      setHandle(await api.generatePlan(detail.project.id, focus));
    } catch (e) {
      setError(e);
    }
  };
  const toggle = (id: string) => setFocus((f) => (f.includes(id) ? f.filter((x) => x !== id) : [...f, id]));

  return (
    <div className="grid grid-cols-1 gap-5 xl:grid-cols-[360px_1fr]">
      <div className="flex flex-col gap-5">
        <Panel
          title="Focus criteria"
          description={focus.length ? `${focus.length} selected. The plan covers only these.` : "None selected, so the plan covers every criterion."}
          actions={focus.length > 0 && <Button size="sm" variant="subtle" onClick={() => setFocus([])}>Clear</Button>}
        >
          {detail.criteria.length === 0 ? (
            <Empty title="No rubric criteria">Without a rubric the plan is driven by the repository alone. Add rubric files under Repo &amp; Rubric to map each step to a requirement.</Empty>
          ) : (
            <div className="-mx-2 flex max-h-96 flex-col overflow-auto scroll-thin">
              {detail.criteria.map((c) => {
                const on = focus.includes(c.id);
                return (
                  <label key={c.id} className={`flex cursor-pointer gap-3 rounded-[8px] px-2 py-2 text-[12.5px] transition-colors ${on ? "bg-accent/[0.06]" : "hover:bg-white/[0.03]"}`}>
                    <input type="checkbox" checked={on} onChange={() => toggle(c.id)} className="mt-[3px] size-3.5 shrink-0 accent-accent" />
                    <span className="leading-relaxed">
                      <span className="mr-1.5 font-mono text-[11.5px] text-accent">{c.id}</span>
                      <span className={on ? "text-zinc-100" : "text-zinc-300"}>{c.requirement_text}</span>
                    </span>
                  </label>
                );
              })}
            </div>
          )}
          <div className="mt-4 flex gap-2 border-t border-hairline pt-4">
            <Button variant="primary" className="flex-1" onClick={generate} disabled={streaming}>
              <Sparkles size={15} /> {streaming ? "Generating…" : "Generate plan"}
            </Button>
            {streaming && (
              <Button variant="danger" onClick={() => handle && api.streamCancel(handle)}>
                <Square size={12} /> Stop
              </Button>
            )}
          </div>
        </Panel>
        <Panel title="Plan history">
          {plans.length === 0 ? (
            <p className="text-[12.5px] text-mute">Plans you generate are saved here.</p>
          ) : (
            <div className="-mx-2 flex flex-col">
              {plans.map((p) => (
                <button
                  key={p.id}
                  onClick={() => {
                    setViewId(p.id);
                    setHandle(null);
                  }}
                  className={`flex items-center gap-2.5 rounded-[8px] px-2 py-2 text-left text-[12.5px] transition-colors ${viewId === p.id ? "bg-white/[0.06] text-zinc-50" : "text-zinc-300 hover:bg-white/[0.03]"}`}
                >
                  <History size={14} className="text-mute" />
                  <span className="min-w-0 flex-1 truncate">{p.title}</span>
                  <span className="tnum shrink-0 text-[11.5px] text-mute">{ago(p.created_at)}</span>
                </button>
              ))}
            </div>
          )}
        </Panel>
      </div>
      <Panel
        title={viewing ? viewing.title : "Implementation plan"}
        description={viewing ? `Saved ${ago(viewing.created_at)}` : "Each step is mapped to the rubric criteria it satisfies and cites the files it touches."}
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
          <div className={streaming ? "caret-blink" : ""}>
            <Markdown text={stream.text} />
          </div>
        ) : streaming ? (
          <SkeletonLines lines={6} />
        ) : (
          <Empty icon={ClipboardList} title="No plan yet">
            Choose focus criteria, or leave them all, then generate. The plan streams here and is saved to history.
          </Empty>
        )}
      </Panel>
    </div>
  );
}
