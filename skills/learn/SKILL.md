---
name: learn
description: Turn the user's corrections into lasting rules. Use when the user critiques your output or says how they want things done from now on, and for `/learn <note>`, `/learn --review`, `/learn --prune`.
---

# learn

Corrections become rules. A one-rule change (add, edit, merge or delete a rule) is written as soon as
`cockpit learn process` makes it, with one git commit each in the profile repo; a bigger change (a
skill rewritten, merged, split or retired, a new skill, a new hook) waits until the user applies or
dismisses it, in the app's Learnings page or with the commands below. Every applied change can be
undone. Every step is a `cockpit learn` command. Never edit `~/.agent-profile/profile.md`,
`AGENTS.md`, a `SKILL.md`, an automation's workflow file or the lessons store yourself to record a rule: queue it.

The policy is one line in `~/.cockpit/config.toml`: `[learn]` `auto_apply = "delta"` (the default),
`"all"` (nothing waits) or `"none"` (everything waits).
`[learn]` `owners = ["your-github-login"]` lists the accounts whose repos count as yours (default:
`git config github.user`); only those repos, and repos with no remote, get learned lines in `AGENTS.md`.

## The user critiques something ("no, do X", "stop doing Y", "always Z")

1. Fix the thing first.
2. If the critique is a reusable preference (not a one-off fix), queue it in the user's words:

   ```bash
   cockpit learn add "<what the user said>" --evidence "<the line or code of yours they objected to>"
   ```

   Add `--skill <name>` if you were following a skill when it happened.
3. Say in one line that it is queued. Do not distill or apply it in the middle of the task.

Short corrections are also captured automatically by the `UserPromptSubmit` hook, so check
`cockpit learn queue` before adding a duplicate.

## `/learn <note>`

```bash
cockpit learn add "<note>"
cockpit learn process        # one cheap model call per queued item
```

`process` prints each result as `applied` or `waiting`, with the rule, target file, diff and the
quote that triggered it. Tell the user what was applied, in one line each. If the user does not want
one of them:

```bash
cockpit learn undo <id>
```

For each one that waits, show it and ask:

```bash
cockpit learn approve <id>                    # write it
cockpit learn approve <id> --text "<rule>"    # write it with the user's wording (one-line rules)
cockpit learn reject <id>
```

Rejected as one-off or already covered is a normal outcome; report it and stop.

## `/learn --review`

```bash
cockpit learn process            # anything still queued
cockpit learn applied            # what was written, newest first, with the quote behind each
cockpit learn proposals          # what waits
cockpit learn show <id>          # one proposal with its diff
```

Go through what waits with the user one at a time, then `approve` or `reject` each, and `undo` any
applied change they do not want. For the weekly structural pass, also run
`cockpit learn review-structure` (skill rewrites, retire unused skills). Those wait, and
apply onto a git branch; run `cockpit learn eval <id>` before approving and again after, and tell the
user the branch name so they can merge it. `undo` switches back and deletes the branch.

## `/learn --prune`

```bash
cockpit learn prune
```

It merges and deletes duplicate, conflicting, contradicted and over-budget rules (the profile has a
hard budget of 150 lines). They are one-rule changes: applied at once under the default policy, and
undone the same way. A rule that would push the profile over its budget is not written; it waits
with that reason until `prune` has made room.

## Where a rule goes

| Kind | Target |
|---|---|
| code or explanation preference | `~/.agent-profile/profile.md` (one git commit per rule) |
| project convention | the repo's `AGENTS.md` in a repo you own (no remote, or its owner is in `[learn] owners`); in an org's or someone else's repo, your lessons for that repo |
| correction made while a skill was running | that skill's `SKILL.md` |
| how an automation should work, a convention or a "never do X" (no hook), said in a session an automation started | that automation's workflow file: one line in the `## Learned corrections` section at the end of its `prompt: \|` block, checked by the same validation as `cockpit workflow validate` before it is written. A `run:` automation has no prompt and is not a target; code and explanation preferences keep their own target |
| short behavioural rule | the lessons store (`lessons.py add`) |
| repeated procedure of 3+ steps | a new skill (waits) |
| a rule a machine can check (the distiller's ladder level above prose: architecture, types, check, test) | a rule in the agentmaxx registry, `rules/<id>.json` with fixtures (waits: write the file, then `cockpit learn eval <id>` runs its `prove` and approval needs it to pass; approving removes the prose line) |
| a correction that repeats an existing rule | the rule escalates: a prose rule gets that registry proposal at the first repeat, an enforced rule gets a proposal to tighten its check |

`cockpit learn rules` lists the rules in force. `cockpit learn undo <id>` takes a change back: a git
revert of its commit in the profile repo, `rm` in the lessons store, the previous text for any other
file (an automation's workflow file included).

A correction reaches an automation only when it carries the session the automation started: the hook
captures it with the session, and `cockpit learn add --session <id>` does it by hand. A skill linked in
from another checkout (`~/.claude/skills/learn` links into the app's repo) takes one-rule changes through
the link, but a skill rewrite of it waits with the reason and cannot be applied (it would branch that
repo), and it is never retired. Plugin skills are not changed: the plugin cache is replaced on update.
