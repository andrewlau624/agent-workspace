import "../styles/library.css";
import "../styles/learnings.css";
import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Icon, Menu, Page } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { relTime } from "../lib/model";
import type { LearnChange } from "../types";

export const LEARNINGS_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select a change" },
  { keys: "↵", label: "Show or hide the selected change's diff" },
  { keys: "a", label: "Apply the selected waiting change" },
  { keys: "x", label: "Dismiss the selected waiting change" },
  { keys: "u", label: "Undo the selected applied change" },
];

/** A unified diff from learn, already without its file header: the hunks only. */
function Diff({ text }: { text: string }) {
  return (
    <div className="code learn-diff" role="group" aria-label="Change">
      {text.replace(/\n$/, "").split("\n").map((line, n) => {
        const kind = line.startsWith("@@") ? "hunk" : line[0] === "+" ? "add" : line[0] === "-" ? "del" : "ctx";
        return (
          <div key={n} className={`diff-line diff-${kind}`}>
            <span className="diff-sign" aria-label={kind === "add" ? "added" : kind === "del" ? "removed" : undefined}>
              {kind === "add" ? "+" : kind === "del" ? "−" : " "}
            </span>
            <span className="diff-text">{(kind === "hunk" ? line : line.slice(1)) || " "}</span>
          </div>
        );
      })}
    </div>
  );
}

/** One change: what changed, and the words that led to it. Opened, its diff. */
function ChangeRow({ change, waiting, selected, open, busy, onToggle, onApply, onDismiss, onUndo }: { change: LearnChange; waiting: boolean; selected: boolean; open: boolean; busy: boolean; onToggle: () => void; onApply: () => void; onDismiss: () => void; onUndo: () => void }) {
  const why = change.quote ? `“${change.quote}”` : (change.rationale ?? "");
  return (
    <li>
      <div className="row learn-row" aria-selected={selected} aria-expanded={open} onClick={onToggle}>
        <span className="row-icon lib-chevron">
          <Icon name={open ? "chevron-down" : "chevron-right"} size={14} />
        </span>
        <span className="row-main">
          <span className="row-title">{change.title}</span>
          {why && (
            <span className="row-meta" title={why}>
              {why}
            </span>
          )}
        </span>
        <span className="row-end" onClick={(e) => e.stopPropagation()}>
          {waiting ? (
            <>
              <Button variant="primary" busy={busy} onClick={onApply}>
                Apply
              </Button>
              <Button variant="ghost" busy={busy} onClick={onDismiss}>
                Dismiss
              </Button>
            </>
          ) : (
            <>
              {relTime(change.at).replace(" ago", "")}
              <Menu items={[{ label: "Undo", icon: "restore", disabled: busy, onSelect: onUndo }]} />
            </>
          )}
        </span>
      </div>
      {open && (
        <div className="lib-detail">
          {change.error && <p className="inline-error">{change.error}</p>}
          {change.quote && change.rationale && <p className="lib-text">{change.rationale}</p>}
          <p className="lib-line">
            <span title={change.target_path}>{change.target}</span>
          </p>
          <Diff text={change.diff} />
        </div>
      )}
    </li>
  );
}

export function LearningsView() {
  const app = useApp();
  const learnings = useQuery(() => api.learnList(), []);
  const [open, setOpen] = useState<string | null>(null);
  const [run, busy] = useAction(app.fail);
  const waiting = learnings.data?.waiting ?? [];
  const applied = learnings.data?.applied ?? [];
  const rows = [...waiting, ...applied];
  const toggle = (id: string) => setOpen((o) => (o === id ? null : id));
  const [selected, setSelected] = useListNav(rows.length, (i) => toggle(rows[i]!.id), true, -1);
  useEffect(() => document.querySelector(".learn-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  const act = (fn: (id: string) => Promise<void>) => (id: string) => run(() => fn(id).then(learnings.reload));
  const apply = act(api.learnApply);
  const dismiss = act(api.learnDismiss);
  const undo = act(api.learnUndo);
  const current = rows[selected];
  const isWaiting = selected < waiting.length;
  useKeys({
    a: current && isWaiting && !busy ? () => apply(current.id) : undefined,
    x: current && isWaiting && !busy ? () => dismiss(current.id) : undefined,
    u: current && !isWaiting && !busy ? () => undo(current.id) : undefined,
  });

  const row = (c: LearnChange, i: number, isWaitingRow: boolean) => (
    <ChangeRow key={c.id} change={c} waiting={isWaitingRow} selected={i === selected} open={open === c.id} busy={busy} onToggle={() => (setSelected(i), toggle(c.id))} onApply={() => apply(c.id)} onDismiss={() => dismiss(c.id)} onUndo={() => undo(c.id)} />
  );
  return (
    <Page title="Learnings">
      {learnings.error && <p className="inline-error">{learnings.error}</p>}
      {learnings.data && rows.length === 0 && <Empty>Nothing learned yet</Empty>}
      {waiting.length > 0 && <ul className="list learn-waiting">{waiting.map((c, i) => row(c, i, true))}</ul>}
      {applied.length > 0 && <ul className="list learn-applied">{applied.map((c, i) => row(c, waiting.length + i, false))}</ul>}
    </Page>
  );
}
