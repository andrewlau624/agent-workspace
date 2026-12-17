// Work: one card per project, in the lane its sessions and pull requests put it in. Needs you, Running and Ready are
// derived and cannot be dragged into; Done is the shipped log of the last 14 days (drop a card there to mark it done,
// drag it back to Ready to reopen). The same data reads as a table from the toggle.
import { useState } from "react";
import { useApp } from "../App";
import { Glyph, markGlyph } from "../components/glyphs";
import { DRAG } from "../components/shell/HomePane";
import { Page } from "../components/layout";
import { Button, Empty, Icon, Menu, Segmented } from "../components/ui";
import { useKeys, useStored } from "../lib/hooks";
import { ago, atWork, prTone, routeHash, sessionRoute, type Entry } from "../lib/model";

export const WORK_SHORTCUTS = [
  { keys: "j / k", label: "Next / previous project" },
  { keys: "↵", label: "Open the selected project" },
];
type Lane = "needs" | "running" | "ready" | "done";
const LANES: { key: Lane; label: string }[] = [
  { key: "needs", label: "Needs you" },
  { key: "running", label: "Running" },
  { key: "ready", label: "Ready" },
  { key: "done", label: "Done" },
];
const SHIPPED = 14 * 86_400_000;

/** The one quiet fact of a card: what blocks it, what it is doing, or how it ended. */
function fact(e: Entry): string {
  if (e.waiting[0]) return e.waiting[0].title;
  const item = e.item!;
  if (e.done) return item.status === "merged" && item.number ? `Merged #${item.number}` : item.status === "closed" ? "Closed" : "Done";
  const last = [...e.sessions].sort((a, b) => b.updated_at.localeCompare(a.updated_at))[0];
  if (e.mark === "running") return "Working";
  if (e.mark === "failed") return "Failed";
  return plain(last?.summary ?? "") || (last ? (last.title ?? "") : "");
}
/** The first sentence of a summary, without its Markdown. */
function plain(md: string): string {
  const line = md.split("\n").find((l) => l.trim()) ?? "";
  const text = line.replace(/[`*_#>]/g, "").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").trim();
  const end = text.search(/[.!?](\s|$)/);
  return end > 0 ? text.slice(0, end + 1) : text;
}
/** The tab a project opens at: the session that wants you, else the one that runs, else its overview. */
function target(e: Entry) {
  const s = e.sessions.find((x) => e.waiting.some((w) => w.session_id === x.id)) ?? e.sessions.find(atWork);
  return s ? sessionRoute(s) : e.route;
}

export function WorkView() {
  const app = useApp();
  const [mode, setMode] = useStored<"board" | "table">("cockpit.work.view", "table");
  const [folded, setFolded] = useStored<Lane[]>("cockpit.work.folded", ["done"]);
  const [over, setOver] = useState<Lane | null>(null);
  const [expanded, setExpanded] = useState<string[]>([]);
  const projects = app.entries.filter((e) => e.item && e.group !== "pickup" && (e.sessions.length > 0 || e.item.source === "manual"));
  const lanes: Record<Lane, Entry[]> = {
    needs: projects.filter((e) => !e.done && e.group === "needs"),
    running: projects.filter((e) => !e.done && e.group === "running"),
    ready: projects.filter((e) => !e.done && e.group === "ready"),
    done: projects.filter((e) => e.done && Date.now() - Date.parse(e.updated_at) < SHIPPED).sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
  };
  // A lane shows only when something is in it.
  const shown = LANES.filter((l) => lanes[l.key].length > 0);
  const flat = shown.flatMap((l) => lanes[l.key]);
  const [sel, setSel] = useState(-1);
  useKeys({ j: () => setSel((n) => Math.min(flat.length - 1, n + 1)), k: () => setSel((n) => Math.max(0, n - 1)), Enter: sel >= 0 && flat[sel] ? () => app.go(target(flat[sel]!)) : undefined });

  // Only Done takes a drop (mark done) and only Ready takes one back from it (reopen).
  const accepts = (lane: Lane) => lane === "done" || lane === "ready";
  const drop = (lane: Lane, key: string) => {
    const e = projects.find((x) => x.key === key);
    if (!e?.item || e.item.source !== "manual") return;
    if (lane === "done" && !e.done) app.updateProject(e.item, { done: true });
    if (lane === "ready" && e.done) app.updateProject(e.item, { done: false });
  };
  const menu = (e: Entry) => (
    <Menu
      items={[
        pr(e)?.url && { label: `Open #${pr(e)!.number} on GitHub`, icon: "external", onSelect: () => window.open(pr(e)!.url!, "_blank", "noreferrer") },
        e.item!.source === "manual" && { label: e.done ? "Reopen" : "Mark done", icon: "check", onSelect: () => app.updateProject(e.item!, { done: !e.done }) },
        { label: "Archive", icon: "archive", onSelect: () => app.archive(e) },
      ]}
    />
  );
  const pr = (e: Entry) => app.items.find((i) => i.kind === "pr" && (i.parent_id === e.item!.id || i.id === e.item!.id));
  const chips = (e: Entry) => {
    const p = pr(e);
    return (
      <>
        {p &&
          (p.url ? (
            <a className="card-pr" href={p.url} target="_blank" rel="noreferrer" title={p.title} onClick={(ev) => ev.stopPropagation()}>
              <Glyph kind="pr" tone={prTone(p)} />#{p.number}
            </a>
          ) : (
            <span className="card-pr" title={p.title}>
              <Glyph kind="pr" tone={prTone(p)} />#{p.number}
            </span>
          ))}
        <span className="card-time">{e.done ? new Date(e.updated_at).toLocaleDateString([], { month: "short", day: "numeric" }) : ago(e.updated_at)}</span>
      </>
    );
  };
  const glyph = (e: Entry) => <Glyph kind={e.done ? "step-done" : markGlyph(e.mark)} />;

  return (
    <Page
      wide
      title="Work"
      data-main="work"
      actions={
        <>
          <Segmented
            label="View"
            value={mode}
            onChange={setMode}
            options={[
              { value: "board", label: "Board" },
              { value: "table", label: "Table" },
            ]}
          />
          <Button icon="plus" onClick={app.newProject}>
            New
          </Button>
        </>
      }
    >
      {shown.length === 0 && <Empty>Nothing in progress</Empty>}
      {shown.length === 0 ? null : mode === "board" ? (
        <div className="board" style={{ ["--lanes" as string]: Math.max(shown.length, 1) }}>
          {shown.map((lane) => (
            <section
              key={lane.key}
              className="lane"
              data-lane={lane.key}
              data-over={over === lane.key || undefined}
              aria-label={lane.label}
              onDragOver={(ev) => accepts(lane.key) && ev.dataTransfer.types.includes(DRAG) && (ev.preventDefault(), setOver(lane.key))}
              onDragLeave={() => setOver(null)}
              onDrop={(ev) => (ev.preventDefault(), setOver(null), drop(lane.key, ev.dataTransfer.getData(DRAG)))}
            >
              <h2 className="lane-head">
                <span className="lane-pill">{lane.label}</span>
                {lanes[lane.key].length > 0 && lanes[lane.key].length}
              </h2>
              <div className="lane-cards">
                {lanes[lane.key].map((e) => (
                  <article key={e.key} className="card" data-card={e.key} tabIndex={0} aria-selected={flat[sel] === e || undefined} draggable={e.item!.source === "manual"} onDragStart={(ev) => (ev.dataTransfer.setData(DRAG, e.key), (ev.dataTransfer.effectAllowed = "move"))} onClick={() => app.go(target(e))} onKeyDown={(ev) => ev.key === "Enter" && ev.target === ev.currentTarget && app.go(target(e))}>
                    <h3 className="card-title" data-unread={e.mark === "unseen" || undefined}>
                      {glyph(e)}
                      {e.title}
                    </h3>
                    <p className="card-fact">{fact(e)}</p>
                    <div className="card-chips">{chips(e)}</div>
                    <span onClick={(ev) => ev.stopPropagation()}>{menu(e)}</span>
                  </article>
                ))}
                {lane.key === "done" && (
                  <a className="done-line" href="#/done">
                    Archive
                    <Icon name="arrow-right" size="sm" />
                  </a>
                )}
              </div>
            </section>
          ))}
        </div>
      ) : (
        <div className="work-table" role="table" data-work-table>
          {shown.map((lane) => {
            const shut = folded.includes(lane.key);
            return (
              <section key={lane.key} className="work-group" data-lane={lane.key}>
                <button type="button" className="pane-label" aria-expanded={!shut} onClick={() => setFolded((now) => (now.includes(lane.key) ? now.filter((k) => k !== lane.key) : [...now, lane.key]))}>
                  {lane.label}
                  {lanes[lane.key].length > 0 && <span className="pane-count">{lanes[lane.key].length}</span>}
                </button>
                {!shut &&
                  lanes[lane.key].map((e) => (
                    <div key={e.key} className="work-rows">
                      <div className="work-row" role="row">
                        <button type="button" className="pane-fold" aria-label={expanded.includes(e.key) ? "Hide sessions" : "Show sessions"} aria-expanded={expanded.includes(e.key)} disabled={e.sessions.length === 0} onClick={() => setExpanded((now) => (now.includes(e.key) ? now.filter((k) => k !== e.key) : [...now, e.key]))}>
                          <Icon name={expanded.includes(e.key) ? "chevron-down" : "chevron-right"} size="sm" />
                        </button>
                        <a className="work-name" href={routeHash(target(e))} data-unread={e.mark === "unseen" || undefined}>
                          {glyph(e)}
                          <span>{e.title}</span>
                        </a>
                        <span className="work-fact">{fact(e)}</span>
                        <span className="work-cells">{chips(e)}</span>
                        {menu(e)}
                      </div>
                      {expanded.includes(e.key) &&
                        e.sessions.map((s) => (
                          <a key={s.id} className="work-row work-session" href={routeHash(sessionRoute(s))}>
                            <span className="work-name">{s.title ?? app.prompts[s.id] ?? "Session"}</span>
                            <span className="work-cells">
                              <span className="card-time">{ago(s.updated_at)}</span>
                            </span>
                          </a>
                        ))}
                    </div>
                  ))}
              </section>
            );
          })}
        </div>
      )}
    </Page>
  );
}
