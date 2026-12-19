import "../styles/library.css";
import "../styles/learnings.css";
import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Empty, Icon, IconButton, pressable } from "../components/ui";
import { Page, Section } from "../components/layout";
import { useAction, useListNav, useQuery } from "../lib/hooks";
import { relTime } from "../lib/model";
import type { LearnChange } from "../types";

export const LEARNINGS_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select a change" },
  { keys: "↵", label: "Show or hide the selected change's diff" },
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
      <div className="row learn-row" aria-selected={selected} aria-expanded={open} {...pressable(onToggle)}>
        <span className="row-icon lib-chevron">
          <Icon name={open ? "chevron-down" : "chevron-right"} />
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
              <IconButton icon="check" label="Apply" disabled={busy} onClick={onApply} />
              <IconButton icon="x" label="Dismiss" disabled={busy} onClick={onDismiss} />
            </>
          ) : (
            <>
              {relTime(change.at).replace(" ago", "")}
              <IconButton icon="arrow-left" label="Undo" disabled={busy} onClick={onUndo} />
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
  const [run] = useAction(app.fail);
  const [busyId, setBusyId] = useState<string | null>(null);
  const waiting = learnings.data?.waiting ?? [];
  const applied = learnings.data?.applied ?? [];
  const rows = [...waiting, ...applied];
  const toggle = (id: string) => setOpen((o) => (o === id ? null : id));
  const [selected, setSelected] = useListNav(rows.length, (i) => toggle(rows[i]!.id), true, -1);
  useEffect(() => document.querySelector(".learn-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  const act = (fn: (id: string) => Promise<void>) => (id: string) => (setBusyId(id), run(() => fn(id).then(learnings.reload)).finally(() => setBusyId((b) => (b === id ? null : b))));
  const apply = act(api.learnApply);
  const dismiss = act(api.learnDismiss);
  const undo = act((id) => api.learnUndo(id).then((left) => { if (left) app.notify(left); }));

  const row = (c: LearnChange, i: number, isWaitingRow: boolean) => (
    <ChangeRow key={c.id} change={c} waiting={isWaitingRow} selected={i === selected} open={open === c.id} busy={busyId === c.id} onToggle={() => (setSelected(i), toggle(c.id))} onApply={() => apply(c.id)} onDismiss={() => dismiss(c.id)} onUndo={() => undo(c.id)} />
  );
  return (
    <Page title="Learnings">
      {learnings.error && <p className="inline-error">{learnings.error}</p>}
      {learnings.data && rows.length === 0 && <Empty>Nothing learned yet</Empty>}
      {waiting.length > 0 && (
        <Section title="Waiting for you" count={waiting.length}>
          <ul className="list learn-waiting">{waiting.map((c, i) => row(c, i, true))}</ul>
        </Section>
      )}
      {applied.length > 0 && (
        <Section title="Applied" count={applied.length}>
          <ul className="list learn-applied">{applied.map((c, i) => row(c, waiting.length + i, false))}</ul>
        </Section>
      )}
    </Page>
  );
}
