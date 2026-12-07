// Agents: named presets a session starts from. The list pane is the library; the main column edits the one named in
// the route (`#/agents/<id>`). Everything is stored in the app's own database and reaches a session only as the
// options it starts with; see app/WIRING.md, "Agent profiles".
import { useEffect, useMemo, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import type { Avatar, FolderBehaviour, Profile, ProfileEntry, ProfileInput, ThinkingMode } from "../../agentsApi";
import { ListPane, PaneEmpty, PaneRow } from "../../components/shell/ListPane";
import { Button, Dialog, Empty, Icon, IconButton, Menu, QueryError, Segmented } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import { ago, routeHash, type Route } from "../../lib/model";
import type { Effort, Harness, ModelInfo, PermissionMode } from "../../types";
import { DEFAULT_AVATAR, TINTS, emptyProfile, listText, parseList } from "./draft";
import "../../styles/library.css";

const MODES: [PermissionMode, string, string][] = [
  ["default", "Ask", "Ask before edits and commands"],
  ["accept_edits", "Accept edits", "Edits run without asking"],
  ["plan", "Plan", "Read only: propose, do not change"],
  ["dont_ask", "Don't ask", "Deny anything not allowed instead of asking"],
  ["bypass_permissions", "Bypass", "No prompts at all (dangerous)"],
];
const modeLabel = (m: PermissionMode | null) => MODES.find(([v]) => v === m)?.[1] ?? "Default";
const EFFORTS: Effort[] = ["low", "medium", "high", "xhigh", "max"];
const FOLDERS: [FolderBehaviour, string][] = [
  ["project", "In the project"],
  ["worktree", "In a new worktree"],
  ["scratch", "In a scratch folder"],
  ["ask", "Ask every time"],
];

function AvatarMark({ avatar, size = 22 }: { avatar: Avatar; size?: number }) {
  const tint = TINTS.includes(avatar.color) ? avatar.color : "slate";
  return (
    <span className="agent-avatar" data-tint={tint} style={{ width: size, height: size, fontSize: size * 0.55 }} aria-hidden>
      {avatar.emoji || "•"}
    </span>
  );
}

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
            glyph={<AvatarMark avatar={p.avatar} />}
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
  const [act, busy] = useAction(app.fail);
  const [draft, setDraft] = useState<ProfileInput>(() => ({ ...entry, ...pick(entry) }));
  const [allowed, setAllowed] = useState(() => listText(entry.allowed_tools));
  const [disallowed, setDisallowed] = useState(() => listText(entry.disallowed_tools));
  const [skills, setSkills] = useState(() => listText(entry.skills));
  const [confirmDelete, setConfirmDelete] = useState(false);
  const models = useQuery(() => api.modelsList(), []);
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

  const save = () =>
    act(async () => {
      const input: ProfileInput = {
        ...draft,
        allowed_tools: parseList(allowed),
        disallowed_tools: parseList(disallowed),
        skills: parseList(skills),
        mcp_servers: entry.mcp_servers,
      };
      const saved = await api.profileUpdate(entry.id, input);
      reset(saved);
    });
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
  const model = models.data?.find((m) => m.value === draft.model);
  const modelName = draft.model === null ? "Default" : (model?.display_name ?? draft.model);
  const efforts = model?.effort_levels?.length ? model.effort_levels : EFFORTS;

  return (
    <div className="page" data-main="agents">
      <div className="page-inner page-wide">
        <header className="page-head agent-head">
          <div className="agent-title">
            <AvatarMark avatar={draft.avatar} size={34} />
            <div>
              <input className="input agent-name" aria-label="Agent name" value={draft.name} onChange={(e) => set("name", e.target.value)} />
              <p className="agent-meta">
                {entry.session_count === 0 ? "Not used yet" : entry.session_count === 1 ? "Used by 1 session" : `Used by ${entry.session_count} sessions`}
                {entry.last_session && <> · last {ago(entry.last_session.updated_at)}</>}
                {entry.builtin_key && <> · starter</>}
              </p>
            </div>
          </div>
          <div className="page-actions">
            {dirty && (
              <Button variant="ghost" onClick={() => reset()} disabled={busy}>
                Revert
              </Button>
            )}
            <Button icon="check" onClick={() => void save()} busy={busy} disabled={!dirty || !draft.name.trim()}>
              Save
            </Button>
            <Menu
              label="Agent actions"
              items={[
                { label: "Duplicate", icon: "copy", onSelect: () => void duplicate() },
                { label: "Move up", icon: "up", disabled: position <= 0, onSelect: () => move(-1) },
                { label: "Move down", icon: "down", disabled: position < 0 || position >= list.length - 1, onSelect: () => move(1) },
                { label: "Delete", icon: "trash", danger: true, onSelect: () => setConfirmDelete(true) },
              ]}
            />
          </div>
        </header>
        {entry.last_session && (
          <button type="button" className="agent-last" onClick={() => app.go({ view: "session", id: entry.last_session!.session_id })}>
            <Icon name="chat" />
            <span>{entry.last_session.title ?? "Untitled session"}</span>
            {entry.last_session.line && <span className="agent-last-line">{entry.last_session.line}</span>}
          </button>
        )}

        <div className="agent-grid">
          <section className="set-section" aria-label="What it is">
            <h2 className="agent-h">What it is</h2>
            <label className="field">
              <span className="field-label">Description</span>
              <input className="input" value={draft.description} placeholder="One line: what this agent is for" onChange={(e) => set("description", e.target.value)} />
            </label>
            <div className="field">
              <span className="field-label">Avatar</span>
              <div className="agent-avatar-edit">
                <input className="input" style={{ width: 64 }} aria-label="Emoji" value={draft.avatar.emoji} onChange={(e) => set("avatar", { ...draft.avatar, emoji: [...e.target.value].slice(-2).join("") })} />
                <Segmented
                  label="Tint"
                  value={TINTS.includes(draft.avatar.color) ? draft.avatar.color : DEFAULT_AVATAR.color}
                  onChange={(color) => set("avatar", { ...draft.avatar, color })}
                  options={TINTS.map((t) => ({ value: t, label: <span className="agent-tint" data-tint={t} /> }))}
                />
              </div>
            </div>
            <label className="field">
              <span className="field-label">Appended to the system prompt</span>
              <textarea className="input agent-text" rows={5} value={draft.prompt_append} placeholder="How it should work. Skills named here are also preferred." onChange={(e) => set("prompt_append", e.target.value)} />
            </label>
            <label className="field">
              <span className="field-label">Skills to prefer</span>
              <input className="input" value={skills} placeholder="explain, review" onChange={(e) => (setSkills(e.target.value), setDirty(true))} />
            </label>
            <label className="field agent-check">
              <input type="checkbox" checked={draft.read_only} onChange={(e) => set("read_only", e.target.checked)} />
              <span>
                Read-only
                <span className="field-label"> Edit tools are removed and Bash cannot write in the session's folders.</span>
              </span>
            </label>
          </section>

          <section className="set-section" aria-label="How it starts">
            <h2 className="agent-h">How it starts</h2>
            <div className="field">
              <span className="field-label">Harness</span>
              <Segmented<Harness>
                label="Harness"
                value={draft.harness}
                onChange={(h) => set("harness", h)}
                options={[
                  { value: "claude_code", label: "Claude Code" },
                  { value: "opencode", label: "OpenCode" },
                ]}
              />
              {draft.harness === "opencode" && <span className="set-note">Only the model applies for OpenCode; the appended prompt opens the first message.</span>}
            </div>
            <div className="set-row">
              <span>Model</span>
              <Menu
                label="Agent model"
                trigger={<span className="model-name">{modelName}</span>}
                items={[
                  { label: "Harness default", checked: draft.model === null, onSelect: () => set("model", null) },
                  ...(models.data ?? []).map((m: ModelInfo) => ({ label: m.display_name, title: m.description, checked: m.value === draft.model, section: m === models.data?.[0] ? "Model" : undefined, onSelect: () => (set("model", m.value), set("effort", m.effort_levels.includes(draft.effort as Effort) ? draft.effort : null)) })),
                ]}
              />
            </div>
            <div className="set-row">
              <span>Effort</span>
              <Menu
                label="Agent effort"
                trigger={<span className="model-name">{draft.effort ?? "Default"}</span>}
                items={[{ label: "Default", checked: draft.effort === null, onSelect: () => set("effort", null) }, ...efforts.map((e) => ({ label: e.slice(0, 1).toUpperCase() + e.slice(1), checked: draft.effort === e, onSelect: () => set("effort", e) }))]}
              />
            </div>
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
            <div className="set-row">
              <span>Permissions</span>
              <Menu
                label="Agent permission mode"
                trigger={<span className="model-name">{modeLabel(draft.permission_mode)}</span>}
                items={[{ label: "Default", checked: draft.permission_mode === null, onSelect: () => set("permission_mode", null) }, ...MODES.map(([value, label, title]) => ({ label, title, danger: value === "bypass_permissions", checked: draft.permission_mode === value, onSelect: () => set("permission_mode", value) }))]}
              />
            </div>
            <div className="set-row">
              <span>Starts</span>
              <Menu
                label="Where it starts"
                trigger={<span className="model-name">{FOLDERS.find(([v]) => v === draft.folder)?.[1] ?? "In the project"}</span>}
                items={FOLDERS.map(([value, label]) => ({ label, checked: draft.folder === value, onSelect: () => set("folder", value) }))}
              />
            </div>
          </section>

          <section className="set-section" aria-label="Tools">
            <h2 className="agent-h">Tools</h2>
            <label className="field">
              <span className="field-label">Allowed without asking</span>
              <input className="input" value={allowed} placeholder="Read, Bash(git status:*)" onChange={(e) => (setAllowed(e.target.value), setDirty(true))} />
            </label>
            <label className="field">
              <span className="field-label">Removed</span>
              <input className="input" value={disallowed} placeholder="Edit, Write, mcp__linear" onChange={(e) => (setDisallowed(e.target.value), setDirty(true))} />
            </label>
          </section>
        </div>
      </div>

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
    </div>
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
  };
}
