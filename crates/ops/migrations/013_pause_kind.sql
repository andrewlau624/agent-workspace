-- Why an automation paused itself, as a kind: only a pause caused by the failure streak is re-counted from the run
-- history (`reevaluate_pauses`); a pause caused by a connector's checks failing is not.
ALTER TABLE workflow_state ADD COLUMN pause_kind TEXT;  -- PauseKind; NULL while not paused
UPDATE workflow_state SET pause_kind = CASE WHEN paused_reason LIKE '% checks in a row' THEN 'connector_checks' ELSE 'failure_streak' END WHERE paused_reason IS NOT NULL;
