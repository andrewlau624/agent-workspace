// MOCK: connector controls. In memory, for the browser preview only (see ./index.ts). It resolves
// the levels the way the backend does (session, profile, project, everywhere; the cockpit's own
// connector never off). Nothing here runs a CLI, measures a process or runs a model check.
import type { AgentsBackend, Connector } from "../agentsApi";
import type {
  ConnectorControlsBackend,
  ConnectorKind,
  ConnectorPolicy,
  ConnectorTools,
  OffBy,
  PolicyTarget,
  PreflightItem,
  SessionConnector,
} from "../connectorControlsApi";
import type { Session, WorkItem } from "../types";

interface Host {
  now(): string;
  changed(): void;
  agents: Pick<AgentsBackend, "connectorsList" | "connectorsCatalog" | "profilesList">;
  sessions(): Session[];
  workItems(): WorkItem[];
}

const MB: Record<string, number> = { playwright: 93.4, context7: 87.7 };

export function createConnectorControlsMock(host: Host): ConnectorControlsBackend {
  const later = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
  // Playwright starts paused, so the Connectors page shows the state.
  const policies = new Map<string, ConnectorPolicy>([["global", { off: ["playwright"], tools_off: {} }]]);
  const sessionOff = new Map<string, string[]>();
  const key = (t: PolicyTarget) => (t.kind === "global" ? "global" : t.kind === "project" ? `project:${t.work_item_id}` : `profile:${t.profile_id}`);
  const policy = (t: PolicyTarget): ConnectorPolicy => policies.get(key(t)) ?? { off: [], tools_off: {} };
  const kindOf = (c: Connector): ConnectorKind => (c.transport === "stdio" ? "local" : "remote");
  const list = async () => (await host.agents.connectorsList(null, false)).connectors;
  const tools: Record<string, ConnectorTools> = {
    linear: {
      name: "linear",
      tools: [
        { name: "list_issues", description: "List issues in the workspace", read_only: true, destructive: false },
        { name: "get_issue", description: "Read one issue", read_only: true, destructive: false },
        { name: "save_issue", description: "Create or update an issue", read_only: false, destructive: false },
        { name: "delete_comment", description: "Delete a comment", read_only: false, destructive: true },
      ],
      seen_at: host.now(),
      session_id: null,
      added: ["get_issue"],
      removed: [],
    },
  };

  const offBy = async (name: string, workItemId?: string | null, profileId?: string | null, session: string[] = []): Promise<OffBy | null> => {
    if (name === "cockpit") return null;
    if (session.includes(name)) return "session";
    if (profileId) {
      const profile = (await host.agents.profilesList()).find((p) => p.id === profileId);
      if (policy({ kind: "profile", profile_id: profileId }).off.includes(name) || (profile?.mcp_servers && !profile.mcp_servers.includes(name))) return "profile";
    }
    if (workItemId && policy({ kind: "project", work_item_id: workItemId }).off.includes(name)) return "project";
    return policy({ kind: "global" }).off.includes(name) ? "global" : null;
  };

  return {
    connectorTools: (name) => later(tools[name] ?? null),
    connectorPolicyGet: (target) => later(policy(target)),
    connectorPolicySet: (target, next) => {
      const cleaned: ConnectorPolicy = { off: [...new Set(next.off.map((n) => n.trim()).filter((n) => n && n !== "cockpit"))], tools_off: next.tools_off };
      policies.set(key(target), cleaned);
      host.changed();
      return later(cleaned);
    },
    connectorPause: (name, paused) => {
      if (name === "cockpit" && paused) return Promise.reject(new Error("Agent Cockpit's own connector cannot be paused"));
      const global = policy({ kind: "global" });
      const next: ConnectorPolicy = { ...global, off: [...global.off.filter((n) => n !== name), ...(paused ? [name] : [])] };
      policies.set("global", next);
      host.changed();
      return later(next);
    },
    connectorsResolve: async (request) => {
      const connectors = await list();
      const items = await Promise.all(
        connectors.map(async (c) => {
          const kind = kindOf(c);
          const off_by = await offBy(c.name, request.work_item_id, request.profile_id, request.connectors_off);
          return { name: c.name, catalog_id: c.catalog_id, kind, on: !off_by, off_by, health: c.health, per_session_mb: kind === "local" ? (MB[c.name] ?? 90) : null, estimated: kind === "local" && !(c.name in MB) };
        }),
      );
      const github = { name: "github", catalog_id: "github", kind: "cli" as const, on: true, off_by: null, health: "connected" as const, per_session_mb: null, estimated: false };
      const total = items.filter((i) => i.on).reduce((sum, i) => sum + (i.per_session_mb ?? 0), 0);
      return later({ items: [github, ...items], local_mb_per_session: Math.round(total * 10) / 10 }, 400);
    },
    sessionConnectors: async (sessionId) => {
      const off = sessionOff.get(sessionId) ?? [];
      const open = host.sessions().find((s) => s.id === sessionId)?.state !== "done";
      const items: SessionConnector[] = (await list()).map((c, index) => {
        const kind = kindOf(c);
        const isOff = off.includes(c.name);
        const used = !isOff && index === 0;
        const state = isOff ? "off" : c.health === "needs_auth" ? "needs_auth" : c.health === "failed" ? "failed" : used ? "used" : "available";
        return { name: c.name, kind, state, calls: used ? 3 : 0, last_tool: used ? "list_issues" : null, last_used_at: used ? host.now() : null, rss_mb: open && kind === "local" && !isOff ? (MB[c.name] ?? 90) : null };
      });
      return later(items);
    },
    sessionConnectorSet: (sessionId, name, enabled) => {
      if (name === "cockpit" && !enabled) return Promise.reject(new Error("Agent Cockpit's own connector cannot be switched off"));
      const off = (sessionOff.get(sessionId) ?? []).filter((n) => n !== name);
      sessionOff.set(sessionId, enabled ? off : [...off, name]);
      host.changed();
      const open = host.sessions().find((s) => s.id === sessionId)?.state !== "done";
      return later({ applied: open ? ("live" as const) : ("next_resume" as const), value: enabled ? "on" : "off" });
    },
    sessionConnectorReconnect: () => later(undefined, 600),
    connectorUsage: (name) => {
      const sessions = host.sessions().slice(0, name === "github" ? 2 : 1);
      const calls = sessions.length * 3;
      return later({
        calls,
        last_used_at: calls ? host.now() : null,
        sessions: sessions.map((s) => ({ session_id: s.id, title: s.title ?? null, tool: name === "github" ? "gh pr view" : "list_issues", at: host.now() })),
        by_tool: calls ? [{ tool: name === "github" ? "gh pr view" : "list_issues", calls }] : [],
      });
    },
    connectorUsers: async (name) => {
      const profiles = await host.agents.profilesList();
      const everywhere = policy({ kind: "global" }).off.includes(name);
      return later({
        projects: host.workItems().map((w) => ({ work_item_id: w.id, name: w.title, on: !everywhere && !policy({ kind: "project", work_item_id: w.id }).off.includes(name) })),
        profiles: profiles.map((p) => ({ profile_id: p.id, name: p.name, on: !everywhere && (!p.mcp_servers || p.mcp_servers.includes(name)) && !policy({ kind: "profile", profile_id: p.id }).off.includes(name) })),
      });
    },
    sessionSource: () => later(null),
    sessionSources: () => later({}),
    connectorsMemory: async () =>
      later(
        (await list()).map((c) => {
          const kind = kindOf(c);
          const copies = kind === "local" ? 2 : 0;
          const each = kind === "local" ? (MB[c.name] ?? 90) : null;
          return { name: c.name, kind, per_session_mb: each, estimated: kind === "local" && !(c.name in MB), live_copies: copies, live_mb: Math.round((each ?? 0) * copies * 10) / 10 };
        }),
      ),
    connectorsPreflight: async (needs) => {
      const connectors = await list();
      const catalog = await host.agents.connectorsCatalog();
      const off = policy({ kind: "global" }).off;
      const items: PreflightItem[] = needs.map((need) => {
        if (need.toLowerCase() === "github") return { need, name: "github", state: "ready", fix: null };
        const entry = catalog.find((e) => e.id === need.toLowerCase());
        const found = connectors.find((c) => c.name.toLowerCase() === need.toLowerCase() || (entry && c.catalog_id === entry.id));
        if (!found) return { need, name: null, state: "missing", fix: { kind: "add", command: entry?.add_command ?? null } };
        if (off.includes(found.name)) return { need, name: found.name, state: "off", fix: { kind: "turn_on", command: null } };
        if (found.health === "needs_auth") return { need, name: found.name, state: "needs_auth", fix: { kind: "login", command: `claude mcp login ${found.name}` } };
        if (found.health === "failed") return { need, name: found.name, state: "failed", fix: null };
        return { need, name: found.name, state: "ready", fix: null };
      });
      return later({ ready: items.every((i) => i.state === "ready"), items }, 400);
    },
    triggerSources: async () =>
      later([
        { id: "schedule", name: "Schedule", ready: true, reason: null, kind: "push" as const },
        { id: "github", name: "GitHub", ready: true, reason: null, kind: "push" as const },
        ...(await list())
          .filter((c) => c.name !== "cockpit")
          .map((c) => ({ id: c.name, name: c.name, ready: c.health !== "needs_auth" && c.health !== "failed", reason: c.health === "needs_auth" ? "Needs sign-in" : c.health === "failed" ? "Failed to connect" : null, kind: "poll" as const })),
      ]),
    triggerCheck: (_workflow, _triggerIndex, dry_run) =>
      later(
        {
          checked_at: host.now(),
          items: [
            { id: "ENG-412", title: "Export fails for workspaces over 10k rows", url: "https://linear.app/acme/issue/ENG-412" },
            { id: "ENG-415", title: "Sidebar flickers on resize", url: "https://linear.app/acme/issue/ENG-415" },
          ],
          new_ids: ["ENG-415"],
          error: null,
          tokens: 17900,
          started_run_ids: dry_run ? [] : [],
        },
        1500,
      ),
  };
}
