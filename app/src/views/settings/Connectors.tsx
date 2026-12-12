// Settings → Connectors: the services and tools Claude can call, as the Claude CLI and `gh` report them. Here a connector
// is paused everywhere (left out of new and reopened sessions through `deniedMcpServers`); a project, an agent, the
// composer and a live session switch it narrower with ConnectorPicker. The list draws from the last one kept (window cache, then the backend's file) while
// `claude mcp list` (10 to 30 s) runs behind it. See WIRING.md "Connectors".
import { useEffect, useState } from "react";
import { api } from "../../api";
import type { CatalogEntry, Connector, ConnectorList } from "../../agentsApi";
import type { ConnectorMemory, ConnectorUsage } from "../../connectorControlsApi";
import { useApp } from "../../App";
import { BrandMark } from "../../components/BrandMark";
import { brandFor, connectorName, connectorPurpose, fromClaudeAi, isOwnServer } from "../../components/brandMarks";
import { Button, Dialog, Empty, Menu, QueryError, Segmented, type MenuItem } from "../../components/ui";
import { cached, optimistic, store } from "../../lib/cache";
import { signedInText, signInConnector } from "../../lib/connectorSignIn";
import { useQuery } from "../../lib/hooks";

const LIST = "connectors";
const PAUSED = "connectors-paused";
/** A list this young is not asked for again when the database changes: each `claude mcp list` takes seconds. */
const FRESH_MS = 5 * 60_000;

// One `claude mcp list` at a time. Before, every database change restarted the call and dropped the one in flight, so
// with sessions running the list never arrived and the page stayed empty.
let inflight: Promise<ConnectorList> | null = null;
let last: { list: ConnectorList; at: number } | null = null;
function loadConnectors(): Promise<ConnectorList> {
  if (inflight) return inflight;
  if (last && Date.now() - last.at < FRESH_MS) return Promise.resolve(last.list);
  inflight = api.connectorsList(null, false).then(
    (list) => ((last = { list, at: Date.now() }), (inflight = null), list),
    (e) => {
      inflight = null;
      throw e;
    },
  );
  return inflight;
}
/** After a change the next read must be a real one. */
const expire = () => void (last = null);

type Group = "services" | "tools";
type State = { word: string; bad?: boolean } | { button: string; run: () => void; busy?: boolean };
interface Row {
  key: string;
  /** What the mark is looked up by. */
  mark: string;
  name: string;
  purpose: string;
  group: Group;
  state: State;
  /** Why it is not working, in plain words. */
  reason?: string;
  /** 0 connected, 1 paused, 2 needs you, 3 not added yet. */
  rank: number;
  menu: MenuItem[];
  connector?: Connector;
}

/** The CLI's failure in words a person can act on; the CLI's own text stays in Show details. */
function plainReason(status: string): string {
  if (/ENOENT|command not found|no such file/i.test(status)) return "Can't start: command not found";
  const code = Number(/HTTP (\d{3})/.exec(status)?.[1] ?? 0);
  if (code === 401 || code === 403) return "Sign-in expired";
  if (code === 404) return "Nothing answers at its address";
  if (code === 410) return "The service has moved or closed";
  if (code >= 500) return "The service is having trouble";
  if (code) return "The service refused to connect";
  if (/time(d)? ?out/i.test(status)) return "It did not answer in time";
  return "Can't connect";
}

const mb = (n: number) => `${Math.round(n)} MB`;
function memoryLine(m: ConnectorMemory | undefined): string | undefined {
  if (!m || m.per_session_mb === null) return undefined;
  return m.live_copies > 0 ? `About ${mb(m.live_mb)} now, in ${m.live_copies} ${m.live_copies === 1 ? "session" : "sessions"}` : `About ${mb(m.per_session_mb)} in each session`;
}

/** Settings → Memory: what each local connector costs per session, heaviest first, with its Pause beside it. */
export function ConnectorMemoryRows() {
  const app = useApp();
  const [memory, setMemory] = useState<ConnectorMemory[] | null>(null);
  const paused = useQuery(() => api.connectorPolicyGet({ kind: "global" }).then((p) => p.off), [], PAUSED);
  useEffect(() => void api.connectorsMemory().then(setMemory, () => setMemory([])), []);
  const rows = (memory ?? []).filter((m) => m.per_session_mb !== null && !isOwnServer(m.name)).sort((a, b) => (b.per_session_mb ?? 0) - (a.per_session_mb ?? 0));
  if (!rows.length) return null;
  const off = new Set(paused.data ?? []);
  const pause = (raw: string, on: boolean) => {
    const name = connectorName(raw);
    void optimistic<string[], unknown>(PAUSED, (names) => (on ? [...names.filter((n) => n !== raw), raw] : names.filter((n) => n !== raw)), api.connectorPause(raw, on)).then(
      () => app.notify(on ? `${name} paused in new sessions` : `${name} is back in new sessions`),
      app.fail,
    );
  };
  return (
    <div className="set-group" aria-label="Connectors">
      {rows.map((m) => {
        const on = !off.has(m.name);
        return (
          <div key={m.name} className="set-row">
            <span>
              {connectorName(m.name)} <span className="set-value">{memoryLine(m)}</span>
            </span>
            <button type="button" role="switch" className="switch" aria-checked={on} aria-label={`${connectorName(m.name)} in new sessions`} title={on ? "On in new sessions" : "Paused"} onClick={() => pause(m.name, on)} />
          </div>
        );
      })}
    </div>
  );
}

export function ConnectorsSection() {
  const app = useApp();
  const list = useQuery(loadConnectors, [], LIST);
  const paused = useQuery(() => api.connectorPolicyGet({ kind: "global" }).then((p) => p.off), [], PAUSED);
  const [memory, setMemory] = useState<ConnectorMemory[]>([]);
  const [slow, setSlow] = useState(false);
  const [details, setDetails] = useState<Row | null>(null);
  const [removing, setRemoving] = useState<Row | null>(null);
  const [adding, setAdding] = useState(false);
  /** Connectors whose sign-in (`claude mcp login`, in the browser) is under way. */
  const [signingIn, setSigningIn] = useState<string[]>([]);

  useEffect(() => {
    // The last list the backend kept draws the first frame on a fresh start; the real one replaces it when it lands.
    if (cached(LIST) === undefined) void api.connectorsCached().then((c) => c && cached(LIST) === undefined && store(LIST, c), () => {});
    // What each local server costs, for its menu. Read once: it lists processes.
    void api.connectorsMemory().then(setMemory, () => {});
    const t = setTimeout(() => setSlow(true), 1000);
    return () => clearTimeout(t);
  }, []);

  const data = list.data;
  const off = new Set(paused.data ?? []);

  const copy = (command: string) => {
    void navigator.clipboard?.writeText(command).catch(() => {});
    app.notify("Copied. Paste it in a terminal.");
  };
  const pause = (c: Connector, on: boolean) => {
    const name = connectorName(c.name);
    void optimistic<string[], unknown>(PAUSED, (names) => (on ? [...names.filter((n) => n !== c.name), c.name] : names.filter((n) => n !== c.name)), api.connectorPause(c.name, on)).then(
      () => app.notify(on ? `${name} paused in new sessions` : `${name} is back in new sessions`),
      app.fail,
    );
  };
  const connect = (entry: CatalogEntry) => {
    if (entry.kind === "cli") return copy(entry.add_command);
    expire();
    const standIn: Connector = { name: entry.id, target: entry.target ?? "", transport: entry.transport ?? "http", health: entry.transport === "stdio" ? "not_checked" : "needs_auth", status_text: "", scope: "user", scope_text: null, catalog_id: entry.id, superseded_by: null };
    void optimistic<ConnectorList, unknown>(LIST, (l) => ({ ...l, connectors: [...l.connectors, standIn], catalog: l.catalog.map((e) => (e.id === entry.id ? { ...e, installed: true } : e)) }), api.connectorAddKnown(entry.id, "user", null)).catch(app.fail);
  };
  const signIn = (c: Connector) => {
    const name = connectorName(c.name);
    setSigningIn((now) => [...now, c.name]);
    app.notify(`Finish signing in to ${name} in your browser`);
    const done = () => setSigningIn((now) => now.filter((n) => n !== c.name));
    signInConnector(api, c.name).then(
      (job) => (done(), expire(), list.reload(), app.notify(signedInText(name, job))),
      (e) => (done(), app.fail(e)),
    );
  };
  const remove = (row: Row) => {
    const c = row.connector!;
    setRemoving(null);
    expire();
    void optimistic<ConnectorList, unknown>(LIST, (l) => ({ ...l, connectors: l.connectors.filter((x) => x.name !== c.name) }), api.connectorRemove(c.name, null, null)).then(() => app.notify(`${row.name} removed`), app.fail);
  };

  const rows: Row[] = [];
  if (data) {
    const gh = data.github;
    rows.push({
      key: "github",
      mark: "github",
      name: "GitHub",
      purpose: connectorPurpose("github"),
      group: "services",
      state: gh.authenticated ? { word: "Connected" } : { button: "Sign in", run: () => copy(gh.installed ? "gh auth login" : "brew install gh && gh auth login") },
      rank: gh.authenticated ? 0 : 2,
      menu: [],
    });
    for (const c of data.connectors) {
      if (isOwnServer(c.name)) continue;
      const local = c.transport === "stdio";
      const claudeAi = fromClaudeAi(c.name);
      const known = brandFor(c.name) !== null || connectorPurpose(c.name) !== "";
      const name = connectorName(c.name);
      const isPaused = off.has(c.name);
      const state: State = isPaused
        ? { word: "Paused" }
        : c.health === "needs_auth"
          ? { button: "Sign in", run: () => signIn(c), busy: signingIn.includes(c.name) }
          : c.health === "failed"
            ? { word: "Not working", bad: true }
            : c.health === "disabled"
              ? { word: "Off" }
              : { word: c.health === "connected" ? "Connected" : "On" };
      const row: Row = {
        key: c.name,
        mark: c.name,
        name,
        purpose: connectorPurpose(c.name),
        group: local || (!claudeAi && !known) ? "tools" : "services",
        state,
        // A failing copy of a service whose claude.ai connector is also added points to that one.
        reason: !isPaused && c.health === "failed" ? plainReason(c.status_text) + (c.superseded_by ? `. ${connectorName(c.superseded_by)} is also added through claude.ai; this one can be removed` : "") : undefined,
        rank: isPaused ? 1 : c.health === "needs_auth" || c.health === "failed" ? 2 : 0,
        menu: [],
        connector: c,
      };
      const cost = memoryLine(memory.find((m) => m.name === c.name));
      row.menu = [
        isPaused ? { label: "Resume", title: "Back in new sessions", section: cost, onSelect: () => pause(c, false) } : { label: "Pause", title: "Left out of new and reopened sessions", section: cost, onSelect: () => pause(c, true) },
        !local && !claudeAi && c.health !== "needs_auth" && { label: "Sign out", onSelect: () => copy(`claude mcp logout ${c.name}`) },
        claudeAi && { label: "Manage in Claude", onSelect: () => window.open("https://claude.ai/settings/connectors", "_blank", "noreferrer") },
        { label: "Show details", onSelect: () => setDetails(row) },
        !claudeAi && { label: "Remove…", danger: true, onSelect: () => setRemoving(row) },
      ].filter(Boolean) as MenuItem[];
      rows.push(row);
    }
    for (const entry of data.catalog ?? []) {
      if (entry.installed || entry.kind === "cli") continue;
      rows.push({ key: `catalog:${entry.id}`, mark: entry.id, name: entry.name, purpose: connectorPurpose(entry.id), group: entry.transport === "stdio" ? "tools" : "services", state: { button: "Connect", run: () => connect(entry) }, rank: 3, menu: [] });
    }
  }
  const sorted = (group: Group) => rows.filter((r) => r.group === group).sort((a, b) => a.rank - b.rank || a.name.localeCompare(b.name));

  return (
    <section className="set-section conn" aria-label="Connectors">
      <header className="conn-head">
        <p className="conn-intro">Sessions start with every connected service that is not paused. A project, an agent or a session can leave more out.</p>
        <Button onClick={() => setAdding(true)}>Add custom…</Button>
      </header>
      <QueryError error={list.error} retry={() => (expire(), list.reload())} />
      {!data && !list.error && slow && <Empty>Checking…</Empty>}
      {(["services", "tools"] as const).map((group) => {
        const items = sorted(group);
        if (items.length === 0) return null;
        return (
          <div key={group} className="conn-group">
            <h2 className="conn-group-title">{group === "services" ? "Services" : "Developer tools"}</h2>
            <ul className="conn-list">
              {items.map((r) => (
                <ConnectorRow key={r.key} row={r} onDetails={() => setDetails(r)} />
              ))}
            </ul>
          </div>
        );
      })}
      {details && <DetailsDialog row={details} onClose={() => setDetails(null)} />}
      {removing && (
        <Dialog
          title={`Remove ${removing.name}?`}
          onClose={() => setRemoving(null)}
          footer={
            <>
              <Button variant="ghost" onClick={() => setRemoving(null)}>
                Cancel
              </Button>
              <Button variant="danger" onClick={() => remove(removing)}>
                Remove
              </Button>
            </>
          }
        >
          <p>Claude will no longer be able to use it in any session.</p>
        </Dialog>
      )}
      {adding && <AddDialog onClose={() => setAdding(false)} />}
    </section>
  );
}

function ConnectorRow({ row, onDetails }: { row: Row; onDetails: () => void }) {
  const attention = row.rank === 2 && row.connector !== undefined;
  return (
    <li className="conn-row" data-attention={attention || undefined}>
      <span className="conn-tile">
        <BrandMark name={row.mark} />
      </span>
      <span className="conn-body">
        <span className="conn-main">
          <span className="conn-name">{row.name}</span>
          {row.purpose && <span className="conn-purpose">{row.purpose}</span>}
        </span>
        {"word" in row.state ? (
          <span className="conn-state" data-bad={row.state.bad || undefined}>
            {row.state.word}
          </span>
        ) : (
          <Button busy={row.state.busy} onClick={row.state.run}>
            {row.state.button}
          </Button>
        )}
        <span className="conn-more">{row.menu.length > 0 && <Menu label={`More for ${row.name}`} items={row.menu} />}</span>
        {row.reason && (
          <span className="conn-reason">
            {row.reason}.{" "}
            <button type="button" className="link" onClick={onDetails}>
              Show details
            </button>
          </span>
        )}
      </span>
    </li>
  );
}

function DetailsDialog({ row, onClose }: { row: Row; onClose: () => void }) {
  const c = row.connector;
  const app = useApp();
  const [tools, setTools] = useState<string[] | null>(null);
  const [usage, setUsage] = useState<ConnectorUsage | null>(null);
  useEffect(() => {
    if (c) void api.connectorTools(c.name).then((t) => setTools(t?.tools.map((x) => x.name) ?? null), () => {});
    // How much it is used helps decide whether to pause it.
    if (c) void api.connectorUsage(c.name).then(setUsage, app.fail);
  }, [c, app.fail]);
  return (
    <Dialog title={row.name} onClose={onClose} footer={<Button onClick={onClose}>Done</Button>}>
      {c && (
        <dl className="conn-facts">
          <dt>Runs</dt>
          <dd>{c.transport === "stdio" ? "On this Mac, in each session" : "Remotely"}</dd>
          <dt>{c.transport === "stdio" ? "Command" : "Address"}</dt>
          <dd className="conn-code">{c.target}</dd>
          {c.status_text && (
            <>
              <dt>Claude Code says</dt>
              <dd>{c.status_text}</dd>
            </>
          )}
          {usage && (
            <>
              <dt>Used</dt>
              <dd>{usage.calls ? `${usage.calls} ${usage.calls === 1 ? "time" : "times"} in 30 days${usage.sessions[0] ? `, last in ${usage.sessions[0].title ?? "a session"}` : ""}` : "Not in the last 30 days"}</dd>
            </>
          )}
          {tools && tools.length > 0 && (
            <>
              <dt>Tools</dt>
              <dd className="conn-code">{tools.join(", ")}</dd>
            </>
          )}
        </dl>
      )}
    </Dialog>
  );
}

function AddDialog({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const [kind, setKind] = useState<"stdio" | "http">("stdio");
  const [name, setName] = useState("");
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const save = () => {
    const words = target.trim().split(/\s+/);
    setBusy(true);
    expire();
    const work = api.connectorAdd(kind === "stdio" ? { name: name.trim(), transport: "stdio", target: words[0] ?? "", args: words.slice(1), scope: "user" } : { name: name.trim(), transport: "http", target: target.trim(), scope: "user" }, null);
    const standIn: Connector = { name: name.trim(), target: target.trim(), transport: kind, health: kind === "stdio" ? "not_checked" : "needs_auth", status_text: "", scope: "user", scope_text: null, catalog_id: null, superseded_by: null };
    void optimistic<ConnectorList, unknown>(LIST, (l) => ({ ...l, connectors: [...l.connectors, standIn] }), work).then(onClose, (e) => (setBusy(false), app.fail(e)));
  };
  return (
    <Dialog
      title="Add a custom connector"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" busy={busy} disabled={!name.trim() || !target.trim()} onClick={save}>
            Add
          </Button>
        </>
      }
    >
      <p className="conn-intro">An MCP server, for every project.</p>
      <label className="field">
        <span className="field-label">Name</span>
        <input className="input" data-autofocus value={name} placeholder="my-server" onChange={(e) => setName(e.target.value)} />
      </label>
      <Segmented
        label="Type"
        value={kind}
        onChange={setKind}
        options={[
          { value: "stdio", label: "Local command" },
          { value: "http", label: "Remote URL" },
        ]}
      />
      <label className="field">
        <span className="field-label">{kind === "stdio" ? "Command" : "URL"}</span>
        <input className="input" value={target} placeholder={kind === "stdio" ? "npx -y my-mcp-server" : "https://example.com/mcp"} onChange={(e) => setTarget(e.target.value)} />
      </label>
    </Dialog>
  );
}
