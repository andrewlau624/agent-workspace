import { useCallback, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Card, Dialog, Empty, Icon, Pager, Segmented, usePaged, ViewHead } from "../components/ui";
import { useAction, useQuery } from "../lib/hooks";
import { pct, relTime, sessionTitle } from "../lib/model";
import type { SignalKind, SkillInvocation, SkillRating, SkillStat } from "../types";

type Sort = "uses" | "corrections";
const PER_PAGE = 7;
const RATE_LIMIT = 8;
const rate = (r: number | null) => (r === null ? "–" : pct(r));
const millions = (n: number) => `${(n / 1e6).toFixed(1)}M`;
const SIGNAL_LABEL: Record<SignalKind, string> = {
  tool_failure: "tool failed", permission_denied: "permission denied", interrupt: "interrupted", correction: "corrected", pr_merged: "PR merged", pr_closed: "PR closed",
  ci_green: "CI green", ci_failed: "CI failed", reverted: "reverted", rating_up: "rated up", rating_down: "rated down", discovery_miss: "missed",
};

/** Correction rate before and after the skill's last change. Lower is better, so a drop reads as good. */
function Trend({ s }: { s: SkillStat }) {
  const t = s.trend;
  if (!t) return <span className="cell-muted">–</span>;
  const title = `${t.version}, changed ${relTime(t.changed_at)}: ${t.uses_per_week_before.toFixed(1)} to ${t.uses_per_week_after.toFixed(1)} uses a week`;
  if (t.correction_rate_before === null || t.correction_rate_after === null)
    return (
      <span className="trend" title={title}>
        {t.uses_per_week_before.toFixed(1)} to {t.uses_per_week_after.toFixed(1)} / wk
      </span>
    );
  const delta = Math.round((t.correction_rate_after - t.correction_rate_before) * 100);
  return (
    <span className={`trend ${delta < 0 ? "tone-ok" : delta > 0 ? "tone-attn" : ""}`} title={title}>
      <Icon name={delta < 0 ? "down" : delta > 0 ? "up" : "flat"} size={13} />
      {delta === 0 ? "no change" : `${delta > 0 ? "+" : "−"}${Math.abs(delta)} pts corrected`}
    </span>
  );
}

function RateRow({ inv }: { inv: SkillInvocation }) {
  const app = useApp();
  const [run, busy] = useAction(app.fail);
  const session = app.sessions.find((s) => s.id === inv.session_id);
  const rated: SkillRating | null = inv.signals.includes("rating_up") ? "up" : inv.signals.includes("rating_down") ? "down" : null;
  const other = inv.signals.filter((k) => k !== "rating_up" && k !== "rating_down").map((k) => SIGNAL_LABEL[k]);
  const set = (rating: SkillRating) => run(() => api.skillsRate(inv.id, rating));
  return (
    <li className="row row-static">
      <span className="row-text">
        <span className="row-title">{session ? sessionTitle(session) : `Session ${inv.session_id.slice(0, 8)}`}</span>
        <span className="row-sub">
          {relTime(inv.started_at)} · {inv.trigger === "slash" ? "you typed it" : "the model chose it"}
          {other.length > 0 && ` · ${other.join(", ")}`}
        </span>
      </span>
      <Button variant={rated === "up" ? "primary" : "default"} icon="check" busy={busy} aria-pressed={rated === "up"} onClick={() => set("up")}>
        Helped
      </Button>
      <Button variant={rated === "down" ? "danger" : "default"} icon="x" busy={busy} aria-pressed={rated === "down"} onClick={() => set("down")}>
        Did not
      </Button>
    </li>
  );
}

/** Thumbs up or down on the latest runs of one skill. A new rating of a run replaces its old one. */
function RateDialog({ skill, onClose }: { skill: string; onClose: () => void }) {
  const runs = useQuery(() => api.skillsInvocations(skill, RATE_LIMIT), [skill]);
  return (
    <Dialog title={`Rate ${skill}`} onClose={onClose} wide footer={<Button onClick={onClose}>Done</Button>}>
      {runs.error && <p className="inline-error">{runs.error}</p>}
      {runs.data?.length === 0 && <Empty title="No recorded runs to rate" />}
      <ul className="rows rows-plain">
        {runs.data?.map((inv) => <RateRow key={inv.id} inv={inv} />)}
      </ul>
      <p className="field-hint">The latest {RATE_LIMIT} runs. Ratings are counted in the Rated column.</p>
    </Dialog>
  );
}

export function SkillsView() {
  const report = useQuery(() => api.skillsReport(), []);
  const [sort, setSort] = useState<Sort>("uses");
  const [rating, setRating] = useState<string | null>(null);
  const closeRating = useCallback(() => setRating(null), []);
  const skills = [...(report.data?.skills ?? [])].sort((a, b) => (sort === "uses" ? b.uses_per_week - a.uses_per_week || b.uses - a.uses : (b.correction_rate ?? -1) - (a.correction_rate ?? -1)));
  const unused = report.data?.unused_30_days ?? [];
  const table = usePaged(skills, PER_PAGE);
  const idle = usePaged(unused, PER_PAGE - 1);
  const tokens = report.data?.tokens;

  return (
    <div className="view">
      <ViewHead
        title="Skills"
        meta={
          report.data && (
            <span>
              {skills.length} skills in use · {report.data.installed} installed · {unused.length} unused for 30 days · updated {relTime(report.data.generated_at)}
            </span>
          )
        }
      />
      {report.error && <p className="inline-error">{report.error}</p>}
      <div className="card-row card-row-2-1">
        <Card
          fixed
          title="Use and corrections"
          actions={<Segmented label="Sort" value={sort} onChange={setSort} options={[{ value: "uses", label: "Most used" }, { value: "corrections", label: "Most corrected" }]} />}
          footer={<Pager p={table} noun="skills" />}
        >
          <table className="table table-compact">
            <thead>
              <tr>
                <th>Skill</th>
                <th className="num">Uses</th>
                <th className="num">Per week</th>
                <th>Last used</th>
                <th className="num">Corrected</th>
                <th className="num">Failed</th>
                <th>Since its last change</th>
                <th className="num">Rated</th>
                <th className="col-act" />
              </tr>
            </thead>
            <tbody>
              {table.rows.map((s) => (
                <tr key={s.skill}>
                  <td className="mono" title={s.source ?? "not installed any more"}>
                    {s.skill}
                  </td>
                  <td className="num">{s.uses}</td>
                  <td className="num">{s.uses_per_week.toFixed(1)}</td>
                  <td className="cell-muted">{s.last_used ? relTime(s.last_used) : "never"}</td>
                  <td className="num">{rate(s.correction_rate)}</td>
                  <td className="num">{rate(s.failure_rate)}</td>
                  <td>
                    <Trend s={s} />
                  </td>
                  <td className="num" title={`${s.thumbs_up} up, ${s.thumbs_down} down`}>
                    +{s.thumbs_up} / −{s.thumbs_down}
                  </td>
                  <td className="col-act">
                    <Button variant="ghost" aria-label={`Rate ${s.skill}`} onClick={() => setRating(s.skill)}>
                      Rate
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {report.data && skills.length === 0 && <Empty title="No skill has run yet" hint="Invocations are recorded from hooks as you work, and from Claude Code transcripts." />}
        </Card>

        <Card fixed title="Unused for 30 days" footer={<Pager p={idle} noun="skills" />}>
          {unused.length === 0 && report.data ? (
            <Empty title="Every skill of yours ran in the last 30 days" />
          ) : (
            <ul className="rows rows-plain">
              {idle.rows.map((name) => (
                <li key={name} className="row row-static">
                  <span className="row-text">
                    <span className="row-title mono">{name}</span>
                  </span>
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>
      <p className="footnote">
        Corrected = share of uses followed by a correction from you within a few turns. Failed = share followed by a tool failure, a denied permission or an interrupt. Per week is the average of the last 4 weeks.
        {tokens && ` Tokens in ${tokens.sessions} ingested sessions: ${millions(tokens.input)} input, ${millions(tokens.output)} output, ${millions(tokens.cache_read)} cache read, ${millions(tokens.cache_write)} cache write (${millions(tokens.subagent)} of the total in subagents).`}
      </p>
      {report.data?.notes.map((n) => (
        <p key={n} className="footnote">
          {n}
        </p>
      ))}
      {rating && <RateDialog skill={rating} onClose={closeRating} />}
    </div>
  );
}
