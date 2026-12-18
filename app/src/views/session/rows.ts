// Turns the stored messages into what the column shows: your message, one folded line for the work of a turn,
// and the answer. A tool result arrives in a later message than its call and is shown inside the call.
import { baseName } from "../../lib/model";
import { type Capability, onFile, toolCapability, toolLabel } from "../../lib/tools";
import type { DiffHunk, Message, ToolDetail, WorkItem } from "../../types";
import type { Notice } from "./live";

export type Step =
  | { key: string; kind: "call"; id: string; name: string; capability: Capability | null; summary: string; title?: string; input: unknown; result: string | null; failed: boolean; detail?: ToolDetail }
  | { key: string; kind: "thought"; text: string }
  | { key: string; kind: "said"; text: string }
  | { key: string; kind: "quiet"; name: string; summary: string; text: string | null };

export interface WorkRow {
  key: string;
  kind: "work";
  at: number;
  steps: Step[];
  /** How long the turn took, once it is over. */
  ms: number | null;
  add: number;
  del: number;
  running: boolean;
}
/** A Stop hook that refused to let the turn end, and what the agent said back: a note under the answer it did not replace. */
export interface HookRow {
  key: string;
  kind: "hook";
  at: number;
  command: string;
  reason: string;
  reply: string | null;
}
export type Row =
  | WorkRow
  | { key: string; kind: "user"; at: number; id: string | null; text: string; pending?: boolean; attachments?: number }
  | { key: string; kind: "text"; at: number; text: string; streaming?: boolean }
  | { key: string; kind: "quiet"; at: number; step: Extract<Step, { kind: "quiet" }> }
  | { key: string; kind: "output"; at: number; text: string }
  | { key: string; kind: "pr"; at: number; pr: WorkItem }
  | HookRow
  | { key: string; kind: "denied"; at: number; tool: string; reason: string; subagent: boolean }
  | { key: string; kind: "alert" | "info"; at: number; text: string }
  | { key: string; kind: "now" | "failed"; at: number };

const SETTING = /^\/(model|effort|fast|permissions)$/;
export const INJECTED = /^<(system-reminder|[a-z-]*hook[a-z-]*|command-[a-z-]+|local-command-[a-z-]+)>/i;
const STDOUT = /^<local-command-stdout>([\s\S]*?)(?:<\/local-command-stdout>|$)/;

const str = (input: unknown, key: string): string | undefined => (input && typeof input === "object" && typeof (input as Record<string, unknown>)[key] === "string" ? ((input as Record<string, unknown>)[key] as string) : undefined);
export const filePath = (input: unknown) => str(input, "file_path") ?? str(input, "notebook_path") ?? str(input, "path");

/** The one line of a call: a file by its name (the path is the tooltip), a command by what it says it does. */
function callLine(name: string, input: unknown, summary: string): { summary: string; title?: string } {
  const path = filePath(input);
  const capability = toolCapability(name);
  if (path && onFile(name)) return { summary: baseName(path), title: path };
  if (capability === "runs") return { summary: str(input, "description") ?? (str(input, "command") ?? summary).split("\n", 1)[0]!, title: str(input, "command") };
  if (capability === "spawns") return { summary: str(input, "description") ?? summary };
  // The plan is drawn by its approval card; its JSON is not a summary.
  if (capability === "plans") return { summary: "" };
  if (capability === "skills") return { summary: str(input, "skill") ?? str(input, "command") ?? summary };
  return { summary: summary.split("\n", 1)[0] ?? "" };
}

export const countLines = (hunks: DiffHunk[]) => hunks.reduce((n, h) => h.lines.reduce((m, l) => (l[0] === "+" ? { ...m, add: m.add + 1 } : l[0] === "-" ? { ...m, del: m.del + 1 } : m), n), { add: 0, del: 0 });
/** Added and removed lines of a file change; a new file is its content. */
export function changeSize(detail: Extract<ToolDetail, { kind: "file_change" }>): { add: number; del: number } {
  if (detail.hunks.length > 0) return countLines(detail.hunks);
  return { add: detail.content ? detail.content.replace(/\n$/, "").split("\n").length : 0, del: 0 };
}

const time = (iso: string | null, fallback: number) => (iso ? Date.parse(iso) || fallback : fallback);

export interface Built {
  rows: Row[];
  /** Every call by its id: the status line names the running one from here. */
  calls: Map<string, Extract<Step, { kind: "call" }>>;
  /** Text of the last real prompt, for Retry. */
  lastPrompt: string | null;
  /** What stored local commands printed: the live copy of the same output is left out. */
  outputs: Set<string>;
}

export function buildRows(messages: Message[], aliases: ReadonlyMap<string, string>, busy: boolean): Built {
  const rows: Row[] = [];
  const calls = new Map<string, Extract<Step, { kind: "call" }>>();
  const workOf = new Map<string, WorkRow>();
  const outputs = new Set<string>();
  let lastPrompt: string | null = null;
  let at = 0;
  // The turn being read: its folded line, and how many answer rows trail it.
  let work: WorkRow | null = null;
  let tail = 0;
  let start = 0;
  let end = 0;
  let open = false;
  let quietCommand = false;
  // The Stop hook note that trails the turn's answer, until the agent works again.
  let hook: HookRow | null = null;

  const close = (running: boolean) => {
    hook = null;
    if (work) {
      work.running = running;
      work.ms = running ? null : Math.max(0, end - start);
    }
    [work, tail, open] = [null, 0, false];
  };
  /** The folded line of this turn; answers written before more work move inside it, in order. */
  const fold = (key: string): WorkRow => {
    // Work after a Stop hook block makes the exchange part of the work, and what was said before it moves in too.
    const blocked = hook;
    if (blocked) rows.pop();
    hook = null;
    const said = tail > 0 ? (rows.splice(rows.length - tail, tail) as Extract<Row, { kind: "text" }>[]) : [];
    tail = 0;
    if (!work) rows.push((work = { key: `w:${key}`, kind: "work", at, steps: [], ms: null, add: 0, del: 0, running: false }));
    work.steps.push(...said.map((r) => ({ key: r.key, kind: "said" as const, text: r.text })));
    if (blocked) work.steps.push({ key: blocked.key, kind: "quiet", name: "Stop hook", summary: blocked.reason.split("\n", 1)[0] ?? "", text: [blocked.reason, blocked.reply].filter(Boolean).join("\n\n") });
    return work;
  };

  messages.forEach((m, i) => {
    at = time(m.timestamp, at);
    // Images and files sent with a prompt are stored as "[image]" / "[document]" blocks: counted on the prompt, not bubbles of their own.
    const attached = (b: Message["blocks"][number]) => m.role === "user" && b.type === "text" && /^\[(image|document)\]$/.test(b.text.trim());
    const files = m.blocks.filter(attached).length;
    m.blocks.forEach((b, j) => {
      const key = `${m.id ?? `n${i}`}:${j}`;
      // Shown on the prompt's bubble when there is one; context the app added (a project's brief) is not a prompt.
      if (attached(b) && (m.blocks.some((o) => o.type === "text" && !attached(o) && !INJECTED.test(o.text.trimStart())) || m.blocks.findIndex(attached) !== j)) return;
      if (b.type === "text") {
        const text = b.text.trimStart();
        // A slash command the user (or "Start") sent reads as what was typed.
        const command = m.role === "user" ? b.text.match(/<command-name>([^<]+)<\/command-name>\s*(?:<command-args>([\s\S]*?)<\/command-args>)?/) : null;
        if (command) {
          const [name, args] = [command[1]!.trim(), (command[2] ?? "").trim()];
          quietCommand = SETTING.test(name);
          close(false);
          // A setting changed from the picker is recorded as a command: one quiet row, never a message of yours.
          if (quietCommand) rows.push({ key, kind: "quiet", at, step: { key, kind: "quiet", name: name.slice(1, 2).toUpperCase() + name.slice(2), summary: args, text: null } });
          else (rows.push({ key, kind: "user", at, id: m.id, text: `${name} ${args}`.trim() }), (start = at), (open = true));
          return;
        }
        const printed = m.role === "user" ? text.match(STDOUT) : null;
        if (printed) {
          const out = printed[1]!.replace(/\u001b\[[0-9;]*m/g, "").trim();
          // `/compact` prints one word: the same quiet line a compaction gets live.
          if (out === "Compacted") rows.push({ key, kind: "info", at, text: "Conversation compacted" });
          else if (out && !quietCommand) (outputs.add(out), rows.push({ key, kind: "output", at, text: out }));
          return;
        }
        // Claude Code records a stop as a message of the user's: one quiet line, not a bubble.
        if (m.role === "user" && /^\[Request interrupted by user[^\]]*\]$/.test(text.trim())) {
          close(false);
          rows.push({ key, kind: "info", at, text: "Stopped" });
          return;
        }
        const tag = text.match(INJECTED);
        if (tag || m.role === "system") {
          const step: Step = { key, kind: "quiet", name: tag && /hook/i.test(tag[1]!) ? "Hook" : "Context", summary: b.text.replace(/<[^>]+>/g, " ").trim().split("\n", 1)[0] ?? "", text: b.text };
          if (open) fold(key).steps.push(step);
          else rows.push({ key, kind: "quiet", at, step });
        } else if (m.role === "user") {
          close(false);
          lastPrompt = b.text;
          quietCommand = false;
          rows.push({ key, kind: "user", at, id: m.id, text: attached(b) ? "" : b.text, ...(files ? { attachments: files } : {}) });
          [start, open] = [at, true];
        } else if (hook) {
          // What the agent says to a blocking Stop hook answers the hook; the answer stays the text before it.
          hook.reply = [hook.reply, b.text].filter(Boolean).join("\n\n");
        } else {
          rows.push({ key: (j === 0 && m.id && aliases.get(m.id)) || key, kind: "text", at, text: b.text });
          tail += 1;
        }
      } else if (b.type === "stop_hook_block") {
        hook = { key, kind: "hook", at, command: b.command, reason: b.reason, reply: null };
        rows.push(hook);
      } else if (b.type === "thinking") {
        // Its thinking about a Stop hook's feedback is part of the exchange, not work that folds the answer away.
        if (b.text.trim() && !hook) fold(key).steps.push({ key, kind: "thought", text: b.text });
      } else if (b.type === "tool_call") {
        const w = fold(key);
        const step: Step = { key, kind: "call", id: b.id, name: toolLabel(b.name), capability: toolCapability(b.name), ...callLine(b.name, b.input, b.input_summary), input: b.input, result: null, failed: false };
        calls.set(b.id, step);
        workOf.set(b.id, w);
        w.steps.push(step);
      } else {
        const call = calls.get(b.tool_call_id);
        if (!call) return;
        Object.assign(call, { result: b.text, failed: b.is_error, detail: b.detail });
        const w = workOf.get(b.tool_call_id);
        if (w && b.detail?.kind === "file_change" && !b.is_error) {
          const size = changeSize(b.detail);
          [w.add, w.del] = [w.add + size.add, w.del + size.del];
        }
      }
    });
    end = at;
  });
  close(busy);
  return { rows, calls, lastPrompt, outputs };
}

/** A card for each of the session's pull requests (`session_pull_requests`) that GitHub says was opened or
 *  changed during a turn, after what that turn says. A turn runs from its prompt to the next prompt: work a
 *  background task did after the answer, and the agent's reply to its result, count as the turn that started
 *  it. The last turn ends at its last message, or not yet while the session works or a task of it runs.
 *  "Changed" is GitHub's own clock on the pull request: `created_at` (opened) and `updated_at` (pushed to,
 *  commented on, reviewed, merged, closed; the most recent only, so an earlier turn's card moves to the
 *  latest turn that changed it while its "opened" card stays). A pull request the app does not track has no card. */
export function withPrCards(rows: Row[], prs: readonly WorkItem[], open: boolean): Row[] {
  const starts = rows.flatMap((r, i) => (r.kind === "user" ? [i] : []));
  if (starts.length === 0 || prs.length === 0) return rows;
  // The turn whose window holds `at`, by the index of its prompt in `starts`; -1 for none.
  const turnAt = (at: number) => {
    if (Number.isNaN(at)) return -1;
    for (let t = starts.length - 1; t >= 0; t -= 1) {
      if (at < rows[starts[t]!]!.at) continue;
      if (t < starts.length - 1 || open) return t;
      return at <= rows[rows.length - 1]!.at ? t : -1;
    }
    return -1;
  };
  const cards = new Map<number, WorkItem[]>();
  for (const pr of prs) {
    for (const t of new Set([turnAt(Date.parse(pr.created_at)), turnAt(Date.parse(pr.updated_at))])) {
      if (t >= 0) cards.set(t, [...(cards.get(t) ?? []), pr]);
    }
  }
  if (cards.size === 0) return rows;
  const out: Row[] = [];
  starts.forEach((from, t) => {
    if (t === 0) out.push(...rows.slice(0, from));
    const to = starts[t + 1] ?? rows.length;
    const turn = rows.slice(from, to);
    out.push(...turn, ...(cards.get(t) ?? []).map((pr): Row => ({ key: `pr:${turn[0]!.key}:${pr.id}`, kind: "pr", at: turn[turn.length - 1]!.at, pr })));
  });
  return out;
}

/** Puts what is not a message where it happened: after the last row that is not newer than it. */
export function withNotices(rows: Row[], notices: Notice[], stored: ReadonlySet<string>, outputs: ReadonlySet<string>): Row[] {
  const said = new Set(rows.slice(-4).flatMap((r) => (r.kind === "info" ? [r.text] : [])));
  const live = notices.filter((n) => !(n.kind === "output" && ((n.uuid && stored.has(n.uuid)) || outputs.has(n.text.trim()))) && !(n.kind === "info" && said.has(n.text)));
  if (live.length === 0) return rows;
  const out = [...rows];
  for (const n of [...live].sort((a, b) => a.at - b.at)) {
    let i = out.length;
    while (i > 0 && out[i - 1]!.at > n.at) i -= 1;
    out.splice(i, 0, n.kind === "output" ? { key: n.key, kind: "output", at: n.at, text: n.text } : n.kind === "denied" ? { ...n } : { key: n.key, kind: n.kind, at: n.at, text: n.text });
  }
  return out;
}

export const took = (ms: number) => {
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s}s` : s < 3600 ? `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s` : `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
};
export const tokens = (v: number) => (v >= 1_000_000 ? `${(v / 1_000_000).toFixed(1)}M` : v >= 1000 ? `${Math.round(v / 1000)}k` : String(v));
