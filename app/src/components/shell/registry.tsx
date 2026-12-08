// The pane registry: every rail item (and Settings) maps to the list pane it fills and the main column it shows.
// A workstream that owns an area changes only that area's files; this table is the one seam they share.
import type { ComponentType } from "react";
import type { RailItem, Route } from "../../lib/model";
import { AgentsMain } from "../../views/agents";
import { ArchivedView } from "../../views/ArchivedView";
import { BragView } from "../../views/BragView";
import { HomeStart } from "../../views/home/Start";
import { LearningsView } from "../../views/LearningsView";
import { ProjectView } from "../../views/project/ProjectView";
import { WorkView } from "../../views/WorkView";
import { SettingsPane, SettingsView } from "../../views/SettingsView";
import { SkillsView } from "../../views/SkillsView";
import { AutomationsMain, AutomationsPane } from "../../views/WorkflowsView";

export interface Area {
  /** A list of its own beside the main column (automations, the sections of Settings). The sidebar is the window's, not an area's. */
  Pane?: ComponentType;
  Main: ComponentType<{ route: Route }>;
}

/** Home: the message box over the dashboard. A loose session is drawn by the window itself (Kept.tsx), so it is still there when you come back to it. */
function HomeMain({ route }: { route: Route }) {
  if (route.view === "session") return null;
  return <HomeStart folder={route.view === "home" ? route.folder : undefined} project={route.view === "home" ? route.project : undefined} />;
}
/** Work: the board, or the project that is open with its tabs. */
function WorkMain({ route }: { route: Route }) {
  return route.view === "item" ? <ProjectView key={route.id} itemId={route.id} tab={route.tab ?? "dashboard"} /> : <WorkView />;
}
function MoreMain({ route }: { route: Route }) {
  return route.view === "learnings" ? <LearningsView /> : route.view === "activity" ? <BragView /> : route.view === "done" ? <ArchivedView /> : route.view === "agents" ? <AgentsMain route={route} /> : <SkillsView />;
}

export const AREAS: Record<RailItem | "settings", Area> = {
  home: { Main: HomeMain },
  work: { Main: WorkMain },
  automations: { Pane: AutomationsPane, Main: ({ route }) => <AutomationsMain name={route.view === "automations" ? route.name : undefined} /> },
  more: { Main: MoreMain },
  settings: { Pane: SettingsPane, Main: ({ route }) => <SettingsView section={route.view === "settings" ? route.section : undefined} repo={route.view === "settings" ? route.repo : undefined} /> },
};
