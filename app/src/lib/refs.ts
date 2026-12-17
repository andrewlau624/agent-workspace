/**
 * What a URL points at: the one parser for GitHub pull requests and issues, Linear issues and other
 * web pages. Twin of `cockpit_core::refs` (crates/core/src/refs.rs); keep the two in step.
 */
export type Ref =
  | { kind: "github_pr"; repo: string; number: number }
  | { kind: "github_issue"; repo: string; number: number }
  | { kind: "linear"; workspace: string; identifier: string }
  | { kind: "web"; url: string };

/** `ENG-123`: a team key (a capital letter, then capitals or digits) and a number. */
export const isLinearIdentifier = (text: string) => /^[A-Z][A-Z0-9]{1,9}-[0-9]{1,7}$/.test(text);

function github(parts: string[]): Ref | null {
  const [owner, name, what, n] = parts;
  if (!owner || !name || !n || !/^[0-9]+$/.test(n) || Number(n) <= 0) return null;
  const repo = `${owner}/${name}`;
  if (what === "pull") return { kind: "github_pr", repo, number: Number(n) };
  if (what === "issues") return { kind: "github_issue", repo, number: Number(n) };
  return null;
}

function linear(parts: string[]): Ref | null {
  const [workspace, what, id] = parts;
  const identifier = id?.toUpperCase() ?? "";
  return workspace && what === "issue" && isLinearIdentifier(identifier) ? { kind: "linear", workspace, identifier } : null;
}

/** `null` for text that is not an http(s) URL. */
export function parseRef(text: string): Ref | null {
  const url = text.trim();
  const rest = /^https?:\/\/(.*)$/s.exec(url)?.[1];
  if (rest === undefined) return null;
  const slash = rest.indexOf("/");
  const host = slash < 0 ? rest : rest.slice(0, slash);
  if (!host) return null;
  const parts = (slash < 0 ? "" : rest.slice(slash + 1)).split(/[/?#]/);
  const known = host === "github.com" ? github(parts) : host === "linear.app" ? linear(parts) : null;
  return known ?? { kind: "web", url };
}

/** The one form the URL is stored and compared in: no title slug, query or fragment. */
export function refUrl(ref: Ref): string {
  switch (ref.kind) {
    case "github_pr":
      return `https://github.com/${ref.repo}/pull/${ref.number}`;
    case "github_issue":
      return `https://github.com/${ref.repo}/issues/${ref.number}`;
    case "linear":
      return `https://linear.app/${ref.workspace}/issue/${ref.identifier}`;
    case "web":
      return ref.url;
  }
}

/** The refs of the URLs written in a text, in order (trailing punctuation is not part of a URL). */
export function refsIn(text: string): Ref[] {
  return (text.match(/https?:\/\/\S+/g) ?? []).map((u) => parseRef(u.replace(/[).,;:'"\]>]+$/, ""))).filter((r): r is Ref => r !== null);
}

/** What a link reads as: `owner/name#7`, `ENG-123`, or a web page's host and path. */
export function refLabel(ref: Ref): string {
  switch (ref.kind) {
    case "github_pr":
    case "github_issue":
      return `${ref.repo}#${ref.number}`;
    case "linear":
      return ref.identifier;
    case "web":
      return ref.url.replace(/^https?:\/\/(www\.)?/, "").replace(/[?#].*$/s, "").replace(/\/+$/, "");
  }
}
