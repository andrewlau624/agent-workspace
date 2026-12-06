import { useCallback, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Card, Chip, Dialog, Empty, Kbd, Pager, Segmented, usePaged, ViewHead } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { pct } from "../lib/model";
import type { BragEdit, BragEntry, BragPeriod, BragStatus, BragTag } from "../types";

const PER_PAGE = 3;
const TAGS: BragTag[] = ["feature", "reliability", "perf", "mentoring", "review", "infra", "docs", "learning"];
const SOURCE_LABEL: Record<BragEntry["source"], string> = { github_pr: "Pull request", github_review: "Review", github_issue: "Issue", github_release: "Release", session: "Session", manual: "Written by you" };
const STATEMENT = ["problem", "action", "result"] as const;
const STATEMENT_LABEL: Record<(typeof STATEMENT)[number], string> = { problem: "Problem", action: "What you did", result: "Result" };

/** `owner/repo#12` for a GitHub pull request or issue, otherwise the address without its scheme. */
function linkLabel(url: string): string {
  const gh = /github\.com\/([^/]+\/[^/]+)\/(?:pull|issues)\/(\d+)/.exec(url);
  return gh ? `${gh[1]}#${gh[2]}` : url.replace(/^https?:\/\//, "");
}

function Entry({ entry, selected, onSelect }: { entry: BragEntry; selected: boolean; onSelect: () => void }) {
  const app = useApp();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState<Required<BragEdit>>(entry);
  const [run, busy] = useAction(app.fail);
  const set = (status: BragStatus) => run(() => api.bragSetStatus(entry.id, status));
  const live = selected && !editing && !busy;
  const startEdit = () => (setDraft(entry), setEditing(true));
  useKeys({ a: live && entry.status !== "approved" ? () => set("approved") : undefined, h: live && entry.status !== "hidden" ? () => set("hidden") : undefined, e: live ? startEdit : undefined }, selected);
  // The transcript link (file://) is evidence for the export, not something to open here: the session is.
  const links = entry.links.filter((l) => /^https?:\/\//.test(l));
  const statement = STATEMENT.map((k) => entry[k]).filter(Boolean);

  if (editing)
    return (
      <li className="brag brag-editing">
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            void run(async () => (await api.bragEdit(entry.id, { title: draft.title, problem: draft.problem, action: draft.action, result: draft.result }), setEditing(false)));
          }}
        >
          <input className="input" aria-label="Title" autoFocus value={draft.title} onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
          {STATEMENT.map((k) => (
            <textarea key={k} className="input" aria-label={STATEMENT_LABEL[k]} placeholder={STATEMENT_LABEL[k]} rows={2} value={draft[k]} onChange={(e) => setDraft({ ...draft, [k]: e.target.value })} />
          ))}
          <div className="answer-row">
            <Button variant="primary" type="submit" busy={busy} disabled={!draft.title.trim()}>
              Save
            </Button>
            <Button variant="ghost" onClick={() => setEditing(false)}>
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
        {entry.credited === "delegated" && <Chip>Delegated</Chip>}
      </div>
      {statement.length > 0 && <p className="brag-impact">{statement.join(" → ")}</p>}
      <div className="brag-meta">
        <span className="cell-muted">
          {SOURCE_LABEL[entry.source]}
          {entry.repo && ` · ${entry.repo}`}
        </span>
        {entry.tags.map((t) => (
          <span key={t} className="tag">
            {t}
          </span>
        ))}
        {links.map((l) => (
          <a key={l} className="link mono" href={l} target="_blank" rel="noreferrer">
            {linkLabel(l)}
          </a>
        ))}
        {entry.session_id && (
          <a className="link" href={`#/session/${encodeURIComponent(entry.session_id)}`}>
            session
          </a>
        )}
        {entry.links.length === 0 && <span className="cell-attn">no evidence linked</span>}
        <span className="brag-conf">confidence {pct(entry.confidence)}</span>
      </div>
      <div className="brag-actions">
        {entry.status !== "approved" && (
          <Button icon="check" kbd={selected ? "a" : undefined} busy={busy} onClick={() => set("approved")}>
            Approve
          </Button>
        )}
        <Button variant="ghost" icon="edit" kbd={selected ? "e" : undefined} onClick={startEdit}>
          Edit
        </Button>
        {entry.status !== "hidden" ? (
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

/** An entry in your own words. It is stored approved, dated today unless a date is given. */
function AddDialog({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const [text, setText] = useState({ title: "", problem: "", action: "", result: "", links: "", repo: "", date: "" });
  const [tags, setTags] = useState<BragTag[]>([]);
  const [run, busy] = useAction(app.fail);
  const field = (k: keyof typeof text) => ({ value: text[k], onChange: (e: { target: { value: string } }) => setText({ ...text, [k]: e.target.value }) });
  const submit = () =>
    run(async () => {
      await api.bragAdd({ title: text.title.trim(), problem: text.problem.trim(), action: text.action.trim(), result: text.result.trim(), links: text.links.split(/\s+/).filter(Boolean), tags, repo: text.repo.trim() || null, date: text.date || null });
      onClose();
    });
  return (
    <Dialog
      title="Add a brag entry"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" icon="plus" busy={busy} disabled={!text.title.trim()} onClick={submit}>
            Add entry
          </Button>
        </>
      }
    >
      <form className="form" onSubmit={(e) => (e.preventDefault(), text.title.trim() && void submit())}>
        <label className="field">
          <span className="field-label">Title</span>
          <input className="input" data-autofocus {...field("title")} />
        </label>
        {STATEMENT.map((k) => (
          <label key={k} className="field">
            <span className="field-label">{STATEMENT_LABEL[k]}</span>
            <textarea className="input" rows={2} {...field(k)} />
          </label>
        ))}
        <label className="field">
          <span className="field-label">Evidence links</span>
          <textarea className="input mono" rows={2} placeholder="https://github.com/owner/repo/pull/12" {...field("links")} />
          <span className="field-hint">One address per line.</span>
        </label>
        <div className="field" role="group" aria-label="Tags">
          <span className="field-label">Tags</span>
          <div className="brag-meta">
            {TAGS.map((t) => (
              <label key={t} className="check">
                <input type="checkbox" checked={tags.includes(t)} onChange={(e) => setTags(e.target.checked ? [...tags, t] : tags.filter((x) => x !== t))} />
                <span>{t}</span>
              </label>
            ))}
          </div>
        </div>
        <label className="field">
          <span className="field-label">Repository</span>
          <input className="input input-sm" placeholder="owner/name" {...field("repo")} />
        </label>
        <label className="field">
          <span className="field-label">Date</span>
          <input className="input input-sm" type="date" {...field("date")} />
          <span className="field-hint">Today when left empty.</span>
        </label>
      </form>
    </Dialog>
  );
}

export function BragView() {
  const app = useApp();
  const entries = useQuery(() => api.bragEntries(), []);
  const [filter, setFilter] = useState<BragStatus>("candidate");
  const [period, setPeriod] = useState<BragPeriod>("week");
  const [copied, setCopied] = useState(false);
  const [adding, setAdding] = useState(false);
  const [digest, setDigest] = useState<"sent" | "empty" | null>(null);
  // The brag document for the period containing today: approved entries only, as the export writes it.
  const rollup = useQuery(() => api.bragExport(period), [period]);
  const all = [...(entries.data ?? [])].sort((a, b) => b.date.localeCompare(a.date) || b.created_at.localeCompare(a.created_at));
  const count = (s: BragStatus) => all.filter((e) => e.status === s).length;
  const paged = usePaged(all.filter((e) => e.status === filter), PER_PAGE);
  const [selected, setSelected] = useListNav(paged.rows.length);
  const [run, busy] = useAction(app.fail);
  const closeAdd = useCallback(() => setAdding(false), []);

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
  const sendDigest = () => run(async () => setDigest((await api.bragDigestWeek()) ? "sent" : "empty"));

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
            <span className="toolbar-hint">
              <Kbd>j</Kbd>
              <Kbd>k</Kbd> select
            </span>
            <Button icon="plus" onClick={() => setAdding(true)}>
              Add entry
            </Button>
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
              <span className="pager-count">{digest === "sent" ? "This week's digest is in the inbox" : digest === "empty" ? "No entries this week to digest" : ""}</span>
              <div className="pager-btns">
                <Button variant="ghost" icon="inbox" busy={busy} title="Put this week's entries in the inbox as one digest to approve" onClick={sendDigest}>
                  Digest to inbox
                </Button>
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
          {rollup.error && <p className="inline-error">{rollup.error}</p>}
          <div className="card-scroll">{rollup.data && <Markdown source={rollup.data} />}</div>
        </Card>
      </div>
      {adding && <AddDialog onClose={closeAdd} />}
    </div>
  );
}
