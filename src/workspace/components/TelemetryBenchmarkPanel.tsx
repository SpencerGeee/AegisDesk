import { Activity, CheckCircle2, Download, FlaskConical, Radio, RefreshCw, XCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { Bar, BarChart, CartesianGrid, Legend, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { api, errText, useEvent } from "../../shared/ipc";
import { ms, usd } from "../../shared/format";
import { useWorkspace } from "../../shared/stores/workspace";
import type { RagEvalReport, SessionRow, TelemetryView } from "../../shared/types";
import { Badge, Button, Empty, inputCls, Panel } from "./ui";

type Tone = "ok" | "warn" | "bad" | "info" | undefined;
const toneCls: Record<NonNullable<Tone>, string> = { ok: "text-emerald", warn: "text-amber", bad: "text-[#f87171]", info: "text-cyan" };

/** One cell of a hairline-divided stat strip (not a card). */
function Stat({ label, value, sub, tone, big }: { label: string; value: string; sub?: string; tone?: Tone; big?: boolean }) {
  return (
    <div className="flex flex-col gap-1 px-5 py-4">
      <div className="text-[12px] text-mute">{label}</div>
      <div className={`tnum font-semibold tracking-[-0.02em] ${big ? "text-[26px] leading-8" : "text-[18px] leading-6"} ${tone ? toneCls[tone] : "text-white"}`}>{value}</div>
      {sub && <div className="tnum text-[11.5px] text-mute">{sub}</div>}
    </div>
  );
}

const SERIES = [
  { key: "STT", color: "#F59E0B" },
  { key: "Embed", color: "#6366F1" },
  { key: "Search", color: "#22D3EE" },
  { key: "LLM TTFT", color: "#10B981" },
] as const;
const axis = { fill: "#8d8d98", fontSize: 11, fontFamily: "Geist Mono Variable" };

export default function TelemetryBenchmarkPanel() {
  const { selectedId, detail } = useWorkspace();
  const [view, setView] = useState<TelemetryView | null>(null);
  const [sessions, setSessions] = useState<SessionRow[]>([]);
  const [sessionFilter, setSessionFilter] = useState<string>("");
  const [rag, setRag] = useState<RagEvalReport | null>(null);
  const [ragBusy, setRagBusy] = useState(false);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);

  const refresh = async () => {
    setView(await api.telemetryRecent(sessionFilter || undefined, 500));
    setSessions(await api.sessionList());
  };
  useEffect(() => {
    void refresh();
  }, [sessionFilter]);
  useEvent("telemetry:span", () => void refresh());
  const exportTo = async (f: () => Promise<string>) => {
    try {
      setNote({ ok: true, text: `Saved to ${await f()}` });
    } catch (e) {
      setNote({ ok: false, text: errText(e) });
    }
  };

  const s = view?.summary;
  const chart = (view?.events ?? [])
    .slice(0, 30)
    .reverse()
    .map((e, i) => ({
      name: `${e.id ?? i}`,
      STT: e.stt_ms ?? 0,
      Embed: e.rag_embed_ms ?? 0,
      Search: e.rag_search_ms ?? 0,
      "LLM TTFT": e.llm_ttft_ms ?? 0,
    }));

  return (
    <div className="flex flex-col gap-5">
      <Panel
        title="Latency and cost"
        description="Measured per answer in live walkthroughs. Targets: p50 under 1 s, p95 under 1.5 s."
        actions={
          <>
            <select aria-label="Session filter" className={`${inputCls} !h-7 !text-[12px]`} value={sessionFilter} onChange={(e) => setSessionFilter(e.target.value)}>
              <option value="">All sessions</option>
              {sessions.map((x) => <option key={x.id} value={x.id}>{new Date(x.started_at).toLocaleString()} · {x.mode}</option>)}
            </select>
            <Button size="sm" variant="subtle" onClick={refresh} aria-label="Refresh"><RefreshCw size={13} /></Button>
            <Button size="sm" onClick={() => exportTo(() => api.telemetryExport("csv", sessionFilter || undefined))}><Download size={13} /> CSV</Button>
            <Button size="sm" onClick={() => exportTo(() => api.telemetryExport("jsonl", sessionFilter || undefined))}><Download size={13} /> JSONL</Button>
          </>
        }
      >
        {note && (
          <div className={`mb-4 flex items-center gap-2 text-[12px] ${note.ok ? "text-emerald" : "text-[#f87171]"}`}>
            {note.ok ? <CheckCircle2 size={14} /> : <XCircle size={14} />}
            <span className="truncate font-mono text-[11.5px]">{note.text}</span>
          </div>
        )}
        {s && s.ttft.n > 0 ? (
          <div className="overflow-hidden rounded-[12px] border border-hairline bg-black/20">
            <div className="grid grid-cols-2 divide-x divide-hairline md:grid-cols-4">
              <Stat big label="End-to-end TTFT · p50" value={ms(s.ttft.p50)} tone={s.ttft.p50 < 1000 ? "ok" : "warn"} sub={`${s.ttft.n} answers`} />
              <Stat big label="p95" value={ms(s.ttft.p95)} tone={s.ttft.p95 < 1500 ? "ok" : "bad"} sub="target < 1.5 s" />
              <Stat big label="p99" value={ms(s.ttft.p99)} />
              <Stat big label="LLM TTFT · p50" value={ms(s.llm_ttft.p50)} sub="model only" />
            </div>
            <div className="grid grid-cols-2 divide-x divide-hairline border-t border-hairline md:grid-cols-4">
              <Stat label="Cost" value={usd(s.total_cost_usd)} sub={`${s.input_tokens.toLocaleString()} input tokens`} />
              <Stat label="Prompt cache" value={`${s.cache_savings_pct.toFixed(1)}%`} tone="info" sub={`${s.cached_tokens.toLocaleString()} cached tokens`} />
              <Stat label="Audio jitter" value={`${s.mean_jitter_ms.toFixed(2)} ms`} tone={s.mean_jitter_ms < 2.5 ? "ok" : "warn"} sub="target < 2.5 ms" />
              <Stat label="Dropped frames" value={s.dropped_frames.toLocaleString()} tone={s.dropped_frames === 0 ? "ok" : "bad"} />
            </div>
          </div>
        ) : (
          <Empty icon={Activity} title="No measurements yet">
            Every answer in a live walkthrough records a latency span: speech, embedding, search and first token. Launch one from the sidebar to start collecting.
          </Empty>
        )}
      </Panel>

      {chart.length > 0 && (
        <Panel title="Where the time goes" description={`Stacked stage latency for the last ${chart.length} answers, oldest on the left.`}>
          <div className="h-72">
            <ResponsiveContainer>
              <BarChart data={chart} margin={{ left: 4, right: 8, top: 8, bottom: 0 }} barCategoryGap="28%">
                <CartesianGrid stroke="rgba(255,255,255,0.05)" vertical={false} />
                <XAxis dataKey="name" tick={axis} tickLine={false} axisLine={{ stroke: "rgba(255,255,255,0.08)" }} />
                <YAxis tick={axis} tickLine={false} axisLine={false} unit=" ms" width={64} />
                <Tooltip
                  cursor={{ fill: "rgba(255,255,255,0.03)" }}
                  contentStyle={{ background: "#121217", border: "1px solid rgba(255,255,255,.12)", borderRadius: 10, fontSize: 12, fontFamily: "Geist Variable", boxShadow: "0 12px 32px -12px rgba(0,0,0,.8)" }}
                  labelStyle={{ color: "#8d8d98", marginBottom: 4 }}
                  labelFormatter={(l) => `Answer ${l}`}
                  formatter={(v: number) => `${Math.round(v)} ms`}
                />
                <Legend iconType="circle" iconSize={7} wrapperStyle={{ fontSize: 12, color: "#a1a1aa", paddingTop: 8 }} />
                {SERIES.map((x, i) => (
                  <Bar key={x.key} dataKey={x.key} stackId="a" fill={x.color} radius={i === SERIES.length - 1 ? [4, 4, 0, 0] : 0} />
                ))}
              </BarChart>
            </ResponsiveContainer>
          </div>
        </Panel>
      )}

      <Panel
        title="Retrieval benchmark"
        description="Recall@5, MRR and NDCG@5 over the bundled gold set, comparing hybrid RRF with BM25-only and vector-only. The gold set targets the AegisDesk repository, so index it as a project to reproduce."
        actions={
          <Button
            variant="primary"
            size="sm"
            disabled={!selectedId || ragBusy}
            title={selectedId ? undefined : "Select a project first"}
            onClick={async () => {
              if (!selectedId) return;
              setRagBusy(true);
              try {
                setRag(await api.benchRunRag(selectedId));
              } catch (e) {
                setNote({ ok: false, text: errText(e) });
              } finally {
                setRagBusy(false);
              }
            }}
          >
            <FlaskConical size={13} /> {ragBusy ? "Running…" : `Run on ${detail?.project.name ?? "project"}`}
          </Button>
        }
      >
        {rag ? (
          <table className="w-full text-left text-[12.5px]">
            <thead className="text-[11.5px] text-mute [&_th]:pb-2 [&_th]:font-medium">
              <tr><th>Mode</th><th className="text-right">Recall@5</th><th className="text-right">MRR</th><th className="text-right">NDCG@5</th><th className="text-right">Mean search</th></tr>
            </thead>
            <tbody className="font-mono text-[12px]">
              {rag.scores.map((r) => {
                const best = (k: "recall_at_5" | "mrr" | "ndcg_at_5") => r[k] === Math.max(...rag.scores.map((x) => x[k]));
                const cell = (k: "recall_at_5" | "mrr" | "ndcg_at_5") => <td className={`py-2.5 text-right ${best(k) ? "text-emerald" : "text-zinc-300"}`}>{r[k].toFixed(3)}</td>;
                return (
                  <tr key={r.mode} className="border-t border-hairline">
                    <td className="py-2.5 font-sans">{r.mode === "hybrid" ? <Badge tone="cyan">Hybrid RRF</Badge> : <span className="text-zinc-300">{r.mode === "bm25" ? "BM25 only" : "Vector only"}</span>}</td>
                    {cell("recall_at_5")}
                    {cell("mrr")}
                    {cell("ndcg_at_5")}
                    <td className="py-2.5 text-right text-zinc-400">{r.mean_search_ms.toFixed(1)} ms</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        ) : (
          <p className="text-[12.5px] text-mute">{ragBusy ? "Running 34 gold queries in three modes…" : "Not run yet. Best score per metric is highlighted."}</p>
        )}
      </Panel>

      <Panel title="Live sessions" description="Export a transcript with its answers as Markdown or JSON.">
        {sessions.length === 0 ? (
          <Empty icon={Radio} title="No sessions yet">Sessions appear here once you launch the overlay.</Empty>
        ) : (
          <div className="-mx-2 flex flex-col">
            {sessions.map((x) => (
              <div key={x.id} className="flex items-center gap-3 rounded-[8px] px-2 py-2 text-[12.5px] transition-colors hover:bg-white/[0.03]">
                <span className={`size-1.5 rounded-full ${x.ended_at ? "bg-zinc-700" : "bg-emerald shadow-[0_0_8px_rgb(16_185_129/0.8)]"}`} />
                <span className="tnum text-zinc-200">{new Date(x.started_at).toLocaleString()}</span>
                <Badge tone={x.mode === "bound" ? "cyan" : "zinc"}>{x.mode === "bound" ? "Project-bound" : "Standalone"}</Badge>
                <span className="truncate font-mono text-[11.5px] text-mute">{x.llm_model}</span>
                {!x.ended_at && <Badge tone="emerald">Live</Badge>}
                <div className="ml-auto flex gap-1">
                  <Button size="sm" variant="subtle" onClick={() => exportTo(() => api.exportTranscript(x.id, "md"))}><Download size={12} /> .md</Button>
                  <Button size="sm" variant="subtle" onClick={() => exportTo(() => api.exportTranscript(x.id, "json"))}><Download size={12} /> .json</Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </Panel>
    </div>
  );
}
