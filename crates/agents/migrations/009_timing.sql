-- Where a turn's time went (`crate::timing`): the model, the tool calls, the rest. Answers "why was this slow".

CREATE TABLE turn_timings (      -- one finished turn of a hosted session
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL,
  harness TEXT NOT NULL,         -- Harness
  ended_at TEXT NOT NULL,
  duration_ms INTEGER NOT NULL,  -- the whole turn, as the harness reported it
  api_ms INTEGER,                -- waiting on model responses, as the harness reports it (Claude Code: duration_api_ms, which can exceed duration_ms); NULL: not reported
  model_calls INTEGER,           -- model responses in the turn; NULL: not reported
  tool_ms INTEGER NOT NULL,      -- wall time covered by the main thread's tool calls (overlapping calls counted once)
  interrupted INTEGER NOT NULL   -- the user stopped the turn
);
CREATE INDEX turn_timings_ended ON turn_timings (ended_at);
CREATE INDEX turn_timings_session ON turn_timings (session_id);

CREATE TABLE tool_timings (      -- one tool call of a turn, from its tool_use to its tool_result
  id INTEGER PRIMARY KEY,
  turn_id INTEGER NOT NULL REFERENCES turn_timings(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL,
  tool_use_id TEXT NOT NULL,
  tool TEXT NOT NULL,            -- the tool's name as the harness called it
  summary TEXT NOT NULL,         -- one line of its input (the command, the path), `transcript::summarize_input`
  started_at TEXT NOT NULL,
  ms INTEGER NOT NULL,
  subagent INTEGER NOT NULL,     -- called inside a subagent
  background INTEGER NOT NULL,   -- asked to run in the background (its result came back at once)
  is_error INTEGER,              -- NULL: never finished
  finished INTEGER NOT NULL      -- 0: still running when the turn ended (interrupt, failure); ms runs to that end
);
CREATE INDEX tool_timings_turn ON tool_timings (turn_id);
CREATE INDEX tool_timings_tool ON tool_timings (tool);
