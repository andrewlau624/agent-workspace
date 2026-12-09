// The one answer card. The inbox, a session, a project dashboard, "Since you were away" and the canvas action box
// all answer an inbox item with this component, so the content and the keys are the same everywhere.
import { useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { hold, release } from "../lib/held";
import { useQuery } from "../lib/hooks";
import { baseName, HARNESS_NAME, modelName, sessionRoute } from "../lib/model";
import { choiceChip, factsFor, factsHint, modelLabel } from "../lib/routing";
import "../styles/answer.css";
import type { Harness, InboxAnswer, InboxItem, InboxPayload, PermissionMode, PermissionPayload, Question, Reply, RunAs } from "../types";
import { Markdown } from "./Markdown";
import { Button, Chip, Icon, Menu } from "./ui";

export interface AnswerCardProps {
  item: InboxItem;
  /** "page": the inbox detail. "inline": inside a session, a dashboard or a list. "box": the canvas action box (narrow; evidence opens on demand). */
  variant?: "page" | "inline" | "box";
  /** Offer to open the session it came from. Off inside that session. */
  source?: boolean;
  /** Called once an answer was accepted (or queued behind Undo). */
  onAnswered?: (item: InboxItem) => void;
}

/**
 * True for an item a running agent session is blocked on: a permission, a question, a decision, or the
 * harness's notice that a session is waiting for input (it carries `notification_type`): the ones answered on a
 * card. The attention feed classifies them the same way (`InboxSource` in cockpit_core::attention, `blocking`).
 */
export const blocksSession = (i: InboxItem): boolean =>
  i.kind === "permission" || i.kind === "question" || i.kind === "decision" || (i.kind === "notice" && i.session_id !== null && typeof i.payload.notification_type === "string");

type Line = { sign: "+" | "-" | " "; text: string };
/** What the agent wants to do, as a person would check it: a command as a command, a file change as a diff. */
function evidence(tool: string | undefined, input: unknown): { head: string; title?: string; lines: Line[] } | null {
  if (input === undefined || input === null) return tool ? { head: tool, lines: [] } : null;
  if (typeof input === "string") return { head: tool ?? "", lines: input.split("\n").map((text) => ({ sign: " ", text })) };
  const o = input as Record<string, unknown>;
  const str = (k: string) => (typeof o[k] === "string" ? (o[k] as string) : undefined);
  const plain = (text: string): Line[] => text.split("\n").map((t) => ({ sign: " ", text: t }));
  const path = str("file_path") ?? str("path") ?? str("notebook_path");
  if (str("command") !== undefined) return { head: str("description") ?? tool ?? "Command", lines: plain(str("command")!) };
  if (path && (str("old_string") !== undefined || str("new_string") !== undefined))
    return { head: baseName(path), title: path, lines: [...(str("old_string") ?? "").split("\n").map((text) => ({ sign: "-" as const, text })), ...(str("new_string") ?? "").split("\n").map((text) => ({ sign: "+" as const, text }))] };
  if (path && str("content") !== undefined) return { head: baseName(path), title: path, lines: str("content")!.split("\n").map((text) => ({ sign: "+" as const, text })) };
  if (path) return { head: `${tool ?? "File"} · ${baseName(path)}`, title: path, lines: [] };
  if (str("url")) return { head: tool ?? "Fetch", lines: plain(str("url")!) };
  const pairs = Object.entries(o).map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
  return { head: tool ?? "", lines: plain(pairs.join("\n")) };
}

/** A permission whose body is only its command (or path, or URL) again: the evidence below already shows it. */
function repeatsEvidence(item: InboxItem): boolean {
  if (item.kind !== "permission") return false;
  const ev = evidence(item.payload.tool_name, item.payload.input);
  return !!ev && ev.lines.map((l) => l.text).join("\n").trim() === (item.body ?? "").trim();
}

const CLAMP = 8;
function Evidence({ item, closed }: { item: InboxItem; closed: boolean }) {
  const [all, setAll] = useState(false);
  const [open, setOpen] = useState(!closed);
  const ev = item.kind === "permission" ? evidence(item.payload.tool_name, item.payload.input) : null;
  if (!ev) return null;
  if (!open)
    return (
      <button type="button" className="ask-more" onClick={() => setOpen(true)}>
        {ev.head || "Show"}
      </button>
    );
  const lines = all ? ev.lines : ev.lines.slice(0, CLAMP);
  return (
    <div className="ask-evidence">
      {/* Inline, the description is already the card's body: do not say it twice. A bare tool name ("Bash") says nothing. */}
      {ev.head && ev.head !== (item.kind === "permission" ? item.payload.tool_name : undefined) && (closed || ev.head.trim() !== (item.body ?? "").trim()) && (
        <div className="ask-evidence-head" title={ev.title}>
          {ev.head}
        </div>
      )}
      {lines.length > 0 && (
        <pre className="code ask-code">
          {lines.map((l, i) => (
            <span key={i} className={l.sign === "+" ? "diff-add" : l.sign === "-" ? "diff-del" : undefined}>
              {l.sign !== " " && <i>{l.sign}</i>}
              {l.text || " "}
              {"\n"}
            </span>
          ))}
        </pre>
      )}
      {ev.lines.length > CLAMP && !all && (
        <button type="button" className="ask-more" onClick={() => setAll(true)}>
          Show all
        </button>
      )}
    </div>
  );
}

/** The agent's questions (Claude's AskUserQuestion, an OpenCode form). Picking selects; one single-choice question is sent by the click itself. */
function Questions({ questions, busy, onAnswer }: { questions: Question[]; busy: boolean; onAnswer: (answers: Record<string, string | string[]>) => void }) {
  const [picked, setPicked] = useState<Record<string, string | string[]>>({});
  const [text, setText] = useState<Record<string, string>>({});
  const quick = questions.length === 1 && !questions[0]!.multi_select;
  const value = (q: Question) => text[q.key]?.trim() || picked[q.key];
  const complete = questions.every((q) => !q.required || (Array.isArray(value(q)) ? (value(q) as string[]).length > 0 : Boolean(value(q))));
  const submit = () => complete && onAnswer(Object.fromEntries(questions.flatMap((q) => (value(q) ? [[q.key, value(q)!]] : []))));
  const pick = (q: Question, label: string, send: boolean) => {
    if (quick && send) return onAnswer({ [q.key]: label });
    const now = picked[q.key];
    setPicked({ ...picked, [q.key]: q.multi_select ? (Array.isArray(now) && now.includes(label) ? now.filter((l) => l !== label) : [...(Array.isArray(now) ? now : []), label]) : label });
  };
  return (
    <form
      className="ask-form"
      onSubmit={(e) => (e.preventDefault(), submit())}
      onKeyDown={(e) => {
        // Digits choose; they never send. ⌘↵ sends.
        if ((e.metaKey || e.ctrlKey) && e.key === "Enter") return (e.preventDefault(), submit());
        if (e.target instanceof HTMLInputElement || !quick || !/^[1-9]$/.test(e.key)) return;
        const option = questions[0]!.options[Number(e.key) - 1];
        if (option) (e.preventDefault(), pick(questions[0]!, option.label, false));
      }}
    >
      {questions.map((q) => {
        const chosen = picked[q.key];
        return (
          <div key={q.key} className="ask-options" role="group" aria-label={q.question}>
            {questions.length > 1 && <p className="ask-q">{q.question}</p>}
            {q.options.map((o) => (
              <button key={o.label} type="button" className="ask-option" aria-pressed={Array.isArray(chosen) ? chosen.includes(o.label) : chosen === o.label} disabled={busy} onClick={() => pick(q, o.label, true)}>
                {o.label}
                {o.description && <span className="ask-option-note">{o.description}</span>}
              </button>
            ))}
            {(q.allow_custom || q.options.length === 0) && (
              <input className="input" placeholder={q.options.length ? "Something else" : "Answer"} aria-label={`Your own answer: ${q.question}`} value={text[q.key] ?? ""} onChange={(e) => setText({ ...text, [q.key]: e.target.value })} />
            )}
          </div>
        );
      })}
      {(!quick || questions.some((q) => q.allow_custom || q.options.length === 0) || Object.keys(picked).length > 0) && (
        <div className="ask-actions">
          <Button variant="primary" type="submit" busy={busy} disabled={!complete}>
            Send
          </Button>
        </div>
      )}
    </form>
  );
}

const harnessName = (h: Harness) => HARNESS_NAME[h];

/** Who a spawn_session child runs as: the agent picked on the card (null: as asked) and what that runs. */
interface AgentPick {
  value: { profile_id: string } | { like_parent: true };
  name: string | null;
  harness: Harness;
  model: string | null;
}

/**
 * A spawn_session card: which agent the child runs as. "As asked" keeps the agent's choice; a profile or "Like the parent"
 * replaces it.
 */
function RunAsMenu({ item, parent, value, onPick }: { item: InboxItem; parent: Harness; value: AgentPick | null; onPick: (pick: AgentPick | null) => void }) {
  const profiles = useQuery(() => api.profilesList(), [], "profiles").data ?? [];
  const images = (item.payload.images ?? []).length > 0;
  // Claude Code takes images and PDFs, Codex images only, OpenCode neither (check_runtime in the agents crate).
  const pdfs = (item.payload.images ?? []).some((p: string) => p.toLowerCase().endsWith(".pdf"));
  const refused = (h: Harness) => (images && h === "opencode" ? "OpenCode children do not take images" : pdfs && h === "codex" ? "Codex children do not take PDFs" : undefined);
  const picked = value && "profile_id" in value.value ? value.value.profile_id : null;
  const label = value === null ? (item.payload.profile ?? "As asked") : (value.name ?? "Like the parent");
  return (
    <div className="ask-run-as">
      <span className="ask-quiet">Run as</span>
      <span className="tag-menu">
        <Menu
          align="start"
          label="Run as"
          trigger={
            <span className="crumb-tag">
              {label}
              <Icon name="updown" size="sm" />
            </span>
          }
          items={[
            { label: "As asked", title: item.title, checked: value === null, onSelect: () => onPick(null) },
            { label: refused(parent) ? `Like the parent (${refused(parent)})` : "Like the parent", title: refused(parent) ?? harnessName(parent), disabled: !!refused(parent), checked: value !== null && "like_parent" in value.value, onSelect: () => onPick({ value: { like_parent: true }, name: null, harness: parent, model: null }) },
            ...profiles.map((p, n) => {
              const why = refused(p.harness);
              const runs = [harnessName(p.harness), p.model].filter(Boolean).join(" · ");
              return { label: why ? `${p.name} (${why})` : p.name, title: why ?? runs, section: n === 0 ? "Agent" : undefined, disabled: !!why, checked: picked === p.id, onSelect: () => onPick({ value: { profile_id: p.id }, name: p.name, harness: p.harness, model: p.model }) };
            }),
          ]}
        />
      </span>
    </div>
  );
}

/** The models of one harness, with what each was measured at (the composer's list for Claude Code). */
function useHarnessModels(harness: Harness): { models: { value: string; label: string; hint: string | null }[]; error: string | null } {
  const facts = useQuery(() => api.modelFacts(), [], "model-facts").data;
  const query = useQuery(() => (harness === "claude_code" ? api.modelsList() : harness === "codex" ? api.codexModels() : api.opencodeModels().then((ids) => ids.map((value) => ({ value, display_name: "", resolved_model: null as string | null })))), [harness]);
  const listed = query.data ?? [];
  const models = listed
    .filter((m) => m.value !== "default")
    .map((m) => ({ value: m.value, label: harness === "opencode" ? modelLabel({ harness, model: m.value }) : modelName({ description: "", ...m }), hint: factsHint(factsFor(facts, harness, m.resolved_model, m.value)) }));
  return { models, error: query.error ?? null };
}

/** A spawn_session card: the model the child runs, which the user can change before approving. */
function ModelMenu({ harness, shown, chip, value, onPick }: { harness: Harness; shown: string | null; chip: string | null; value: string | null; onPick: (model: string | null) => void }) {
  const { models, error } = useHarnessModels(harness);
  return (
    <div className="ask-run-as">
      <span className="ask-quiet">Model</span>
      <span className="tag-menu">
        <Menu
          align="start"
          label="Model"
          trigger={
            <span className="crumb-tag">
              {shown ? modelLabel({ harness, model: shown }) : "Default"}
              <Icon name="updown" size="sm" />
            </span>
          }
          items={[{ label: "As asked", checked: value === null, onSelect: () => onPick(null) }, ...(error ? [{ label: `Could not list ${harnessName(harness)} models`, title: error, disabled: true, onSelect: () => {} }] : []), ...models.map((m, n) => ({ label: m.label, hint: m.hint, title: m.value, section: n === 0 ? harnessName(harness) : undefined, checked: value === m.value, onSelect: () => onPick(m.value) }))]}
        />
      </span>
      {chip && <Chip>{chip}</Chip>}
    </div>
  );
}

export function AnswerCard({ item, variant = "inline", source = true, onAnswered }: AnswerCardProps) {
  const app = useApp();
  const [busy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [text, setText] = useState("");
  const noteRef = useRef<HTMLInputElement>(null);
  const session = app.sessions.find((s) => s.id === item.session_id);
  const options = item.kind === "decision" ? (item.payload.options ?? []).slice(0, 9) : [];
  // spawn_session: the agent picked on the card goes back with the approving (first) option.
  const spawn = item.kind === "decision" && item.payload.tool === "spawn_session" && options.length > 0;
  const [agent, setAgent] = useState<AgentPick | null>(null);
  const [model, setModel] = useState<string | null>(null);
  const parentHarness = item.payload.parent_harness ?? session?.harness ?? "claude_code";
  // What the child runs now: the picks on the card over what the agent asked for (and the app chose, when routed).
  const harness = agent?.harness ?? item.payload.harness ?? parentHarness;
  const shownModel = model ?? (agent ? agent.model : (item.payload.model ?? null));
  const runAs: RunAs | null = agent || model ? { ...(agent?.value ?? {}), ...(model ? { harness, model } : {}) } : null;
  const runAsTitle = runAs ? `Start a child session${(agent ? agent.name : item.payload.profile) ? ` (${agent ? agent.name : item.payload.profile})` : ""} on ${harnessName(harness)}${shownModel ? ` with model ${shownModel}` : ""}?` : null;
  const choose = (o: string) => answer(runAs && o === options[0] ? { choice: o, run_as: runAs } : { choice: o }, "Answered");
  const questions = item.kind === "question" ? (item.payload.questions ?? []) : [];
  // A terminal session without a waiting hook cannot receive the answer: the item is a pointer to that terminal.
  const answerable = item.payload.answerable !== false && item.kind !== "notice";
  const said = note?.trim() ?? "";
  // What Claude Code sends with a permission request: the plan to approve, the rules it offers to save, who asks.
  const perm: InboxPayload & Partial<PermissionPayload> = item.kind === "permission" ? item.payload : {};
  const plan = perm.request_kind === "plan";
  const suggestions = perm.suggestions ?? [];
  const [mode, setMode] = useState<PermissionMode>("accept_edits");
  const addNote = () => (setNote(""), setTimeout(() => noteRef.current?.focus()));
  const approvePlan = () => answer({ type: "allow", mode }, "Plan approved");

  const open = () => session && app.go(sessionRoute(session));
  const done = (label: string) => {
    onAnswered?.(item);
    // Inside the session the running mark is the confirmation; elsewhere, say it and offer the way there.
    if (source) app.notify(label, session ? { label: "Open", run: open } : undefined);
  };
  /** The card leaves as the answer is given; it comes back, with the reason, only if the answer did not get through. */
  const answer = (a: InboxAnswer, label: string, withNote?: string) => {
    hold(item.id);
    done(label);
    void api.inboxAnswer(item.id, a, withNote).then(
      () => setTimeout(() => release(item.id), 1500),
      (e) => (release(item.id), app.fail(e)),
    );
  };
  /** Refusals are held for five seconds behind Undo: the card leaves now and comes back if undone. */
  const refuse = (label: string, commit: () => Promise<unknown>) => {
    hold(item.id);
    onAnswered?.(item);
    app.later(label, () => commit().finally(() => setTimeout(() => release(item.id), 1500)), () => release(item.id));
  };
  const allow = (extra?: { always?: boolean; session?: boolean }) => answer({ type: "allow", ...extra } as Reply, extra?.always ? "Always allowed" : "Allowed", said || undefined);
  const deny = () => refuse("Denied", () => api.inboxAnswer(item.id, said ? { type: "deny", message: said } : { type: "deny" }));
  const cancel = () => refuse(answerable ? "Request cancelled" : "Cleared", () => api.inboxDismiss(item.id));

  return (
    <article
      className={`ask ask-${variant}`}
      data-ask={item.id}
      data-kind={item.kind}
      tabIndex={0}
      aria-label={runAsTitle ?? item.title}
      onKeyDown={(e) => {
        // Keys act only while the card itself has focus, and only as a chord: nothing is allowed by a stray letter.
        if (item.kind === "permission" && answerable && !busy && (e.metaKey || e.ctrlKey) && e.key === "Enter") (e.preventDefault(), plan ? approvePlan() : allow());
      }}
    >
      <header className="ask-head">
        <h3 className="ask-title">{runAsTitle ?? item.title}</h3>
        <Menu
          items={[
            item.kind === "permission" && answerable && !plan && suggestions.length === 0 && { label: "Allow this for the session", icon: "check", onSelect: () => allow({ session: true }) },
            item.kind === "permission" && answerable && !plan && suggestions.length === 0 && item.payload.can_always_allow && { label: "Always allow", icon: "check-circle", onSelect: () => allow({ always: true }) },
            item.kind === "permission" && answerable && !plan && note === null && { label: "Add a note to the agent", icon: "edit", onSelect: addNote },
            session && source && { label: "Open the session", icon: "chat", onSelect: open },
            { label: answerable ? "Cancel the request" : "Clear", icon: "x", danger: answerable, onSelect: cancel },
          ]}
        />
      </header>

      {item.body && !plan && item.body.trim() !== item.title.trim() && !repeatsEvidence(item) && variant !== "box" && <Markdown className="ask-body" source={item.body} />}
      {(perm.agent_id || (perm.decision_reason && !plan)) && <p className="ask-quiet ask-why">{[perm.agent_id && "Asked by a subagent", !plan && perm.decision_reason].filter(Boolean).join(" · ")}</p>}
      {plan ? perm.plan && variant !== "box" && <PlanText source={perm.plan} /> : <Evidence item={item} closed={variant === "box"} />}

      {questions.length > 0 && answerable && <Questions questions={questions} busy={busy} onAnswer={(answers) => answer({ type: "answers", answers }, "Answered")} />}
      {item.kind === "decision" && (
        <form
          className="ask-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (text.trim()) answer({ choice: text.trim() }, "Answered");
          }}
        >
          {spawn && (
            <div className="ask-pickers">
              <RunAsMenu item={item} parent={parentHarness} value={agent} onPick={(pick) => (setAgent(pick), setModel(null))} />
              <ModelMenu harness={harness} shown={shownModel} chip={agent || model ? null : choiceChip(item.payload.model_choice)} value={model} onPick={setModel} />
            </div>
          )}
          <div className="ask-options">
            {options.map((o) => (
              <button key={o} type="button" className="ask-option" disabled={busy} onClick={() => choose(o)}>
                {o}
              </button>
            ))}
            <input className="input" placeholder={options.length ? "Something else" : "Answer"} aria-label="Your own answer" value={text} onChange={(e) => setText(e.target.value)} />
          </div>
          {text.trim() && (
            <div className="ask-actions">
              <Button variant="primary" type="submit" busy={busy}>
                Send
              </Button>
            </div>
          )}
        </form>
      )}
      {item.kind === "permission" && answerable && plan && (
        <>
          {note !== null && <input ref={noteRef} className="input" placeholder="What should change" aria-label="Feedback on the plan" value={note} onChange={(e) => setNote(e.target.value)} onKeyDown={(e) => e.key === "Enter" && said && answer({ type: "deny", message: said }, "Sent back")} />}
          <div className="ask-actions">
            <Button variant="primary" busy={busy} onClick={approvePlan}>
              Approve
            </Button>
            <select className="input ask-mode" aria-label="Continue in" value={mode} onChange={(e) => setMode(e.target.value as PermissionMode)}>
              <option value="accept_edits">Accept edits</option>
              <option value="default">Ask before edits</option>
              <option value="auto">Auto</option>
            </select>
            <Button busy={busy} onClick={() => (note === null ? addNote() : answer(said ? { type: "deny", message: said } : { type: "deny" }, "Sent back"))}>
              Keep planning
            </Button>
          </div>
        </>
      )}
      {item.kind === "permission" && answerable && !plan && (
        <>
          {suggestions.length > 0 && (
            <div className="ask-options" role="group" aria-label="Allow a rule">
              {suggestions.map((sug, n) => (
                <button key={n} type="button" className="ask-option" disabled={busy} onClick={() => answer({ type: "allow", suggestions: [n] }, "Allowed")}>
                  {sug.label}
                </button>
              ))}
            </div>
          )}
          {note !== null && <input ref={noteRef} className="input" placeholder="Note to the agent" aria-label="Note to the agent" value={note} onChange={(e) => setNote(e.target.value)} />}
          <div className="ask-actions">
            <Button variant="primary" busy={busy} onClick={() => allow()}>
              {suggestions.length > 0 ? "Allow once" : "Allow"}
            </Button>
            <Button busy={busy} onClick={deny}>
              Deny
            </Button>
            {note === null && (
              <Button variant="ghost" onClick={addNote}>
                Add a note
              </Button>
            )}
          </div>
        </>
      )}
      {!answerable && (
        <div className="ask-actions">
          <span className="ask-quiet">{item.kind === "notice" ? "Waiting for your reply" : "Waiting in its terminal"}</span>
          {session && source && <Button onClick={open}>Open</Button>}
        </div>
      )}
    </article>
  );
}

/** A plan to approve: its first lines, then the whole of it on request, so one plan never fills the screen. */
function PlanText({ source }: { source: string }) {
  const [whole, setWhole] = useState(false);
  return (
    <div className="ask-plan-wrap" data-whole={whole || undefined}>
      <Markdown className="ask-plan" source={source} />
      {!whole && (
        <button type="button" className="link-btn ask-plan-more" onClick={() => setWhole(true)}>
          Show the whole plan
        </button>
      )}
    </div>
  );
}
