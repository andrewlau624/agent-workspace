import "../styles/library.css";
import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Empty, Icon, IconButton, pressable, Segmented } from "../components/ui";
import { Page } from "../components/layout";
import { useAction, useListNav, useQuery } from "../lib/hooks";
import { pct, relTime, sessionTitle } from "../lib/model";
import type { SignalKind, SkillInvocation, SkillRating, SkillStat } from "../types";

export const SKILLS_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select a skill" },
  { keys: "↵", label: "Open or close the selected skill" },
];

type Sort = "uses" | "corrections";
const RUNS = 8;
const SIGNAL_LABEL: Record<SignalKind, string> = {
  tool_failure: "tool failed", permission_denied: "permission denied", interrupt: "interrupted", correction: "corrected", pr_merged: "PR merged", pr_closed: "PR closed",
  ci_green: "CI green", ci_failed: "CI failed", reverted: "reverted", rating_up: "rated up", rating_down: "rated down", discovery_miss: "missed",
};
const perWeek = (n: number) => (n >= 10 ? Math.round(n) : Number(n.toFixed(1)));

/** The one quiet line of a skill: how much it is used, and how often you corrected it. */
function summary(s: SkillStat): string {
  const use = s.uses_per_week > 0 ? `${perWeek(s.uses_per_week)} uses a week` : `used ${relTime(s.last_used)}`;
  return s.correction_rate === null ? use : `${use} · ${pct(s.correction_rate)} corrected`;
}

/** The rest of what is known about a skill, for the opened row. */
function more(s: SkillStat): string {
  const parts = [`${s.uses} uses`, `last ${relTime(s.last_used)}`];
  if (s.failure_rate !== null) parts.push(`${pct(s.failure_rate)} failed`);
  const t = s.trend;
  if (t && t.correction_rate_before !== null && t.correction_rate_after !== null) {
    const delta = Math.round((t.correction_rate_after - t.correction_rate_before) * 100);
    if (delta !== 0) parts.push(`${delta > 0 ? "+" : "−"}${Math.abs(delta)} pts corrected since it changed`);
  }
  return parts.join(" · ");
}

function RunRow({ inv }: { inv: SkillInvocation }) {
  const app = useApp();
  const [run, busy] = useAction(app.fail);
  const session = app.sessions.find((s) => s.id === inv.session_id);
  const rated: SkillRating | null = inv.signals.includes("rating_up") ? "up" : inv.signals.includes("rating_down") ? "down" : null;
  const other = inv.signals.filter((k) => k !== "rating_up" && k !== "rating_down").map((k) => SIGNAL_LABEL[k]);
  const set = (rating: SkillRating) => run(() => api.skillsRate(inv.id, rating));
  return (
    <li className={session ? "row run-row" : "row row-static run-row"} {...(session ? pressable(() => app.go({ view: "session", id: session.id })) : {})}>
      <span className="row-main">
        <span className="row-title">{session ? sessionTitle(session, app.prompts) : "Earlier session"}</span>
        <span className="row-meta">{[relTime(inv.started_at), inv.trigger === "slash" ? "you typed it" : "the model chose it", ...other].join(" · ")}</span>
      </span>
      <span className="row-end" onClick={(e) => e.stopPropagation()}>
        <IconButton icon="up" label="Helped" active={rated === "up"} disabled={busy} onClick={() => set("up")} />
        <IconButton icon="down" label="Did not help" active={rated === "down"} disabled={busy} onClick={() => set("down")} />
      </span>
    </li>
  );
}

/** A skill's latest runs, each to rate. A new rating of a run replaces its old one. */
function Detail({ skill }: { skill: SkillStat }) {
  const runs = useQuery(() => api.skillsInvocations(skill.skill, RUNS), [skill.skill]);
  return (
    <div className="lib-detail">
      <p className="lib-line">{more(skill)}</p>
      {runs.error && <p className="inline-error">{runs.error}</p>}
      {runs.data?.length === 0 ? <Empty>No recorded runs</Empty> : <ul className="list">{runs.data?.map((inv) => <RunRow key={inv.id} inv={inv} />)}</ul>}
    </div>
  );
}

export function SkillsView() {
  const report = useQuery(() => api.skillsReport(), []);
  const [sort, setSort] = useState<Sort>("uses");
  const [open, setOpen] = useState<string | null>(null);
  const skills = [...(report.data?.skills ?? [])].sort((a, b) => (sort === "uses" ? b.uses_per_week - a.uses_per_week || b.uses - a.uses : (b.correction_rate ?? -1) - (a.correction_rate ?? -1)));
  const unused = report.data?.unused_30_days ?? [];
  const toggle = (name: string) => setOpen((o) => (o === name ? null : name));
  const [selected, setSelected] = useListNav(skills.length, (i) => toggle(skills[i]!.skill), true, -1);
  useEffect(() => document.querySelector(".skill-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  return (
    <Page title="Skills" actions={<Segmented label="Sort" value={sort} onChange={setSort} options={[{ value: "uses", label: "Most used" }, { value: "corrections", label: "Most corrected" }]} />}>
      {report.error && <p className="inline-error">{report.error}</p>}
      {report.data && skills.length === 0 && <Empty>No skill has run yet</Empty>}
      <ul className="list">
        {skills.map((s, i) => (
          <li key={s.skill}>
            <div className="row skill-row" aria-selected={i === selected} aria-expanded={open === s.skill} onClick={() => (setSelected(i), toggle(s.skill))}>
              <span className="row-icon lib-chevron">
                <Icon name={open === s.skill ? "chevron-down" : "chevron-right"} />
              </span>
              <span className="row-main">
                <span className="row-title">{s.skill}</span>
                <span className="row-meta">{summary(s)}</span>
              </span>
            </div>
            {open === s.skill && <Detail skill={s} />}
          </li>
        ))}
      </ul>
      {unused.length > 0 && (
        <section className="section">
          <header className="section-head">
            <h2 className="section-title">Unused for 30 days</h2>
          </header>
          <ul className="list">
            {unused.map((name) => (
              <li key={name} className="row row-static unused-row">
                <span className="row-main">
                  <span className="row-title">{name}</span>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </Page>
  );
}
