import { useCallback, useEffect, useMemo, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Page } from "../../components/layout";
import { Chip, Icon, Menu, type MenuItem } from "../../components/ui";
import { preflightLines } from "../../lib/connectorPicker";
import { useQuery } from "../../lib/hooks";
import { baseName, HARNESS_LABEL, isScratch, recentFolders } from "../../lib/model";
import { defaults } from "../../lib/modes";
import type { Harness } from "../../types";
import type { ProfileEntry } from "../../agentsApi";
import { projectPlaces } from "../project/ProjectView";
import { HomeBoard } from "./Board";
import { Composer, putDraft, useDraft, type Attached } from "../session/Composer";
import { SettingsMenu, useModeControl, useModelControl, type Choice } from "../session/ModelMenu";
import { ConnectorDialog } from "../settings/ConnectorPicker";

const HARNESSES: Harness[] = ["claude_code", "opencode"];

/**
 * Home with nothing selected: the one way to start. The message box carries where the session runs (a folder, or
 * none for a quick chat), the project it belongs to and the agent. The session is created by the first message,
 * so changing your mind leaves nothing behind. A message that cannot be sent stays in the box with the reason above it.
 */
export function HomeStart({ folder: presetFolder, project: presetProject, embedded, focus }: { folder?: string; project?: string; /** In a project: only the message box, and the session it starts is in that project. */ embedded?: boolean; focus?: boolean }) {
  const app = useApp();
  const [choice, setChoice] = useState<Choice>(() => ({ model: defaults.model(), mode: defaults.mode() }));
  const [projectId, setProjectId] = useState<string | null>(presetProject ?? null);
  // undefined: not chosen, so a project's own folder applies. null: no folder, on purpose.
  const [picked, setPicked] = useState<string | null | undefined>(presetFolder);
  const [harness, setHarness] = useState<Harness>("claude_code");
  // An agent's "Use" opens Home with that agent picked.
  const [profileId, setProfileId] = useState<string | null>(() => {
    const picked = sessionStorage.getItem("cockpit.start.agent");
    sessionStorage.removeItem("cockpit.start.agent");
    return picked;
  });
  useEffect(() => (setProjectId(presetProject ?? null), setPicked(presetFolder)), [presetProject, presetFolder]);

  const project = app.items.find((i) => i.id === projectId) ?? null;
  const workspaces = useQuery(() => (projectId ? api.workspacesList(projectId) : Promise.resolve([])), [projectId]);
  const places = useMemo(() => (project ? projectPlaces(workspaces.data ?? [], app.sessions.filter((s) => s.work_item_id === project.id)) : []), [project, workspaces.data, app.sessions]);
  const place = picked === undefined ? places[0] : places.find((p) => p.path === picked);
  const folder = picked === undefined ? (place?.path ?? null) : picked;

  const [draft, setDraft] = useDraft(`new:${projectId ?? ""}`);
  const [attached, setAttached] = useState<Attached[]>([]);
  // "/" and "@" work before the session exists: the folder's own commands, skills and files.
  const commands = useCallback(() => api.sessionCommands({ cwd: folder ?? undefined }).then((l) => l.commands), [folder]);
  const profiles = useQuery(() => api.profilesList(), [], "profiles");
  const profile = profiles.data?.find((p) => p.id === profileId) ?? null;
  const model = useModelControl({ choice, onChoice: setChoice });
  const mode = useModeControl({ choice, onChoice: setChoice });
  // Connectors left out of this session only ("not this time"), and whether the agent's own connectors are ready.
  const [connectorsOff, setConnectorsOff] = useState<string[]>([]);
  const [picking, setPicking] = useState(false);
  const needs = profile?.mcp_servers ?? [];
  const preflight = useQuery(() => (needs.length ? api.connectorsPreflight(needs, folder) : Promise.resolve(null)), [needs.join("\n"), folder]);
  const problems = preflight.data ? preflightLines(preflight.data) : [];
  const copyFix = (command: string) => void navigator.clipboard.writeText(command).then(() => app.notify("Copied. Paste it in a terminal."), app.fail);

  const send = (plan = false) => {
    const prompt = draft.trim();
    const files = harness === "claude_code" ? attached : [];
    if (!prompt && files.length === 0) return;
    // The window moves to the session at once; a start that fails comes back here with the message in the box.
    const key = `new:${projectId ?? ""}`;
    setDraft("");
    setAttached([]);
    app.start({ prompt, cwd: folder, workItemId: project?.id, workspaceId: place?.workspaceId, harness, model: harness === "claude_code" ? choice.model : null, permissionMode: plan ? "plan" : choice.mode, profileId, connectorsOff, attachments: files.map(({ media_type, data, name }) => ({ media_type, data, name })) }).then(
      () => setConnectorsOff([]),
      () => (putDraft(key, prompt), setAttached((now) => (now.length ? now : files))),
    );
  };

  const recent = recentFolders(app.sessions).filter((p) => !isScratch(p) && !places.some((x) => x.path === p));
  const folderItems: MenuItem[] = [
    ...places.map((p, n) => ({ label: p.label, title: p.path, section: n === 0 ? project?.title : undefined, checked: folder === p.path, onSelect: () => setPicked(p.path) })),
    ...recent.map((p, n) => ({ label: baseName(p), title: p, section: n === 0 ? "Recent" : undefined, checked: folder === p, onSelect: () => setPicked(p) })),
    { label: "Choose a folder…", icon: "folder", onSelect: () => void api.pickFolder().then((f) => f && setPicked(f), app.fail) },
    { label: "No folder", checked: folder === null, onSelect: () => setPicked(null) },
  ];
  const projects = app.entries.filter((e) => e.item && !e.done && e.group !== "pickup");
  const projectItems: MenuItem[] = [
    ...projects.map((e) => ({ label: e.title, checked: e.item!.id === projectId, onSelect: () => (setProjectId(e.item!.id), setPicked(undefined)) })),
    { label: "No project", checked: !project, onSelect: () => setProjectId(null) },
    { label: "New project…", icon: "plus", onSelect: app.newProject },
  ];
  const agentItems: MenuItem[] = [
    ...(profiles.data ?? []).map((p: ProfileEntry, n) => ({ label: p.name, title: p.description, section: n === 0 ? "Agent" : undefined, checked: p.id === profileId, onSelect: () => (setProfileId(p.id), setHarness(p.harness)) })),
    { label: "No agent", checked: !profileId, onSelect: () => setProfileId(null) },
    ...HARNESSES.map((h, n) => ({ label: HARNESS_LABEL[h], section: n === 0 ? "Harness" : undefined, checked: !profileId && h === harness, onSelect: () => (setProfileId(null), setHarness(h)) })),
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
          attachments={harness === "claude_code" ? attached : undefined}
          onAttachments={harness === "claude_code" ? setAttached : undefined}
          focusOnMount={!embedded || focus}
          sendMenu={[{ label: "Start in plan mode", onSelect: () => send(true) }]}
          tools={
            <>
              <SettingsMenu model={harness === "claude_code" ? model : { label: "", items: [] }} mode={mode} />
              <span data-pick="folder">
                <Menu align="start" label="Where it runs" items={folderItems} trigger={chip(folder ? (place?.label ?? baseName(folder)) : "No folder", folder ?? undefined)} />
              </span>
              {!embedded && (
                <span data-pick="project">
                  <Menu align="start" label="Project" items={projectItems} trigger={chip(project?.title ?? "No project")} />
                </span>
              )}
              <span data-pick="agent">
                <Menu align="start" label="Agent" items={agentItems} trigger={chip(profile?.name ?? HARNESS_LABEL[harness])} />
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
