import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Card, Chip, Empty, Kbd, MockTag, Pager, Segmented, usePaged, ViewHead } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { pct } from "../lib/model";
import type { BragEntry, BragPeriod, BragState } from "../types";

const PER_PAGE = 3;

function Entry({ entry, selected, onSelect }: { entry: BragEntry; selected: boolean; onSelect: () => void }) {
  const app = useApp();
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState(entry.title);
  const [impact, setImpact] = useState(entry.impact);
  const [run, busy] = useAction(app.fail);
  const set = (state: BragState) => run(() => api.bragSetState(entry.id, state));
  const live = selected && !editing && !busy;
  useKeys({ a: live && entry.state !== "approved" ? () => set("approved") : undefined, h: live && entry.state !== "hidden" ? () => set("hidden") : undefined, e: live ? () => setEditing(true) : undefined }, selected);

  if (editing)
    return (
      <li className="brag brag-editing">
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            void run(async () => (await api.bragEdit(entry.id, { title: title.trim(), impact: impact.trim() }), setEditing(false)));
          }}
        >
          <input className="input" aria-label="Title" autoFocus value={title} onChange={(e) => setTitle(e.target.value)} />
          <textarea className="input" aria-label="Impact" rows={3} value={impact} onChange={(e) => setImpact(e.target.value)} />
          <div className="answer-row">
            <Button variant="primary" type="submit" busy={busy} disabled={!title.trim()}>
              Save
            </Button>
            <Button variant="ghost" onClick={() => (setEditing(false), setTitle(entry.title), setImpact(entry.impact))}>
              Cancel
            </Button>
          </div>
        </form>
      </li>
    );

  return (
    <li className="brag" aria-selected={selected} onClick={onSelect}>
      <div className="brag-head">
        <span className="brag-date">{entry.date}</span>
        <span className="brag-title">{entry.title}</span>
        {entry.credit === "delegated" && <Chip>Delegated</Chip>}
      </div>
      <p className="brag-impact">{entry.impact}</p>
      <div className="brag-meta">
        {entry.tags.map((t) => (
          <span key={t} className="tag">
            {t}
          </span>
        ))}
        {entry.links.map((l) => (
          <a key={l.url} className="link mono" href={l.url} target="_blank" rel="noreferrer">
            {l.label}
          </a>
        ))}
        {entry.links.length === 0 && <span className="cell-attn">no evidence linked</span>}
        <span className="brag-conf">confidence {pct(entry.confidence)}</span>
      </div>
      <div className="brag-actions">
        {entry.state !== "approved" && (
          <Button icon="check" kbd={selected ? "a" : undefined} busy={busy} onClick={() => set("approved")}>
            Approve
          </Button>
        )}
        <Button variant="ghost" icon="edit" kbd={selected ? "e" : undefined} onClick={() => setEditing(true)}>
          Edit
        </Button>
        {entry.state !== "hidden" ? (
          <Button variant="ghost" icon="eye-off" kbd={selected ? "h" : undefined} busy={busy} onClick={() => set("hidden")}>
            Hide
          </Button>
        ) : (
          <Button variant="ghost" busy={busy} onClick={() => set("candidate")}>
            Restore
          </Button>
        )}
      </div>
    </li>
  );
}

export function BragView() {
  const app = useApp();
  const entries = useQuery(() => api.bragEntries(), []);
  const [filter, setFilter] = useState<BragState>("candidate");
  const [period, setPeriod] = useState<BragPeriod>("week");
  const [copied, setCopied] = useState(false);
  const digest = useQuery(() => api.bragDigest(period), [period]);
  const all = entries.data ?? [];
  const count = (s: BragState) => all.filter((e) => e.state === s).length;
  const paged = usePaged(all.filter((e) => e.state === filter), PER_PAGE);
  const [selected, setSelected] = useListNav(paged.rows.length);
  const [run, busy] = useAction(app.fail);

  const copy = () =>
    run(async () => {
      await navigator.clipboard.writeText(await api.bragExport(period));
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  const download = () =>
    run(async () => {
      const url = URL.createObjectURL(new Blob([await api.bragExport(period)], { type: "text/markdown" }));
      const a = Object.assign(document.createElement("a"), { href: url, download: `brag-${period}.md` });
      a.click();
      URL.revokeObjectURL(url);
    });

  return (
    <div className="view">
      <ViewHead
        title="Brag sheet"
        meta={
          <span>
            {all.length} entries: {count("candidate")} to review, {count("approved")} approved, {count("hidden")} hidden
          </span>
        }
        actions={
          <>
            <MockTag of="bragEntries" />
            <span className="toolbar-hint">
              <Kbd>j</Kbd>
              <Kbd>k</Kbd> select
            </span>
          </>
        }
      />
      {entries.error && <p className="inline-error">{entries.error}</p>}
      <div className="card-row card-row-3-2">
        <Card
          fixed
          className="card-tall"
          title="Entries"
          actions={
            <Segmented
              label="Entry state"
              value={filter}
              onChange={setFilter}
              options={[
                { value: "candidate", label: `To review ${count("candidate")}` },
                { value: "approved", label: `Approved ${count("approved")}` },
                { value: "hidden", label: `Hidden ${count("hidden")}` },
              ]}
            />
          }
          footer={<Pager p={paged} noun="entries" />}
        >
          {entries.data && paged.total === 0 ? (
            <Empty title={filter === "candidate" ? "Nothing to review" : `No ${filter} entries`} hint={filter === "candidate" ? "New entries appear when a session ends or a pull request merges." : undefined} />
          ) : (
            <ul className="brags">
              {paged.rows.map((e, i) => (
                <Entry key={e.id} entry={e} selected={i === selected} onSelect={() => setSelected(i)} />
              ))}
            </ul>
          )}
        </Card>

        <Card
          fixed
          className="card-tall"
          title="Rollup"
          actions={<Segmented label="Period" value={period} onChange={setPeriod} options={[{ value: "week", label: "Week" }, { value: "month", label: "Month" }, { value: "quarter", label: "Quarter" }]} />}
          footer={
            <div className="pager">
              <span className="pager-count">{digest.data ? `${digest.data.entry_count} approved ${digest.data.entry_count === 1 ? "entry" : "entries"}` : ""}</span>
              <div className="pager-btns">
                <Button variant="ghost" icon={copied ? "check" : "copy"} busy={busy} onClick={copy}>
                  {copied ? "Copied" : "Copy markdown"}
                </Button>
                <Button icon="download" busy={busy} onClick={download}>
                  Export .md
                </Button>
              </div>
            </div>
          }
        >
          <div className="card-scroll">{digest.data && <Markdown source={digest.data.markdown} />}</div>
        </Card>
      </div>
    </div>
  );
}
