// Partial-message handling for the sidecar: turns the SDK's `stream_event` messages (raw Anthropic
// stream events, sent when `includePartialMessages` is on) into a few coalesced `live` events.
//
//   block_start  a content block opened (text | thinking | tool_use, with the tool's id and name)
//   delta        text or thinking written since the last flush, at most one per block per FLUSH_MS
//   block_final  the SDK delivered the finished block as an `assistant` message; `uuid` is that
//                message's uuid, which is also the uuid of its record in the transcript file
//   stream_end   the response ended (stop reason, output tokens)
//
// Payload keys are snake_case: the Rust side decodes them straight into `LiveEvent`.
//
// Each response is also timed, from `message_start` to `message_stop`, for the model's measured
// speed (`takeGenerated`, see measure.ts).
import type { Generated } from "./measure.ts";

type Json = Record<string, unknown>;

export interface StreamBlock {
  message_id: string;
  index: number;
  block: "text" | "thinking";
  text: string;
  parent_tool_use_id: string | null;
}

interface Response {
  messageId: string;
  /** The block the stream is writing now. */
  index: number;
  stopReason: string | null;
  outputTokens: number | null;
  model: string | null;
  /** When its `message_start` arrived (ms). */
  startedAt: number;
}

export class StreamState {
  /** The response being streamed per thread: `""` is the main thread, else the subagent's tool call id. */
  private responses = new Map<string, Response>();
  /** Text not sent yet, by `${messageId}:${index}`. */
  private pending = new Map<string, StreamBlock>();
  /** Everything streamed of blocks that are not final yet, for a view that opens in the middle of a turn. */
  private open = new Map<string, StreamBlock>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** Responses finished since the last `takeGenerated`, timed. */
  private generated: Generated[] = [];
  private emit: (event: Json) => void;
  private flushMs: number;
  private now: () => number;

  constructor(emit: (event: Json) => void, flushMs: number, now: () => number = Date.now) {
    this.emit = emit;
    this.flushMs = flushMs;
    this.now = now;
  }

  /** One raw stream event of the thread `parent` (`null`: the main thread). */
  onEvent(event: Json, parent: string | null): void {
    const thread = parent ?? "";
    const index = typeof event.index === "number" ? event.index : 0;
    switch (event.type) {
      case "message_start": {
        const message = (event.message ?? {}) as Json;
        const model = typeof message.model === "string" ? message.model : null;
        this.responses.set(thread, { messageId: String(message.id ?? ""), index: 0, stopReason: null, outputTokens: null, model, startedAt: this.now() });
        return;
      }
      case "content_block_start": {
        const response = this.responses.get(thread);
        if (!response) return;
        response.index = index;
        const block = (event.content_block ?? {}) as Json;
        const kind = block.type === "text" || block.type === "thinking" ? block.type : block.type === "tool_use" || block.type === "server_tool_use" || block.type === "mcp_tool_use" ? "tool_use" : null;
        if (!kind) return;
        this.flush();
        this.emit({
          kind: "block_start",
          message_id: response.messageId,
          index,
          block: kind,
          tool_use_id: kind === "tool_use" ? (block.id ?? null) : null,
          tool_name: kind === "tool_use" ? (block.name ?? null) : null,
          parent_tool_use_id: parent,
        });
        return;
      }
      case "content_block_delta": {
        const response = this.responses.get(thread);
        const delta = (event.delta ?? {}) as Json;
        const kind = delta.type === "text_delta" ? "text" : delta.type === "thinking_delta" ? "thinking" : null;
        const text = kind === "text" ? delta.text : delta.thinking;
        // Tool input (`input_json_delta`) and signatures are not streamed: the finished call follows at once.
        if (!response || !kind || typeof text !== "string" || text.length === 0) return;
        const key = `${response.messageId}:${index}`;
        const block = { message_id: response.messageId, index, block: kind, parent_tool_use_id: parent } as const;
        const waiting = this.pending.get(key);
        if (waiting) waiting.text += text;
        else this.pending.set(key, { ...block, text });
        const whole = this.open.get(key);
        if (whole) whole.text += text;
        else this.open.set(key, { ...block, text });
        this.timer ??= setTimeout(() => this.flush(), this.flushMs);
        return;
      }
      case "message_delta": {
        const response = this.responses.get(thread);
        if (!response) return;
        const delta = (event.delta ?? {}) as Json;
        const usage = (event.usage ?? {}) as Json;
        if (typeof delta.stop_reason === "string") response.stopReason = delta.stop_reason;
        if (typeof usage.output_tokens === "number") response.outputTokens = usage.output_tokens;
        return;
      }
      case "message_stop": {
        const response = this.responses.get(thread);
        if (!response) return;
        this.flush();
        this.responses.delete(thread);
        if (response.model && response.outputTokens !== null) this.generated.push({ model: response.model, outputTokens: response.outputTokens, ms: this.now() - response.startedAt });
        this.emit({ kind: "stream_end", message_id: response.messageId, stop_reason: response.stopReason, output_tokens: response.outputTokens, parent_tool_use_id: parent });
        return;
      }
      default:
        return; // content_block_stop, ping
    }
  }

  /**
   * The SDK delivered a finished block of `messageId` as an `assistant` message with this uuid.
   * Everything streamed for the block goes out first, so a `block_final` is never overtaken by its text.
   */
  onFinalBlock(messageId: string, uuid: string | null, parent: string | null): void {
    const response = this.responses.get(parent ?? "");
    // Not streamed (a synthetic message, or partial messages are off): nothing to reconcile.
    if (!response || response.messageId !== messageId) return;
    this.flush();
    this.open.delete(`${messageId}:${response.index}`);
    this.emit({ kind: "block_final", message_id: messageId, index: response.index, uuid, parent_tool_use_id: parent });
  }

  flush(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    for (const block of this.pending.values()) this.emit({ kind: "delta", ...block });
    this.pending.clear();
  }

  /** The turn ended or was interrupted: nothing streamed is provisional any more. */
  reset(): void {
    this.flush();
    this.responses.clear();
    this.open.clear();
  }

  /** The responses timed since the last call (the turn's), and forgets them. */
  takeGenerated(): Generated[] {
    const taken = this.generated;
    this.generated = [];
    return taken;
  }

  /** The unfinished blocks with all their text so far. */
  snapshot(): StreamBlock[] {
    return [...this.open.values()].map((block) => ({ ...block }));
  }
}
