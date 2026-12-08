// Brand marks for connectors and connected sources, bundled offline from simple-icons (CC0-1.0 for the drawing; the
// trademarks stay their owners'). Each import is per icon so only these marks reach the bundle. Shown unmodified,
// monochrome, beside the service's name, to say "connects to X". Slack (owner objected), Context7, Canva and anything
// unknown get the neutral server glyph instead: see `brandFor`.
import {
  siAsana,
  siAtlassian,
  siBox,
  siCloudflare,
  siDocker,
  siFigma,
  siFramer,
  siGithub,
  siGmail,
  siGooglecalendar,
  siGoogledocs,
  siGoogledrive,
  siGooglesheets,
  siGoogleslides,
  siHubspot,
  siIntercom,
  siJira,
  siLinear,
  siNotion,
  siPostgresql,
  siPuppeteer,
  siQuickbooks,
  siSentry,
  siStripe,
  siSupabase,
  siVercel,
  siZoom,
} from "simple-icons";
import { mcpTool } from "../lib/tools";

export interface Brand {
  /** The service's display name. */
  title: string;
  /** 24 × 24 SVG path. */
  path: string;
}

const MARKS: Record<string, Brand> = {
  asana: siAsana,
  atlassian: siAtlassian,
  confluence: siAtlassian,
  box: siBox,
  cloudflare: siCloudflare,
  docker: siDocker,
  figma: siFigma,
  framer: siFramer,
  github: siGithub,
  gmail: siGmail,
  googlecalendar: siGooglecalendar,
  googledocs: siGoogledocs,
  googledrive: siGoogledrive,
  googlesheets: siGooglesheets,
  googleslides: siGoogleslides,
  hubspot: siHubspot,
  intercom: siIntercom,
  jira: siJira,
  linear: siLinear,
  notion: siNotion,
  postgres: siPostgresql,
  postgresql: siPostgresql,
  puppeteer: siPuppeteer,
  quickbooks: siQuickbooks,
  intuitquickbooks: siQuickbooks,
  sentry: siSentry,
  stripe: siStripe,
  supabase: siSupabase,
  vercel: siVercel,
  zoom: siZoom,
  zoomforclaude: siZoom,
};

/** A claude.ai connector without its prefix, as the CLI lists it ("claude.ai Linear") or as tool names spell it ("claude_ai_Linear"). */
const bare = (name: string) => name.replace(/^claude[._ ]ai[\s_]+/i, "");

/** The key a server or source name is matched on: "claude.ai Google Drive" → "googledrive", "github-mcp" → "github". */
export function brandKey(name: string): string {
  return bare(name)
    .toLowerCase()
    .replace(/[-_\s]*(mcp|server|mcp-server)$/, "")
    .replace(/^mcp[-_\s]+/, "")
    .replace(/[^a-z0-9]/g, "");
}

/** The licensed mark for a connector or source name, or null for the neutral server glyph. */
export function brandFor(name: string): Brand | null {
  return MARKS[brandKey(name)] ?? null;
}

interface Known {
  /** Shown in place of the server's id when the mark's own title is not the right name (or there is no mark). */
  name?: string;
  /** What it lets the agent do, in one line, written by us. */
  purpose: string;
  /** Past-tense step lines for its tools, by tool name. */
  verbs?: Record<string, string>;
}

const KNOWN: Record<string, Known> = {
  github: { purpose: "Open pull requests, read issues and checks" },
  linear: { purpose: "Read and create issues", verbs: { list_issues: "Read issues in Linear", get_issue: "Read an issue in Linear", save_issue: "Saved an issue in Linear", save_comment: "Commented in Linear", list_projects: "Read projects in Linear" } },
  notion: { purpose: "Read and write pages" },
  figma: { purpose: "Read designs and export assets" },
  sentry: { purpose: "Look up errors and stack traces" },
  slack: { name: "Slack", purpose: "Read and send messages" },
  gmail: { purpose: "Read and draft email" },
  googlecalendar: { purpose: "Read and plan events" },
  googledrive: { purpose: "Find and read files" },
  googledocs: { purpose: "Read and write documents" },
  googlesheets: { purpose: "Read and edit spreadsheets" },
  googleslides: { purpose: "Read and edit slides" },
  atlassian: { purpose: "Read Jira and Confluence" },
  jira: { purpose: "Read and update issues" },
  asana: { purpose: "Read and update tasks" },
  hubspot: { purpose: "Look up contacts and deals" },
  intercom: { purpose: "Read customer conversations" },
  zoom: { purpose: "Read meetings and recordings" },
  zoomforclaude: { purpose: "Read meetings and recordings" },
  box: { purpose: "Find and read files" },
  canva: { name: "Canva", purpose: "Create and edit designs" },
  quickbooks: { purpose: "Look up accounts and invoices" },
  intuitquickbooks: { purpose: "Look up accounts and invoices" },
  stripe: { purpose: "Look up payments and customers" },
  supabase: { purpose: "Query the database" },
  postgres: { purpose: "Query the database" },
  postgresql: { purpose: "Query the database" },
  vercel: { purpose: "Check deployments" },
  cloudflare: { purpose: "Manage sites and workers" },
  docker: { purpose: "Run and inspect containers" },
  framer: { purpose: "Edit and publish sites" },
  puppeteer: { purpose: "Drive a browser" },
  mondaycom: { name: "monday.com", purpose: "Read and update boards" },
  granola: { name: "Granola", purpose: "Read meeting notes" },
  attio: { name: "Attio", purpose: "Look up records" },
  ramp: { name: "Ramp", purpose: "Look up spending" },
  vanta: { name: "Vanta", purpose: "Check compliance status" },
  superhumanmail: { name: "Superhuman Mail", purpose: "Read and draft email" },
  context7: { name: "Context7", purpose: "Current docs for any library", verbs: { "query-docs": "Looked up docs", "resolve-library-id": "Looked up docs", "get-library-docs": "Looked up docs" } },
  playwright: { name: "Playwright", purpose: "Drive a browser to test pages" },
  cockpit: { name: "Agent Cockpit", purpose: "This app" },
  claudedocs: { name: "Claude Docs", purpose: "Create and edit docs" },
  claudedata: { name: "Claude Data", purpose: "Run shared data queries" },
  meetings: { name: "Meetings", purpose: "Read meeting transcripts" },
};

/** True for the app's own server: never listed on the Connectors page. */
export const isOwnServer = (name: string) => brandKey(name) === "cockpit";
/** A connector the user added through claude.ai (its sign-in lives there). */
export const fromClaudeAi = (name: string) => /^claude[._ ]ai[\s_]/i.test(name);

/** The name a person knows a connector by: "claude.ai Linear" → "Linear", "context7" → "Context7", "my-db-server" → "My db server". */
export function connectorName(name: string): string {
  const key = brandKey(name);
  const known = KNOWN[key]?.name ?? MARKS[key]?.title;
  if (known) return known;
  const rest = bare(name).replace(/_/g, " ").trim();
  // A name someone typed with capitals or spaces is already a name; an id is made readable.
  if (/[A-Z\s.]/.test(rest)) return rest;
  const words = rest.split(/[-\s]+/).filter((w) => w && w !== "mcp");
  const text = (words.length ? words : [rest]).join(" ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** One line of what a connector lets the agent do; empty for a server we know nothing about (no filler caption). */
export function connectorPurpose(name: string): string {
  return KNOWN[brandKey(name)]?.purpose ?? "";
}

/** A tool call on a connector: from `mcp__claude_ai_Linear__list_issues` or the transcript's "claude_ai_Linear · list_issues". */
export function connectorCall(toolName: string): { server: string; name: string; tool: string } | null {
  const label = /^(\S+) · (.+)$/.exec(toolName);
  const call = mcpTool(toolName) ?? (label ? { server: label[1]!, tool: label[2]! } : null);
  if (!call || isOwnServer(call.server)) return null;
  return { server: call.server, name: connectorName(call.server), tool: call.tool };
}

/** The past-tense line for connector calls folded together: "Read issues in Linear", "Used Linear and Context7". */
export function connectorPhrase(calls: { server: string; name: string; tool: string }[], running: boolean): string {
  const names = [...new Set(calls.map((c) => c.name))];
  if (running) return `Using ${names.slice(0, 2).join(" and ")}${names.length > 2 ? " and more" : ""}`;
  if (names.length > 1) return names.length === 2 ? `Used ${names[0]} and ${names[1]}` : `Used ${names.length} connectors`;
  const verbs = [...new Set(calls.map((c) => KNOWN[brandKey(c.server)]?.verbs?.[c.tool] ?? null))];
  return verbs.length === 1 && verbs[0] ? verbs[0] : `Used ${names[0]}`;
}
