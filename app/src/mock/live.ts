// The live session path for the browser preview: plausible event sequences with no agent behind
// them, so the session view can be built and looked at without a running session.
//
// What the text of a sent message triggers:
//   "/context", "/cost"     a slash command: `local_command_output`, no model turn
//   "/compact"              status compacting, then `compact_result: "success"`
//   contains "agent"        a subagent: task_started, task_progress, subagent_message, task_notification; it runs a background shell of its own
//   contains "retry"        two api_retry events before the answer
//   contains "limit"        a rate_limit warning
//   contains "plan"         a plan to approve (an inbox item with `request_kind: "plan"`), then the mode it was approved in
//   contains "permission"   a Bash permission request with a rule to allow, then its output
//   contains "denied"       a call the auto mode refused: `permission_denied`
//   contains "fail"         a turn that ends in an API error
//   contains "todo"         a checklist update (TodoWrite)
//   contains "pull request" `gh pr create` and the pull request it opened
//   contains "background"   a run_in_background shell (output for ~15s, then it ends) and a Monitor that runs until stopped
//   anything else           thinking, an Edit call with a diff, then a streamed answer
// A message sent while a turn runs is queued and delivered when the turn ends.
import type { Backend } from "../api";
import type { Checkpoint, CommandList, FileChange, InboxAnswer, InboxPayload, LiveEvent, Message, PermissionPayload, QueuedMessage, SendOutcome, TodoItem } from "../types";

interface Host {
  id(prefix: string): string;
  now(): string;
  transcript(sessionId: string): Message[];
  /** Appends a message to the transcript and hands it to the transcript followers. */
  push(sessionId: string, message: Message): void;
  setState(sessionId: string, state: "working" | "idle"): void;
  cwdOf(sessionId: string): string | null;
  /** Puts a permission request in the inbox; resolves with the answer. */
  ask(sessionId: string, title: string, payload: InboxPayload & PermissionPayload): Promise<InboxAnswer>;
}

type LiveMethods = Pick<
  Backend,
  | "sessionSend" | "sessionLiveFollow" | "sessionLiveState" | "sessionQueue" | "sessionQueueRemove" | "sessionQueueSendNow" | "sessionCommands" | "sessionAccount"
  | "sessionMcpServers" | "sessionPlanUsage" | "sessionStopTask" | "sessionTaskOutput" | "sessionBackgroundTask" | "sessionCompact" | "sessionChecklist" | "sessionSubagentMessages" | "sessionCheckpoints"
  | "sessionRewindPreview" | "sessionRewind" | "fileSuggest" | "promptHistory" | "sessionChanges"
>;

const COMMANDS: CommandList = {
  commands: [
    { name: "compact", description: "Free up context by summarizing the conversation so far", argument_hint: "<optional custom summarization instructions>", aliases: [], builtin: true },
    { name: "context", description: "Show current context usage", argument_hint: "", aliases: [], builtin: true },
    { name: "cost", description: "Show the total cost and duration of the current session", argument_hint: "", aliases: [], builtin: true },
    { name: "code-review", description: "Review the current diff for correctness bugs", argument_hint: "[level] [target]", aliases: [], builtin: false },
    { name: "explain", description: "Explain a piece of work as a step-by-step artifact", argument_hint: "<url or topic>", aliases: [], builtin: false },
    { name: "learn", description: "Turn the user's corrections into lasting rules", argument_hint: "<note>", aliases: [], builtin: false },
    { name: "fast-commit", description: "Batched git commit workflow", argument_hint: "", aliases: [], builtin: false },
  ],
  agents: [
    { name: "Explore", description: "Fast read-only search agent for locating code", model: "haiku" },
    { name: "Plan", description: "Software architect agent for designing implementation plans", model: null },
    { name: "general-purpose", description: "General-purpose agent for multi-step tasks", model: null },
  ],
  skills: ["code-review", "explain", "learn", "fast-commit"],
  source: "live",
};

const FILES = ["README.md", "app/", "app/src/", "app/src/App.tsx", "app/src/api.ts", "app/src/types.ts", "app/src/views/", "app/src/views/SessionView.tsx", "app/src/views/session/Composer.tsx", "app/src/views/session/Transcript.tsx", "crates/", "crates/agents/src/service.rs", "docs/ARCHITECTURE.md", "sidecar/claude/index.ts"];

const PLAN = "## Show what a turn is doing\n\n1. Subscribe to the live events next to the transcript.\n2. Fold the tool calls of a turn into one line.\n3. Render edits as diffs.\n\n**Files:** `Transcript.tsx`, `Work.tsx`";

const CONTEXT = "## Context Usage\n\n**Model:** claude-sonnet-4-5  \n**Tokens:** 34k / 200k (17%)\n\n| Category | Tokens | Percentage |\n|----------|--------|------------|\n| System prompt | 2.5k | 1.3% |\n| System tools | 13.3k | 6.7% |\n| Memory files | 0.8k | 0.4% |\n| Skills | 9.0k | 4.5% |\n| Messages | 8.4k | 4.2% |";

export function createLiveMock(host: Host): LiveMethods & { interrupt(sessionId: string): void } {
  const followers = new Map<string, Set<(batch: LiveEvent[]) => void>>();
  const queues = new Map<string, (QueuedMessage & { run: string })[]>();
  const busy = new Set<string>();
  const history: { cwd: string | null; text: string; session_id: string; created_at: string }[] = [];
  /** Bumped by an interrupt: the timers of the turn it ended do nothing more. */
  const turn = new Map<string, number>();
  let checklist: TodoItem[] = [
    { id: "1", content: "Read the session view", status: "completed", active_form: "Reading the session view" },
    { id: "2", content: "Stream text into the last row", status: "in_progress", active_form: "Streaming text into the last row" },
    { id: "3", content: "Show the queue above the composer", status: "pending", active_form: "Showing the queue" },
  ];

  const emit = (sid: string, ...events: LiveEvent[]) => followers.get(sid)?.forEach((f) => f(structuredClone(events)));

  /** Background shells and monitors: what they wrote so far, until they end or are stopped. */
  const shells = new Map<string, { sid: string; type: string; description: string; parent: string | null; text: string; done: boolean; timer: ReturnType<typeof setInterval> }>();
  const emitShells = (sid: string) =>
    emit(sid, { kind: "background_tasks_changed", tasks: [...shells].filter(([, t]) => t.sid === sid && !t.done).map(([task_id, t]) => ({ task_id, task_type: t.type, subagent_type: null, description: t.description, parent_task_id: t.parent })) });
  /** Starts a background task that writes `next(i)` every `every` ms; it ends by itself when `next` returns null. `parent`: the subagent task that started it. */
  function background(sid: string, toolUseId: string, type: string, description: string, every: number, next: (i: number) => string | null, parent: string | null = null) {
    const taskId = host.id(type === "monitor" ? "m" : "b");
    let i = 0;
    const timer = setInterval(() => {
      const t = shells.get(taskId);
      if (!t || t.done) return clearInterval(timer);
      const line = next(i++);
      if (line !== null) return void (t.text += line + "\n");
      endShell(taskId, "completed", `Background command "${description}" completed (exit code 0)`);
    }, every);
    shells.set(taskId, { sid, type, description, parent, text: "", done: false, timer });
    emit(sid, { kind: "task_started", task_id: taskId, tool_use_id: toolUseId, description, subagent_type: null, task_type: type, workflow_name: null, is_backgrounded: true, parent_task_id: parent, prompt: null });
    emitShells(sid);
    return taskId;
  }
  function endShell(taskId: string, status: "completed" | "stopped", summary: string) {
    const t = shells.get(taskId);
    if (!t || t.done) return false;
    t.done = true;
    clearInterval(t.timer);
    emit(t.sid, { kind: "task_notification", task_id: taskId, tool_use_id: null, status, task_type: null, output_file: `/private/tmp/claude-501/mock/tasks/${taskId}.output`, summary, usage: null, duration_ms: null });
    emitShells(t.sid);
    return true;
  }
  const queueOf = (sid: string) => queues.get(sid) ?? queues.set(sid, []).get(sid)!;
  const publicQueue = (sid: string): QueuedMessage[] => queueOf(sid).map(({ run: _run, ...q }) => q);
  const emitQueue = (sid: string) => emit(sid, { kind: "queue_changed", items: publicQueue(sid), held: false });

  /** Runs `steps` one after another with their delays, unless the turn was interrupted meanwhile. */
  function play(sid: string, steps: [number, () => void][], done: () => void) {
    const mine = (turn.get(sid) ?? 0) + 1;
    turn.set(sid, mine);
    let at = 0;
    for (const [wait, step] of [...steps, [200, done] as [number, () => void]]) {
      at += wait;
      setTimeout(() => turn.get(sid) === mine && step(), at);
    }
  }

  function finish(sid: string, localCommand: string | null = null) {
    busy.delete(sid);
    host.setState(sid, "idle");
    emit(sid, { kind: "turn_result", ok: true, subtype: "success", terminal_reason: localCommand ? null : "completed", api_error_status: null, stop_reason: localCommand ? null : "end_turn", errors: [], permission_denials: [], num_turns: 1, duration_ms: 4200, duration_api_ms: 3900, total_cost_usd: 0.04, model_usage: {}, fast_mode_state: "off", local_command: localCommand });
    const next = queueOf(sid).shift();
    if (!next) return;
    emitQueue(sid);
    const uuid = start(sid, next.run);
    emit(sid, { kind: "queue_delivered", id: next.id, uuid, text: next.text });
  }

  /** Streams `text` as block `index` of `messageId`, then stores it as a message a moment later, like the transcript file does. */
  function streamed(sid: string, messageId: string, index: number, block: "text" | "thinking", text: string): [number, () => void][] {
    const uuid = host.id("m");
    const words = text.split(/(?<= )/);
    const chunks = Array.from({ length: Math.ceil(words.length / 4) }, (_, i) => words.slice(i * 4, i * 4 + 4).join(""));
    return [
      [80, () => emit(sid, { kind: "block_start", message_id: messageId, index, block, tool_use_id: null, tool_name: null, parent_tool_use_id: null })],
      ...chunks.map((chunk): [number, () => void] => [70, () => emit(sid, { kind: "delta", message_id: messageId, index, block, text: chunk, parent_tool_use_id: null })]),
      [60, () => emit(sid, { kind: "block_final", message_id: messageId, index, uuid, parent_tool_use_id: null })],
      [250, () => host.push(sid, { id: uuid, session_id: sid, role: "assistant", blocks: [{ type: block, text }], timestamp: host.now() })],
    ];
  }

  /** Starts a turn for `text` and returns the user message's id. */
  function start(sid: string, text: string): string {
    const uuid = host.id("m");
    busy.add(sid);
    host.setState(sid, "working");
    host.push(sid, { id: uuid, session_id: sid, role: "user", blocks: [{ type: "text", text }], timestamp: host.now() });
    emit(sid, { kind: "command_lifecycle", command_uuid: uuid, state: "started" });
    const command = text.trim().match(/^\/([\w-]+)/)?.[1];
    if (command === "context" || command === "cost") {
      const content = command === "context" ? CONTEXT : "Total cost: $0.42\nTotal duration (API): 3m 12s\nTotal code changes: 48 lines added, 12 lines removed";
      play(sid, [[400, () => emit(sid, { kind: "local_command_output", content, uuid: host.id("m") })]], () => finish(sid, command));
      return uuid;
    }
    if (command === "compact") {
      play(
        sid,
        [
          [200, () => emit(sid, { kind: "status", status: "compacting", permission_mode: null, compact_result: null, compact_error: null })],
          [2500, () => emit(sid, { kind: "status", status: null, permission_mode: null, compact_result: "success", compact_error: null })],
          [100, () => emit(sid, { kind: "local_command_output", content: "Compacted. 182k → 24k tokens.", uuid: host.id("m") })],
        ],
        () => finish(sid, "compact"),
      );
      return uuid;
    }
    const say = (body: string) => {
      const mid = host.id("msg");
      play(sid, [...streamed(sid, mid, 0, "text", body), [50, () => emit(sid, { kind: "stream_end", message_id: mid, stop_reason: "end_turn", output_tokens: 20, parent_tool_use_id: null })]], () => finish(sid));
    };
    /** One finished tool call with its result, as two stored messages. */
    const called = (name: string, input: Record<string, unknown>, summary: string, result: Message["blocks"][number] & { type: "tool_result" }): [number, () => void][] => [
      [200, () => host.push(sid, { id: host.id("m"), session_id: sid, role: "assistant", blocks: [{ type: "tool_call", id: result.tool_call_id, name, input_summary: summary, input }], timestamp: host.now() })],
      [500, () => host.push(sid, { id: host.id("m"), session_id: sid, role: "user", blocks: [result], timestamp: host.now() })],
    ];
    const ask = { request_kind: "tool" as const, plan: null, plan_file_path: null, tool_use_id: null, display_name: null, decision_reason: null, blocked_path: null, suggestions: [], agent_id: null, mcp_server: null, default_to_no: false };
    if (/\bplan\b/i.test(text)) {
      emit(sid, { kind: "status", status: "requesting", permission_mode: "plan", compact_result: null, compact_error: null });
      void host.ask(sid, "Ready to code?", { source: "adapter", answerable: true, tool_name: "ExitPlanMode", input: { plan: PLAN }, ...ask, request_kind: "plan", plan: PLAN }).then((answer) => {
        const reply = answer as { type?: string; mode?: string; message?: string };
        if (reply.type === "allow") emit(sid, { kind: "status", status: null, permission_mode: (reply.mode ?? "default") as "default", compact_result: null, compact_error: null });
        say(reply.type === "allow" ? "Plan approved. Starting on it." : `Keeping the plan open. ${reply.message ?? ""}`);
      });
      return uuid;
    }
    if (/permission/i.test(text)) {
      const tid = host.id("toolu");
      const input = { command: "npm test -- --run invoices", description: "Run the invoice tests" };
      void host.ask(sid, "Run the invoice tests", { source: "adapter", answerable: true, tool_name: "Bash", input, can_always_allow: true, ...ask, tool_use_id: tid, decision_reason: "This command is not in the allowed list", suggestions: [{ kind: "addRules", behavior: "allow", destination: "session", rules: ["Bash(npm test:*)"], mode: null, directories: [], label: "Allow Bash(npm test:*) for this session" }, { kind: "addRules", behavior: "allow", destination: "localSettings", rules: ["Bash(npm test:*)"], mode: null, directories: [], label: "Always allow Bash(npm test:*) in this project (just you)" }] }).then((answer) => {
        const ok = (answer as { type?: string }).type === "allow";
        play(sid, called("Bash", input, input.description, { type: "tool_result", tool_call_id: tid, text: ok ? "12 passed" : "The user denied this command.", is_error: !ok, ...(ok ? { detail: { kind: "command" as const, stdout: "12 passed", stderr: "", interrupted: false, background_task_id: null } } : {}) }), () => say(ok ? "The invoice tests pass." : "I did not run the tests."));
      });
      return uuid;
    }
    if (/denied/i.test(text)) {
      play(sid, [[300, () => emit(sid, { kind: "permission_denied", tool_name: "Bash", tool_use_id: host.id("toolu"), agent_id: null, decision_reason_type: "classifier", decision_reason: "rm -rf outside the project folder", message: "Denied by auto mode" })]], () => say("I left the folder alone."));
      return uuid;
    }
    if (/\bfail/i.test(text)) {
      play(sid, [[400, () => emit(sid, { kind: "assistant_error", error: "overloaded", message_id: null, text: "API Error: 529 Overloaded", parent_tool_use_id: null })]], () => {
        busy.delete(sid);
        host.setState(sid, "idle");
        emit(sid, { kind: "turn_result", ok: false, subtype: "error_during_execution", terminal_reason: "api_error", api_error_status: 529, stop_reason: null, errors: [], permission_denials: [], num_turns: 1, duration_ms: 400, duration_api_ms: 300, total_cost_usd: 0, model_usage: {}, fast_mode_state: "off", local_command: null });
      });
      return uuid;
    }
    if (/todo/i.test(text)) {
      checklist = [
        { id: null, content: "Read the session view", status: "completed", active_form: "Reading the session view" },
        { id: null, content: "Fold the tool calls", status: "in_progress", active_form: "Folding the tool calls" },
        { id: null, content: "Render diffs", status: "pending", active_form: "Rendering diffs" },
      ];
      const todos = structuredClone(checklist);
      play(sid, [...called("TodoWrite", { todos }, "3 items", { type: "tool_result", tool_call_id: host.id("toolu"), text: "Todos have been modified successfully", is_error: false, detail: { kind: "todos", todos } }), [2500, () => {}]], () => say("The checklist is up to date."));
      return uuid;
    }
    if (/pull request/i.test(text)) {
      const input = { command: "gh pr create --fill", description: "Open the pull request" };
      play(sid, called("Bash", input, input.description, { type: "tool_result", tool_call_id: host.id("toolu"), text: "https://github.com/acme/ledger-api/pull/431", is_error: false, detail: { kind: "command", stdout: "https://github.com/acme/ledger-api/pull/431", stderr: "", interrupted: false, background_task_id: null } }), () => say("I opened a pull request."));
      return uuid;
    }
    if (/background/i.test(text)) {
      const [shellCall, monitorCall] = [host.id("toolu"), host.id("toolu")];
      const build = ["> ledger-api@2.4.0 test", "> vitest run", "", ...Array.from({ length: 18 }, (_, n) => ` ✓ src/${["invoices", "ledger", "accounts", "payouts", "tax"][n % 5]}/${["list", "create", "keyset", "totals"][n % 4]}.test.ts (${4 + (n % 7)} tests) ${120 + n * 37}ms`), "", " Test Files  18 passed (18)", "      Tests  112 passed (112)", "   Duration  14.82s"];
      const shellInput = { command: "npm test", description: "Run the test suite", run_in_background: true };
      const monitorInput = { command: "tail -f .logs/dev.log | grep --line-buffered -E 'ERROR|WARN'", description: "Watch the dev server for errors" };
      play(
        sid,
        [
          ...called("Bash", shellInput, shellInput.description, { type: "tool_result", tool_call_id: shellCall, text: "Command running in background with ID: b1. Output is being written to: /private/tmp/claude-501/mock/tasks/b1.output", is_error: false }),
          [0, () => background(sid, shellCall, "local_bash", "Run the test suite", 700, (i) => build[i] ?? null)],
          ...called("Monitor", monitorInput, monitorInput.description, { type: "tool_result", tool_call_id: monitorCall, text: "Monitor started.", is_error: false }),
          [0, () => background(sid, monitorCall, "monitor", "Watch the dev server for errors", 1800, (i) => `${new Date().toISOString().slice(11, 19)} ${i % 3 === 2 ? "ERROR" : "WARN "} ${["slow query: invoices.list took 812ms", "retrying webhook delivery (attempt 2)", "TypeError: Cannot read properties of undefined (reading 'cursor')"][i % 3]}`)],
        ],
        () => say("The tests are running in the background, and a monitor is watching the dev server log."),
      );
      return uuid;
    }
    const first = host.id("msg");
    const second = host.id("msg");
    const [toolId, callUuid, resultUuid, taskId] = [host.id("toolu"), host.id("m"), host.id("m"), host.id("task")];
    const steps: [number, () => void][] = [[150, () => emit(sid, { kind: "status", status: "requesting", permission_mode: null, compact_result: null, compact_error: null })]];
    if (/retry/i.test(text)) {
      steps.push([400, () => emit(sid, { kind: "api_retry", attempt: 1, max_retries: 10, retry_delay_ms: 1000, error_status: 529, error: "overloaded" })]);
      steps.push([1000, () => emit(sid, { kind: "api_retry", attempt: 2, max_retries: 10, retry_delay_ms: 2000, error_status: 529, error: "overloaded" })]);
      steps.push([2000, () => {}]);
    }
    if (/limit/i.test(text)) {
      steps.push([100, () => emit(sid, { kind: "rate_limit", status: "allowed_warning", rate_limit_type: "five_hour", resets_at: Math.floor(Date.now() / 1000) + 5400, utilization: 0.86, overage_status: null, is_using_overage: false, raw: {} })]);
    }
    steps.push([200, () => emit(sid, { kind: "thinking_tokens", estimated_tokens: 240, estimated_tokens_delta: 240 })]);
    steps.push(...streamed(sid, first, 0, "thinking", "The request is small. I should read the file, make the one edit, and say what changed. "));
    if (/agent/i.test(text)) {
      const sub = (role: "assistant" | "user", body: string): LiveEvent => ({ kind: "subagent_message", parent_tool_use_id: toolId, agent_id: taskId, subagent_type: "Explore", message: { id: host.id("m"), session_id: sid, role, blocks: [{ type: "text", text: body }], timestamp: host.now() } });
      steps.push(
        [100, () => emit(sid, { kind: "block_start", message_id: first, index: 1, block: "tool_use", tool_use_id: toolId, tool_name: "Agent", parent_tool_use_id: null }, { kind: "block_final", message_id: first, index: 1, uuid: callUuid, parent_tool_use_id: null })],
        [100, () => host.push(sid, { id: callUuid, session_id: sid, role: "assistant", blocks: [{ type: "tool_call", id: toolId, name: "Agent", input_summary: "Find where sessions are listed", input: { description: "Find where sessions are listed", subagent_type: "Explore", prompt: "Find where sessions are listed." } }], timestamp: host.now() })],
        [100, () => emit(sid, { kind: "task_started", task_id: taskId, tool_use_id: toolId, description: "Find where sessions are listed", subagent_type: "Explore", task_type: "local_agent", workflow_name: null, is_backgrounded: false, parent_task_id: null, prompt: "Find where sessions are listed." })],
        [300, () => emit(sid, sub("user", "Find where sessions are listed."), sub("assistant", "Searching the views for the session list."))],
        // The subagent's own background shell: listed under it in the Agents panel, not at the top.
        [100, () => background(sid, host.id("toolu"), "local_bash", "Search the views for SessionRow", 400, (i) => ["app/src/views/SessionsView.tsx:42:function SessionRow(", "app/src/views/SessionsView.tsx:118:  <SessionRow session={s} />", "app/src/views/Home.tsx:77:import { SessionRow } from \"./SessionsView\";"][i] ?? null, taskId)],
        [1200, () => emit(sid, { kind: "task_progress", task_id: taskId, tool_use_id: toolId, description: "Searching app/src/views", subagent_type: "Explore", usage: { total_tokens: 18400, tool_uses: 4, duration_ms: 1500 }, last_tool_name: "Grep", summary: "Found the list in SessionsView; checking how rows are built" })],
        [1200, () => emit(sid, { kind: "tool_progress", tool_use_id: toolId, tool_name: "Agent", elapsed_time_seconds: 3, parent_tool_use_id: null, task_id: taskId, description: null, subagent_type: "Explore", subagent_retry: null })],
        [900, () => emit(sid, { kind: "task_updated", task_id: taskId, patch: { status: "completed", description: null, error: null, is_backgrounded: null, end_time: Date.now() } }, { kind: "task_notification", task_id: taskId, tool_use_id: toolId, status: "completed", task_type: "local_agent", output_file: "", summary: "Sessions are listed in app/src/views/SessionsView.tsx", usage: { total_tokens: 31200, tool_uses: 7, duration_ms: 3600 }, duration_ms: 3600 })],
        [100, () => host.push(sid, { id: resultUuid, session_id: sid, role: "user", blocks: [{ type: "tool_result", tool_call_id: toolId, text: "Sessions are listed in app/src/views/SessionsView.tsx", is_error: false }], timestamp: host.now() })],
      );
    } else {
      steps.push(
        [100, () => emit(sid, { kind: "block_start", message_id: first, index: 1, block: "tool_use", tool_use_id: toolId, tool_name: "Edit", parent_tool_use_id: null }, { kind: "block_final", message_id: first, index: 1, uuid: callUuid, parent_tool_use_id: null })],
        [100, () => host.push(sid, { id: callUuid, session_id: sid, role: "assistant", blocks: [{ type: "tool_call", id: toolId, name: "Edit", input_summary: "app/src/views/session/Transcript.tsx", input: { file_path: "app/src/views/session/Transcript.tsx", old_string: "const dots = <Dots />;", new_string: "const dots = <Activity status={status} />;" } }], timestamp: host.now() })],
        [900, () => emit(sid, { kind: "tool_progress", tool_use_id: toolId, tool_name: "Edit", elapsed_time_seconds: 1, parent_tool_use_id: null, task_id: null, description: null, subagent_type: null, subagent_retry: null })],
        [300, () =>
          host.push(sid, {
            id: resultUuid, session_id: sid, role: "user", timestamp: host.now(),
            blocks: [{ type: "tool_result", tool_call_id: toolId, text: "The file app/src/views/session/Transcript.tsx has been updated successfully.", is_error: false, detail: { kind: "file_change", file_path: "app/src/views/session/Transcript.tsx", created: false, old_string: "const dots = <Dots />;", new_string: "const dots = <Activity status={status} />;", content: null, hunks: [{ old_start: 220, old_lines: 3, new_start: 220, new_lines: 3, lines: ["   const working = session.state === \"working\";", "-  const dots = <Dots />;", "+  const dots = <Activity status={status} />;", "   return ("] }] } }],
          })],
      );
      checklist = checklist.map((t) => (t.id === "2" ? { ...t, status: "completed" } : t.id === "3" ? { ...t, status: "in_progress" } : t));
    }
    steps.push([100, () => emit(sid, { kind: "stream_end", message_id: first, stop_reason: "tool_use", output_tokens: 180, parent_tool_use_id: null })]);
    steps.push([300, () => emit(sid, { kind: "status", status: "requesting", permission_mode: null, compact_result: null, compact_error: null })]);
    steps.push(...streamed(sid, second, 0, "text", "Mock reply: the browser preview has no agent behind it. This text arrives in pieces the way a real answer streams, and is then replaced by the stored message with the same id. "));
    steps.push([50, () => emit(sid, { kind: "stream_end", message_id: second, stop_reason: "end_turn", output_tokens: 64, parent_tool_use_id: null })]);
    play(sid, steps, () => finish(sid));
    return uuid;
  }

  return {
    interrupt: (sid) => {
      turn.set(sid, (turn.get(sid) ?? 0) + 1);
      if (!busy.delete(sid)) return;
      emit(sid, { kind: "turn_result", ok: false, subtype: "error_during_execution", terminal_reason: "aborted_streaming", api_error_status: null, stop_reason: null, errors: [], permission_denials: [], num_turns: 1, duration_ms: 900, duration_api_ms: 800, total_cost_usd: 0.01, model_usage: {}, fast_mode_state: "off", local_command: null });
      if (queueOf(sid).length > 0) emit(sid, { kind: "queue_changed", items: publicQueue(sid), held: true });
    },
    sessionSend: async (sid, text, attachments) => {
      const shown = attachments?.length ? `${text}\n[${attachments.length} attachment${attachments.length > 1 ? "s" : ""}]` : text;
      history.unshift({ cwd: host.cwdOf(sid), text, session_id: sid, created_at: host.now() });
      if (busy.has(sid)) {
        const queued = { id: host.id("q"), text, attachments: attachments?.length ?? 0, queued_at: host.now(), run: shown };
        queueOf(sid).push(queued);
        emitQueue(sid);
        return { queued: true, queue_id: queued.id, uuid: null } satisfies SendOutcome;
      }
      return { queued: false, queue_id: null, uuid: start(sid, shown) } satisfies SendOutcome;
    },
    sessionLiveFollow: (sid, onEvents) => {
      const set = followers.get(sid) ?? new Set();
      followers.set(sid, set);
      set.add(onEvents);
      return () => void set.delete(onEvents);
    },
    sessionLiveState: async (sid) => ({ live: true, busy: busy.has(sid), streaming: [], queue: publicQueue(sid), queue_held: false, tasks: [], permission_mode: "default" }),
    sessionQueue: async (sid) => publicQueue(sid),
    sessionQueueRemove: async (sid, queueId) => {
      const at = queueOf(sid).findIndex((q) => q.id === queueId);
      if (at < 0) return false;
      queueOf(sid).splice(at, 1);
      emitQueue(sid);
      return true;
    },
    sessionQueueSendNow: async (sid, queueId) => {
      const at = queueOf(sid).findIndex((q) => q.id === queueId);
      if (at < 0) return null;
      const next = queueOf(sid).splice(at, 1)[0];
      if (!next) return null;
      emitQueue(sid);
      // The preview has one turn at a time: "now" ends the running one first.
      turn.set(sid, (turn.get(sid) ?? 0) + 1);
      const uuid = start(sid, next.run);
      emit(sid, { kind: "queue_delivered", id: next.id, uuid, text: next.text });
      return uuid;
    },
    sessionCommands: async () => structuredClone(COMMANDS),
    sessionAccount: async () => ({ email: "you@example.com", organization: "Example", subscription_type: "max", token_source: "claude.ai", api_key_source: null, api_provider: "firstParty" }),
    sessionMcpServers: async () => [
      { name: "cockpit", status: "connected", error: null, scope: "user", tools: [{ name: "publish_artifact", description: "Publish an artifact" }, { name: "notify", description: "Notify the user" }], server_info: { name: "cockpit", version: "0.1.0" } },
      { name: "context7", status: "needs-auth", error: null, scope: "user", tools: [], server_info: null },
    ],
    sessionPlanUsage: async () => ({ five_hour: { utilization: 0.62, resets_at: Math.floor(Date.now() / 1000) + 5400 }, seven_day: { utilization: 0.31, resets_at: Math.floor(Date.now() / 1000) + 400000 } }),
    sessionStopTask: async (_sid, taskId) => (shells.has(taskId) ? endShell(taskId, "stopped", "Stopped") : true),
    sessionTaskOutput: async (_sid, taskId) => {
      const t = shells.get(taskId);
      return { text: t?.text ?? "", truncated: false, done: !t || t.done };
    },
    sessionBackgroundTask: async () => true,
    sessionCompact: async (sid, instructions) => {
      const text = instructions?.trim() ? `/compact ${instructions.trim()}` : "/compact";
      if (busy.has(sid)) {
        const queued = { id: host.id("q"), text, attachments: 0, queued_at: host.now(), run: text };
        queueOf(sid).push(queued);
        emitQueue(sid);
        return { queued: true, queue_id: queued.id, uuid: null };
      }
      return { queued: false, queue_id: null, uuid: start(sid, text) };
    },
    sessionChecklist: async () => structuredClone(checklist),
    sessionSubagentMessages: async (sid, toolUseId) => {
      const at = (n: number) => new Date(Date.now() - (60 - n) * 1000).toISOString();
      const grep = `${toolUseId}-grep`;
      return [
        { id: host.id("m"), session_id: sid, role: "user", blocks: [{ type: "text", text: "Find where sessions are listed." }], timestamp: at(0) },
        { id: host.id("m"), session_id: sid, role: "assistant", blocks: [{ type: "text", text: "Searching the views for the session list." }, { type: "tool_call", id: grep, name: "Grep", input_summary: "SessionRow", input: { pattern: "SessionRow", path: "app/src/views" } }], timestamp: at(2) },
        { id: host.id("m"), session_id: sid, role: "user", blocks: [{ type: "tool_result", tool_call_id: grep, text: "app/src/views/SessionsView.tsx:42:function SessionRow(", is_error: false }], timestamp: at(3) },
        { id: host.id("m"), session_id: sid, role: "assistant", blocks: [{ type: "text", text: "Sessions are listed in app/src/views/SessionsView.tsx; each row is built by SessionRow." }], timestamp: at(5) },
      ];
    },
    sessionCheckpoints: async (sid) => {
      let before: string | null = null;
      const out: Checkpoint[] = [];
      for (const m of host.transcript(sid)) {
        const text = m.role === "user" ? m.blocks.find((b) => b.type === "text") : undefined;
        if (text && text.type === "text" && m.id) out.push({ message_id: m.id, prompt: text.text.slice(0, 200), timestamp: m.timestamp, files: true, resume_at: before });
        before = m.id ?? before;
      }
      return out;
    },
    sessionRewindPreview: async () => ({ can_rewind: true, error: null, files_changed: ["app/src/views/session/Transcript.tsx"], insertions: 1, deletions: 1 }),
    sessionRewind: async (sid, messageId, options) => {
      const all = host.transcript(sid);
      const at = all.findIndex((m) => m.id === messageId);
      if (at < 0) throw new Error(`${messageId} is not a prompt of session ${sid}`);
      if (options.conversation && at === 0) throw new Error("the conversation cannot be rewound past its first prompt: start a new session instead");
      const first = all[at]?.blocks[0];
      // As in the app: the transcript is shorter from here on, and the view follows it again to see that.
      if (options.conversation) all.splice(at);
      return { files: options.files ? { can_rewind: true, error: null, files_changed: ["app/src/views/session/Transcript.tsx"], insertions: 1, deletions: 1 } : null, conversation: options.conversation, prompt: first?.type === "text" ? first.text : "" };
    },
    sessionChanges: async (sid) => {
      // The preview has no folder: the changes are what the transcript's edits say.
      const files = new Map<string, FileChange>();
      for (const m of host.transcript(sid))
        for (const b of m.blocks)
          if (b.type === "tool_result" && b.detail?.kind === "file_change" && !b.is_error) {
            const f = files.get(b.detail.file_path) ?? { path: b.detail.file_path, status: b.detail.created ? ("added" as const) : ("modified" as const), insertions: 0, deletions: 0, binary: false, hunks: [] };
            f.hunks.push(...b.detail.hunks);
            f.insertions += b.detail.hunks.flatMap((h) => h.lines).filter((l) => l.startsWith("+")).length;
            f.deletions += b.detail.hunks.flatMap((h) => h.lines).filter((l) => l.startsWith("-")).length;
            files.set(f.path, f);
          }
      const list = [...files.values()];
      return { is_repo: true, branch: "feat/keyset-invoices", base: "main", insertions: list.reduce((n, f) => n + f.insertions, 0), deletions: list.reduce((n, f) => n + f.deletions, 0), files: list };
    },
    fileSuggest: async (_cwd, query, limit = 30) => {
      const q = query.toLowerCase();
      return FILES.filter((p) => p.toLowerCase().includes(q)).slice(0, limit).map((path) => ({ path, is_dir: path.endsWith("/") }));
    },
    promptHistory: async (cwd, query, limit = 100) =>
      history.filter((h) => (h.cwd ?? "") === cwd || h.cwd === null).filter((h) => !query || h.text.toLowerCase().includes(query.toLowerCase())).slice(0, limit).map(({ text, session_id, created_at }) => ({ text, session_id, created_at })),
  };
}
