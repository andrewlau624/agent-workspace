-- Whether a Claude Code profile is offered to Claude Code sessions as a subagent the Agent tool can
-- pick (the SDK's `agents` option). Profiles on other harnesses are reached through spawn_session.
ALTER TABLE agent_profiles ADD COLUMN subagent INTEGER NOT NULL DEFAULT 1;
-- Whether the user ever edited the profile. A starter left as it came takes its newer definition when
-- the starter roster changes (`ProfileService::seed`). Rows from before: edited when they were updated.
ALTER TABLE agent_profiles ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
UPDATE agent_profiles SET edited = (updated_at <> created_at);
