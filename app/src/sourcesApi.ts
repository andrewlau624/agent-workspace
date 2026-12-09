// A project's connected sources (GitHub pull requests and issues, Linear issues, links) and the project's Generate
// actions. Types, the contract (`SourcesBackend`, merged into `Backend` in ./api.ts) and the real calls
// (src-tauri/src/ops.rs, backed by cockpit_ops::project_sources). See WIRING.md "Connected sources and Generate".
import { invoke } from "@tauri-apps/api/core";
import type { Artifact, ProjectResource } from "./types";

/** An open item of the user's accounts that can be linked to a project. */
export interface SourceCandidate {
  service: "github" | "linear";
  kind: "pr" | "issue";
  title: string;
  url: string;
  /** `#431` (GitHub, with `repo`) or `ENG-12` (Linear). */
  identifier: string;
  repo: string | null;
  /** As the service says it: `open`, `In Progress`, ... */
  state: string | null;
  is_draft: boolean;
  /** When it last changed on the service, if it said. */
  updated_at: string | null;
  /** Linear: the cycle it is planned in, and where that cycle stands now. */
  cycle: LinearCycle | null;
  cycle_phase: CyclePhase | null;
  /** Quiet for 30 days and not in the current cycle: Home folds it under "Older". */
  stale: boolean;
}

export type CyclePhase = "current" | "upcoming" | "past";

export interface LinearCycle {
  number: number;
  name: string | null;
  starts_at: string;
  ends_at: string;
}

/** Generate › Name and description: a proposal. Nothing is applied by the backend. */
export interface ProjectIdentity {
  title: string;
  description: string;
  cost_usd: number;
}

/** Generate › Links and artifacts: what was attached and written. */
export interface LinksReport {
  added: ProjectResource[];
  artifacts: Artifact[];
  /** What could not be looked at, one plain sentence each. */
  skipped: string[];
}

export interface SourcesBackend {
  /** Open items to link. `github`: PRs and issues you are involved in (gh search). `linear`: issues assigned to you, via the
   *  Linear connector (one cheap model run, cached six hours; `refresh` reads again). Read only. */
  sourceCandidates(service: "github" | "linear", refresh?: boolean): Promise<SourceCandidate[]>;
  /** Links a pasted or picked URL: a GitHub PR or issue, a Linear issue, or any web page. `title`/`state` come with a picked item. */
  projectSourceAdd(workItemId: string, url: string, title?: string, state?: string): Promise<ProjectResource>;
  /** Reads a Linear source's title and state (one cheap model run unless cached). Other sources come back as they are. */
  projectSourceResolve(workItemId: string, resourceId: string): Promise<ProjectResource>;
  /** A name and description from the project's sessions, notes, sources and README. Not applied. */
  projectGenerateIdentity(workItemId: string): Promise<ProjectIdentity>;
  /** Attaches missing PRs, issues and Linear issues and writes a summary artifact for open PRs that have none. */
  projectGenerateLinks(workItemId: string): Promise<LinksReport>;
}

export const sourcesReal: SourcesBackend = {
  sourceCandidates: (service, refresh) => invoke("source_candidates", { service, refresh: refresh ?? null }),
  projectSourceAdd: (workItemId, url, title, state) => invoke("project_source_add", { workItemId, url, title: title ?? null, state: state ?? null }),
  projectSourceResolve: (workItemId, resourceId) => invoke("project_source_resolve", { workItemId, resourceId }),
  projectGenerateIdentity: (workItemId) => invoke("project_generate_identity", { workItemId }),
  projectGenerateLinks: (workItemId) => invoke("project_generate_links", { workItemId }),
};
