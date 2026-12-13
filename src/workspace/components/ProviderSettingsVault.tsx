import { ArrowDown, ArrowUp, CheckCircle2, CircleDashed, KeyRound, Loader2, Plug, Save, Trash2, XCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { api, errText } from "../../shared/ipc";
import type { AppInfo, AppSettings, ProviderConfig, ZenModel } from "../../shared/types";
import GitHubPanel from "./GitHubPanel";
import { Badge, Button, ConfirmButton, Field, inputCls, Panel } from "./ui";

const KEYS: { id: string; label: string; role: string }[] = [
  { id: "opencode_zen", label: "OpenCode Zen", role: "LLM · free models (opencode.ai/auth)" },
  { id: "freellmapi", label: "FreeLLMAPI", role: "LLM · local router unified key (127.0.0.1:3001)" },
  { id: "gemini", label: "Google Gemini", role: "LLM" },
  { id: "anthropic", label: "Anthropic", role: "LLM" },
  { id: "openai", label: "OpenAI", role: "LLM" },
  { id: "openrouter", label: "OpenRouter", role: "LLM" },
  { id: "deepgram", label: "Deepgram", role: "Live captions · recommended (instant)" },
  { id: "groq", label: "Groq", role: "Speech · tier 2" },
  { id: "firecrawl", label: "Firecrawl", role: "Web search + page scraping" },
  { id: "tavily", label: "Tavily", role: "Web search · fallback" },
];

type Msg = { tone: "ok" | "err" | "busy"; text: string };

export default function ProviderSettingsVault() {
  const [vault, setVault] = useState<Record<string, boolean>>({});
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [savedJson, setSavedJson] = useState("");
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [msg, setMsg] = useState<Record<string, Msg>>({});
  const [saved, setSaved] = useState(false);
  const [zen, setZen] = useState<ZenModel[]>([]);
  const [freeModels, setFreeModels] = useState<string[]>([]);
  const dirty = !!settings && JSON.stringify(settings) !== savedJson;

  const refresh = async () => {
    setVault(await api.vaultStatus());
    const s = await api.settingsGet();
    setSettings(s);
    setSavedJson(JSON.stringify(s));
    setInfo(await api.appInfo());
  };
  useEffect(() => {
    void refresh();
    api.zenModels().then(setZen, () => {}); // offline: the field stays free text
    api.freellmapiModels().then((ms) => setFreeModels(ms.map((m) => m.id)), () => {}); // local router down / no key: free text
  }, []);

  const note = (k: string, m: Msg | null) => setMsg((all) => {
    const next = { ...all };
    if (m) next[k] = m;
    else delete next[k];
    return next;
  });
  const saveKey = async (id: string) => {
    try {
      await api.vaultSave(id, drafts[id] ?? "");
      setDrafts((d) => ({ ...d, [id]: "" }));
      note(id, null);
      setVault(await api.vaultStatus());
      if (id === "freellmapi") api.freellmapiModels().then((ms) => setFreeModels(ms.map((m) => m.id)), () => {});
    } catch (e) {
      note(id, { tone: "err", text: errText(e) });
    }
  };
  const updateProvider = (i: number, patch: Partial<ProviderConfig>) =>
    setSettings((s) => s && { ...s, providers: s.providers.map((p, j) => (j === i ? { ...p, ...patch } : p)) });
  const move = (i: number, d: -1 | 1) =>
    setSettings((s) => {
      if (!s) return s;
      const p = [...s.providers];
      const j = i + d;
      if (j < 0 || j >= p.length) return s;
      [p[i], p[j]] = [p[j], p[i]];
      return { ...s, providers: p };
    });
  const save = async () => {
    if (!settings) return;
    await api.settingsSave(settings);
    setSavedJson(JSON.stringify(settings));
    setSaved(true);
    setTimeout(() => setSaved(false), 1500);
  };
  const test = async (label: string) => {
    if (settings) await save();
    note(label, { tone: "busy", text: "Sending a test prompt…" });
    try {
      note(label, { tone: "ok", text: await api.providerTest(label) });
    } catch (e) {
      note(label, { tone: "err", text: errText(e) });
    }
  };

  const saveBtn = (
    <Button variant={dirty ? "primary" : "ghost"} size="sm" onClick={save} disabled={!dirty && !saved}>
      {saved ? <CheckCircle2 size={13} /> : <Save size={13} />} {saved ? "Saved" : dirty ? "Save changes" : "Saved"}
    </Button>
  );

  return (
    <div className="grid grid-cols-1 gap-5 xl:grid-cols-[440px_1fr]">
      <div className="flex flex-col gap-5">
        <Panel
          title="Credential vault"
          description="Keys go only to Windows Credential Manager under AegisDesk:<provider>. They never touch SQLite, files or logs."
          actions={<KeyRound size={16} className="text-mute" />}
        >
          <div className="-mx-1 flex flex-col">
            {KEYS.map((k) => (
              <div key={k.id} className="flex flex-col gap-1.5 border-t border-hairline px-1 py-3 first:border-t-0 first:pt-0">
                <div className="flex items-center gap-3">
                  <span className={`size-2 shrink-0 rounded-full ${vault[k.id] ? "bg-ok" : "bg-zinc-700"}`} title={vault[k.id] ? "Key stored. Paste a new one to replace it." : "No key"} />
                  <div className="w-32 shrink-0 leading-tight">
                    <div className="text-[13px] text-zinc-100">{k.label}</div>
                    <div className="text-[11.5px] text-mute">{k.role}</div>
                  </div>
                  <input
                    type="password"
                    autoComplete="off"
                    aria-label={`${k.label} API key`}
                    className={`${inputCls} min-w-0 flex-1 font-mono !text-[12px]`}
                    placeholder={vault[k.id] ? "Stored ••••••" : "Paste API key"}
                    value={drafts[k.id] ?? ""}
                    onChange={(e) => setDrafts((d) => ({ ...d, [k.id]: e.target.value }))}
                    onKeyDown={(e) => e.key === "Enter" && drafts[k.id] && void saveKey(k.id)}
                  />
                  <Button variant={drafts[k.id] ? "primary" : "ghost"} disabled={!drafts[k.id]} onClick={() => saveKey(k.id)} aria-label={`Save ${k.label} key`}>
                    <Save size={13} />
                  </Button>
                  <ConfirmButton
                    disabled={!vault[k.id]}
                    label="Remove?"
                    aria-label={`Remove ${k.label} key`}
                    onConfirm={async () => {
                      await api.vaultDelete(k.id);
                      setVault(await api.vaultStatus());
                    }}
                  >
                    <Trash2 size={13} />
                  </ConfirmButton>
                </div>
                {msg[k.id] && <span className="pl-5 text-[12px] text-err">{msg[k.id].text}</span>}
              </div>
            ))}
          </div>
        </Panel>
        {settings && <GitHubPanel settings={settings} setSettings={setSettings} save={save} />}
        {info && (
          <Panel title="Local engines" description="Offline fallbacks used when cloud speech is unavailable.">
            <div className="flex flex-col gap-2.5 text-[12.5px]">
              {(
                [
                  ["whisper-server sidecar", info.whisper_sidecar, "missing"],
                  ["Whisper model", info.whisper_model, "missing"],
                  ["Silero VAD", info.silero_vad, "energy fallback"],
                ] as const
              ).map(([label, ok, miss]) => (
                <div key={label} className="flex items-center gap-2.5">
                  {ok ? <CheckCircle2 size={15} className="text-ok" /> : <CircleDashed size={15} className="text-warn" />}
                  <span className="text-zinc-200">{label}</span>
                  <span className={`ml-auto ${ok ? "text-mute" : "text-warn"}`}>{ok ? "Ready" : miss}</span>
                </div>
              ))}
            </div>
            <dl className="mt-4 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 border-t border-hairline pt-4 text-[12px]">
              <dt className="text-mute">Data</dt>
              <dd className="truncate font-mono text-[11.5px] text-zinc-300">{info.data_dir}</dd>
              <dt className="text-mute">Patches</dt>
              <dd className="truncate font-mono text-[11.5px] text-zinc-300">{info.patches_dir}</dd>
            </dl>
            {!(info.whisper_sidecar && info.whisper_model) && (
              <p className="mt-3 text-[12px] leading-relaxed text-mute">
                Run <code className="rounded-[5px] bg-black/40 px-1.5 py-0.5 font-mono text-[11.5px] text-zinc-200">scripts/fetch-whisper-sidecar.ps1</code> to download the missing engines.
              </p>
            )}
          </Panel>
        )}
      </div>
      {settings && (
        <div className="flex flex-col gap-5">
          <Panel title="LLM fallback chain" description="Requests go to the first enabled provider. On failure they fall through in order." actions={saveBtn}>
            <ol className="flex flex-col gap-2">
              {settings.providers.map((p, i) => {
                const m = msg[p.label];
                const keyed = !p.credential_id || vault[p.credential_id];
                return (
                  <li key={p.label} className={`rounded-[12px] border p-3.5 transition-colors ${p.enabled ? "border-hairline bg-black/25" : "border-hairline/50 bg-transparent opacity-60"}`}>
                    <div className="flex items-center gap-3">
                      <span className="tnum grid size-6 shrink-0 place-items-center rounded-full border border-hairline font-mono text-[11px] text-mute">{i + 1}</span>
                      <Switch checked={p.enabled} onChange={(v) => updateProvider(i, { enabled: v })} label={`Enable ${p.label}`} />
                      <span className="text-[13px] font-medium text-zinc-50">{p.label}</span>
                      <Badge>{p.kind}</Badge>
                      {p.credential_id && <Badge tone={keyed ? "ok" : "err"} dot>{keyed ? "Key stored" : "No key"}</Badge>}
                      <div className="ml-auto flex gap-1">
                        <Button size="sm" variant="subtle" disabled={i === 0} onClick={() => move(i, -1)} aria-label={`Move ${p.label} up`}><ArrowUp size={13} /></Button>
                        <Button size="sm" variant="subtle" disabled={i === settings.providers.length - 1} onClick={() => move(i, 1)} aria-label={`Move ${p.label} down`}><ArrowDown size={13} /></Button>
                        <Button size="sm" disabled={m?.tone === "busy"} onClick={() => test(p.label)}>
                          {m?.tone === "busy" ? <Loader2 size={13} className="animate-spin" /> : <Plug size={13} />} Test
                        </Button>
                      </div>
                    </div>
                    <div className="mt-3 grid grid-cols-[1fr_1.4fr] gap-2 pl-9">
                      <input
                        aria-label={`${p.label} model`}
                        list={p.base_url.includes("opencode.ai") ? "zen-models" : p.credential_id === "freellmapi" ? "freellmapi-models" : undefined}
                        className={`${inputCls} font-mono !text-[12px]`}
                        value={p.model}
                        onChange={(e) => updateProvider(i, { model: e.target.value })}
                      />
                      <input aria-label={`${p.label} base URL`} className={`${inputCls} font-mono !text-[12px]`} value={p.base_url} onChange={(e) => updateProvider(i, { base_url: e.target.value })} />
                    </div>
                    {m && m.tone !== "busy" && (
                      <div className={`mt-2 flex items-start gap-1.5 pl-9 text-[12px] ${m.tone === "ok" ? "text-ok" : "text-err"}`}>
                        {m.tone === "ok" ? <CheckCircle2 size={13} className="mt-[2px]" /> : <XCircle size={13} className="mt-[2px]" />}
                        <span className="min-w-0 break-words">{m.text}</span>
                      </div>
                    )}
                  </li>
                );
              })}
            </ol>
            <datalist id="zen-models">
              {zen.map((m) => (
                <option key={m.id} value={m.id}>{`${m.name}${m.free ? " · free" : ""}`}</option>
              ))}
            </datalist>
            <datalist id="freellmapi-models">
              {freeModels.map((id) => (
                <option key={id} value={id} />
              ))}
            </datalist>
            <p className="mt-3 text-[12px] leading-relaxed text-mute">
              <span className="font-medium text-zinc-300">FreeLLMAPI</span> runs locally (desktop app or Docker from{" "}
              <code className="rounded-[5px] bg-black/40 px-1.5 py-0.5 font-mono text-[11.5px] text-zinc-200">github.com/tashfeenahmed/freellmapi</code>
              ), pooling free provider tiers behind one{" "}
              <code className="rounded-[5px] bg-black/40 px-1.5 py-0.5 font-mono text-[11.5px] text-zinc-200">http://127.0.0.1:3001/v1</code>{" "}
              endpoint. Start it, add your free provider keys on its Keys page, paste its unified{" "}
              <code className="rounded-[5px] bg-black/40 px-1.5 py-0.5 font-mono text-[11.5px] text-zinc-200">freellmapi-…</code>{" "}
              key above, then enable a FreeLLMAPI row and move it up the chain. The model field lists ready
              flash/coder models live from your router; <code className="rounded-[5px] bg-black/40 px-1.5 py-0.5 font-mono text-[11.5px] text-zinc-200">auto:fast</code>{" "}
              lets the router pick the fastest ready model per request.
            </p>
          </Panel>
          <Panel title="Live walkthrough" description="Speech, screen context and HUD behaviour for the overlay." actions={saveBtn}>
            <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
              <div className="flex flex-col gap-4">
                <Field label="Speech-to-text">
                  <select className={inputCls} value={settings.stt_preference} onChange={(e) => setSettings({ ...settings, stt_preference: e.target.value as AppSettings["stt_preference"] })}>
                    <option value="auto">Auto: Deepgram, then Groq, then local</option>
                    <option value="cloud">Cloud only</option>
                    <option value="local">Local whisper-server only</option>
                  </select>
                </Field>
                <Field label="Local whisper model" hint="Larger models are more accurate and slower.">
                  <select className={`${inputCls} font-mono !text-[12px]`} value={settings.whisper_model} onChange={(e) => setSettings({ ...settings, whisper_model: e.target.value })}>
                    {["ggml-tiny.en-q5_1.bin", "ggml-base.en-q5_1.bin", "ggml-small.en-q5_1.bin"].map((m) => <option key={m}>{m}</option>)}
                  </select>
                </Field>
                <Field label="HUD opacity">
                  <div className="flex items-center gap-3">
                    <input type="range" min={0.3} max={1} step={0.02} value={settings.hud_opacity} onChange={(e) => setSettings({ ...settings, hud_opacity: Number(e.target.value) })} className="flex-1 accent-accent" />
                    <span className="tnum w-10 text-right font-mono text-[12px] text-zinc-300">{Math.round(settings.hud_opacity * 100)}%</span>
                  </div>
                </Field>
              </div>
              <div className="flex flex-col">
                {(
                  [
                    ["web_search", "Live web search", "Answer questions beyond the repo. Gemini and Claude search natively; other models get Firecrawl, Tavily or DuckDuckGo results. Pasted links are scraped."],
                    ["auto_answer", "Auto-answer", "Answer detected questions without a hotkey."],
                    ["ocr_enabled", "Screen OCR", "Read the foreground window locally for context."],
                    ["capture_candidate_mic", "Capture my microphone", "Transcribe your side as the candidate channel."],
                    ["safety_autohide", "Safety auto-hide", "Hide the HUD if capture exclusion cannot be verified."],
                  ] as const
                ).map(([k, label, hint]) => (
                  <div key={k} className="flex items-start gap-3 border-t border-hairline py-3 first:border-t-0 first:pt-0">
                    <div className="flex-1">
                      <div className="text-[13px] text-zinc-100">{label}</div>
                      <div className="text-[12px] text-mute">{hint}</div>
                    </div>
                    <Switch checked={settings[k]} onChange={(v) => setSettings({ ...settings, [k]: v })} label={label} />
                  </div>
                ))}
              </div>
            </div>
          </Panel>
        </div>
      )}
    </div>
  );
}

function Switch({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return (
    <button
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      className={`relative h-[18px] w-8 shrink-0 rounded-full border transition-colors duration-200 ${checked ? "border-accent/60 bg-accent/80" : "border-hairline-strong bg-white/[0.06]"}`}
    >
      <span className={`absolute left-0 top-[2px] size-3 rounded-full bg-white shadow-[0_1px_2px_rgb(0_0_0/0.5)] transition-transform duration-200 ease-[cubic-bezier(0.32,0.72,0,1)] ${checked ? "translate-x-[15px]" : "translate-x-[2px]"}`} />
    </button>
  );
}
