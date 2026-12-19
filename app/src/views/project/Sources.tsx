// A project's connected sources: its GitHub pull requests and issues, Linear issues and links, each with its service's
// mark. The section exists only when there is a source; adding one is an action (the project's "…" and Generate),
// never an empty section. Every source is a plain link that opens in the browser.
import { useEffect, useRef, useState } from "react";
import { api } from "../../api";
import { BrandMark } from "../../components/BrandMark";
import { LinkList, type LinkRow } from "../../components/LinkList";
import { Button, Dialog, Empty, Icon, Menu, pressable, QueryError, Segmented } from "../../components/ui";
import { humanError } from "../../lib/errors";
import { useQuery } from "../../lib/hooks";
import type { SourceCandidate } from "../../sourcesApi";
import type { ProjectResource } from "../../types";

export const isSource = (r: ProjectResource) => r.kind === "github" || r.kind === "linear" || r.kind === "url";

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

/** A source's one quiet word: a ticket's state, whether a pull request or issue is over. */
const note = (r: ProjectResource): string | null => (r.item ? (r.item.upstream_state === "merged" ? "Merged" : r.item.upstream_state === "closed" ? "Closed" : null) : (r.state ?? null));

export function Sources({ sources, onRemove, onAdd }: { sources: ProjectResource[]; onRemove: (r: ProjectResource) => void; onAdd: () => void }) {
  if (sources.length === 0) return null;
  const links = sources.map((r): LinkRow => ({
    key: r.id,
    url: r.value,
    label: r.label,
    note: note(r),
    menu: !r.id.startsWith("self:") && <Menu items={[{ label: "Remove", icon: "trash", danger: true, onSelect: () => onRemove(r) }]} />,
  }));
  return (
    <section className="section" aria-label="Connected sources">
      <div className="section-head">
        <h2 className="section-title">Connected sources</h2>
        <button type="button" className="icon-btn" aria-label="Add a source" title="Add a source" onClick={onAdd}>
          <Icon name="plus" />
        </button>
      </div>
      <LinkList label="Connected sources" links={links} />
    </section>
  );
}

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
            <li key={c.url} className="row" {...pressable(() => void add(c.url, c))} aria-busy={busy === c.url || undefined}>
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
