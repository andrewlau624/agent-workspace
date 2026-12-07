# Claude Code parity audit

Audited 2026-12-06. Audit only: no product code was changed and nothing was run against a live session.

- Claude Code: 2.1.337 (`claude --version`), docs at code.claude.com/docs fetched the same day, `claude --help`.
- SDK: `@anthropic-ai/claude-agent-sdk` 0.3.337, `sidecar/claude/node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts` (cited as `d.ts:<line>`) and `sdk-tools.d.ts`.
- App: read from source. Nothing here was confirmed in the running app; items that need one live session to confirm are marked **unverified** and collected in section 8.

File shorthand used in every table:

| Short | File |
|---|---|
| SC | `sidecar/claude/index.ts` |
| AD | `crates/agents/src/claude/adapter.rs` |
| TR | `crates/agents/src/claude/transcript.rs` |
| TY | `crates/agents/src/types.rs` |
| SV | `crates/agents/src/service.rs` |
| IT | `crates/agents/src/inspect/types.rs` |
| T | `app/src/views/session/Transcript.tsx` |
| C | `app/src/views/session/Composer.tsx` |
| MM | `app/src/views/session/ModelMenu.tsx` |
| IN | `app/src/views/session/Inspector.tsx` |
| DR | `app/src/views/session/Draft.tsx` |
| SVW | `app/src/views/SessionView.tsx` |
| AC | `app/src/components/AnswerCard.tsx` |

Status words: **UI** = usable in the app today. **Backend only** = the sidecar or Rust supports it, no UI reaches it. **Dropped** = the SDK delivers it and the app discards it. **Missing** = the SDK supports it, the app never asks. **No SDK API** = not reachable through the public SDK surface.

## 1. Why things keep going missing

Three structural facts explain every gap the owner found, and most of the ones below.

1. **The sidecar forwards 7 of the 40 message types.** `forward()` handles `assistant`, `user` (and its replay form), `result` and three `system` subtypes (`init`, `compact_boundary`, `session_state_changed`); the other 33 end at `default: return; // stream events, status, hook progress...: not needed by the app` (SC:362-363). The `SDKMessage` union is at d.ts:6147.
2. **The transcript the user reads is the JSONL file, not the live stream.** `Transcript` subscribes to `api.transcriptFollow` (T:121), which tails `~/.claude/projects/.../<id>.jsonl` and keeps only `user` and `assistant` records (TR:201-206), minus sidechain and meta records (TR:208). Anything Claude Code shows that is not a finished chat message (streaming text, progress, retries, task state, command output, limits) has no path to the screen.
3. **The sidecar calls 8 of the 30 `Query` methods.** Used: `interrupt`, `setModel`, `setPermissionMode`, `applyFlagSettings` (effort only), `supportedModels`, `getContextUsage`, `mcpServerStatus`, `close`. Never called: `supportedCommands`, `supportedAgents`, `initializationResult`, `accountInfo`, `usage_EXPERIMENTAL...`, `rewindFiles`, `stopTask`, `backgroundTasks`, `reconnectMcpServer`, `toggleMcpServer`, `setMcpServers`, `setMcpPermissionModeOverride`, `setMaxThinkingTokens`, `updateSettings`, `reloadPlugins`, `reloadSkills`, `reloadOutputStyles`, `readFile`, `readMcpResource`, `seedReadState`, `reinitialize`, `streamInput` (d.ts:3253-3697).

Two guards that stop the pattern, to build before any feature (both S):

- **Forward-by-default.** Replace the `default: return` at SC:362 with an `sdk_event` event carrying `{ type, subtype, payload }`, and give `translate()` (AD:151) a catch-all `AgentEvent::Other`. The Inspector gets a quiet "Events" section counting types the UI does not render yet. A new SDK message then shows up as a visible unhandled row instead of vanishing.
- **A coverage test.** One test that parses the `SDKMessage` union (d.ts:6147), the `Query` interface and the `Options` type, and compares them with a checked-in table of `handled | ignored-with-reason`. An SDK upgrade that adds a member fails the test until someone decides. Section 4 is the seed for that table.

## 2. Parity table

Size: S under a day, M one to three days, L more. Priority: P0 daily, P1 weekly, P2 rare.

### 2.1 Reading the conversation

| # | Capability | Claude Code | SDK support | App today | Gap | Proposed UI | Size | Pri |
|---|---|---|---|---|---|---|---|---|
| 1 | Text streams as it is written | Tokens appear live | `Options.includePartialMessages: true` (d.ts:2045) → `stream_event` with `content_block_delta` (d.ts:6318) | Missing. Option not set (SC:247-267); rows appear only when a whole message lands in the JSONL (T:121) | A long answer shows three dots, then everything at once | The last assistant row grows as deltas arrive; replaced by the stored message when it lands (match on `message.id`) | M | P0 |
| 2 | Thinking shown while it happens | Collapsed thinking, Ctrl+O expands; `↓ N tokens` | `thinking_delta` in `stream_event`; `system/thinking_tokens.estimated_tokens` (d.ts:7167); `Options.thinking: { type: 'adaptive', display: 'summarized' }` (d.ts:10996) | Finished thinking blocks are a collapsed row (T:48). Live: dropped. `thinking` option never set, so display follows the CLI default (**unverified** whether that is `omitted` on current models, which would leave the rows empty) | No live thinking; possibly no thinking text at all | Same "Thinking" row, live; set `display: 'summarized'` explicitly | S | P0 |
| 3 | What it is doing right now | Spinner line: verb, elapsed time, output tokens, "compacting", retry countdown | `tool_progress.elapsed_time_seconds` (d.ts:7180), `system/status.status: 'compacting' / 'requesting'` (d.ts:6868-6876), `system/api_retry` (d.ts:4017), `message_delta.usage` in `stream_event` | Dropped (SC:362). UI shows three dots (T:220-225) | A 4-minute Bash call, a compaction and an API retry storm all look the same, and all look like a hang | One quiet status line where the dots are: `Bash · 42s`, `Compacting…`, `Retrying 3/10 in 8s`, `Thinking · 2.1k tokens` | S | P0 |
| 4 | File edits shown as diffs | Coloured diff per Edit/Write | `SDKUserMessage.tool_use_result` holds the tool's structured output (d.ts:7297); the call's `input` has `old_string` / `new_string` | Tool row shows the result text only (T:74). `tool_use_result` is dropped at AD:162 and TR:245-249. A diff renderer exists but only for permission cards (AC:34-49) | Cannot see what changed without opening a terminal | Opened Edit/Write rows reuse the `evidence()` diff from AC | S | P0 |
| 5 | Task checklist | Ctrl+T list, survives compaction | Tool calls `TodoWrite` (sdk-tools.d.ts:1098), `TaskCreate` / `TaskUpdate` / `TaskList` (sdk-tools.d.ts:2802-2868) are in the message stream | Each call is a generic tool row whose summary is one field (TR:274-284) | The plan of record is not visible as a list | A pinned, collapsible checklist above the composer, derived from the latest todo/task calls | S | P0 |
| 6 | Subagents: live progress | Agent panel under the prompt, per-agent tokens and tool count | `system/task_started`, `task_progress` (usage, `last_tool_name`, `summary`), `task_updated`, `task_notification` (d.ts:7001-7160); `Options.agentProgressSummaries` (d.ts:2296) | Dropped (SC:362). Inspector lists finished subagents from the transcript (IN:168-174). Subagent messages are cut at SC:304 | A running Agent call is one silent row for minutes | The Agent tool row shows `description · 12 tools · 48k · 1m20s` and the 30-second summary line | M | P0 |
| 7 | Subagents: read their transcript | Enter on an agent opens its conversation | `getSubagentMessages(sessionId, agentId)` (d.ts:1026), `listSubagents` (d.ts:1283), `Options.forwardSubagentText` (d.ts:2052) | Missing; sidechain records filtered (TR:208) | No way to see why a subagent returned what it did | Opening an Agent row loads its messages nested under it | M | P1 |
| 8 | Background tasks | `/tasks`, Ctrl+B to background, stop one | `system/background_tasks_changed` (d.ts:4150), `q.backgroundTasks(toolUseId?)` (d.ts:3686), `q.stopTask(taskId)` (d.ts:3671), `Options.perTaskStopAffordance` (d.ts:1990), `task_notification.output_file` | Dropped / never called | Background shells and agents are invisible and cannot be stopped; Stop kills them all because `perTaskStopAffordance` is unset (d.ts:1984-1986) | A "Running" list in the side panel: name, age, Stop. "Run in background" on a long tool row | M | P0 |
| 9 | Slash command output | `/context`, `/usage`, `/cost` etc. print a block | `system/local_command_output.content` (d.ts:6085) | Dropped live (SC:362); the stored copy is hidden on purpose (T:44) | Typing `/context` or `/usage` in the app prints nothing | An assistant-style row with the output | S | P0 |
| 10 | Compaction marker and failure | "Summarized conversation" line; error if compaction fails | `compact_boundary` (d.ts:4200); `system/status.compact_result / compact_error` (d.ts:6875) | Inspector lists compactions (IN:101-103); the transcript shows nothing; failures dropped | The conversation silently loses its history | One quiet transcript row "Compacted 182k → 24k"; a failed compaction is an alert row | S | P1 |
| 11 | Hook activity | Hook messages inline (blocked, feedback) | `Options.includeHookEvents` (d.ts:2040) → `hook_started / hook_progress / hook_response` with stdout, stderr, exit code, outcome (d.ts:5995-6040) | Inspector lists hook runs read from the transcript (IN:161-167). Live events not requested. Meta records with hook feedback are filtered (TR:208) | The owner runs 20+ hooks (section 7); a Stop hook that blocks and sends Claude back to work is invisible in the chat | A quiet "Hook" row only when a hook blocks, fails, or injects text | S | P1 |
| 12 | Model refusal and fallback notices | Notice that the model fell back | `system/model_refusal_fallback`, `model_refusal_no_fallback` (d.ts:6244-6293) | Dropped | The answer changes model without a trace | Quiet row "Answered by <fallback model>" | S | P2 |
| 13 | Memory recall | Shows which memories were pulled in | `system/memory_recall.memories[]` (d.ts:6121) | Dropped | Small | Line in Inspector → Loaded | S | P2 |
| 14 | Images in the conversation | Image chips; images in tool results | Content blocks `image` / `document` | Replaced with the text `[image]` (TR:250-251, TR:263) | Screenshots Claude takes or the user sends are not viewable | Thumbnail in the row, click to open | M | P1 |
| 15 | Verbose / transcript mode | Ctrl+O | Not an SDK matter | Tool rows open on click (T:66-77) | None worth porting | Keep rows; add "Open all / Close all" to the session menu | S | P2 |

### 2.2 Writing and sending

| # | Capability | Claude Code | SDK support | App today | Gap | Proposed UI | Size | Pri |
|---|---|---|---|---|---|---|---|---|
| 16 | Slash command and skill menu | `/` opens a filtered list with descriptions and argument hints | `q.supportedCommands()` → `{ name, description, argumentHint, aliases, builtin }` (d.ts:3427, 10616); `system/commands_changed` (d.ts:4191); `init.terminal_slash_commands` to hide terminal-only ones (d.ts:6921) | Typed commands pass through as text and are dispatched by the CLI (SC:483-494; rendering at T:35-42). Names reach Rust (`InitInfo.slash_commands`, TY:78; IT:283) and are never drawn. Descriptions never fetched | The owner cannot see or search their 29 skills plus plugin skills and built-ins; must remember names | `/` at the start of the box opens the app's `Menu` with name, description, hint; Enter inserts. This one control makes every command the SDK supports discoverable | M | P0 |
| 17 | @-mention a file or folder | `@` autocomplete; file is attached | The CLI expands `@path` in prompt text unless `client_composed` is set (d.ts:7347). Suggestions: **No SDK API** (`file_suggestions` exists only as an unexported control type, d.ts:4392; not on `Query`) | Typing `@src/x.ts` by hand should work (**unverified**); no autocomplete | Paths must be typed from memory | `@` opens a fuzzy file list from a Rust-side index of the cwd and added folders (`git ls-files`, fallback walk) | M | P0 |
| 18 | Paste or drop an image, attach a file | Ctrl+V, drag-drop → `[Image #N]` | `SDKUserMessage.message.content` accepts an array of blocks: `{ type: 'image', source: { type: 'base64', media_type, data } }`, `document`, `text` (d.ts:7291) | `userMessage(text)` sends a string only (SC:133-135); `send` requires a string (SC:485); `session_send(text: String)` | No screenshots, no PDFs | Paste/drop adds a chip in the composer row; `send` takes `attachments[]` | M | P0 |
| 19 | Queue messages while it works | Enter queues; shown above the prompt; Up takes one back; Ctrl+Enter sends now | Streaming input accepts messages any time; `SDKUserMessage.priority: 'now' / 'next' / 'later'` and `uuid` (d.ts:7301); `interrupt()` returns `still_queued` (d.ts:5286). Take-back: **No SDK API** (`cancel_async_message` unexported, d.ts:4341) | Send stays enabled during a turn and pushes straight to the CLI (SC:491-492); the UI holds one pending bubble and overwrites it on a second send (T:107, T:178) | A second queued message replaces the first on screen; nothing can be edited or withdrawn | Queued messages as dimmed rows above the composer with Edit / Remove / Send now. Hold them in the sidecar and push at turn end, so take-back needs no SDK call; "Send now" pushes with `priority: 'now'` (**unverified** semantics, the field's doc comment is stripped) | M | P0 |
| 20 | Interrupt | Esc | `q.interrupt()` (d.ts:3267) | UI: Stop button, Esc Esc, ⌘. (C:59-66, T:194, SC:529-534) | Key differs: Claude Code uses single Esc to stop and Esc Esc for rewind | Keep; when rewind lands (row 27) decide which gesture owns Esc Esc | - | - |
| 21 | Prompt history | Up/Down, Ctrl+R search | Not an SDK matter | Missing. Drafts are kept per session in memory (C:6-17) | Cannot recall the previous prompt | Up on an empty box recalls earlier prompts of this session (already in `messages`) | S | P0 |
| 22 | Shell mode | `!cmd` runs, output joins the context | No run-shell API. A user message with `shouldQuery: false` is appended without starting a turn (d.ts:7337) | Missing. A separate Terminals panel exists (SVW:69) | Output of a quick command cannot be handed to Claude | `!` prefix: run in the session cwd from Rust, show the output as a row, push it with `shouldQuery: false` | M | P1 |
| 23 | Prompt suggestions | Ghost text, Tab accepts | `Options.promptSuggestions: true` → `prompt_suggestion.suggestion` after `result` (d.ts:2278, 6470) | Missing | Minor | Placeholder text in the empty composer; Tab or → accepts | S | P1 |
| 24 | Side question | `/btw` answers without touching history | **No SDK API**: only mentioned in comments (d.ts:5754, 6250), no `Query` method | Missing | - | See section 5 | M | P1 |
| 25 | Long paste handling | Collapsed `Pasted text #N` chip | `SDKUserMessage.pasted_content / inline_pastes` (d.ts:7288) | Plain textarea grows without limit (C:49-54) | Cosmetic | Cap the box height and scroll | S | P2 |
| 26 | Newline keys | Shift+Enter, `\`+Enter, Ctrl+J, Option+Enter | - | Shift+Enter (C:104) | None | - | - | - |

### 2.3 Control: modes, permissions, plans, rewind

| # | Capability | Claude Code | SDK support | App today | Gap | Proposed UI | Size | Pri |
|---|---|---|---|---|---|---|---|---|
| 27 | All six permission modes | default, acceptEdits, plan, auto, dontAsk, bypassPermissions; auto is the starting mode in the terminal since 2.1.283 | `PermissionMode` (d.ts:2732); `q.setPermissionMode()` resolves with the mode in effect (d.ts:3279); `ModelInfo.supportsAutoMode` (d.ts:1561); bypass needs `allowDangerouslySkipPermissions` at launch (d.ts:2212) | Backend only for three of them. Types carry all six (TY:17, `app/src/types.ts:84`), the sidecar accepts all (SC:504-511), the menu offers `default`, `accept_edits`, `plan` (MM:8-12). `allowDangerouslySkipPermissions` is set only when a session starts in bypass (SC:261), so switching to bypass later is refused | Auto mode, the terminal default, cannot be chosen | Add "Auto", "Don't ask", "Bypass" to the "Before it acts" section; gate Auto on `supportsAutoMode`; always pass `allowDangerouslySkipPermissions: true` only if the owner's settings allow bypass | S | P0 |
| 28 | Mode always visible, one key to cycle | Label on the prompt bar; Shift+Tab cycles | `system/status.permissionMode` reports changes the CLI makes itself (d.ts:6874); `init.permissionMode` | Mode is inside the model menu (MM:69-74); no key. `status` dropped (SC:362), so a mode change made by plan approval or by Claude leaves the menu stale | You cannot tell at a glance whether it will ask | A quiet chip in the composer row next to the context ring; Shift+Tab cycles; update from `status.permissionMode` | S | P0 |
| 29 | Plan approval | Plan rendered; "Yes, auto mode" / "Yes, accept edits" / "Yes, approve edits manually" / "No, keep planning" + feedback | `canUseTool('ExitPlanMode', input, …)`; answer `{ behavior: 'allow', updatedInput, updatedPermissions: [{ type: 'setMode', mode, destination: 'session' }] }` (d.ts:2757-2912) or `{ behavior: 'deny', message }` | Arrives as a generic permission card: Allow / Deny, input printed as `key: value` text (AC:47-48). No mode choice. The typed input has no `plan` field (sdk-tools.d.ts:844), **unverified** where the plan text arrives | Plans are unreadable and approval cannot pick the next mode | A plan card: the plan as Markdown, three approve buttons, "Keep planning" with a note | M | P0 |
| 30 | Permission prompt: what the rule will be | "Yes, and don't ask again for `npm test *`"; "Yes, and switch to auto mode"; Tab adds a comment | `options.suggestions: PermissionUpdate[]` with the exact rules and destination; `blockedPath`, `decisionReason`, `displayName`, `agentID`, `mcpServer`, `matchedAskRule`, `defaultToNo` (d.ts:246-269) | UI: Allow, Deny, Allow for the session, Always allow, note (AC:195-203, AC:239-250; SC:202-240). Suggestions collapse to a boolean (SC:196); `displayName` and `blockedPath` are sent (SC:192, 195) and dropped at AD:178-187; `agentID` never sent | "Always allow" does not say what it will allow or which file it writes to; a subagent's prompt does not name the subagent | Menu item text from the suggestion: "Always allow `npm test *` in this project"; add "Allow and switch to Auto"; show "asked by <agent>" | S | P0 |
| 31 | See what auto / dontAsk blocked | Notification + `/permissions` → Recently blocked, retry | `system/permission_denied` (d.ts:6360); `result.permission_denials[]` (d.ts:6347); hook `PermissionDenied` can return `retry: true` (d.ts:2716-2726) | Dropped | Once row 27 ships, auto mode will refuse things silently | Quiet "Blocked: <tool> · reason" row with "Allow and retry" | S | P0 (ships with 27) |
| 32 | Rewind code and conversation | Esc Esc or `/rewind`: restore code, conversation, or both, per prompt | `Options.enableFileCheckpointing` (d.ts:1876); `q.rewindFiles(userMessageId, { dryRun })` → `{ canRewind, filesChanged, insertions, deletions }` (d.ts:3569, 3883); conversation: `resume` + `resumeSessionAt` (d.ts:2315) or `forkSession(id, { upToMessageId })` | Missing. Checkpointing never enabled (SC:247-267). The sidecar's `fork` accepts `upToMessageId` (SC:524) but Rust never sends it (AD:383), so "Branch from here" (SVW:74) copies the whole session | No undo for a bad turn | Hover a user message → "Rewind to here": dry-run shows "3 files, +40 −12", then Restore code / Restore conversation / Both | L | P0 |
| 33 | Branch from a chosen message | `/branch`, fork at a point | `forkSession(id, { upToMessageId, title })` (d.ts:919) | Backend only (SC:520-528); menu item is whole-session only | The label says "from here" and is not | Same hover menu as row 32: "Branch from here" passes the message id | S | P1 |
| 34 | Compact now, with instructions | `/compact [focus]` | Send the text `/compact …`; `compact_boundary` follows | Typing it works (**unverified** in the app); no control | Hidden unless you know the command | Item in the context ring's menu: "Compact…" with an optional focus line | S | P0 |
| 35 | Clear / new conversation | `/clear` | `/clear` emits `conversation_reset.new_conversation_id` (d.ts:5906), dropped | "New chat" is a new session (DR:33). Typing `/clear` in a session is **unverified** and may orphan the view, since the app follows one transcript file per session id | Risk of a session that stops updating | Intercept `/clear` in the composer and open a new draft in the same folder | S | P1 |
| 36 | Permission rules | `/permissions`: allow / ask / deny rules, directories | `resolveSettings()` (d.ts:3811) reads merged settings; `q.applyFlagSettings({ permissions })` (d.ts:3370); rule listing on `Query`: **No SDK API** (`ListPermissionRules` unexported, d.ts:5751) | Inspector shows decisions already made (IN:190-199) | Cannot review or remove a rule saved by "Always allow" | Inspector → Permissions lists rules by source file, each with Remove | M | P1 |
| 37 | Add a folder mid-session | `/add-dir` | `additionalDirectories` at open (d.ts:1711); a permission prompt can return `addDirectories` (d.ts:2795) | Set at start and reopen only (SC:264; SV:60-69) | Needs a project resource change | "Add folder…" in the session menu; close and resume with the longer list | S | P1 |
| 38 | MCP elicitation | Form or URL dialog | `Options.onElicitation(request)` → `{ action, content }` (d.ts:1934, 799); without it requests are declined automatically (d.ts:1919-1920) | Missing: callback not provided | MCP servers that ask for input or URL sign-in fail silently | Reuse the question card (`Questions`, AC:92) for form mode; an "Open link" card for URL mode | M | P1 |
| 39 | AskUserQuestion | Options, Other, multi-select, option previews | `canUseTool('AskUserQuestion')`; `toolConfig.askUserQuestion.previewFormat` (d.ts:1887) | UI (AC:92-142; AD:272-300). Option `preview` is not carried (AD:281-285) | Previews of code or mock-ups are lost | Show the preview under the focused option | S | P2 |
| 40 | Refusal fallback dialog | Prompt to retry on another model | `Options.onUserDialog` + `supportedDialogKinds: ['refusal_fallback_prompt']` (d.ts:1948-1970) | Missing; the CLI falls back to its no-dialog behaviour | Rare | Skip until seen | S | P2 |

### 2.4 Model and behaviour

| # | Capability | Claude Code | SDK support | App today | Gap | Proposed UI | Size | Pri |
|---|---|---|---|---|---|---|---|---|
| 41 | Switch model | `/model`, Alt+P | `q.setModel()`, `q.supportedModels()` | UI (MM:54-60; SC:497-503, 393-426) | No shortcut | ⌥P opens the menu | S | P2 |
| 42 | Effort | `/effort low…max` | `Options.effort`; `q.applyFlagSettings({ effortLevel })` | UI for live sessions (MM:61-68; SC:512-517). Not offered before the first message (MM:61 needs `sessionId`); `StartOpts` has no effort field (TY:131-147) though the sidecar accepts one (SC:75) | A new chat cannot start at a chosen effort | Show Effort in the draft menu; add `effort` to `StartOpts` | S | P1 |
| 43 | Thinking on/off | Alt+T | `Options.thinking` (d.ts:11004); `q.applyFlagSettings({ alwaysThinkingEnabled })` (d.ts:10187); `ModelInfo.supportsAdaptiveThinking` | Missing | Docs say it cannot be turned off on current top models; low value | Menu toggle only where the model allows it | S | P2 |
| 44 | Fast mode | `/fast`, Alt+O, `↯` icon | `q.applyFlagSettings({ fastMode })` (d.ts:388, 10231); `fast_mode_state` on `init` and `result` (d.ts:859); `ModelInfo.supportsFastMode` | Missing; state dropped (SC:338-352). `T:23` already expects a `/fast` record | Cannot toggle or see it | "Fast" check item in the model menu when supported | S | P1 |
| 45 | Ultracode / workflows | `/effort ultracode on`, `/workflows` | `q.applyFlagSettings({ ultracode })` (d.ts:3359, 10219); `task_started.workflow_name` | Missing. Owner's settings carry `skipWorkflowUsageWarning`, so workflows are in use | Workflow runs are invisible (covered by rows 6 and 8) | Toggle under Effort; workflow runs in the Running list | S | P1 |
| 46 | Output style | `/output-style` | `initializationResult().available_output_styles` (d.ts:5191); `q.updateSettings('localSettings', { outputStyle })` (d.ts:3385); `init.output_style` | Sidecar keeps it (SC:351); Rust drops it (AD:253-269) | Owner has no custom styles; low value | "Style" section in the model menu if more than one exists | S | P2 |
| 47 | 1M context, model aliases | `opus[1m]`, `opusplan`, `default`, `best` | Whatever `supportedModels()` returns; `fallbackModel` (d.ts:1865) | The menu lists `supportedModels()` as is | None if the list includes them (**unverified**) | - | - | - |
| 48 | Auto-compact window | `/autocompact` | `getContextUsage().autoCompactThreshold / isAutoCompactEnabled` (d.ts:4418) | Threshold drives the ring's warning (IN:20) | Cannot change it | Leave | - | P2 |

### 2.5 Seeing the session's state

| # | Capability | Claude Code | SDK support | App today | Gap | Proposed UI | Size | Pri |
|---|---|---|---|---|---|---|---|---|
| 49 | Context breakdown | `/context` | `q.getContextUsage()` | UI: ring + Inspector (IN:26-40, 90-104; SC:315, 436) | Per-item detail (`mcpTools`, `skills.skillFrontmatter`, `messageBreakdown`, `systemPromptSections`) reaches Rust and only category totals are drawn (IN:96-100) | Category lines open to their items | S | P1 |
| 50 | Cost and tokens | `/cost`, `/usage` session block | `result.total_cost_usd`, `usage`, `modelUsage` | UI (IN:106-135). `modelUsage`, `durationApiMs`, `numTurns` are emitted (SC:323-326) and not mapped (AD:208-227) | Lines added/removed and API time missing | Two more lines in Usage | S | P2 |
| 51 | Plan limits | `/usage` bars, "limit reached, resets at…" | `rate_limit_event.rate_limit_info` (status, `resetsAt`, `utilization`, type) (d.ts:6481-6584); `q.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({ skipBehaviors: true })` → 5-hour, 7-day, per-model windows (d.ts:3476, 4771) | Dropped / never called | Hitting the 5-hour limit looks like a failed turn | Inspector → Usage: "5-hour 62% · resets 15:00", "Week 31%". At `allowed_warning` the context ring's neighbour shows a quiet warning; at `rejected` an alert row with the reset time | S | P0 |
| 52 | Errors with a cause | Clear messages for auth, billing, overload, rate limit | `SDKAssistantMessage.error` (d.ts:4134); `auth_status` (d.ts:4136); `result.terminal_reason`, `api_error_status`, `errors[]` (d.ts:6524, 10991); `system/notification`, `system/informational` (d.ts:6301, 6043) | Only `result.errors` joined into one string (SC:331) and shown as "The last turn failed" + Retry (T:227-235) | "Sign in again" and "overloaded, retrying" are indistinguishable | The failed row names the cause and the fix ("Signed out. Run `claude` in a terminal to sign in") | S | P0 |
| 53 | Status: version, account, model, folders | `/status` | `q.accountInfo()` (d.ts:3560), `initializationResult()`, `init.claude_code_version`, `apiKeySource`, `plugin_errors` | Version, tools, agents, slash commands reach Rust (TY:69-80; IT:268-285) and the Inspector draws none of them (IN:137-176). Account never asked. `apiKeySource`, `plugins` path/version, `plugin_errors`, `capabilities` dropped at SC:338-352 | No answer to "which account, which version, did my plugins load" | Inspector → "Session": version, account and plan, key source, cwd, added folders, plugins (errors in red) | S | P1 |
| 54 | MCP servers | `/mcp`: status, reconnect, enable/disable, sign in | `q.mcpServerStatus()`, `q.reconnectMcpServer(name)` (d.ts:3600), `q.toggleMcpServer(name, enabled)` (d.ts:3608). OAuth sign-in: **No SDK API** | Read-only list with status and tool count (IN:154-160; SC:442-444); tool names and `serverInfo` dropped | A failed server cannot be reconnected; `needs-auth` has no next step | Each server line opens to its tools, with Reconnect and Disable; `needs-auth` says where to sign in | S | P1 |
| 55 | Skills | `/skills`, `/skill-doctor` | `init.skills`; `getContextUsage().skills.skillFrontmatter` (name, source, tokens); `q.reloadSkills()` (d.ts:3544) | Names and invocations (IN:146-153) | No token cost per skill, no source, no reload after editing a skill | Skill lines show source and tokens; "Reload" in the group | S | P1 |
| 56 | Memory files | `/memory` opens CLAUDE.md files | `getContextUsage().memoryFiles` | Listed with tokens (IN:139-145) | Not openable | Click opens the file (the app already edits notes) | S | P1 |
| 57 | Hooks configured | `/hooks` | `resolveSettings()`; hook listing on `Query`: **No SDK API** (`GetHooksListing` unexported, d.ts:5751) | Shows hooks that ran (IN:161-167), not what is configured | Cannot see that a hook exists until it fires | Inspector → Hooks lists configured hooks by event from the settings files | S | P2 |
| 58 | Agents available | `/agents`, `@agent` | `q.supportedAgents()` → name, description, model (d.ts:3439); `Options.agent` | Names reach Rust (`agents_available`, IT:276) and are not drawn | Low | Listed in Inspector → Loaded; included in the `@` menu | S | P2 |
| 59 | Custom status line | User script fed JSON | **No SDK API**: the SDK does not run `statusLine` (it is a settings key only, d.ts:8464) | Missing | The owner has one configured (section 7) | Do not run the script; rows 28, 49, 51 show the same facts natively | - | - |
| 60 | Notify when done or waiting | Bell / desktop notification | `result`, `session_state_changed`, `canUseTool` | macOS banner for inbox items a session is blocked on (`app/WIRING.md` "notify" job) | A turn that simply finishes while the app is in the background: **unverified** whether it notifies | Banner on `finished` when the window is not focused | S | P1 |
| 61 | Working-tree diff | `/diff` with per-turn views | App-side git; per-turn file lists from `rewindFiles(…, { dryRun: true })` | Missing in the session view | Review means leaving the app | "Changes" side panel: `git diff` of the session cwd | M | P1 |
| 62 | Session picker, resume, rename, archive | `/resume`, `/rename` | `listSessions`, `renameSession`, `tagSession`, `archiveSession` (d.ts:153-1227, 3709) | UI: sessions list, resume on send, rename, archive. Rename writes the app DB only (`app/src-tauri/src/commands.rs:58`) | A name set in the app does not appear in `claude --resume` | Also call `renameSession()` | S | P2 |
| 63 | Copy / export | `/copy`, `/export` | App-side | Copy per assistant message (T:214) | No whole-conversation export | "Copy conversation" in the session menu | S | P2 |
| 64 | Scheduled prompts | `/loop`, reminders | Cron tools appear as tool calls; runs appear as tasks | Generic tool rows | Low | Covered by the Running list (row 8) | - | P2 |

## 3. P0 in build order

Order is by dependency first, then by how often the gap bites. Items 0 and 1 change the plumbing every later item uses.

**0. Forward-by-default and the coverage test** (section 1). No UI. Do it first so that nothing below is built on a pipe that still drops data.

**1. Live event channel + streaming text and thinking (rows 1, 2).**
- SC `open()`: add `includePartialMessages: true` and `thinking: { type: 'adaptive', display: 'summarized' }`.
- SC `forward()`: on `stream_event` with `parent_tool_use_id === null`, emit `delta` `{ messageId, index, kind: 'text' | 'thinking', text }` from `event.type === 'content_block_delta'` (`delta.type` `text_delta` / `thinking_delta`).
- AD: new `AgentEvent::Delta`. The session view needs a live subscription next to `transcriptFollow`; today only `sessionInspectFollow` carries live events to the page.
- T: a provisional row keyed by `messageId`, removed when the stored message with that id arrives.

**2. Activity line (row 3).** Forward `tool_progress` (`tool_name`, `elapsed_time_seconds`), `system/status` (`status`), `system/api_retry` (`attempt`, `max_retries`, `retry_delay_ms`), `system/thinking_tokens` (`estimated_tokens`). One line replaces the dots at T:220.

**3. Modes complete and visible (rows 27, 28, 31).**
- MM:8-12: add `auto`, `dont_ask`, `bypass_permissions`; hide Auto unless the current `ModelInfo.supportsAutoMode` (carry the field through `models`).
- SC:261: decide `allowDangerouslySkipPermissions` at open, not only when starting in bypass.
- Forward `system/status.permissionMode` and store it the way `set_permission_mode` already stores the answered mode (SC:508-510).
- Chip in the composer row; Shift+Tab cycles `default → acceptEdits → plan → auto`.
- Forward `system/permission_denied` (`tool_name`, `decision_reason`, `message`) and `result.permission_denials`.

**4. Plan approval card (row 29).** In `canUseToolFor` (SC:169) branch on `toolName === 'ExitPlanMode'` the way `AskUserQuestion` is branched at SC:183, emit `plan_proposed` with the full `input`. Reply shape: `{ behavior: 'allow', updatedInput: input, updatedPermissions: [{ type: 'setMode', mode: 'auto' | 'acceptEdits' | 'default', destination: 'session' }] }`; keep planning = `{ behavior: 'deny', message: feedback }`. Extend `Reply::Allow` (TY:243) with an optional `mode`.

**5. Permission prompt detail (row 30).** Send `suggestions` themselves instead of the boolean at SC:196, plus `agentID`; stop dropping `displayName` / `blockedPath` at AD:178-187. Label "Always allow" from `suggestions[].rules[].ruleContent` and `destination`.

**6. Slash menu and command output (rows 16, 9).**
- SC: new `commands` method → `session.query.supportedCommands()`; forward `system/commands_changed`; drop names in `init.terminal_slash_commands`.
- Forward `system/local_command_output.content` as an assistant-style row; remove the blanket hide at T:44 once the live row exists (keep it for setting changes matched by `SETTING`, T:23).
- C: `/` at position 0 opens the menu.

**7. Diffs and the checklist (rows 4, 5).** Pure UI on data already in `Block::ToolCall.input` (TY:108): Edit/Write/NotebookEdit rows render with `evidence()` (AC:34); the latest `TodoWrite` / `TaskCreate` / `TaskUpdate` inputs render as the pinned list.

**8. Limits and errors (rows 51, 52).** Forward `rate_limit_event`, `auth_status`, `SDKAssistantMessage.error`, `result.terminal_reason`, `result.api_error_status`. Add a `usage` sidecar method calling `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({ skipBehaviors: true })` behind the existing `settle()` timeout (SC:374); treat failure as "unavailable", the name says it may change.

**9. Subagents and background tasks (rows 6, 8).** `Options.perTaskStopAffordance: true`, `agentProgressSummaries: true`. Forward `task_started`, `task_progress`, `task_updated`, `task_notification`, `background_tasks_changed`. Sidecar methods `stop_task` → `q.stopTask(taskId)` and `background` → `q.backgroundTasks(toolUseId?)`.

**10. Attachments and @-files (rows 18, 17).** `send` and `start` accept `attachments: [{ mediaType, dataBase64 }]`; `userMessage()` (SC:133) builds a content array. File suggestions come from a Rust index, not the SDK.

**11. Queue (row 19) and prompt history (row 21).** Sidecar-held queue per session, flushed on `result`; `queue_list`, `queue_remove`, `queue_send_now`.

**12. Compact control (row 34).** A menu item that sends `/compact <focus>`.

**13. Rewind (row 32).** `enableFileCheckpointing: true` at open (checkpoints only exist for edits made after this ships). Set `uuid: randomUUID()` on every pushed user message (SC:133) so the id is known before the transcript echoes it. Sidecar `rewind_preview` → `q.rewindFiles(id, { dryRun: true })`, `rewind_files` → `q.rewindFiles(id)`. Conversation rewind: close, then reopen with `resume: sessionId, resumeSessionAt: <uuid of the entry before the chosen prompt>`; offer `forkSession: true` as the non-destructive default. Pass `upToMessageId` through AD:383 while there (row 33).

## 4. SDK data currently thrown away

Everything below reaches the sidecar process today and is discarded. Ordered by value.

**Whole message types dropped at SC:362-363**

| Message | Carries | Value |
|---|---|---|
| `stream_event` (not requested) | Text, thinking and tool-input deltas; time to first token | Streaming. Row 1 |
| `system/status` | `compacting` / `requesting`; **the permission mode after any change**; compaction result and error | Rows 3, 10, 28 |
| `tool_progress` | Tool name, elapsed seconds, subagent retry details | Row 3 |
| `system/api_retry` | Attempt, max, delay, HTTP status, error class | Row 3 |
| `rate_limit_event` | Allowed / warning / rejected, reset time, utilization, which window, overage state | Row 51 |
| `system/task_started`, `task_progress`, `task_updated`, `task_notification`, `background_tasks_changed` | Every subagent, background shell and workflow: description, tokens, tool count, duration, summary, final status, output file | Rows 6, 8 |
| `system/local_command_output` | The printed output of slash commands | Row 9 |
| `system/permission_denied` | Tool, reason, message for auto / dontAsk denials | Row 31 |
| `system/commands_changed` | The refreshed command and skill list | Row 16 |
| `auth_status` | Signing in / signed out, error | Row 52 |
| `system/notification`, `system/informational` | The CLI's own notices with priority and level | Row 52 |
| `system/hook_started / hook_progress / hook_response` (not requested) | Hook name, event, stdout, stderr, exit code, outcome | Row 11 |
| `prompt_suggestion` (not requested) | Predicted next prompt | Row 23 |
| `system/thinking_tokens` | Live thinking token estimate | Row 2 |
| `system/model_refusal_fallback`, `model_refusal_no_fallback` | Original and fallback model, refusal category | Row 12 |
| `conversation_reset` | New conversation id after `/clear` | Row 35 |
| `system/memory_recall` | Memory files pulled into the turn | Row 13 |
| `system/session_writes_lost` | Disk full: transcript no longer being saved | Should be an alert; the app reads that transcript |
| `tool_use_summary` | One-line summary of a group of tool calls | Could title collapsed runs |
| `system/plugin_install`, `elicitation_complete`, `files_persisted`, `control_request_progress`, `worker_shutting_down`, `mirror_error` | Housekeeping | Ignore, on record |

**Fields dropped from messages that are handled**

| Where | Dropped | Value |
|---|---|---|
| Subagent `assistant` / `user` messages, SC:304 | Everything but usage | Row 7 |
| `user.tool_use_result`, AD:162 and TR:245-249 | Structured tool output (patches, stdout/stderr split, agent totals) | Row 4 |
| `image` / `document` blocks, TR:250-251, 263 | The content | Row 14 |
| `result`, SC:308-336 | `modelUsage` (per-model cost and window), `permission_denials`, `stop_reason`, `terminal_reason`, `api_error_status`, `fast_mode_state`, `ttft_ms`, `queued_turn_count` | Rows 31, 44, 50, 52 |
| `usage` event, AD:208-227 | `durationApiMs`, `numTurns` (emitted at SC:325-326, not mapped) | Row 50 |
| `init`, SC:338-352 | `apiKeySource`, `betas`, `plugins[].path / version`, `plugin_errors`, `fast_mode_state`, `capabilities`, `terminal_slash_commands`, `mcp_servers[].source` | Rows 16, 44, 53 |
| `init` → Rust, AD:253-269 | `plugins`, `outputStyle` (the sidecar sends both) | Rows 46, 53 |
| `InitInfo` → UI | `slash_commands`, `tools`, `agents`, `claude_code_version` arrive in `SessionInspection` and are not drawn (IN:137-176) | Rows 16, 53, 58 |
| `assistant`, SC:298-307 | `error`, `context_usage`, `usage_report`, `aborted`, `supersedes` | Row 52 |
| `canUseTool` options, SC:186-197 | `suggestions` content (only a boolean survives), `agentID`, `mcpServer`, `matchedAskRule`, `defaultToNo`; `displayName` and `blockedPath` die at AD:178-187 | Row 30 |
| AskUserQuestion options, AD:281-285 | `preview` | Row 39 |
| `mcpServerStatus()`, SC:442-444 | Tool names and annotations, `serverInfo`, `config` | Row 54 |
| `supportedModels()` → UI | `supportsAutoMode`, `supportsFastMode`, `supportsAdaptiveThinking` (only `supports_effort` is kept, IT:41) | Rows 27, 43, 44 |
| `interrupt()` result, SC:532 | `still_queued` message ids | Row 19 |

## 5. What the SDK cannot do

Evidence is the public `Query` interface (d.ts:3253-3697) and the exported functions. Several of these exist in the CLI's control protocol as unexported types (`declare type`, listed in the union at d.ts:5751) with no `Query` method to send them.

| Capability | What is missing | Workaround |
|---|---|---|
| `/btw` side question | No method; `side_question` appears only in comments (d.ts:5754, 6250) | A second short-lived `query()` with `resume: sessionId, forkSession: true, persistSession: false` and the question as its prompt, shown in an overlay and closed. **Unverified** that this option combination is accepted |
| Take back a message already queued in the CLI | `cancel_async_message` is unexported (d.ts:4341) | Hold the queue in the sidecar (row 19) |
| `@` file suggestions | `file_suggestions` is unexported (d.ts:4392) | App-side file index |
| "Summarize from here" / "Summarize up to here" in rewind | No API at all (no match in d.ts) | Only whole-conversation `/compact <instructions>` |
| Restore conversation in place | No single call; `rewindFiles` restores files only | Truncating resume: `resume` + `resumeSessionAt` (row 32) |
| List permission rules, hooks, effective settings from the live session | `ListPermissionRules`, `GetHooksListing`, `GetSettings` unexported (d.ts:5751) | `resolveSettings()` (d.ts:3811) reads the same files from disk |
| Tail of a background shell's output | `get_task_output` unexported (d.ts:4720) | Read `task_notification.output_file` / the task's file from Rust |
| MCP OAuth sign-in | No method (no match for an authenticate call in d.ts) | Show `needs-auth` and send the user to `claude mcp` in a terminal; URL-mode elicitation covers servers that use it |
| `/login`, `/logout` | Only `auth_status` and `accountInfo()` report state | Tell the user to sign in from a terminal |
| Run a shell command into the context (`!`) | No method | Run it app-side, push the output with `shouldQuery: false` (row 22) |
| Custom status line script | The SDK does not execute `statusLine` | Native indicators (row 59) |
| Voice dictation, vim mode, themes, external editor, transcript viewer keys | Terminal UI features, not in the protocol | See section 6 |

## 6. Deliberately not ported

| Feature | Why not |
|---|---|
| Custom status line script | It prints ANSI text for a terminal row. Its facts (model, context %, cost, limits, mode) are native controls here; running the script would add a second, uglier copy |
| Vim mode, `/keybindings`, readline editing keys, Ctrl+L, Ctrl+Z, Ctrl+S stash | Terminal input editing. The composer is a native text field with the platform's own editing keys |
| `/theme`, `/color`, `/tui`, `/scroll-speed`, `/terminal-setup`, `/focus` | Terminal rendering options; the app has its own design system |
| Ctrl+G external editor | The composer is already a real editor; plans get a card (row 29) |
| Ctrl+O transcript viewer and its navigation keys | The app's transcript is already scrollable, virtualised and expandable per row |
| Voice dictation (`/voice`) | macOS dictation works in any text field |
| `/login`, `/logout`, `/upgrade`, `/usage-credits`, `/privacy-settings`, `/passes`, `/access`, `/install-github-app`, `/install-slack-app`, `/setup-bedrock`, `/setup-vertex`, `/web-setup`, `/remote-env` | Account and one-time setup. No SDK path, done once, belongs in the terminal. The app should only say when sign-in is needed (row 52) |
| `/teleport`, `/desktop`, `/remote-control`, `/mobile`, `/ide`, `/chrome`, `--cloud` | Hand-off to other surfaces. The cockpit is the surface |
| `/background`, `/stop`, `/fork` into a background session, agent view, `claude attach / logs / respawn` | Claude Code's own background-session manager. The app already keeps many sessions alive side by side through the sidecar; two managers would fight over the same sessions |
| Agent teams with tmux / iTerm split panes | Terminal multiplexing. Teammates would surface through the task events (row 6) if used |
| `/plugin` marketplace UI, `/import`, `/config` as a general settings editor, `/statusline`, `/update-config` | Rare, global configuration with a complete terminal UI. The app shows what is loaded (row 53) and offers Reload; editing stays in Claude Code |
| `/doctor`, `/debug`, `/heapdump`, `/feedback`, `/bug`, `/release-notes`, `/help`, `/powerup`, `/insights`, `/stickers`, `/radio`, `/team-onboarding` | Diagnostics and extras. Those that are prompt-type commands still work from the slash menu (row 16) with no extra work |
| `/exit`, Ctrl+C, Ctrl+D | Closing a tab or the app; the sidecar already closes idle sessions (SC:79) |
| `/sandbox`, `/advisor`, `/auto-mode-setup`, `/autocompact` | Rare switches; reachable by typing the command once the slash menu and command output exist. Revisit if the owner asks |
| Session recap, "You should know" notes | The app has its own "Since you were away" and inbox |

Everything else in the built-in command list is either a table row above or a prompt-type command or skill (`/init`, `/code-review`, `/review`, `/security-review`, `/simplify`, `/verify`, `/run`, `/batch`, `/deep-research`, `/loop`, `/plan`, `/goal`, `/recap`, `/schedule`, `/ship`, `/steward`, the design and artifact skills, user and plugin skills, MCP prompts). Those need no port of their own: they run when sent as text, and row 16 makes them discoverable. Which of them a given session actually accepts is exactly `supportedCommands()`; do not hard-code the list.

## 7. The owner's setup, as inputs

Read-only look at `~/.claude` on the audit date.

| What | Found | What the app should do with it |
|---|---|---|
| Hooks | 8 events configured: PreToolUse (3), PostToolUse (3), SessionStart (4), Stop (4), UserPromptSubmit (3), PostToolUseFailure (2), Notification (1), SessionEnd (1). Stop runs `verify.py` and `review.py`; PreToolUse runs `guard.py`; UserPromptSubmit runs `prompt_guard.py` | These can block a tool, block a prompt, or send Claude back to work at Stop. Row 11 is what makes that visible in the chat |
| Status line | A custom command | Not run (section 6); its facts are rows 28, 49, 51 |
| Skills | 29 user skills in `~/.claude/skills`, plus plugin skills | The reason row 16 is P0 |
| Plugins | `enabledPlugins` set; `~/.claude/plugins` populated | Row 53: list them, show `plugin_errors` |
| MCP servers | cockpit, context7, mcp-unframer-co (user scope) | Row 54; row 38 if any of them elicits |
| Settings keys | `model: fable`, `autoMode`, `skipDangerousModePermissionPrompt`, `skipWorkflowUsageWarning`, `switchModelsOnFlag`, no `permissions` rules, no `outputStyle`, no `keybindings.json` | Auto mode and bypass are part of the owner's normal use (row 27); workflows are used (rows 8, 45); output styles are not (row 46 stays P2) |
| Memory | `~/.claude/CLAUDE.md` | Row 56 |
| Custom agents, commands, rules, output styles | None at user level | Rows 46, 58 stay P2 |

## 8. Unverified, to settle with one live session

1. **System prompt.** The sidecar does not pass `systemPrompt` (SC:247-267). The d.ts lists the `claude_code` preset as one choice (d.ts:2558) and does not state the default when the option is omitted. If the default is not the preset, app sessions do not behave like Claude Code at all. Check the Inspector's system-prompt category size against a terminal session's `/context`; if it is small, add `systemPrompt: { type: 'preset', preset: 'claude_code' }`. This outranks every row above if it turns out wrong.
2. **Thinking display default** (row 2): whether thinking text arrives today without `display: 'summarized'`.
3. **`ExitPlanMode` input** (row 29): which field holds the plan text; log one request.
4. **`@path` typed by hand** (row 17) and **`/compact`, `/clear` typed in the app** (rows 34, 35): behaviour in a sidecar session, especially whether `/clear` leaves the view following a dead transcript.
5. **`priority` on user messages** (row 19): exact delivery semantics of `now` / `next` / `later`.
6. **`supportedModels()` contents** (row 47): whether 1M and alias entries are listed.
7. **Notification on a finished turn** (row 60).
8. **The `/btw` workaround** (section 5).
9. From the docs pass: the `#` memory shortcut is absent from current docs (treated as removed); hook output rendering in the terminal and the full `settings.json` key list were not read in detail.
