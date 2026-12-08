// The tabs of the floating panel beside a conversation. One entry per tab; a later workstream fills in or adds an
// entry here and owns the component it points to. Order is the order on screen.
import { lazy, Suspense, type ComponentType } from "react";
import type { Session, SessionChanges, SessionInspection, WorkItem } from "../../../types";
import type { ChildSession } from "../../../agentsApi";
import type { Live } from "../live";
import { agentEntries, AgentsPanel } from "./Agents";
import type { Place } from "../../project/ProjectView";
import { Artifacts } from "../Artifacts";
import { Inspector } from "../Inspector";
import { Changes } from "./Changes";
import { PullRequest } from "./PullRequest";

// xterm is fetched the first time a terminal tab opens.
const Terminals = lazy(() => import("../Terminals").then((m) => ({ default: m.Terminals })));

export type PanelTab = "changes" | "pr" | "agents" | "terminal" | "notes" | "inspector";

/** Everything a tab may need about the session it sits beside. */
export interface PanelContext {
  session: Session;
  /** In a project: every folder its terminals may open in. */
  places?: Place[];
  inspection: SessionInspection | undefined;
  unshaped: number;
  changes: SessionChanges | null;
  pr?: WorkItem;
  live: Live;
  kids: ChildSession[];
  /** The subagent open in the Agents tab (its key), or null for the list. */
  agentFocus: string | null;
  onAgentFocus: (key: string | null) => void;
}

export interface PanelTabDef {
  id: PanelTab;
  label: string;
  /** False: the tab has nothing to show for this session and is left out. */
  shown?: (ctx: PanelContext) => boolean;
  /** Reached from the panel's "…" and listed as a tab only while it is open. */
  behindMenu?: boolean;
  Body: ComponentType<{ ctx: PanelContext }>;
}

// Changes, Pull request, Agents, Terminal, in that order. A tab is hidden until it has something to show, except
// Terminal. Notes belong to the project (its Overview); here they and the Inspector are behind the panel's "…".
export const PANEL_TABS: PanelTabDef[] = [
  {
    id: "changes",
    label: "Changes",
    shown: (c) => !!c.changes,
    Body: ({ ctx }) => (
      <div className="panel-body" role="tabpanel">
        <Changes changes={ctx.changes} />
      </div>
    ),
  },
  {
    id: "pr",
    label: "Pull request",
    shown: (c) => !!c.pr,
    Body: ({ ctx }) => (
      <div className="panel-body" role="tabpanel">
        {ctx.pr && <PullRequest pr={ctx.pr} projectId={ctx.session.work_item_id ?? ctx.pr.parent_id ?? ctx.pr.id} sessionId={ctx.session.id} changes={ctx.changes} />}
      </div>
    ),
  },
  {
    id: "agents",
    label: "Agents",
    shown: (c) => c.kids.length > 0 || Object.keys(c.live.tasks).length > 0 || agentEntries(c.live.messages, c.live.tasks).length > 0,
    Body: ({ ctx }) => <AgentsPanel session={ctx.session} live={ctx.live} kids={ctx.kids} focus={ctx.agentFocus} onFocus={ctx.onAgentFocus} />,
  },
  {
    id: "terminal",
    label: "Terminal",
    Body: ({ ctx }) => (
      <Suspense fallback={null}>
        <Terminals session={ctx.session} places={ctx.places} />
      </Suspense>
    ),
  },
  { id: "notes", label: "Notes", behindMenu: true, Body: ({ ctx }) => <Artifacts session={ctx.session} /> },
  { id: "inspector", label: "Inspector", behindMenu: true, Body: ({ ctx }) => <Inspector inspection={ctx.inspection} unshaped={ctx.unshaped} /> },
];
export const PANEL_TAB_IDS = PANEL_TABS.map((t) => t.id);
