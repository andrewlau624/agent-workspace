-- Hook targets used to be hookify rule files (`.claude/hookify.*.local.md`) that nothing reads. A Hook target is
-- now a rule in the agentmaxx registry, so a registry rule must not be mistaken for one of those files: the
-- hookify rules stop counting as enforced (a repeat of their rule escalates to a real one) and the hookify
-- proposals that still wait are closed. Applied proposals stay as they were (their undo still uses the branch).
UPDATE learn_rules SET state = 'deleted', body = json_set(body, '$.state', 'deleted')
  WHERE target_kind = 'hook' AND state = 'active' AND target_path LIKE '%/.claude/hookify.%';
UPDATE learn_proposals SET state = 'rejected',
  body = json_set(body, '$.state', 'rejected', '$.error', 'a hookify rule file is read by nothing; the rule registry replaced it')
  WHERE target_kind = 'hook' AND state = 'pending' AND target_path LIKE '%/.claude/hookify.%';
