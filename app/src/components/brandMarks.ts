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

/** The key a server or source name is matched on: "claude.ai Google Drive" → "googledrive", "github-mcp" → "github". */
export function brandKey(name: string): string {
  return name
    .toLowerCase()
    .replace(/^claude\.ai\s+/, "")
    .replace(/[-_\s]*(mcp|server|mcp-server)$/, "")
    .replace(/[^a-z0-9]/g, "");
}

/** The licensed mark for a connector or source name, or null for the neutral server glyph. */
export function brandFor(name: string): Brand | null {
  return MARKS[brandKey(name)] ?? null;
}
