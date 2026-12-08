/**
 * Secrets pasted into a message never reach the model. Each one is swapped for a placeholder
 * (`{{secret:STRIPE_KEY}}`) before Claude Code gets the message and held here, in memory only.
 * The agent writes the placeholder into a tool call; a PreToolUse hook puts the value back just
 * before the tool runs, and a PostToolUse hook masks the value again in what the tool returns.
 * Everything the sidecar writes to the app is masked too.
 *
 * Only formats with a known prefix are detected, plus `NAME_KEY=value` lines (pasted .env files),
 * so ordinary text is never taken for a secret.
 */

interface Rule {
  name: string;
  pattern: RegExp;
  /** Index of the capture group that holds the value; the whole match when absent. */
  group?: number;
  /** Index of the capture group that names it (`OPENAI_API_KEY=...`). */
  nameGroup?: number;
}

const RULES: Rule[] = [
  // `OPENAI_API_KEY=...`, `"client_secret": "..."`: named by the variable, and first so that its name
  // wins over a prefix rule's for the same value. The value must look random (16+ characters of a
  // key's alphabet, letters and digits both), so `password: true` or `apiKey: process.env.KEY` is left alone.
  {
    name: "",
    pattern: /\b([A-Za-z0-9_]*(?:API_?KEY|APIKEY|TOKEN|SECRET|PASSWORD|PASSWD)[A-Za-z0-9_]*)["']?\s*[=:]\s*["']?((?=[A-Za-z0-9_+\/=-]*[0-9])(?=[A-Za-z0-9_+\/=-]*[a-z])[A-Za-z0-9_+\/=-]{16,})/gi,
    group: 2,
    nameGroup: 1,
  },
  { name: "PRIVATE_KEY", pattern: /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]+?-----END [A-Z ]*PRIVATE KEY-----/g },
  { name: "ANTHROPIC_API_KEY", pattern: /\bsk-ant-[A-Za-z0-9_-]{20,}/g },
  { name: "OPENAI_API_KEY", pattern: /\bsk-(?!ant-)(?:proj-|svcacct-|admin-)?[A-Za-z0-9_-]{20,}/g },
  { name: "STRIPE_KEY", pattern: /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9_]{16,}/g },
  { name: "STRIPE_WEBHOOK_SECRET", pattern: /\bwhsec_[A-Za-z0-9]{24,}/g },
  { name: "GITHUB_TOKEN", pattern: /\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{50,})/g },
  { name: "AWS_ACCESS_KEY_ID", pattern: /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/g },
  { name: "GOOGLE_API_KEY", pattern: /\bAIza[0-9A-Za-z_-]{35}/g },
  { name: "SLACK_TOKEN", pattern: /\bxox[abprs]-[A-Za-z0-9-]{10,}/g },
];

const PLACEHOLDER = /\{\{secret:([A-Z0-9_]+)\}\}/g;

export const placeholder = (name: string): string => `{{secret:${name}}}`;

/** The secrets one session was given: name → value. */
export class Vault {
  private byName = new Map<string, string>();
  private byValue = new Map<string, string>();

  get size(): number {
    return this.byName.size;
  }

  values(): string[] {
    return [...this.byName.values()];
  }

  /** Stores a value under a free name based on `base`; the same value keeps its first name. */
  add(base: string, value: string): string {
    const known = this.byValue.get(value);
    if (known) return known;
    const clean = base.toUpperCase().replace(/[^A-Z0-9_]/g, "_") || "SECRET";
    let name = clean;
    for (let n = 2; this.byName.has(name); n++) name = `${clean}_${n}`;
    this.byName.set(name, value);
    this.byValue.set(value, name);
    return name;
  }

  get(name: string): string | undefined {
    return this.byName.get(name);
  }

  nameOf(value: string): string | undefined {
    return this.byValue.get(value);
  }
}

/** Every secret in `text`, by position, longest first where they overlap. */
function findSecrets(text: string): { start: number; end: number; name: string; value: string }[] {
  const found: { start: number; end: number; name: string; value: string }[] = [];
  for (const rule of RULES) {
    for (const m of text.matchAll(rule.pattern)) {
      const value = rule.group ? m[rule.group] : m[0];
      if (!value || value.includes("{{secret:")) continue;
      const start = m.index + (rule.group ? m[0].lastIndexOf(value) : 0);
      found.push({ start, end: start + value.length, name: rule.nameGroup ? m[rule.nameGroup] : rule.name, value });
    }
  }
  found.sort((a, b) => a.start - b.start || b.end - b.start - (a.end - a.start));
  const kept: typeof found = [];
  for (const f of found) if (!kept.some((k) => f.start < k.end && k.start < f.end)) kept.push(f);
  return kept;
}

/**
 * Swaps every secret in a message for its placeholder and stores it. `names` lists the
 * placeholders used, empty when the message had none (and `text` is unchanged).
 */
export function redactMessage(text: string, vault: Vault): { text: string; names: string[] } {
  const found = findSecrets(text);
  if (found.length === 0) return { text, names: [] };
  const names: string[] = [];
  let out = "";
  let at = 0;
  for (const f of found) {
    const name = vault.add(f.name, f.value);
    if (!names.includes(name)) names.push(name);
    out += text.slice(at, f.start) + placeholder(name);
    at = f.end;
  }
  out += text.slice(at);
  const list = names.map(placeholder).join(", ");
  out +=
    `\n\n[Agent Workspace: ${names.length === 1 ? "a secret" : `${names.length} secrets`} in this message ${names.length === 1 ? "was" : "were"} replaced with ${list}. ` +
    "You cannot see the value. To use it, write the placeholder exactly as shown inside a tool call (a Bash command, or file content in Write or Edit): " +
    "the real value is put in when the tool runs, and masked again in what the tool returns.]";
  return { text: out, names };
}

/** Applies `f` to every string inside a JSON value. */
function mapStrings(value: unknown, f: (s: string) => string): unknown {
  if (typeof value === "string") return f(value);
  if (Array.isArray(value)) return value.map((v) => mapStrings(v, f));
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, mapStrings(v, f)]));
  return value;
}

/**
 * Puts the values back into a tool call's input. `missing` names placeholders this vault does not
 * hold (the app restarted since they were pasted, or the agent made one up).
 */
export function reveal(input: unknown, vault: Vault): { input: unknown; changed: boolean; missing: string[] } {
  let changed = false;
  const missing: string[] = [];
  const out = mapStrings(input, (s) =>
    s.replace(PLACEHOLDER, (whole, name: string) => {
      const value = vault.get(name);
      if (value === undefined) {
        if (!missing.includes(name)) missing.push(name);
        return whole;
      }
      changed = true;
      return value;
    }),
  );
  return { input: out, changed, missing };
}

/** Masks every held value in a JSON value with its placeholder. */
export function mask(value: unknown, vaults: Iterable<Vault>): { value: unknown; changed: boolean } {
  const pairs: [string, string][] = [];
  for (const vault of vaults) for (const v of vault.values()) pairs.push([v, placeholder(vault.nameOf(v)!)]);
  if (pairs.length === 0) return { value, changed: false };
  pairs.sort((a, b) => b[0].length - a[0].length);
  let changed = false;
  const out = mapStrings(value, (s) => {
    let r = s;
    for (const [v, p] of pairs) if (r.includes(v)) (r = r.split(v).join(p)), (changed = true);
    return r;
  });
  return { value: out, changed };
}

/** Masks held values in a line of serialized JSON (what the sidecar writes to the app). */
export function maskLine(line: string, vaults: Iterable<Vault>): string {
  let out = line;
  for (const vault of vaults) {
    for (const v of vault.values().sort((a, b) => b.length - a.length)) {
      const p = placeholder(vault.nameOf(v)!);
      out = out.split(v).join(p);
      const escaped = JSON.stringify(v).slice(1, -1);
      if (escaped !== v) out = out.split(escaped).join(p);
    }
  }
  return out;
}
