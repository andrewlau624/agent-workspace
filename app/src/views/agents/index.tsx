// Agents: named presets a session starts from. The list pane is the library; the main column edits the one named in
// the route (`#/agents/<id>`). Everything is stored in the app's own database and reaches a session only as the
// options it starts with; see app/WIRING.md, "Agent profiles".
import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import type { FolderBehaviour, Profile, ProfileEntry, ProfileInput, ThinkingMode } from "../../agentsApi";
import { ListPane, PaneEmpty, PaneRow } from "../../components/shell/ListPane";
import { Button, Dialog, Empty, Icon, IconButton, Menu, QueryError, Segmented } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import { revalidate } from "../../lib/cache";
import { HARNESS_NAME, modelName as nameOfModel, routeHash, type Route } from "../../lib/model";
import type { Effort, Harness, ModelInfo, PermissionMode } from "../../types";
import { emptyProfile, listText, parseList } from "./draft";
import { Page } from "../../components/layout";
import { ConnectorPicker } from "../settings/ConnectorPicker";
import "../../styles/library.css";

const MODES: [PermissionMode, string, string][] = [
  ["default", "Ask", "Ask before edits and commands"],
  ["accept_edits", "Accept edits", "Edits run without asking"],
  ["plan", "Plan", "Read only: propose, do not change"],
  ["dont_ask", "Don't ask", "Deny anything not allowed instead of asking"],
  ["bypass_permissions", "Bypass", "No prompts at all (dangerous)"],
];
const modeLabel = (m: PermissionMode | null) => MODES.find(([v]) => v === m)?.[1] ?? "Default";
const SAVE_AFTER_MS = 600;
const UNDO_GAP_MS = 10_000;
const EFFORTS: Effort[] = ["low", "medium", "high", "xhigh", "max"];
const FOLDERS: [FolderBehaviour, string][] = [
  ["project", "In the project"],
  ["worktree", "In a new worktree"],
  ["scratch", "In a scratch folder"],
  ["ask", "Ask every time"],
];

export function AgentsPane() {
  const app = useApp();
  const profiles = useQuery(() => api.profilesList(), [], "profiles");
  const [act, busy] = useAction(app.fail);
  const list = profiles.data ?? [];

  const create = () =>
    act(async () => {
      const made = await api.profileCreate(emptyProfile());
      profiles.reload();
      app.go({ view: "agents", id: made.id });
    });

  return (
    <ListPane
      title="Agents"
      actions={
        <IconButton icon="plus" label="New agent" disabled={busy} onClick={() => void create()} />
      }
    >
      <QueryError error={profiles.error} retry={profiles.reload} />
      <div className="pane-list">
        {list.map((p) => (
          <PaneRow
            key={p.id}
            row={`agent:${p.id}`}
            href={routeHash({ view: "agents", id: p.id })}
            active={app.route.view === "agents" && app.route.id === p.id}
            title={p.name}
            phrase={p.description || p.last_session?.line || undefined}
            end={p.session_count > 0 ? p.session_count : undefined}
            tall
          />
        ))}
      </div>
      {profiles.data?.length === 0 && <PaneEmpty>No agents yet</PaneEmpty>}
      <div className="pane-foot">
        <Menu
          label="Agent defaults"
          trigger={<span className="pane-foot-link">Restore the starters</span>}
          items={[
            {
              label: "Restore the starter agents",
              icon: "refresh",
              onSelect: () =>
                void api.profilesRestoreDefaults().then(
                  (restored) => {
                    profiles.reload();
                    app.go({ view: "agents", id: restored[0]?.id });
                  },
                  app.fail,
                ),
            },
          ]}
        />
      </div>
    </ListPane>
  );
}

export function AgentsMain({ route }: { route: Route }) {
  const app = useApp();
  const profiles = useQuery(() => api.profilesList(), [], "profiles");
  const list = profiles.data ?? [];
  const picked = route.view === "agents" ? route.id : undefined;
  const entry = useMemo(() => list.find((p) => p.id === picked) ?? list[0], [list, picked]);

  useEffect(() => {
    if (!picked && entry) app.go({ view: "agents", id: entry.id });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [picked, entry?.id]);

  if (!entry) return <div className="page"><Empty>{profiles.data ? "No agents yet. Make one from the + in the list." : "Loading agents…"}</Empty></div>;
  return (
    <div className="agents-split">
      <AgentsPane />
      <div className="agents-detail">
        {profiles.error ? <div className="page"><QueryError error={profiles.error} retry={profiles.reload} /></div> : <ProfileEditor key={entry.id} entry={entry} list={list} />}
      </div>
    </div>
  );
}

function ProfileEditor({ entry, list }: { entry: ProfileEntry; list: ProfileEntry[] }) {
  const app = useApp();
  const [act] = useAction(app.fail);
  const [draft, setDraft] = useState<ProfileInput>(() => ({ ...entry, ...pick(entry) }));
  const [allowed, setAllowed] = useState(() => listText(entry.allowed_tools));
  const [disallowed, setDisallowed] = useState(() => listText(entry.disallowed_tools));
  const [skills, setSkills] = useState(() => listText(entry.skills));
  const [confirmDelete, setConfirmDelete] = useState(false);
  // The connector list runs `claude mcp list` (seconds): only once the section is opened.
  const [showConnectors, setShowConnectors] = useState(false);
  const models = useQuery(() => api.modelsList(), [], undefined, []);
  const ocModels = useQuery(() => (draft.harness === "opencode" ? api.opencodeModels() : Promise.resolve([] as string[])), [draft.harness], undefined, []);
  const codexModels = useQuery(() => (draft.harness === "codex" ? api.codexModels() : Promise.resolve([] as ModelInfo[])), [draft.harness]);
  const [dirty, setDirty] = useState(false);
  const set = <K extends keyof ProfileInput>(key: K, value: ProfileInput[K]) => {
    setDraft((d) => ({ ...d, [key]: value }));
    setDirty(true);
  };
  const reset = (p: Profile = entry) => {
    setDraft({ ...p, ...pick(p) });
    setAllowed(listText(p.allowed_tools));
    setDisallowed(listText(p.disallowed_tools));
    setSkills(listText(p.skills));
    setDirty(false);
  };

  // Autosave: a change is written a moment after the last keystroke, optimistically; the first save of a burst offers Undo.
  const [saved, setSaved] = useState<Profile>(entry);
  const lastSave = useRef(0);
  useEffect(() => {
    if (!dirty || !draft.name.trim()) return;
    const t = setTimeout(() => {
      const input: ProfileInput = { ...draft, allowed_tools: parseList(allowed), disallowed_tools: parseList(disallowed), skills: parseList(skills) };
      const before = saved;
      const burst = Date.now() - lastSave.current > UNDO_GAP_MS;
      lastSave.current = Date.now();
      setDirty(false);
      void api.profileUpdate(entry.id, input).then((next) => {
        setSaved(next);
        void revalidate("profiles");
        if (burst) app.notify(`Saved ${next.name}`, { label: "Undo", run: () => void api.profileUpdate(entry.id, pick(before)).then((back) => (reset(back), setSaved(back), void revalidate("profiles")), app.fail) });
      }, app.fail);
    }, SAVE_AFTER_MS);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draft, allowed, disallowed, skills, dirty]);
  const use = () => {
    sessionStorage.setItem("cockpit.start.agent", entry.id);
    app.go({ view: "home" });
  };
  const duplicate = () =>
    act(async () => {
      const copy = await api.profileDuplicate(entry.id);
      app.go({ view: "agents", id: copy.id });
    });
  const remove = () =>
    act(async () => {
      await api.profileDelete(entry.id);
      const next = list.find((p) => p.id !== entry.id);
      app.go(next ? { view: "agents", id: next.id } : { view: "agents" });
    });
  const move = (delta: number) => {
    const at = list.findIndex((p) => p.id === entry.id);
    const to = at + delta;
    if (at < 0 || to < 0 || to >= list.length) return;
    const ids = list.map((p) => p.id);
    const moved = ids[at]!;
    ids[at] = ids[to]!;
    ids[to] = moved;
    void api.profilesReorder(ids).then(() => app.go({ view: "agents", id: entry.id }), app.fail);
  };
  const position = list.findIndex((p) => p.id === entry.id);
  const model = (draft.harness === "codex" ? codexModels.data : models.data)?.find((m) => m.value === draft.model);
  const fallback = models.data?.find((m) => m.value === "default");
  const oc = draft.harness === "opencode";
  const childDefaults = useQuery(() => api.childrenSettings(), [], "children-settings");
  const isChildDefault = childDefaults.data?.default_profile === entry.id;
  const setChildDefault = (on: boolean) =>
    childDefaults.data &&
    void api.childrenSetSettings({ ...childDefaults.data, default_profile: on ? entry.id : null }).then(() => {
      childDefaults.reload();
      app.notify(on ? `Child sessions now start as ${draft.name || "this agent"}` : "Child sessions start like their parent again");
    }, app.fail);
  const modelName = oc ? (draft.model ?? "OpenCode default") : draft.harness === "codex" && draft.model === null ? "Codex default" : draft.model === null ? (fallback ? nameOfModel(fallback) : "Default model") : model ? nameOfModel(model) : draft.model;
  const efforts = model?.effort_levels?.length ? model.effort_levels : EFFORTS;

  const summary = [draft.harness === "claude_code" ? null : HARNESS_NAME[draft.harness], modelName, draft.effort ? draft.effort[0]!.toUpperCase() + draft.effort.slice(1) : null, draft.permission_mode ? modeLabel(draft.permission_mode) : null].filter(Boolean).join(" · ");
  return (
    <Page
      data-main="agents"
      title={
        <div className="agent-title">
          <input className="agent-name" aria-label="Agent name" placeholder="Name" value={draft.name} onChange={(e) => set("name", e.target.value)} autoFocus={entry.session_count === 0 && !entry.builtin_key && !entry.description} />
        </div>
      }
      actions={
        <>
          <Button variant="primary" icon="play" onClick={use}>
            Use
          </Button>
          <Menu
            label="Agent actions"
            items={[
              { label: "Use for child sessions", title: "When an agent starts a child session without naming one, it runs as this agent", checked: isChildDefault, onSelect: () => setChildDefault(!isChildDefault) },
              { label: "Duplicate", icon: "copy", onSelect: () => void duplicate() },
              { label: "Move up", icon: "up", disabled: position <= 0, onSelect: () => move(-1) },
              { label: "Move down", icon: "down", disabled: position < 0 || position >= list.length - 1, onSelect: () => move(1) },
              { label: "Delete", icon: "trash", danger: true, onSelect: () => setConfirmDelete(true) },
            ]}
          />
        </>
      }
    >
      <input className="agent-desc" aria-label="Description" value={draft.description} placeholder="What this agent is for" onChange={(e) => set("description", e.target.value)} />
      <div className="agent-chips" aria-label="How it starts">
        {draft.harness === "claude_code" && <Menu
          label="Agent model"
          trigger={<span className="composer-chip">{modelName}</span>}
          items={[
            { label: "Harness default", checked: draft.model === null, onSelect: () => set("model", null) },
            ...(models.data ?? []).map((m: ModelInfo) => ({ label: nameOfModel(m), title: m.description, checked: m.value === draft.model, onSelect: () => (set("model", m.value), m.supports_effort || set("effort", null)) })),
          ]}
        />}
        {draft.harness === "opencode" && <Menu
          label="Agent model"
          trigger={<span className="composer-chip">{draft.model ?? "OpenCode default"}</span>}
          items={[
            { label: "OpenCode default", checked: draft.model === null, onSelect: () => set("model", null) },
            ...(ocModels.error ? [{ label: "Could not list OpenCode models", disabled: true, onSelect: () => {} }] : []),
            ...(ocModels.data ?? []).map((m) => ({ label: m, checked: m === draft.model, onSelect: () => set("model", m) })),
          ]}
        />}
        {draft.harness === "codex" && <Menu
          label="Agent model"
          trigger={<span className="composer-chip">{modelName}</span>}
          items={[
            { label: "Codex default", title: "The model in your Codex config", checked: draft.model === null, onSelect: () => set("model", null) },
            ...(codexModels.error ? [{ label: "Could not list Codex models", disabled: true, onSelect: () => {} }] : []),
            ...(codexModels.data ?? []).map((m: ModelInfo) => ({ label: nameOfModel(m), title: m.description, checked: m.value === draft.model, onSelect: () => (set("model", m.value), m.supports_effort || set("effort", null)) })),
          ]}
        />}
        {draft.harness !== "opencode" && <Menu
          label="Agent effort"
          trigger={<span className="composer-chip">{draft.effort ? draft.effort[0]!.toUpperCase() + draft.effort.slice(1) : "Default effort"}</span>}
          items={[{ label: "Default", checked: draft.effort === null, onSelect: () => set("effort", null) }, ...efforts.map((e) => ({ label: e[0]!.toUpperCase() + e.slice(1), checked: draft.effort === e, onSelect: () => set("effort", e) }))]}
        />}
        {!oc && <Menu
          label="Agent permission mode"
          trigger={<span className="composer-chip">{draft.permission_mode ? modeLabel(draft.permission_mode) : "Ask"}</span>}
          items={[{ label: "Default", checked: draft.permission_mode === null, onSelect: () => set("permission_mode", null) }, ...MODES.map(([value, label, title]) => ({ label, title, danger: value === "bypass_permissions", checked: draft.permission_mode === value, onSelect: () => set("permission_mode", value) }))]}
        />}
        <Menu
          label="Harness"
          trigger={<span className="composer-chip">{HARNESS_NAME[draft.harness]}</span>}
          items={(["claude_code", "opencode", "codex"] as Harness[]).map((h) => ({ label: HARNESS_NAME[h], checked: draft.harness === h, onSelect: () => draft.harness !== h && (set("harness", h), set("model", null), set("effort", null)) }))}
        />
      </div>
      <textarea className="input agent-text" rows={8} aria-label="Instructions" value={draft.prompt_append} placeholder="How it should work. Added to the system prompt." onChange={(e) => set("prompt_append", e.target.value)} />
      {draft.harness === "codex" && <p className="set-note">Codex runs this agent in its own sandbox: the permission mode picks it (Plan and read-only are read-only), and it asks here when it needs approval. Instructions are given as developer instructions; thinking and the tool lists apply to Claude Code only.</p>}
      {oc && <p className="set-note">OpenCode runs this agent with its own permission and tool settings, and asks here when it needs approval. Instructions are added to the start of its first message.</p>}
      <details className="agent-advanced">
        <summary>Advanced</summary>
        <div className="set-group">
          {!oc && <>
          <label className="set-row">
            <span>Read-only</span>
            <button type="button" role="switch" className="switch" aria-checked={draft.read_only} aria-label="Read-only" onClick={() => set("read_only", !draft.read_only)} />
          </label>
          {draft.harness === "claude_code" && (
            <label className="set-row" title="Claude Code sessions can hand subtasks to this agent through their Agent tool, on this agent's model">
              <span>Available as a subagent</span>
              <button type="button" role="switch" className="switch" aria-checked={draft.subagent} aria-label="Available as a subagent" onClick={() => set("subagent", !draft.subagent)} />
            </label>
          )}
          <div className="set-row">
            <span>Thinking</span>
            <Segmented<ThinkingMode | "default">
              label="Thinking"
              value={draft.thinking ?? "default"}
              onChange={(t) => set("thinking", t === "default" ? null : t)}
              options={[
                { value: "default", label: "Default" },
                { value: "adaptive", label: "Adaptive" },
                { value: "off", label: "Off" },
              ]}
            />
          </div>
          </>}
          <div className="set-row">
            <span>Starts</span>
            <Menu
              label="Where it starts"
              trigger={<span className="popup"><span className="model-name">{FOLDERS.find(([v]) => v === draft.folder)?.[1] ?? "In the project"}</span><Icon name="updown" size="sm" /></span>}
              items={FOLDERS.map(([value, label]) => ({ label, checked: draft.folder === value, onSelect: () => set("folder", value) }))}
            />
          </div>
          {!oc && <>
          <label className="set-row">
            <span>Skills to prefer</span>
            <input className="input agent-inline" value={skills} placeholder="explain, review" onChange={(e) => (setSkills(e.target.value), setDirty(true))} />
          </label>
          <label className="set-row">
            <span>Allowed without asking</span>
            <input className="input agent-inline" value={allowed} placeholder="Read, Bash(git status:*)" onChange={(e) => (setAllowed(e.target.value), setDirty(true))} />
          </label>
          <label className="set-row">
            <span>Removed tools</span>
            <input className="input agent-inline" value={disallowed} placeholder="Edit, Write" onChange={(e) => (setDisallowed(e.target.value), setDirty(true))} />
          </label>
          </>}
        </div>
      </details>
      <details className="agent-advanced" onToggle={(e) => setShowConnectors(e.currentTarget.open)}>
        <summary>Connectors</summary>
        {showConnectors && <ConnectorPicker target={{ kind: "profile", only: draft.mcp_servers, onChange: (only) => set("mcp_servers", only) }} />}
      </details>
      <span className="sr-only">{summary}</span>

      {confirmDelete && (
        <Dialog
          title={`Delete ${entry.name}?`}
          onClose={() => setConfirmDelete(false)}
          footer={
            <>
              <Button onClick={() => setConfirmDelete(false)}>Keep it</Button>
              <Button variant="danger" onClick={() => (setConfirmDelete(false), void remove())}>
                Delete
              </Button>
            </>
          }
        >
          <p>Sessions it started stay, and keep its name. This cannot be undone.</p>
        </Dialog>
      )}
    </Page>
  );
}

/** The editable fields, copied off an entry so drafts never share arrays with the cache. */
function pick(p: Profile): ProfileInput {
  return {
    name: p.name,
    avatar: { ...p.avatar },
    description: p.description,
    prompt_append: p.prompt_append,
    harness: p.harness,
    model: p.model,
    effort: p.effort,
    thinking: p.thinking,
    permission_mode: p.permission_mode,
    allowed_tools: [...p.allowed_tools],
    disallowed_tools: [...p.disallowed_tools],
    mcp_servers: p.mcp_servers ? [...p.mcp_servers] : null,
    skills: [...p.skills],
    folder: p.folder,
    read_only: p.read_only,
    subagent: p.subagent,
  };
}
