import "../styles/library.css";
import { useCallback, useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Dialog, Empty, Icon, Menu, Page, Segmented } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { baseName } from "../lib/model";
import type { BragEdit, BragEntry, BragPeriod, BragTag } from "../types";

export const BRAG_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select an entry" },
  { keys: "↵", label: "Open or close the selected entry" },
  { keys: "h", label: "Hide the selected entry" },
  { keys: "e", label: "Edit the selected entry" },
];

const TAGS: BragTag[] = ["feature", "reliability", "perf", "mentoring", "review", "infra", "docs", "learning"];
const STATEMENT = ["problem", "action", "result"] as const;
const STATEMENT_LABEL: Record<(typeof STATEMENT)[number], string> = { problem: "Problem", action: "What you did", result: "Result" };
/** What the list shows: everything recorded, this week's rollup, or what the user hid. */
type Show = "all" | "week" | "hidden";
const EMPTY: Record<Show, string> = { all: "Nothing recorded yet", week: "Nothing this week", hidden: "No hidden entries" };
const newestFirst = (a: BragEntry, b: BragEntry) => b.date.localeCompare(a.date) || b.created_at.localeCompare(a.created_at);
const day = (date: string) => new Date(`${date}T00:00`).toLocaleDateString(undefined, { day: "numeric", month: "short" });

/** "PR #128" or "Issue #12" for GitHub, otherwise the site's name. The address itself is the tooltip. */
function linkLabel(url: string): string {
  const gh = /github\.com\/[^/]+\/[^/]+\/(pull|issues)\/(\d+)/.exec(url);
  if (gh) return `${gh[1] === "pull" ? "PR" : "Issue"} #${gh[2]}`;
  return /^https?:\/\/(?:www\.)?([^/]+)/.exec(url)?.[1] ?? "Link";
}

function EditForm({ entry, onDone }: { entry: BragEntry; onDone: () => void }) {
  const app = useApp();
  const [draft, setDraft] = useState<Required<BragEdit>>({ title: entry.title, problem: entry.problem, action: entry.action, result: entry.result });
  const [run, busy] = useAction(app.fail);
  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        void run(async () => (await api.bragEdit(entry.id, draft), onDone()));
      }}
    >
      <input className="input" aria-label="Title" autoFocus value={draft.title} onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
      {STATEMENT.map((k) => (
        <textarea key={k} className="input" aria-label={STATEMENT_LABEL[k]} placeholder={STATEMENT_LABEL[k]} rows={2} value={draft[k]} onChange={(e) => setDraft({ ...draft, [k]: e.target.value })} />
      ))}
      <div className="lib-actions">
        <Button variant="primary" type="submit" busy={busy} disabled={!draft.title.trim()}>
          Save
        </Button>
        <Button variant="ghost" onClick={onDone}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

/** The impact statement and its evidence, for the opened row. */
function Detail({ entry }: { entry: BragEntry }) {
  // The transcript link (file://) is evidence for the export, not something to open here: the session is.
  const links = entry.links.filter((l) => /^https?:\/\//.test(l));
  return (
    <>
      {STATEMENT.map((k) => entry[k] && <p key={k} className="lib-text">{entry[k]}</p>)}
      <p className="lib-line" hidden={!links.length && !entry.session_id && !entry.tags.length}>
        {links.map((l) => (
          <a key={l} className="link" href={l} title={l} target="_blank" rel="noreferrer">
            {linkLabel(l)}
          </a>
        ))}
        {entry.session_id && (
          <a className="link" href={`#/session/${encodeURIComponent(entry.session_id)}`}>
            Session
          </a>
        )}
        {entry.tags.length > 0 && <span>{entry.tags.join(" · ")}</span>}
      </p>
    </>
  );
}

/** An entry in your own words, dated today unless a date is given. */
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
      title="Add entry"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" busy={busy} disabled={!text.title.trim()} onClick={submit}>
            Add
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
          <span className="field-label">Links</span>
          <textarea className="input" rows={2} {...field("links")} />
        </label>
        <div className="field" role="group" aria-label="Tags">
          <span className="field-label">Tags</span>
          <div className="lib-checks">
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
          <input className="input" {...field("repo")} />
        </label>
        <label className="field">
          <span className="field-label">Date</span>
          <input className="input" type="date" {...field("date")} />
        </label>
      </form>
    </Dialog>
  );
}

/** The brag document for the period containing today, as the export writes it. */
function ExportDialog({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const [period, setPeriod] = useState<BragPeriod>("week");
  const [copied, setCopied] = useState(false);
  const rollup = useQuery(() => api.bragExport(period), [period]);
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
    <Dialog
      title="Export"
      wide
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" icon={copied ? "check" : "copy"} busy={busy} onClick={copy}>
            {copied ? "Copied" : "Copy"}
          </Button>
          <Button variant="primary" icon="download" busy={busy} onClick={download}>
            Download
          </Button>
        </>
      }
    >
      <div className="lib-export">
        <Segmented label="Period" value={period} onChange={setPeriod} options={[{ value: "week", label: "Week" }, { value: "month", label: "Month" }, { value: "quarter", label: "Quarter" }]} />
        {rollup.error && <p className="inline-error">{rollup.error}</p>}
        {rollup.data !== undefined && (rollup.data.trim() ? <Markdown source={rollup.data} /> : <Empty>Nothing recorded yet</Empty>)}
      </div>
    </Dialog>
  );
}

export function BragView() {
  const app = useApp();
  const entries = useQuery(() => api.bragEntries(), []);
  const week = useQuery(() => api.bragDigestWeek(), []);
  const [show, setShow] = useState<Show>("all");
  const [open, setOpen] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"add" | "export" | null>(null);
  const closeDialog = useCallback(() => setDialog(null), []);
  const [run, busy] = useAction(app.fail);
  // The week is a rollup: your own work first, then what agents did for you. The other lists are one plain group.
  const groups: { label: string | null; rows: BragEntry[] }[] =
    show === "week"
      ? [
          { label: null, rows: (week.data?.entries ?? []).filter((e) => e.credited === "own").sort(newestFirst) },
          { label: "Delegated to agents", rows: (week.data?.entries ?? []).filter((e) => e.credited === "delegated").sort(newestFirst) },
        ].filter((g) => g.rows.length > 0)
      : [{ label: null, rows: (entries.data ?? []).filter((e) => e.status === (show === "hidden" ? "hidden" : "approved")).sort(newestFirst) }];
  const rows = groups.flatMap((g) => g.rows);
  const loaded = show === "week" ? week : entries;
  const toggle = (id: string) => (setEditing(null), setOpen((o) => (o === id ? null : id)));
  const [selected, setSelected] = useListNav(rows.length, (i) => toggle(rows[i]!.id), !editing, -1);
  const current = rows[selected];
  useEffect(() => document.querySelector(".brag-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  const hide = (e: BragEntry) => run(() => api.bragSetStatus(e.id, "hidden"));
  const edit = (e: BragEntry) => (setOpen(e.id), setEditing(e.id));
  const live = current && !editing && !busy;
  useKeys({
    h: live && current.status !== "hidden" ? () => hide(current) : undefined,
    e: live ? () => edit(current) : undefined,
  });

  return (
    <Page
      title="Brag sheet"
      actions={
        <>
          <Button icon="plus" onClick={() => setDialog("add")}>
            Add entry
          </Button>
          <Menu items={[{ label: "Export", icon: "download", onSelect: () => setDialog("export") }]} />
        </>
      }
    >
      <Segmented label="Entries" value={show} onChange={(v) => (setShow(v), setSelected(-1), setOpen(null), setEditing(null))} options={[{ value: "all", label: "All" }, { value: "week", label: "This week" }, { value: "hidden", label: "Hidden" }]} />
      {loaded.error && <p className="inline-error">{loaded.error}</p>}
      {loaded.data && rows.length === 0 && <Empty>{EMPTY[show]}</Empty>}
      {groups.map((g, n) => {
        const offset = groups.slice(0, n).reduce((sum, x) => sum + x.rows.length, 0);
        return (
          <section key={g.label ?? "own"} className={g.label ? "lib-section" : undefined}>
            {g.label && <h2 className="label">{g.label}</h2>}
            <ul className="list">
              {g.rows.map((e, k) => (
                <li key={e.id}>
                  <div className="row brag-row" aria-selected={offset + k === selected} aria-expanded={open === e.id} onClick={() => (setSelected(offset + k), toggle(e.id))}>
                    <span className="row-icon lib-chevron">
                      <Icon name={open === e.id ? "chevron-down" : "chevron-right"} size={14} />
                    </span>
                    <span className="row-main">
                      <span className="row-title brag-title">{e.title}</span>
                      <span className="row-meta brag-meta" title={e.repo ?? undefined}>
                        {[day(e.date), e.repo && baseName(e.repo)].filter(Boolean).join(" · ")}
                      </span>
                    </span>
                    <span className="row-end">
                      <Menu
                        items={[
                          { label: "Edit", icon: "edit", onSelect: () => edit(e) },
                          e.status === "hidden" ? { label: "Restore", disabled: busy, onSelect: () => void run(() => api.bragSetStatus(e.id, "approved")) } : { label: "Hide", icon: "eye-off", disabled: busy, onSelect: () => void hide(e) },
                        ]}
                      />
                    </span>
                  </div>
                  {open === e.id && <div className="lib-detail">{editing === e.id ? <EditForm entry={e} onDone={() => setEditing(null)} /> : <Detail entry={e} />}</div>}
                </li>
              ))}
            </ul>
          </section>
        );
      })}
      {dialog === "add" && <AddDialog onClose={closeDialog} />}
      {dialog === "export" && <ExportDialog onClose={closeDialog} />}
    </Page>
  );
}
