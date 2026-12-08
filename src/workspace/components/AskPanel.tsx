import { ArrowUp, Globe, Layers, MessageSquareText, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";
import { api, useLlmStream } from "../../shared/ipc";
import { useWorkspace } from "../../shared/stores/workspace";
import type { WebSource } from "../../shared/types";
import { Button, CopyButton, Empty, InlineError, Markdown, Panel, SkeletonLines, StreamMeta, WebSources } from "./ui";

interface Turn { question: string; answer: string; sources: WebSource[]; error: string | null; provider: string | null }

// Module store so the thread survives tab switches.
const useThread = create<{ turns: Turn[]; deep: boolean; push: (t: Turn) => void; clear: () => void; setDeep: (v: boolean) => void }>((set) => ({
  turns: [],
  deep: false,
  setDeep: (deep) => set({ deep }),
  push: (t) => set((s) => ({ turns: [...s.turns, t] })),
  clear: () => set({ turns: [] }),
}));

const EXAMPLES = ["Where is authentication handled, and how?", "What changed in the latest React release?", "How should I rate-limit this API in production?"];

function Question({ text }: { text: string }) {
  return (
    <div className="flex justify-end">
      <div className="max-w-[85%] whitespace-pre-wrap rounded-[12px] rounded-br-[4px] border border-hairline bg-white/[0.04] px-3.5 py-2 text-[13px] leading-relaxed text-zinc-100">{text}</div>
    </div>
  );
}

export default function AskPanel() {
  const { detail, setError } = useWorkspace();
  const { turns, push, clear, deep, setDeep } = useThread();
  const [q, setQ] = useState("");
  const [pending, setPending] = useState<string | null>(null);
  const [handle, setHandle] = useState<string | null>(null);
  const stream = useLlmStream(handle);
  const end = useRef<HTMLDivElement>(null);
  const streaming = !!handle && !stream.done;

  useEffect(() => {
    if (handle && stream.done && pending !== null) {
      push({ question: pending, answer: stream.text, sources: stream.sources, error: stream.error, provider: stream.provider });
      setPending(null);
      setHandle(null);
    }
  }, [handle, stream, pending, push]);

  useEffect(() => {
    end.current?.scrollIntoView({ block: "end", behavior: "smooth" });
  }, [turns.length, pending, stream.text.length > 0]);

  const ask = async (text: string) => {
    const question = text.trim();
    if (!question || pending !== null) return;
    setQ("");
    setPending(question);
    try {
      const history = turns.filter((t) => !t.error).map(({ question, answer }) => ({ question, answer }));
      setHandle(await api.ask(detail?.project.id ?? null, question, history, deep));
    } catch (e) {
      setPending(null);
      setError(e);
    }
  };

  return (
    <div className="mx-auto flex max-w-[880px] flex-col gap-5">
      <Panel
        title="Ask"
        description={
          detail
            ? `Answers use ${detail.project.name}'s indexed code plus live web search for anything outside the repo.`
            : "No project selected: answers use live web search and model knowledge."
        }
        actions={turns.length > 0 && !pending && <Button size="sm" variant="subtle" onClick={clear}>New thread</Button>}
      >
        {turns.length === 0 && pending === null ? (
          <Empty icon={MessageSquareText} title="Ask about the code or anything beyond it">
            <span className="mt-3 flex flex-wrap justify-center gap-1.5">
              {EXAMPLES.map((e) => (
                <button key={e} onClick={() => void ask(e)} className="rounded-full border border-hairline px-3 py-1 text-[12px] text-zinc-300 transition-colors hover:border-hairline-strong hover:text-zinc-50">
                  {e}
                </button>
              ))}
            </span>
          </Empty>
        ) : (
          <div className="flex flex-col gap-5">
            {turns.map((t, i) => (
              <div key={i} className="flex flex-col gap-3">
                <Question text={t.question} />
                <div>
                  {t.error ? <InlineError>{t.error}</InlineError> : <Markdown text={t.answer} />}
                  <WebSources sources={t.sources} />
                  {!t.error && (
                    <div className="mt-2 flex items-center gap-2 text-[11.5px] text-mute">
                      <CopyButton text={t.answer} />
                      {t.provider && <span>{t.provider}</span>}
                    </div>
                  )}
                </div>
              </div>
            ))}
            {pending !== null && (
              <div className="flex flex-col gap-3">
                <Question text={pending} />
                <div className={streaming && stream.text ? "caret-blink" : ""}>
                  {stream.text ? (
                    <Markdown text={stream.text} />
                  ) : (
                    <>
                      {deep && <div className="mb-2 flex items-center gap-1.5 text-[12px] text-mute"><Layers size={13} className="animate-pulse text-accent" /> Searching and reading pages…</div>}
                      <SkeletonLines lines={3} />
                    </>
                  )}
                  <WebSources sources={stream.sources} />
                  <div className="mt-2 flex flex-wrap items-center gap-1.5">
                    <StreamMeta stream={stream} live={streaming} />
                  </div>
                </div>
              </div>
            )}
            <div ref={end} />
          </div>
        )}
      </Panel>

      <div className="surface sticky bottom-4 rounded-[14px] p-2">
        <div className="flex items-end gap-2">
          <textarea
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void ask(q);
              }
            }}
            rows={2}
            placeholder={turns.length ? "Ask a follow-up…" : "Ask a question. Enter to send, Shift+Enter for a new line."}
            aria-label="Question"
            className="max-h-48 min-h-[44px] flex-1 resize-none bg-transparent px-2.5 py-2 text-[13px] leading-relaxed text-zinc-100 outline-none placeholder:text-mute"
          />
          {streaming ? (
            <Button variant="danger" onClick={() => handle && api.streamCancel(handle)} aria-label="Stop answer">
              <Square size={12} /> Stop
            </Button>
          ) : (
            <Button variant="primary" onClick={() => void ask(q)} disabled={!q.trim() || pending !== null} aria-label="Send question">
              <ArrowUp size={15} /> Ask
            </Button>
          )}
        </div>
        <div className="flex items-center gap-2 px-1.5 pb-0.5 pt-1.5 text-[11px] text-mute">
          <button
            type="button"
            aria-pressed={deep}
            onClick={() => setDeep(!deep)}
            title="Search and read full pages (Firecrawl). Slower, more thorough."
            className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1 transition-colors ${deep ? "border-accent/40 bg-accent/[0.08] text-accent" : "border-hairline text-zinc-400 hover:border-hairline-strong hover:text-zinc-200"}`}
          >
            <Layers size={12} /> Deep web
          </button>
          <span className="flex items-center gap-1"><Globe size={12} /> {deep ? "Reads full result pages before answering." : "Fast: live search snippets. Paste a link to have it read."}</span>
        </div>
      </div>
    </div>
  );
}
