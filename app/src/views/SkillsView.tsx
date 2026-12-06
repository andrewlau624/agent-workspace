import { useState } from "react";
import { api } from "../api";
import { Card, Empty, Icon, MockTag, Pager, Segmented, usePaged, ViewHead } from "../components/ui";
import { useQuery } from "../lib/hooks";
import { HARNESS_LABEL, pct, relTime } from "../lib/model";
import type { SkillStat } from "../types";

type Sort = "uses" | "corrections";
const PER_PAGE = 7;
const last = (xs: number[]) => xs[xs.length - 1] ?? 0;
const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);

/** Eight weekly bars; the current week is the accent bar. The numbers are in the title for hover and screen readers. */
function Spark({ values }: { values: number[] }) {
  const max = Math.max(1, ...values);
  const w = 6;
  const gap = 2;
  const h = 22;
  return (
    <svg className="spark" width={values.length * (w + gap) - gap} height={h} role="img" aria-label={`Uses per week, oldest first: ${values.join(", ")}`}>
      <title>{`Uses per week, oldest first: ${values.join(", ")}`}</title>
      {values.map((v, i) => {
        const bar = Math.max(1.5, (v / max) * h);
        return <rect key={i} className={i === values.length - 1 ? "spark-now" : "spark-bar"} x={i * (w + gap)} y={h - bar} width={w} height={bar} rx={1} />;
      })}
    </svg>
  );
}

/** Correction rate now against the four weeks before. Lower is better, so a drop reads as good. */
function Trend({ s }: { s: SkillStat }) {
  const delta = Math.round((s.correction_rate - s.prev_correction_rate) * 100);
  if (delta === 0)
    return (
      <span className="trend">
        <Icon name="flat" size={13} /> no change
      </span>
    );
  return (
    <span className={`trend ${delta < 0 ? "tone-ok" : "tone-attn"}`}>
      <Icon name={delta < 0 ? "down" : "up"} size={13} />
      {delta > 0 ? "+" : "−"}
      {Math.abs(delta)} pts
    </span>
  );
}

export function SkillsView() {
  const report = useQuery(() => api.skillsReport(), []);
  const [sort, setSort] = useState<Sort>("uses");
  const skills = [...(report.data?.skills ?? [])].sort((a, b) => (sort === "uses" ? last(b.weekly_uses) - last(a.weekly_uses) : b.correction_rate - a.correction_rate));
  const unused = report.data?.unused_30d ?? [];
  const table = usePaged(skills, PER_PAGE);
  const idle = usePaged(unused, PER_PAGE - 1);
  const thisWeek = sum(skills.map((s) => last(s.weekly_uses)));
  const lastWeek = sum(skills.map((s) => s.weekly_uses[s.weekly_uses.length - 2] ?? 0));

  return (
    <div className="view">
      <ViewHead
        title="Skills"
        meta={
          report.data && (
            <span>
              {skills.length} skills in use · {thisWeek} uses this week ({lastWeek} last week) · {unused.length} unused for 30 days · updated {relTime(report.data.generated_at)}
            </span>
          )
        }
        actions={<MockTag of="skillsReport" />}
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
                <th>8 weeks</th>
                <th className="num">This week</th>
                <th className="num">Corrected</th>
                <th>Trend</th>
                <th className="col-harness">Harness</th>
              </tr>
            </thead>
            <tbody>
              {table.rows.map((s) => (
                <tr key={s.skill}>
                  <td className="mono">{s.skill}</td>
                  <td>
                    <Spark values={s.weekly_uses} />
                  </td>
                  <td className="num">{last(s.weekly_uses)}</td>
                  <td className="num">{pct(s.correction_rate)}</td>
                  <td>
                    <Trend s={s} />
                  </td>
                  <td className="col-harness cell-muted">{s.harnesses.map((h) => HARNESS_LABEL[h]).join(", ")}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {report.data && skills.length === 0 && <Empty title="No skill has run yet" hint="Invocations are recorded from hooks as you work." />}
        </Card>

        <Card fixed title="Unused for 30 days" footer={<Pager p={idle} noun="skills" />}>
          {unused.length === 0 && report.data ? (
            <Empty title="Every skill ran in the last 30 days" />
          ) : (
            <ul className="rows rows-plain">
              {idle.rows.map((u) => (
                <li key={u.skill} className="row row-static">
                  <span className="row-text">
                    <span className="row-title mono">{u.skill}</span>
                  </span>
                  <span className="row-time">{u.last_used_at ? `last used ${relTime(u.last_used_at)}` : "never used"}</span>
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>
      <p className="footnote">Corrected = share of uses followed by a correction from you within a few turns, over the last 4 weeks. Trend compares that with the 4 weeks before.</p>
    </div>
  );
}
