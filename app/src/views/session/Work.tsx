// The work of a turn: one folded line, the calls inside it, and what each call did.
import { memo, useEffect, useState, type ReactNode } from "react";
import { Markdown } from "../../components/Markdown";
import { Icon, Live as LiveDot } from "../../components/ui";
import type { DiffHunk, Message, TodoItem } from "../../types";
import type { TaskRun } from "./live";
import { changeSize, filePath, took, tokens, type Step, type WorkRow } from "./rows";

const CLAMP = 400;
type DiffLine = { sign: string; text: string; old: number | null; now: number | null };
function linesOf(hunks: DiffHunk[]): (DiffLine | null)[] {
  const out: (DiffLine | null)[] = [];
  hunks.forEach((h, n) => {
    if (n > 0) out.push(null);
    let [old, now] = [h.old_start, h.new_start];
    for (const l of h.lines) {
      const sign = l[0] === "+" || l[0] === "-" ? l[0] : " ";
      out.push({ sign, text: l.slice(1), old: sign === "+" ? null : old, now: sign === "-" ? null : now });
      if (sign !== "+") old += 1;
      if (sign !== "-") now += 1;
    }
  });
  return out;
}
const whole = (text: string, sign: "+" | "-", from = 1): DiffLine[] => text.replace(/\n$/, "").split("\n").map((t, i) => ({ sign, text: t, old: sign === "-" ? from + i : null, now: sign === "+" ? from + i : null }));

/** A real diff: line numbers, added and removed lines tinted. A new file is all additions. */
export const Diff = memo(function Diff({ hunks, content, before, after }: { hunks?: DiffHunk[]; /** a new file */ content?: string | null; /** an edit whose result has not arrived: what it replaces */ before?: string | null; after?: string | null }) {
  const [all, setAll] = useState(false);
  const lines = hunks && hunks.length > 0 ? linesOf(hunks) : content != null ? whole(content, "+") : [...(before ? whole(before, "-") : []), ...(after ? whole(after, "+") : [])];
  if (lines.length === 0) return null;
  const shown = all ? lines : lines.slice(0, CLAMP);
  return (
    <div className="diff code" role="group" aria-label="Changes">
      {shown.map((l, i) =>
        l === null ? (
          <div key={i} className="diff-gap" />
        ) : (
          <div key={i} className="diff-line" data-sign={l.sign === " " ? undefined : l.sign}>
            <span className="diff-no" aria-hidden="true">
              {l.now ?? l.old ?? ""}
            </span>
            <span className="diff-sign">{l.sign}</span>
            <span className="diff-text">{l.text || " "}</span>
          </div>
        ),
      )}
      {lines.length > CLAMP && !all && (
        <button type="button" className="link diff-more" onClick={() => setAll(true)}>
          Show all
        </button>
      )}
    </div>
  );
});

export function Counts({ add, del }: { add: number; del: number }) {
  if (add === 0 && del === 0) return null;
  return (
    <span className="counts">
      <span className="counts-add">+{add}</span>
      <span className="counts-del">−{del}</span>
    </span>
  );
}

const MARK: Record<TodoItem["status"], string> = { completed: "done", in_progress: "doing", pending: "todo" };
export function Checklist({ todos }: { todos: TodoItem[] }) {
  return (
    <ul className="todos">
      {todos.map((t, i) => (
        <li key={t.id ?? i} className="todo" data-state={MARK[t.status]}>
          <span className="todo-box" role="img" aria-label={t.status === "completed" ? "Done" : t.status === "in_progress" ? "In progress" : "To do"}>
            {t.status === "completed" && <Icon name="check" size={11} />}
          </span>
          <span className="todo-text">{t.status === "in_progress" ? (t.active_form ?? t.content) : t.content}</span>
        </li>
      ))}
    </ul>
  );
}

/** The checklist above the message box while a turn runs: the item being worked on; opened, all of them. It updates in place. */
export function PinnedChecklist({ todos }: { todos: TodoItem[] }) {
  const [open, setOpen] = useState(false);
  const current = todos.find((t) => t.status === "in_progress") ?? todos.find((t) => t.status === "pending");
  if (!current) return null;
  const done = todos.filter((t) => t.status === "completed").length;
  return (
    <div className="pinned" data-pinned-checklist>
      <button type="button" className="pinned-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="pinned-now">{open ? "Checklist" : (current.active_form ?? current.content)}</span>
        <span className="pinned-count">
          {done}/{todos.length}
        </span>
      </button>
      {open && <Checklist todos={todos} />}
    </div>
  );
}

const pairs = (input: unknown) =>
  input && typeof input === "object"
    ? Object.entries(input as Record<string, unknown>)
        .map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`)
        .join("\n")
    : typeof input === "string"
      ? input
      : "";
const str = (input: unknown, key: string) => (input && typeof input === "object" && typeof (input as Record<string, unknown>)[key] === "string" ? ((input as Record<string, unknown>)[key] as string) : undefined);

export function taskLine(t: TaskRun, now = Date.now()): string {
  const ms = t.usage?.duration_ms ?? (t.status === "running" ? now - t.started : 0);
  return [t.usage && t.usage.tool_uses > 0 && `${t.usage.tool_uses} tool${t.usage.tool_uses === 1 ? "" : "s"}`, t.usage && t.usage.total_tokens > 0 && tokens(t.usage.total_tokens), ms >= 1000 && took(ms)].filter(Boolean).join(" · ");
}

/** What a subagent said and did, nested under its Agent call. */
function SubagentBody({ task, messages }: { task?: TaskRun; messages: Message[] }) {
  return (
    <div className="sub">
      {task?.summary && task.status === "running" && <p className="sub-summary">{task.summary}</p>}
      {messages.flatMap((m, i) =>
        m.blocks.map((b, j) =>
          b.type === "text" ? (
            <div key={`${i}:${j}`} className={`sub-msg sub-${m.role}`}>
              <Markdown source={b.text} />
            </div>
          ) : b.type === "tool_call" ? (
            <div key={`${i}:${j}`} className="tool">
              <span className="tool-head">
                <span className="tool-name">{b.name}</span>
                <span className="tool-summary">{b.input_summary}</span>
              </span>
            </div>
          ) : null,
        ),
      )}
    </div>
  );
}

/** What one call was given and what came back: an edit as a diff, a command with its output, the rest as text. */
function CallBody({ step, task }: { step: Extract<Step, { kind: "call" }>; task?: TaskRun }) {
  const d = step.detail;
  const path = filePath(step.input);
  if (step.name === "Agent")
    return (
      <>
        <SubagentBody task={task} messages={task?.messages ?? []} />
        {step.result && <Markdown className="step-result" source={step.result} />}
      </>
    );
  if (d?.kind === "file_change" && !step.failed)
    return (
      <>
        <p className="step-path">{d.file_path}</p>
        <Diff hunks={d.hunks} content={d.created ? d.content : null} before={d.old_string} after={d.new_string} />
      </>
    );
  if (d?.kind === "todos") return <Checklist todos={d.todos} />;
  if (str(step.input, "command") !== undefined) {
    const out = d?.kind === "command" ? [d.stdout, d.stderr].filter((s) => s.trim()).join("\n") : step.result;
    return (
      <>
        <pre className="code step-code">{str(step.input, "command")}</pre>
        {out?.trim() && <pre className="code step-code step-out">{out}</pre>}
      </>
    );
  }
  const edit = path !== undefined && (str(step.input, "old_string") !== undefined || str(step.input, "content") !== undefined);
  return (
    <>
      {edit ? (
        <>
          <p className="step-path">{path}</p>
          <Diff content={str(step.input, "content")} before={str(step.input, "old_string")} after={str(step.input, "new_string")} />
        </>
      ) : (
        pairs(step.input) && <pre className="code step-code">{pairs(step.input)}</pre>
      )}
      {step.result?.trim() && <pre className="code step-code step-out">{step.result}</pre>}
    </>
  );
}

interface FoldProps {
  open: ReadonlySet<string>;
  onToggle: (key: string) => void;
  tasks: Record<string, TaskRun>;
  onStopTask?: (taskId: string) => void;
}

/** One step of the work: a quiet line that opens to what it did. */
export function StepRow({ step, open, onToggle, tasks, onStopTask }: { step: Step } & FoldProps) {
  const isOpen = open.has(step.key);
  const task = step.kind === "call" ? tasks[step.id] : undefined;
  const failed = step.kind === "call" && step.failed;
  const head = (name: string, summary: ReactNode, title?: string, extra?: ReactNode) => (
    <div className="tool-line">
      <button type="button" className="tool-head" aria-expanded={isOpen} onClick={() => onToggle(step.key)}>
        <Icon name={failed ? "x-circle" : isOpen ? "chevron-down" : "chevron-right"} size={13} />
        <span className="tool-name">{name}</span>
        <span className="tool-summary" title={title}>
          {summary}
        </span>
      </button>
      {extra}
    </div>
  );
  if (step.kind === "said")
    return (
      <div className="step-said">
        <Markdown source={step.text} />
      </div>
    );
  if (step.kind === "thought")
    return (
      <div className="tool">
        {head("Thought", isOpen ? "" : step.text.trim().split("\n", 1)[0])}
        {isOpen && <p className="thought">{step.text}</p>}
      </div>
    );
  if (step.kind === "quiet")
    return (
      <div className="tool">
        {head(step.name, step.summary)}
        {isOpen && <pre className="code step-code">{step.text || "…"}</pre>}
      </div>
    );
  const size = step.detail?.kind === "file_change" && !step.failed ? changeSize(step.detail) : null;
  return (
    <div className="tool" data-failed={failed || undefined} data-step={step.name}>
      {head(
        step.name === "Agent" ? (task?.subagent_type ?? str(step.input, "subagent_type") ?? "Agent") : step.name,
        // While it runs the task says what it is doing now; afterwards the call's own description stands.
        step.name === "Agent" ? (task?.status === "running" ? task.description || step.summary : step.summary || task?.description) : step.summary,
        step.title,
        <>
          {size && <Counts add={size.add} del={size.del} />}
          {task && taskLine(task) && <span className="tool-meta">{taskLine(task)}</span>}
          {task?.status === "running" && (
            <>
              <LiveDot />
              {onStopTask && (
                <button type="button" className="link tool-stop" onClick={() => onStopTask(task.task_id)}>
                  Stop
                </button>
              )}
            </>
          )}
        </>,
      )}
      {isOpen && (
        <div className="step-body">
          <CallBody step={step} task={task} />
        </div>
      )}
    </div>
  );
}

/** All the work of a turn behind one quiet line: how long it took and how many lines it changed. */
export const Work = memo(function Work({ row, open, onToggle, tasks, onStopTask }: { row: WorkRow } & FoldProps) {
  const isOpen = open.has(row.key);
  const callCount = row.steps.filter((s) => s.kind === "call").length;
  const failed = row.steps.some((s) => s.kind === "call" && s.failed);
  const label = row.running ? "Working" : callCount > 0 ? (row.ms !== null && row.ms >= 1000 ? `Worked ${took(row.ms)}` : "Worked") : row.steps.some((s) => s.kind === "thought") ? "Thought" : (row.steps[0] as { name?: string } | undefined)?.name ?? "Context";
  return (
    <div className="work" data-work data-open={isOpen || undefined}>
      <button type="button" className="work-head" aria-expanded={isOpen} onClick={() => onToggle(row.key)}>
        <Icon name={isOpen ? "chevron-down" : "chevron-right"} size={13} />
        <span className="work-label">{label}</span>
        <Counts add={row.add} del={row.del} />
        {failed && !isOpen && <Icon name="alert" size={13} />}
      </button>
      {isOpen && (
        <div className="work-steps">
          {row.steps.map((s) => (
            <StepRow key={s.key} step={s} open={open} onToggle={onToggle} tasks={tasks} onStopTask={onStopTask} />
          ))}
        </div>
      )}
    </div>
  );
});

/** A clock that ticks once a second while something runs. */
export function useNow(running: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);
  return now;
}
