-- The main thread's foreground tool call running now (JSON RunningCall, `cockpit_core::lifecycle`); NULL when none
-- has run long enough to be reported, or the turn ended.
ALTER TABLE sessions ADD COLUMN running_call TEXT;
