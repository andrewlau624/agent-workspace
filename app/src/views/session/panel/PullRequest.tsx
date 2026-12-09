import { useState } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import { AddressAction } from "../../../components/AddressAction";
import { Glyph } from "../../../components/glyphs";
import { Markdown } from "../../../components/Markdown";
import { Button, Dialog, Empty, Icon, IconButton, Menu, QueryError, type MenuItem } from "../../../components/ui";
import { optimistic } from "../../../lib/cache";
import { useAction, useQuery } from "../../../lib/hooks";
import { prIntents } from "../../../lib/intent";
import { ago, baseName, prTone } from "../../../lib/model";
import { conversation } from "./conversation";
import { PrFiles } from "./PrFiles";
import { PrMergeBox } from "./PrMergeBox";
import { PrReviewBox } from "./PrReviewBox";
import type { Finding, Severity } from "../../../rrw/types";
import type { ActivityItem, Check, SessionChanges, WorkItem } from "../../../types";
import { Counts } from "../Work";
import { usePanelMenu } from "./menu";

const REVIEW: Record<string, string> = { approved: "Approved", changes_requested: "Changes requested", review_required: "Review required" };
const TALK = new Set(["review_comment", "review", "bot_review", "comment"]);
const STATE: Record<string, string> = { open: "Open", merged: "Merged", closed: "Closed" };
type Tab = "conversation" | "files" | "checks";
const SEVERITY: Record<Severity, string> = { p0: "P0", p1: "P1", p2: "P2", p3: "P3" };
const RISK: Record<string, string> = { low: "Low risk", medium: "Medium risk", high: "High risk" };
/** The "src/invoices/cursor.ts: " a check item may start with: the item says what to check, not where. */
const CHECK_PATH = /^`?[\w.@/-]+\.\w+(?::\d+)?`?:\s+/;

/** One of the session's pull requests: its state, what it changes, its checks, what reviewers said,
 *  the analysis, and the review findings (with the actions that dismiss, send or post them). */
export function PullRequest({ pr, projectId, sessionId, changes }: { pr: WorkItem; projectId: string; sessionId: string | null; changes: SessionChanges | null }) {
  const app = useApp();
  // Its checks and activity are kept under the project it belongs to, which need not be the session's.
  const holder = pr.parent_id ?? pr.id;
  const checks = useQuery(() => api.workItemChecks(holder), [holder, pr.updated_at], undefined, ["pr_checks", "work_items"]);
  const activity = useQuery(() => api.projectActivity(holder, 100), [holder, pr.updated_at], undefined, ["work_items", "github_events", "pr_checks", "project_resources"]);
  const details = useQuery(
    () => (pr.repo && pr.number !== null ? api.prDetails(pr.repo, pr.number) : Promise.resolve(null)),
    [pr.repo, pr.number, pr.updated_at],
    `pr-details:${pr.repo ?? ""}:${pr.number ?? ""}`,
    // GitHub's answer (`gh pr view`): asked again when the sync records news of it, not on every write a working chat makes.
    ["work_items", "pr_checks", "github_events"],
  );
  const reviews = useQuery(
    () => (pr.repo && pr.number !== null ? api.reviewsList({ repo: pr.repo, pr_number: pr.number, limit: 10 }) : Promise.resolve([])),
    [pr.repo, pr.number],
    `reviews:${pr.repo ?? ""}:${pr.number ?? ""}`,
  );
  const latest = (reviews.data ?? []).find((r) => r.status === "done") ?? (reviews.data ?? [])[0];
  const findings = useQuery(() => (latest ? api.reviewFindings(latest.id, true) : Promise.resolve([])), [latest?.id], `findings:${latest?.id ?? ""}`);
  const [act, busy] = useAction(app.fail);
  const [tab, setTab] = useState<Tab>("conversation");
  const [posting, setPosting] = useState(false);
  const [rerunning, setRerunning] = useState(false);
  const [analyzing, setAnalyzing] = useState(false);
  const [openFindings, setOpenFindings] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const all = findings.data ?? [];
  const active = all.filter((f) => f.state !== "dismissed");
  const dismissed = all.filter((f) => f.state === "dismissed");
  /** What the actions apply to: the ticked findings, or every open one when none is ticked. */
  const openOnes = active.filter((f) => f.state === "open");
  const chosen = openOnes.some((f) => selected.has(f.id)) ? openOnes.filter((f) => selected.has(f.id)) : openOnes;
  const chosenIds = chosen.map((f) => f.id);
  const select = (id: string) =>
    setSelected((now) => {
      const next = new Set(now);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const runs = (checks.data ?? []).filter((c) => c.work_item_id === pr.id);
  const said = (activity.data ?? []).filter((a) => a.work_item_id === pr.id && TALK.has(a.kind) && a.body.trim());
  const state = pr.upstream_state ?? "open";
  // Requested changes with no comment row to act on are addressed from the pull request's line.
  const reviewOpen = prIntents(pr).includes("address_review") && !said.some((a) => a.intent === "address_review");
  const tone = prTone(pr);
  const d = details.data;
  // The Linear tickets of the row this pull request lives in (`work_rows`).
  // GitHub's answer when it has come, else what the last sync stored.
  const draft = state === "open" && (d ? d.is_draft : pr.is_draft);
  // What it changes: GitHub's count, else the session's own diff until GitHub answers.
  const size = d ? { files: d.changed_files, add: d.additions, del: d.deletions } : changes ? { files: changes.files.length, add: changes.insertions, del: changes.deletions } : null;
  const thread = conversation(said);
  const tickets = app.entries.find((e) => e.parts.some((p) => p.item.id === pr.id))?.tickets ?? [];

  const reload = () => (details.reload(), reviews.reload(), findings.reload());
  // After a write to GitHub: read the pull request again now, and sync so its row, checks and conversation follow.
  const afterWrite = () => {
    details.reload();
    void api.githubSync().then(() => (checks.reload(), activity.reload()), app.fail);
  };
  const analyze = () => {
    if (!pr.repo || pr.number === null) return;
    setAnalyzing(true);
    void api.prDetails(pr.repo, pr.number, true).then(reload, app.fail).finally(() => setAnalyzing(false));
  };
  const runReview = (full = false) =>
    act(async () => {
      if (!pr.repo || pr.number === null) return;
      await api.reviewRun({ repo: pr.repo, pr_number: pr.number, work_item_id: projectId, session_id: sessionId, full });
      reload();
    });
  const setFindingState = (ids: string[], reopen: boolean) =>
    // Shown at once; the backend's answer replaces it.
    optimistic<Finding[], Finding[]>(`findings:${latest?.id ?? ""}`, (list) => list.map((f) => (ids.includes(f.id) ? { ...f, state: reopen ? "open" : "dismissed" } : f)), reopen ? api.reviewReopen(ids) : api.reviewDismiss(ids)).then(() => findings.reload(), app.fail);
  const send = (ids: string[]) =>
    act(async () => {
      const out = await api.reviewSendToAgent(ids);
      app.notify("Sent to the agent", { label: "Open", run: () => app.go({ view: "session", id: out.session_id }) });
      findings.reload();
    });
  const post = (ids: string[]) =>
    act(async () => {
      const out = await api.reviewPost(ids);
      setPosting(false);
      app.notify(out.inline ? "Posted with inline comments" : "Posted (line comments refused; in the review body)");
      findings.reload();
    });
  // The findings' actions: in the panel's "…" (the panel is too narrow for a row of them); on a tab of its own, in the header.
  const many = chosen.length === 1 ? "" : ` ${chosen.length}`;
  const actions: MenuItem[] =
    pr.repo && pr.number !== null
      ? [
          ...(chosen.length > 0
            ? [
                { label: chosen.length === 1 ? "Have the agent address this" : `Have the agent address these${many}`, icon: "bot" as const, disabled: busy, section: "Findings", onSelect: () => void send(chosenIds) },
                { label: `Dismiss${many}`, icon: "x" as const, disabled: busy, onSelect: () => void setFindingState(chosenIds, false) },
                { label: "Post to GitHub…", icon: "up" as const, disabled: busy, onSelect: () => setPosting(true) },
              ]
            : []),
          { label: latest ? "Run review again" : "Run review", icon: "search", disabled: busy, onSelect: () => void runReview() },
        ]
      : [];
  const inPanel = usePanelMenu(actions);
  const toggle = (id: string) =>
    setOpenFindings((now) => {
      const next = new Set(now);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const tabs: { id: Tab; label: string; count?: number }[] = [
    { id: "conversation", label: "Conversation", count: said.length || undefined },
    { id: "files", label: "Files", count: size?.files },
    { id: "checks", label: "Checks", count: runs.length || undefined },
  ];
  const openCount = active.filter((f) => f.state === "open").length;
  const tally = { failed: runs.filter((c) => checkState(c) === "failed").length, running: runs.filter((c) => checkState(c) === "running").length, ok: runs.filter((c) => checkState(c) === "ok").length };
  const rerun = () =>
    act(async () => {
      if (!pr.repo || pr.number === null) return;
      const n = await api.prRerunFailed(pr.repo, pr.number);
      setRerunning(false);
      app.notify(n === 1 ? "Re-running 1 failed run" : `Re-running ${n} failed runs`);
      afterWrite();
    });

  return (
    <div className="prx" data-pr-tab>
      <p className="prx-line" data-tone={draft ? "draft" : tone}>
        <Glyph kind="pr" tone={tone} />
        <span className="prx-state">{draft ? "Draft" : (STATE[state] ?? state)}</span>
        {pr.repo && pr.number !== null && (
          <span className="prx-repo">
            {pr.repo} #{pr.number}
          </span>
        )}
        {pr.url && <IconButton icon="external" label="Open on GitHub" onClick={() => window.open(pr.url!, "_blank", "noreferrer")} />}
      </p>
      <h3 className="prx-title">{pr.title}</h3>
      <p className="prx-meta">
        {pr.author && <span>{pr.author}</span>}
        {pr.base_ref && pr.head_ref && (
          <span className="prx-refs" title={`Merges ${pr.head_ref} into ${pr.base_ref}`}>
            <span className="tag">{pr.base_ref}</span>
            <Icon name="arrow-left" />
            <span className="tag">{pr.head_ref}</span>
          </span>
        )}
        {size && (
          <span className="prx-size">
            {size.files === 1 ? "1 file" : `${size.files} files`}
            <Counts add={size.add} del={size.del} />
          </span>
        )}
        {pr.review_decision && REVIEW[pr.review_decision] && <span>{REVIEW[pr.review_decision]}</span>}
        {tickets.map((t) => (
          <a key={t.url} className="tag" href={t.url} target="_blank" rel="noreferrer" title={[t.title, t.state].filter(Boolean).join(" · ")}>
            {t.identifier ?? t.title}
          </a>
        ))}
        {state === "open" && reviewOpen && <AddressAction itemId={pr.id} intent="address_review" />}
      </p>

      <QueryError error={details.error} retry={details.reload} />
      <div className="prx-tabs" role="tablist" aria-label="Pull request">
        {tabs.map((t) => (
          <button key={t.id} type="button" role="tab" aria-selected={tab === t.id} className="panel-tab" data-prx-tab={t.id} onClick={() => setTab(t.id)}>
            {t.label}
            {t.count !== undefined && <span className="pane-count"> {t.count}</span>}
          </button>
        ))}
      </div>

      {tab === "conversation" && (
        <>
          {pr.body?.trim() ? <Markdown className="prx-body" source={pr.body} /> : <p className="set-note">No description</p>}

          {pr.repo && pr.number !== null && (
            <details className="prx-assist">
              <summary>
                <Icon name="chevron-right" size="sm" />
                Assistant review
                {d?.analysis && <span className="tag">{RISK[d.analysis.risk]}</span>}
                {openCount > 0 && <span className="pane-count">{openCount === 1 ? "1 open finding" : `${openCount} open findings`}</span>}
                {latest?.status === "running" && <span className="pane-count">reviewing…</span>}
              </summary>
              <section className="prx-section" aria-label="Analysis">
                <header className="prx-section-head">
                  <span>Analysis</span>
                  {!d?.analysis && (
                    <Button variant="ghost" icon="gauge" onClick={analyze} busy={analyzing} disabled={analyzing}>
                      Analyze
                    </Button>
                  )}
                </header>
                {d?.analysis ? (
                  <div className="prx-analysis" data-risk={d.analysis.risk}>
                    <p className="prx-risk">
                      <span className="tag">{RISK[d.analysis.risk]}</span>
                      {d.analysis.risk_reason}
                    </p>
                    <Markdown source={d.analysis.summary} />
                    {d.analysis.what_to_check.length > 0 && (
                      <ul className="prx-check-list">
                        {d.analysis.what_to_check.map((w) => (
                          <li key={w}>
                            <Markdown source={w.replace(CHECK_PATH, "")} />
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                ) : (
                  analyzing && <p className="set-note">Reading the diff…</p>
                )}
              </section>
              <section className="prx-section" aria-label="Review findings">
                <header className="prx-section-head">
                  <span>
                    Findings {active.length > 0 && <span className="pane-count">{active.length}</span>}
                  </span>
                  {!inPanel && <Menu label="Findings actions" items={actions} />}
                </header>
                <QueryError error={reviews.error ?? findings.error} retry={() => (reviews.reload(), findings.reload())} />
                {latest?.status === "failed" && <p className="set-note set-bad">{latest.error ?? "The review failed"}</p>}
                <ul className="prx-findings">
                  {active.map((f) => (
                    <FindingItem key={f.id} finding={f} open={openFindings.has(f.id)} onToggle={() => toggle(f.id)} onDismiss={() => void setFindingState([f.id], false)} onSend={() => void send([f.id])} selected={selected.has(f.id)} onSelect={() => select(f.id)} />
                  ))}
                </ul>
                {findings.data && active.length === 0 && latest?.status !== "running" &&
                  (latest ? (
                    <p className="set-note">No findings open</p>
                  ) : (
                    <span>
                      <Button variant="ghost" icon="search" busy={busy} disabled={busy} onClick={() => void runReview()}>
                        Run review
                      </Button>
                    </span>
                  ))}
                {dismissed.length > 0 && (
                  <details className="prx-dismissed">
                    <summary>{dismissed.length} dismissed</summary>
                    <ul className="prx-findings">
                      {dismissed.map((f) => (
                        <FindingItem key={f.id} finding={f} open={openFindings.has(f.id)} onToggle={() => toggle(f.id)} onReopen={() => void setFindingState([f.id], true)} />
                      ))}
                    </ul>
                  </details>
                )}
              </section>
            </details>
          )}

          <QueryError error={activity.error} retry={activity.reload} />
          {thread.length > 0 && (
            <ul className="prx-list" aria-label="Conversation">
              {thread.map((e) =>
                e.kind === "said" ? (
                  <Said key={e.item.id} a={e.item} prId={pr.id} />
                ) : (
                  <li key={`${e.path}:${e.line ?? ""}`} className="prx-thread">
                    <p className="prx-where" title={e.path}>
                      {e.path}
                      {e.line ? `:${e.line}` : ""}
                    </p>
                    <ul className="prx-list">
                      {e.items.map((a) => (
                        <Said key={a.id} a={a} prId={pr.id} />
                      ))}
                    </ul>
                  </li>
                ),
              )}
            </ul>
          )}
          {activity.data && said.length === 0 && <Empty>No reviews or comments yet</Empty>}
          {pr.repo && pr.number !== null && <PrMergeBox pr={pr} repo={pr.repo} number={pr.number} headSha={d?.head_sha ?? pr.head_sha} draft={draft} onDone={afterWrite} />}
          {state === "open" && pr.repo && pr.number !== null && <PrReviewBox repo={pr.repo} number={pr.number} url={pr.url} onDone={afterWrite} />}
        </>
      )}

      {tab === "files" && d && <PrFiles key={`${d.repo}#${d.number}@${d.head_sha}`} pr={d} />}

      {tab === "checks" && (
        <>
          {runs.length > 0 && (
            <header className="prx-section-head">
              <span className="prx-tally">
                {tally.failed > 0 && <span data-state="failed">{tally.failed} failed</span>}
                {tally.running > 0 && <span data-state="running">{tally.running} running</span>}
                {tally.ok > 0 && <span data-state="ok">{tally.ok} passed</span>}
              </span>
              {tally.failed > 0 && state === "open" && pr.repo && pr.number !== null && (
                <Button variant="ghost" icon="refresh" disabled={busy} onClick={() => setRerunning(true)}>
                  Re-run failed
                </Button>
              )}
            </header>
          )}
          {runs.length > 0 && (
            <ul className="prx-list" aria-label="Checks">
              {[...runs].sort((x, y) => CHECK_ORDER[checkState(x)] - CHECK_ORDER[checkState(y)]).map((c) => (
                <li key={c.name} className="prx-check" data-state={checkState(c)}>
                  <Glyph kind={c.failed ? "step-failed" : c.status !== "completed" ? "step-running" : "step-done"} />
                  {c.url ? (
                    <a className="prx-name" href={c.url} target="_blank" rel="noreferrer">
                      {c.name}
                    </a>
                  ) : (
                    <span className="prx-name">{c.name}</span>
                  )}
                  {c.failed && state === "open" && <AddressAction itemId={pr.id} intent="fix_checks" />}
                </li>
              ))}
            </ul>
          )}
          {checks.data && runs.length === 0 && <Empty>No checks on this pull request</Empty>}
        </>
      )}

      {rerunning && (
        <Dialog
          title={`Re-run failed checks on ${pr.repo} #${pr.number}?`}
          onClose={() => setRerunning(false)}
          footer={
            <>
              <Button onClick={() => setRerunning(false)}>Cancel</Button>
              <Button variant="primary" icon="refresh" busy={busy} onClick={() => void rerun()}>
                Re-run failed
              </Button>
            </>
          }
        >
          <p>GitHub Actions starts the failed jobs of this commit's failed runs again. Checks from other CI are re-run there.</p>
        </Dialog>
      )}

      {posting && (
        <Dialog
          title="Post these findings to GitHub?"
          onClose={() => setPosting(false)}
          footer={
            <>
              <Button onClick={() => setPosting(false)}>Cancel</Button>
              <Button icon="up" variant="danger" disabled={busy} onClick={() => void post(chosenIds)}>
                Post as one review
              </Button>
            </>
          }
        >
          <p>They become line comments on {pr.repo} #{pr.number}. This is the only action here that writes to GitHub; it cannot be undone from the app.</p>
        </Dialog>
      )}
    </div>
  );
}

/** How a check row reads: failed (decided by the backend), still running, or passed. */
const checkState = (c: Check) => (c.failed ? "failed" : c.status !== "completed" ? "running" : "ok");
/** Failed first, then running, as GitHub lists them. */
const CHECK_ORDER: Record<ReturnType<typeof checkState>, number> = { failed: 0, running: 1, ok: 2 };

const SAID_STATE: Record<string, string> = { approved: "approved", changes_requested: "requested changes", commented: "reviewed", dismissed: "review dismissed" };

/** One review or comment: who, what kind of review, when (linking to it on GitHub), and the agent action it asks for. */
function Said({ a, prId }: { a: ActivityItem; prId: string }) {
  return (
    <li className="prx-say" data-open={!!a.intent || undefined}>
      <p className="prx-who">
        <span className="prx-author">{a.author ?? "Reviewer"}</span>
        {(a.kind === "review" || a.kind === "bot_review") && a.state && SAID_STATE[a.state] && <span>{SAID_STATE[a.state]}</span>}
        {a.url ? (
          <a className="prx-when" href={a.url} target="_blank" rel="noreferrer">
            {ago(a.occurred_at)}
          </a>
        ) : (
          <span className="prx-when">{ago(a.occurred_at)}</span>
        )}
        {a.intent && <AddressAction itemId={prId} intent={a.intent} />}
      </p>
      <Markdown className="prx-body" source={a.body} />
    </li>
  );
}

function FindingItem({ finding, open, onToggle, onDismiss, onSend, onReopen, selected, onSelect }: { finding: Finding; open: boolean; onToggle: () => void; onDismiss?: () => void; onSend?: () => void; onReopen?: () => void; selected?: boolean; onSelect?: () => void }) {
  const dormant = finding.state === "dismissed" || finding.state === "posted";
  return (
    <li className="prx-finding" data-severity={finding.severity} data-state={finding.state} data-open={open || undefined}>
      <div className="prx-finding-head">
        {onSelect && finding.state === "open" && <input type="checkbox" checked={!!selected} onChange={onSelect} aria-label={`Select: ${finding.title}`} />}
        <button type="button" className="prx-finding-title" aria-expanded={open} onClick={onToggle}>
          <span className="prx-sev" data-severity={finding.severity}>
            {SEVERITY[finding.severity]}
          </span>
          <span className="prx-finding-text">{finding.title}</span>
          {finding.validated && (
            <span className="prx-valid" title={finding.validation_note ?? "Confirmed by the second pass"}>
              <Icon name="check" size="sm" /> Confirmed
            </span>
          )}
          <span className="prx-where" title={`${finding.file}:${finding.line_start}`}>
            {baseName(finding.file)}:{finding.line_start}
          </span>

        </button>
        {!dormant && (
          <Menu
            label={`Finding: ${finding.title}`}
            items={[
              { label: "Dismiss", icon: "x", onSelect: () => onDismiss?.() },
              ...(finding.state === "open" ? [{ label: "Have the agent address this", icon: "bot" as const, onSelect: () => onSend?.() }] : []),
            ]}
          />
        )}
        {finding.state === "dismissed" && onReopen && (
          <button type="button" className="link" onClick={onReopen}>
            Reopen
          </button>
        )}
      </div>
      {open && (
        <div className="prx-finding-body">
          <Markdown source={finding.explanation} />
          {finding.suggested_fix && (
            <blockquote className="prx-fix">
              <Markdown source={finding.suggested_fix} />
            </blockquote>
          )}
          {finding.validation_note && <p className="set-note">{finding.validated ? "Confirmed" : "Not confirmed"}: {finding.validation_note}</p>}
          {finding.state === "posted" && <p className="set-note">Posted{finding.posted_url ? <> · <a href={finding.posted_url} target="_blank" rel="noreferrer">on GitHub</a></> : ""}</p>}
          {finding.state === "sent_to_agent" && <p className="set-note">Sent to the agent</p>}
        </div>
      )}
    </li>
  );
}
