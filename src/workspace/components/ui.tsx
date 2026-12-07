import type { LucideIcon } from "lucide-react";
import { Check, Copy, FolderGit2, Globe } from "lucide-react";
import { open } from "@tauri-apps/plugin-shell";
import type { StreamState } from "../../shared/ipc";
import type { WebSource } from "../../shared/types";
import { useEffect, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import StreamMarkdown from "../../shared/StreamMarkdown";

export const spring = { type: "spring", stiffness: 420, damping: 32 } as const;

export function Panel({ title, description, actions, children, className = "" }: { title?: ReactNode; description?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={`surface rounded-[14px] p-5 ${className}`}>
      {(title || actions) && (
        <header className="mb-4 flex items-start justify-between gap-4">
          <div className="min-w-0">
            <h2 className="truncate text-[14px] font-semibold text-ink">{title}</h2>
            {description && <p className="mt-0.5 text-[12px] text-mute">{description}</p>}
          </div>
          <div className="flex shrink-0 items-center gap-2">{actions}</div>
        </header>
      )}
      {children}
    </section>
  );
}

type Variant = "primary" | "ghost" | "danger" | "amber" | "subtle";
type Size = "sm" | "md";
export function Button({ variant = "ghost", size = "md", className = "", ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: Size }) {
  const v: Record<Variant, string> = {
    primary: "bg-cyan text-obsidian font-semibold border-cyan shadow-[0_1px_0_rgb(255_255_255/0.35)_inset,0_6px_20px_-8px_rgb(34_211_238/0.55)] hover:bg-[#45dcf2]",
    ghost: "bg-white/[0.04] text-zinc-200 border-hairline hover:bg-white/[0.08] hover:border-hairline-strong hover:text-white",
    subtle: "bg-transparent text-mute border-transparent hover:bg-white/[0.05] hover:text-zinc-100",
    danger: "bg-crimson/10 text-[#f87171] border-crimson/35 hover:bg-crimson/20",
    amber: "bg-amber/10 text-amber border-amber/35 hover:bg-amber/20",
  };
  const s = size === "sm" ? "h-7 px-2.5 text-[12px] gap-1.5 rounded-[8px]" : "h-8 px-3.5 text-[12.5px] gap-2 rounded-[10px]";
  return (
    <button
      {...p}
      className={`inline-flex select-none items-center justify-center whitespace-nowrap border font-medium transition-[background-color,border-color,color,transform,box-shadow] duration-150 ease-[cubic-bezier(0.32,0.72,0,1)] active:scale-[0.97] disabled:pointer-events-none disabled:opacity-35 ${s} ${v[variant]} ${className}`}
    />
  );
}

/** Two-step destructive action: first click arms, second confirms; disarms after 3 s. */
export function ConfirmButton({ onConfirm, children, label = "Confirm", ...p }: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick"> & { onConfirm: () => void; label?: string }) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const t = setTimeout(() => setArmed(false), 3000);
    return () => clearTimeout(t);
  }, [armed]);
  return (
    <Button {...p} variant={armed ? "danger" : "ghost"} onClick={() => (armed ? (setArmed(false), onConfirm()) : setArmed(true))}>
      {armed ? label : children}
    </Button>
  );
}

export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-[12px] font-medium text-zinc-300">{label}</span>
      {children}
      {hint && <span className="text-[11.5px] leading-snug text-mute">{hint}</span>}
    </label>
  );
}

export const inputCls = "field h-8 rounded-[10px] px-3 text-[13px] text-zinc-100 outline-none";
export const textareaCls = "field rounded-[10px] px-3 py-2.5 text-[13px] leading-relaxed text-zinc-100 outline-none resize-y";

export function Markdown({ text }: { text: string }) {
  return (
    <div className="prose-hud text-[13.5px] leading-[1.65] text-zinc-200">
      <StreamMarkdown text={text} />
    </div>
  );
}

type Tone = "zinc" | "cyan" | "amber" | "emerald" | "crimson";
export function Badge({ tone = "zinc", children, dot }: { tone?: Tone; children: ReactNode; dot?: boolean }) {
  const t = {
    zinc: "text-zinc-300 bg-white/[0.04] border-hairline",
    cyan: "text-cyan bg-cyan/[0.08] border-cyan/25",
    amber: "text-amber bg-amber/[0.08] border-amber/25",
    emerald: "text-emerald bg-emerald/[0.08] border-emerald/25",
    crimson: "text-[#f87171] bg-crimson/[0.08] border-crimson/25",
  }[tone];
  return (
    <span className={`tnum inline-flex h-[22px] items-center gap-1.5 rounded-full border px-2 text-[11px] font-medium ${t}`}>
      {dot && <span className="size-1.5 rounded-full bg-current" />}
      {children}
    </span>
  );
}

export const severityTone = (s: string) => (s === "blocker" ? "crimson" : s === "major" ? "amber" : s === "praise" ? "emerald" : "zinc") as Tone;

/** Empty state that teaches the next step. */
export function Empty({ icon: Icon, title, children, action }: { icon?: LucideIcon; title?: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 rounded-[12px] border border-dashed border-hairline-strong/60 px-6 py-10 text-center">
      {Icon && (
        <span className="mb-1 grid size-10 place-items-center rounded-full border border-hairline bg-white/[0.03] text-mute">
          <Icon size={18} />
        </span>
      )}
      {title && <p className="text-[13px] font-medium text-zinc-200">{title}</p>}
      {children && <p className="max-w-[46ch] text-[12.5px] leading-relaxed text-mute">{children}</p>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

export function Progress({ value, label }: { value: number | null; label?: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5">
      <div className="relative h-1 overflow-hidden rounded-full bg-white/[0.06]">
        {value === null ? (
          <div className="skeleton absolute inset-0 !rounded-full !bg-[linear-gradient(90deg,transparent,rgb(34_211_238/0.6),transparent)]" />
        ) : (
          <div className="h-full rounded-full bg-cyan transition-[width] duration-300 ease-[cubic-bezier(0.16,1,0.3,1)]" style={{ width: `${Math.max(2, Math.min(100, value))}%` }} />
        )}
      </div>
      {label && <div className="truncate text-[11.5px] text-mute">{label}</div>}
    </div>
  );
}

export function SkeletonLines({ lines = 4 }: { lines?: number }) {
  return (
    <div className="flex flex-col gap-2.5" aria-busy="true">
      {Array.from({ length: lines }, (_, i) => (
        <div key={i} className="skeleton h-3" style={{ width: `${92 - ((i * 17) % 40)}%` }} />
      ))}
    </div>
  );
}

export function CopyButton({ text, label = "Copy" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  return (
    <Button
      size="sm"
      disabled={!text}
      onClick={() => {
        copy(text);
        setDone(true);
        setTimeout(() => setDone(false), 1400);
      }}
    >
      {done ? <Check size={13} className="text-emerald" /> : <Copy size={13} />} {done ? "Copied" : label}
    </Button>
  );
}

export function copy(text: string) {
  void navigator.clipboard.writeText(text);
}

export function NoProject() {
  return (
    <Empty icon={FolderGit2} title="No project selected">
      Pick a project in the sidebar, or create one under Repo &amp; Rubric. This page works on the selected project.
    </Empty>
  );
}

export function InlineError({ children }: { children: ReactNode }) {
  return <div role="alert" className="mb-4 rounded-[10px] border border-crimson/30 bg-crimson/[0.06] px-3 py-2 text-[12.5px] text-[#fca5a5]">{children}</div>;
}

/** Provider + token usage badges for an LLM stream. */
export function StreamMeta({ stream, live }: { stream: StreamState; live?: boolean }) {
  return (
    <>
      {live && <Badge tone="cyan" dot>Streaming</Badge>}
      {stream.provider && <Badge>{stream.provider}</Badge>}
      {stream.usage && (
        <Badge>
          {stream.usage.input_tokens.toLocaleString()} in · {stream.usage.cached_tokens.toLocaleString()} cached · {stream.usage.output_tokens.toLocaleString()} out
        </Badge>
      )}
    </>
  );
}

const host = (u: string) => {
  try {
    return new URL(u).hostname.replace(/^www\./, "");
  } catch {
    return u;
  }
};

/** Numbered web citations; opens in the system browser. */
export function WebSources({ sources }: { sources: WebSource[] }) {
  if (sources.length === 0) return null;
  return (
    <div className="mt-4 border-t border-hairline pt-3">
      <div className="mb-2 flex items-center gap-1.5 text-[11.5px] text-mute">
        <Globe size={13} /> Web sources
      </div>
      <ol className="flex flex-wrap gap-1.5">
        {sources.map((s, i) => {
          const h = host(s.url);
          const showHost = h !== s.title && !h.includes("vertexaisearch");
          return (
            <li key={s.url} className="min-w-0">
              <button
                type="button"
                onClick={() => void open(s.url)}
                title={s.url}
                className="flex max-w-[300px] items-center gap-1.5 rounded-[7px] border border-hairline bg-white/[0.02] px-2 py-1 text-[11.5px] text-zinc-300 transition-colors hover:border-hairline-strong hover:text-white"
              >
                <span className="tnum font-mono text-[10px] text-cyan">{i + 1}</span>
                <span className="truncate">{s.title || h}</span>
                {showHost && <span className="shrink-0 text-mute">{h}</span>}
              </button>
            </li>
          );
        })}
      </ol>
    </div>
  );
}
