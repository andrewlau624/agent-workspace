---
name: learn
description: Turn the user's corrections into lasting fixes. Use when the user critiques your output or says how they want things done from now on, and for `/learn <note>`, `/learn --review`, `/learn --prune`.
---

# learn

A correction is a bug report. Prose in a prompt is the weakest fix, so go up the ladder as far as the
mistake allows.

## When the user corrects you

1. Fix the thing first.
2. If it is a reusable preference, not a one-off, record it in the user's words:

   ```bash
   cockpit learn add "<what the user said>" --evidence "<the line or code of yours they objected to>"
   ```

   Add `--skill <name>` if you were following a skill. Short corrections are also captured by the
   `UserPromptSubmit` hook: run `cockpit learn queue` before adding a duplicate. Say in one line that it is queued.
3. Pick the highest rung that fits and make the change there:

| Rung | Use when | Change |
|---|---|---|
| architecture, types | the mistake was easy to make because the code allows it | change the code so it cannot happen |
| check | a machine can see the mistake | agent behaviour: `~/.claude/agentmaxx/rules/<id>.json` with fixtures, then `rules.py prove <id>` and `rules.py replay <id>` (read the hits for false positives). A code convention: a rule in the repo's own linter, the offending commit's file as its fixture, and CI running it |
| test | behaviour has a right answer | a test that fails on the mistake |
| prose | judgment only | one general line: the repo's `AGENTS.md` if you own the repo, else the lessons store (`lessons.py add`), the profile, or the skill that was running |

   A rule's `source` names the lesson and session. Delete the lesson's prose once its rule proves.
   State a lesson as a general principle covering the class of work, not the one task, and keep edits to
   skills and the profile general too.

## Exceptions and repeats

An exception to a rule needs a reason and an expiry (`rules.py except <id> --match … --reason … --expires …`);
an expired one stops applying. If a prose rule is broken again, it has failed: `process` escalates it to a check proposal, and an
enforced rule that is broken again gets a proposal to tighten its check.

## `/learn <note>`, `--review`, `--prune`

```bash
cockpit learn add "<note>"        # then: cockpit learn process
cockpit learn applied | proposals | show <id>
cockpit learn eval <id>           # runs rules.py prove; a check proposal can't be approved until it passes
cockpit learn approve <id> | reject <id> | undo <id>
cockpit learn prune               # merge and delete duplicate, conflicting and over-budget rules
```

`process` writes one-rule changes at once (one git commit each in `~/.agent-profile`) and queues bigger
ones (a skill rewritten, a new skill or hook) until the user approves. `cockpit learn rules` lists what is
in force. Never edit `~/.agent-profile/profile.md`, a `SKILL.md` or the lessons store by hand to record a
rule: use these commands.
