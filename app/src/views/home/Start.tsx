import { useCallback, useEffect, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Page } from "../../components/layout";
import { Chip, Icon, Menu, type MenuItem } from "../../components/ui";
import { preflightLines } from "../../lib/connectorPicker";
import { useQuery } from "../../lib/hooks";
import { modelLabel } from "../../lib/routing";
import { baseName, HARNESS_LABEL, isScratch, modelName, recentFolders } from "../../lib/model";
import type { Harness } from "../../types";
import type { ProfileEntry } from "../../agentsApi";
import { startFolder, type PickedFolder } from "../../lib/places";
import { HomeBoard } from "./Board";
import { Composer, putDraft, useDraft, type Attached } from "../session/Composer";
import { SettingsMenu, useModeControl, useModelControl, type Choice, type Control } from "../session/ModelMenu";
import { ConnectorDialog } from "../settings/ConnectorPicker";

const HARNESSES: Harness[] = ["claude_code", "opencode", "codex"];

/**
 * Home with nothing selected: the one way to start. The message box carries where the session runs (a folder, or
 * none for a quick chat), the project it belongs to and the agent. The session is created by the first message,
 * so changing your mind leaves nothing behind. A message that cannot be sent stays in the box with the reason above it.
 */
export function HomeStart({ folder: presetFolder, project: presetProject, embedded, focus }: { folder?: string; project?: string; /** In a project: only the message box, and the session it starts is in that project. */ embedded?: boolean; focus?: boolean }) {
  const app = useApp();
  // Only what is picked here goes to the backend, which fills the rest: the agent's, else your defaults (Settings).
  const [choice, setChoice] = useState<Choice>({ model: null, mode: null });
  const [projectId, setProjectId] = useState<string | null>(presetProject ?? null);
  // undefined: not chosen, so a project's own place applies. null: no folder, on purpose.
  const [picked, setPicked] = useState<PickedFolder>(presetFolder);
  const [harness, setHarness] = useState<Harness>("claude_code");
  // An agent's "Use" opens Home with that agent picked.
  const [profileId, setProfileId] = useState<string | null>(() => {
    const picked = sessionStorage.getItem("cockpit.start.agent");
    sessionStorage.removeItem("cockpit.start.agent");
    return picked;
  });
  useEffect(() => (setProjectId(presetProject ?? null), setPicked(presetFolder)), [presetProject, presetFolder]);

  const project = app.items.find((i) => i.id === projectId) ?? null;
  // The project's places (its worktrees, folders and repos, every worktree git lists for them), and where its sessions start.
  const placesQuery = useQuery(() => (projectId ? api.projectPlaces(projectId) : Promise.resolve([])), [projectId], undefined, ["workspaces", "work_items", "project_resources", "sessions"]);
  const startsAt = useQuery(() => (projectId ? api.projectPlace(projectId) : Promise.resolve(null)), [projectId], undefined, ["workspaces", "work_items", "project_resources"]);
  const failed = placesQuery.error ?? startsAt.error;
  useEffect(() => {
    if (failed) app.fail(failed);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [failed]);
  const places = placesQuery.data ?? [];
  // Not chosen: shown where the project's sessions start; the backend picks (and makes) it when the session starts.
  const folder = picked === undefined ? (startsAt.data?.cwd ?? null) : picked;
  const place = places.find((p) => p.path === folder);

  const [draft, setDraft] = useDraft(`new:${projectId ?? ""}`);
  const [attached, setAttached] = useState<Attached[]>([]);
  // "/" and "@" work before the session exists: the folder's own commands, skills and files.
  const commands = useCallback(() => api.sessionCommands({ cwd: folder ?? undefined }).then((l) => l.commands), [folder]);
  const profiles = useQuery(() => api.profilesList(), [], "profiles");
  const profile = profiles.data?.find((p) => p.id === profileId) ?? null;
  const launchDefaults = useQuery(() => api.launchDefaults(harness), [harness]);
  // What the session will start with, as the backend resolves it: picked here, else the agent's, else your default.
  const shown: Choice = { model: choice.model ?? profile?.model ?? launchDefaults.data?.model ?? null, mode: choice.mode ?? profile?.permission_mode ?? launchDefaults.data?.permission_mode ?? null };
  const pickChoice = (next: Choice) => setChoice((now) => ({ model: next.model !== shown.model ? next.model : now.model, mode: next.mode !== shown.mode ? next.mode : now.mode }));
  const model = useModelControl({ choice: shown, onChoice: pickChoice });
  const mode = useModeControl({ choice: shown, onChoice: pickChoice });
  // Connectors left out of this session only ("not this time"), and whether the agent's own connectors are ready.
  const [connectorsOff, setConnectorsOff] = useState<string[]>([]);
  const [picking, setPicking] = useState(false);
  const needs = profile?.mcp_servers ?? [];
  const preflight = useQuery(() => (needs.length ? api.connectorsPreflight(needs, folder) : Promise.resolve(null)), [needs.join("\n"), folder]);
  const problems = preflight.data ? preflightLines(preflight.data) : [];
  const copyFix = (command: string) => void navigator.clipboard.writeText(command).then(() => app.notify("Copied. Paste it in a terminal."), app.fail);
  // Codex has its own models (its app-server's list); null = your default for Codex, else the model in your Codex config.
  const [codexModel, setCodexModel] = useState<string | null>(null);
  const codexModels = useQuery(() => (harness === "codex" ? api.codexModels() : Promise.resolve([])), [harness]);
  const codexPicked = codexModels.data?.find((m) => m.value === codexModel);
  const codexControl: Control = {
    label: codexPicked ? modelName(codexPicked) : (codexModel ?? "Codex default"),
    items: [
      { label: "Codex default", title: "Your default for Codex, else the model in your Codex config", section: "Model", checked: codexModel === null, onSelect: () => setCodexModel(null) },
      ...(codexModels.error ? [{ label: "Could not list Codex models", disabled: true, onSelect: () => {} }] : []),
      ...(codexModels.data ?? []).map((m) => ({ label: modelName(m), title: m.description || undefined, checked: m.value === codexModel, onSelect: () => setCodexModel(m.value) })),
    ],
  };
  // OpenCode's models are `providerID/modelID`; null = OpenCode's own default.
  const [opencodeModel, setOpencodeModel] = useState<string | null>(null);
  const opencodeModels = useQuery(() => (harness === "opencode" ? api.opencodeModels() : Promise.resolve([])), [harness], undefined, []);
  const opencodeControl: Control = {
    label: opencodeModel ? modelLabel({ harness: "opencode", model: opencodeModel }) : "OpenCode default",
    items: [
      { label: "OpenCode default", section: "Model", checked: opencodeModel === null, onSelect: () => setOpencodeModel(null) },
      ...(opencodeModels.error ? [{ label: "Could not list OpenCode models", title: opencodeModels.error, disabled: true, onSelect: () => {} }] : []),
      ...(opencodeModels.data ?? []).map((m) => ({ label: modelLabel({ harness: "opencode", model: m }), title: m, checked: m === opencodeModel, onSelect: () => setOpencodeModel(m) })),
    ],
  };
  // OpenCode takes no attachments; Codex takes images (a PDF is refused when the session starts).
  const takesFiles = harness !== "opencode";

  const send = (plan = false) => {
    const prompt = draft.trim();
    const files = takesFiles ? attached : [];
    if (!prompt && files.length === 0) return;
    // The window moves to the session at once; a start that fails comes back here with the message in the box.
    const key = `new:${projectId ?? ""}`;
    setDraft("");
    setAttached([]);
    const where = startFolder(picked, places);
    app.start({ prompt, cwd: where.cwd, folder: where.folder, workItemId: project?.id, workspaceId: where.workspaceId, harness, model: harness === "claude_code" ? choice.model : harness === "codex" ? codexModel : opencodeModel, permissionMode: plan ? "plan" : choice.mode, profileId, connectorsOff, attachments: files.map(({ media_type, data, name }) => ({ media_type, data, name })) }).then(
      () => setConnectorsOff([]),
      () => (putDraft(key, prompt), setAttached((now) => (now.length ? now : files))),
    );
  };

  const recent = recentFolders(app.sessions).filter((p) => !isScratch(p) && !places.some((x) => x.path === p));
  const folderItems: MenuItem[] = [
    ...places.map((p, n) => ({ label: p.label, title: p.path, section: n === 0 ? project?.title : undefined, checked: folder === p.path, onSelect: () => setPicked(p.path) })),
    ...recent.map((p, n) => ({ label: baseName(p), title: p, section: n === 0 ? "Recent" : undefined, checked: folder === p, onSelect: () => setPicked(p) })),
    { label: "Choose a folder…", icon: "folder", onSelect: () => void api.pickFolder().then((f) => f && setPicked(f), app.fail) },
    { label: "No folder", checked: picked === null || (picked === undefined && folder === null && !startsAt.data?.repo), onSelect: () => setPicked(null) },
  ];
  const projects = app.entries.filter((e) => e.item && !e.done && e.group !== "pickup");
  const projectItems: MenuItem[] = [
    ...projects.map((e) => ({ label: e.title, checked: e.item!.id === projectId, onSelect: () => (setProjectId(e.item!.id), setPicked(undefined)) })),
    { label: "No project", checked: !project, onSelect: () => setProjectId(null) },
    { label: "New project…", icon: "plus", onSelect: app.newProject },
  ];
  const agentItems: MenuItem[] = [
    ...HARNESSES.map((h, n) => ({ label: HARNESS_LABEL[h], section: n === 0 ? "Harness" : undefined, checked: !profileId && h === harness, onSelect: () => (setProfileId(null), setHarness(h)) })),
    ...(profiles.data ?? []).map((p: ProfileEntry, n) => ({ label: p.name, title: p.description, section: n === 0 ? "Agent" : undefined, checked: p.id === profileId, onSelect: () => (setProfileId(p.id), setHarness(p.harness)) })),
    { label: "No agent", checked: !profileId, onSelect: () => setProfileId(null) },
  ];
  const chip = (label: string, title?: string) => (
    <span className="composer-chip" title={title}>
      <span className="composer-chip-text">{label}</span>
      <Icon name="chevron-down" size="sm" />
    </span>
  );


  const box = (
        <Composer
          value={draft}
          onChange={setDraft}
          onSend={() => send()}
          placeholder={embedded ? "Start a session in this project" : "Plan a feature, fix a bug, ask a question"}
          commands={folder ? commands : undefined}
          cwd={folder ?? undefined}
          onError={app.fail}
          attachments={takesFiles ? attached : undefined}
          onAttachments={takesFiles ? setAttached : undefined}
          focusOnMount={!embedded || focus}
          sendMenu={[{ label: "Start in plan mode", onSelect: () => send(true) }]}
          tools={
            <>
              <SettingsMenu model={harness === "claude_code" ? model : harness === "codex" ? codexControl : opencodeControl} mode={mode} />
              <span data-pick="folder">
                <Menu align="start" label="Where it runs" items={folderItems} trigger={chip(folder ? (place?.label ?? baseName(folder)) : picked === undefined && startsAt.data?.repo ? `${baseName(startsAt.data.repo)} · new worktree` : "No folder", folder ?? undefined)} />
              </span>
              {!embedded && (
                <span data-pick="project">
                  <Menu align="start" label="Project" items={projectItems} trigger={chip(project?.title ?? "No project")} />
                </span>
              )}
              <span data-pick="agent">
                <Menu align="start" label="Agent" items={agentItems} trigger={chip(profile ? (harness === "claude_code" ? profile.name : `${profile.name} · ${HARNESS_LABEL[harness]}`) : HARNESS_LABEL[harness])} />
              </span>
              <button type="button" className="menu-trigger" data-pick="connectors" aria-label="Connectors for this session" onClick={() => setPicking(true)}>
                {chip(connectorsOff.length ? `${connectorsOff.length} connector${connectorsOff.length === 1 ? "" : "s"} off` : "Connectors")}
              </button>
              {problems.map((p) => (
                <button key={p.text} type="button" className="menu-trigger" title={p.command ? `Copy: ${p.command}` : `${profile?.name} expects it`} disabled={!p.command} onClick={() => p.command && copyFix(p.command)}>
                  <Chip tone="danger">{p.text}</Chip>
                </button>
              ))}
              {preflight.error && (
                <span title={preflight.error}>
                  <Chip tone="danger">Could not check {profile?.name}'s connectors</Chip>
                </span>
              )}
              {picking && <ConnectorDialog title="Connectors for this session" target={{ kind: "draft", cwd: folder, workItemId: project?.id ?? null, profileId, off: connectorsOff, onChange: setConnectorsOff }} onClose={() => setPicking(false)} />}
            </>
          }
        />
  );
  if (embedded) return box;
  return (
    <Page title="Home" data-start>
      {box}
      <HomeBoard />
    </Page>
  );
}
