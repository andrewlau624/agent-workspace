// A project's connected sources: its GitHub pull requests and issues, Linear issues and links, each with its service's
// mark. The section exists only when there is a source; adding one is an action (the project's "…" and Generate),
// never an empty section. A pull request opens as the project's PR tab; anything else opens in the browser.
import { useEffect, useRef, useState } from "react";
import { api } from "../../api";
import { BrandMark } from "../../components/BrandMark";
import { Button, Dialog, Empty, Icon, Menu, QueryError, Segmented } from "../../components/ui";
import { humanError } from "../../lib/errors";
import { useQuery } from "../../lib/hooks";
import { parseRef } from "../../lib/refs";
import type { SourceCandidate } from "../../sourcesApi";
import type { LinkedItem, ProjectResource } from "../../types";

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
/** What a pull request's one quiet phrase is built from. */
export type PrState = Pick<LinkedItem, "upstream_state" | "review_decision" | "unresolved_threads" | "checks_total" | "checks_failed" | "checks_passed" | "checks_running" | "merge_state">;
const decided = (p: PrState, decision: string) => p.review_decision?.toLowerCase() === decision;
export function prText(p: PrState): string {
  if (p.upstream_state === "merged") return "Merged";
  if (p.upstream_state === "closed") return "Closed";
  if (p.checks_failed > 0) return `${plural(p.checks_failed, "check")} failed`;
  if (p.checks_running > 0) return "Checks running";
  // Cancelled, skipped, neutral and stale runs are not passes.
  if (p.checks_passed < p.checks_total) return `${p.checks_passed} of ${p.checks_total} checks passed`;
  if (decided(p, "changes_requested")) return "Changes requested";
  if ((p.unresolved_threads ?? 0) > 0) return plural(p.unresolved_threads!, "unresolved thread");
  if (decided(p, "approved")) return "Approved";
  if (p.checks_total > 0) return p.merge_state === "blocked" || p.merge_state === "dirty" || p.merge_state === "behind" ? "Checks passed, cannot merge yet" : "Checks passed";
  return "Open";
}

export const isSource = (r: ProjectResource) => r.kind === "github" || r.kind === "linear" || r.kind === "url";

const host = (url: string) => {
  try {
    return new URL(url).host.replace(/^www\./, "");
  } catch {
    return url;
  }
};
/** The service a web page belongs to, for its mark: notion.so → notion, docs.google.com → googledocs. */
function hostBrand(h: string): string {
  const parts = h.split(".");
  if (h.endsWith("google.com") && parts.length > 2) return `google${parts[0]}`;
  return parts.length >= 2 ? parts[parts.length - 2]! : h;
}
/** `ENG-123` of a Linear issue URL. */
const linearId = (url: string) => {
  const ref = parseRef(url);
  return ref?.kind === "linear" ? ref.identifier : null;
};

/** Name, short id and state of one source, as its row shows them. */
function describeSource(r: ProjectResource): { mark: string; title: string; id: string | null; state: string | null } {
  if (r.kind === "github") {
    const it = r.item;
    const ref = parseRef(r.value);
    const title = r.label ?? it?.title ?? (ref?.kind === "github_pr" || ref?.kind === "github_issue" ? `${ref.repo} #${ref.number}` : r.value);
    const id = it?.number ? `#${it.number}` : null;
    const state = it ? (it.kind === "pr" ? prText(it) : it.upstream_state === "closed" ? "Closed" : "Open") : null;
    return { mark: "github", title, id, state };
  }
  if (r.kind === "linear") {
    const id = linearId(r.value);
    return { mark: "linear", title: r.label ?? id ?? r.value, id: r.label ? id : null, state: r.state ?? null };
  }
  const h = host(r.value);
  const lin = linearId(r.value);
  if (lin) return { mark: "linear", title: r.label ?? lin, id: r.label ? lin : null, state: r.state ?? null };
  return { mark: hostBrand(h), title: r.label ?? h, id: null, state: null };
}

/** Reads each Linear source's title and state through the backend once per mount, so the row is not the snapshot taken
 *  when it was linked; `onResolved` reloads the list once they are read. A failed read is the caller's error. */
export function useResolveLinear(projectId: string, sources: ProjectResource[], onResolved: () => void, onError: (message: string) => void) {
  const asked = useRef(new Set<string>());
  const fresh = sources.filter((r) => r.kind === "linear" && !asked.current.has(r.id));
  const key = fresh.map((r) => r.id).join(" ");
  useEffect(() => {
    if (!fresh.length) return;
    for (const r of fresh) asked.current.add(r.id);
    void Promise.all(fresh.map((r) => api.projectSourceResolve(projectId, r.id))).then(onResolved, (e) => onError(humanError(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, key]);
}

export function Sources({ sources, findings, onOpenPr, onRemove, onAdd }: { sources: ProjectResource[]; findings: (repo: string, n: number) => number; onOpenPr: (itemId: string) => void; onRemove: (r: ProjectResource) => void; onAdd: () => void }) {
  if (sources.length === 0) return null;
  const order = (r: ProjectResource) => (r.item?.kind === "pr" ? 0 : r.kind === "github" ? 1 : r.kind === "linear" ? 2 : 3);
  const sorted = [...sources].sort((a, b) => order(a) - order(b));
  return (
    <section className="section" aria-label="Connected sources">
      <div className="section-head">
        <h2 className="section-title">Connected sources</h2>
        <button type="button" className="icon-btn" aria-label="Add a source" title="Add a source" onClick={onAdd}>
          <Icon name="plus" />
        </button>
      </div>
      <ul className="list">
        {sorted.map((r) => {
          const d = describeSource(r);
          const pr = r.item?.kind === "pr" ? r.item : null;
          const n = pr?.repo && pr.number ? findings(pr.repo, pr.number) : 0;
          const openIt = () => (pr ? onOpenPr(pr.id) : window.open(r.value, "_blank", "noreferrer"));
          return (
            <li key={r.id} className="row source-row" title={r.value} onClick={openIt}>
              <span className="row-icon">
                <BrandMark name={d.mark} />
              </span>
              <span className="row-main">
                <span className="row-title">{d.title}</span>
              </span>
              {(d.id || d.state || n > 0) && <span className="row-end">{[d.id, n > 0 && plural(n, "finding"), d.state].filter(Boolean).join(" · ")}</span>}
              {!r.id.startsWith("self:") && (
                <Menu
                  items={[
                    { label: "Open in browser", icon: "external", onSelect: () => window.open(r.value, "_blank", "noreferrer") },
                    { label: "Remove", icon: "trash", danger: true, onSelect: () => onRemove(r) },
                  ]}
                />
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** Paste a URL, or pick one of your open GitHub or Linear items. */
export function AddSource({ projectId, linked, onAdded, onClose }: { projectId: string; linked: ProjectResource[]; onAdded: () => void; onClose: () => void }) {
  const [service, setService] = useState<"github" | "linear">("github");
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const picks = useQuery(() => api.sourceCandidates(service), [service], `source-candidates:${service}`);
  const have = new Set(linked.map((r) => r.value.toLowerCase()));
  const add = async (value: string, c?: SourceCandidate) => {
    setBusy(value);
    setError(null);
    try {
      await api.projectSourceAdd(projectId, value.trim(), c?.title, c?.state ?? undefined);
      onAdded();
      onClose();
    } catch (e) {
      setError(humanError(e));
      setBusy(null);
    }
  };
  const list = (picks.data ?? []).filter((c) => !have.has(c.url.toLowerCase()));
  return (
    <Dialog title="Add a source" onClose={onClose} wide>
      <form
        className="source-paste"
        onSubmit={(e) => {
          e.preventDefault();
          if (url.trim()) void add(url);
        }}
      >
        <input className="input" data-autofocus placeholder="Paste a GitHub, Linear or web link" value={url} onChange={(e) => setUrl(e.target.value)} aria-label="Link" />
        <Button type="submit" disabled={!url.trim()} busy={busy === url}>
          Add
        </Button>
      </form>
      <QueryError error={error} />
      <div className="source-pick-head">
        <Segmented
          label="Service"
          value={service}
          onChange={setService}
          options={[
            { value: "github", label: "GitHub" },
            { value: "linear", label: "Linear" },
          ]}
        />
      </div>
      <QueryError error={picks.error} retry={picks.reload} />
      {!picks.data && !picks.error && <Empty>{service === "linear" ? "Reading your Linear issues…" : "Reading your open pull requests and issues…"}</Empty>}
      {picks.data && list.length === 0 && <Empty>Nothing open that isn't linked already</Empty>}
      {list.length > 0 && (
        <ul className="list source-picks">
          {list.map((c) => (
            <li key={c.url} className="row" onClick={() => void add(c.url, c)} aria-busy={busy === c.url || undefined}>
              <span className="row-icon">
                <BrandMark name={c.service} />
              </span>
              <span className="row-main">
                <span className="row-title">{c.title}</span>
                <span className="row-meta">{[c.repo?.split("/").pop(), c.identifier].filter(Boolean).join(" ")}</span>
              </span>
              {c.state && <span className="row-end">{c.is_draft ? "Draft" : c.state}</span>}
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  );
}
