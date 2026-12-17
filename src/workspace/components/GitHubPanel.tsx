import { open } from "@tauri-apps/plugin-shell";
import { Copy, Github, Loader2, LogOut, Terminal } from "lucide-react";
import { useEffect, useState } from "react";
import { api, errText } from "../../shared/ipc";
import type { AppSettings, DeviceCode, GithubStatus } from "../../shared/types";
import { Badge, Button, copy, Field, inputCls, InlineError, Panel } from "./ui";

/** GitHub sign-in: device code (needs your OAuth App's Client ID), GitHub CLI import, or a pasted token. */
export default function GitHubPanel({ settings, setSettings, save }: { settings: AppSettings; setSettings: (s: AppSettings) => void; save: () => Promise<void> }) {
  const [status, setStatus] = useState<GithubStatus | null>(null);
  const [code, setCode] = useState<DeviceCode | null>(null);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const refresh = () => api.githubStatus().then(setStatus, (e) => setErr(errText(e)));
  useEffect(() => {
    void refresh();
  }, []);

  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setErr(null);
    try {
      await f();
      await refresh();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
      setCode(null);
    }
  };

  const deviceSignIn = () =>
    run(async () => {
      await save(); // the backend reads the Client ID from saved settings
      const c = await api.githubDeviceStart();
      setCode(c);
      copy(c.user_code);
      await open(c.verification_uri);
      await api.githubDeviceWait(c);
    });

  return (
    <Panel
      title="GitHub"
      description="Sign in and your own non-fork repositories auto-clone + index in the background (sidebar shows live status). Repos are shallow-cloned into AegisDesk's own cache; the token stays in Credential Manager."
      actions={<Github size={16} className="text-mute" />}
    >
      {status?.login ? (
        <div className="flex items-center gap-3">
          <Badge tone="ok" dot>
            Signed in as {status.login}
          </Badge>
          <Button size="sm" variant="subtle" className="ml-auto" onClick={() => run(() => api.vaultDelete("github"))}>
            <LogOut size={13} /> Sign out
          </Button>
        </div>
      ) : (
        <div className="flex flex-col gap-4">
          <Field label="OAuth App Client ID" hint="github.com → Settings → Developer settings → OAuth Apps → New (any URLs), tick 'Enable Device Flow', copy the Client ID.">
            <input className={`${inputCls} font-mono !text-[12px]`} value={settings.github_client_id} onChange={(e) => setSettings({ ...settings, github_client_id: e.target.value.trim() })} placeholder="Ov23li…" />
          </Field>
          <div className="flex flex-wrap gap-2">
            <Button variant="primary" disabled={busy || !settings.github_client_id} onClick={deviceSignIn}>
              {busy && code ? <Loader2 size={14} className="animate-spin" /> : <Github size={14} />} Sign in with GitHub
            </Button>
            <Button disabled={busy} onClick={() => run(api.githubImportGh)} title="Use your existing `gh auth login`">
              <Terminal size={14} /> Use GitHub CLI login
            </Button>
          </div>
          {code && (
            <div className="flex items-center gap-3 rounded-[12px] border border-accent/30 bg-accent/[0.06] px-3.5 py-3">
              <div className="flex-1 text-[12.5px] text-zinc-300">
                Enter this code on the GitHub page that just opened (it's on your clipboard). Waiting for approval…
              </div>
              <button className="flex items-center gap-1.5 font-mono text-[18px] tracking-[0.12em] text-zinc-50" onClick={() => copy(code.user_code)} title="Copy code">
                {code.user_code} <Copy size={13} className="text-mute" />
              </button>
            </div>
          )}
          <Field label="…or paste a token" hint="Fine-grained token with read access to Contents and Metadata.">
            <div className="flex gap-2">
              <input type="password" className={`${inputCls} flex-1 font-mono !text-[12px]`} value={token} onChange={(e) => setToken(e.target.value)} placeholder="github_pat_…" autoComplete="off" />
              <Button
                disabled={busy || !token.trim()}
                onClick={() =>
                  run(async () => {
                    await api.githubSetToken(token);
                    setToken("");
                  })
                }
              >
                Save
              </Button>
            </div>
          </Field>
        </div>
      )}
      {err && <InlineError>{err}</InlineError>}
    </Panel>
  );
}
