---
name: learn
description: Turn the user's corrections into lasting rules. Use when the user critiques your output or says how they want things done from now on, and for `/learn <note>`, `/learn --review`, `/learn --prune`.
---

# learn

Corrections become proposals; the user approves each one before anything is written. Every step is a
`cockpit learn` command. Never edit `~/.agent-profile/profile.md`, `AGENTS.md`, a `SKILL.md` or the
lessons store yourself to record a rule: queue it and let the user approve the diff.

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

`process` prints each proposal: rule, target file, diff, and the quote that triggered it. Show them
to the user and ask which to approve. Then:

```bash
cockpit learn approve <id>                    # write it
cockpit learn approve <id> --text "<rule>"    # write it with the user's wording
cockpit learn reject <id>
```

Rejected as one-off or already covered is a normal outcome; report it and stop.

## `/learn --review`

```bash
cockpit learn apply-answered     # decisions already made in the app inbox
cockpit learn process            # anything still queued
cockpit learn proposals          # what is pending
cockpit learn show <id>          # one proposal with its diff
```

Go through the pending proposals with the user one at a time, then `approve` or `reject` each.
For the weekly structural pass, also run `cockpit learn review-structure` (skill rewrites, rule→hook,
retire unused skills). Those apply onto a git branch; run `cockpit learn eval <id>` before approving
and again after, and tell the user the branch name so they can merge or delete it.

## `/learn --prune`

```bash
cockpit learn prune
```

It proposes merges and deletes for duplicate, conflicting, contradicted and over-budget rules (the
profile has a hard budget of 150 lines). Review them the same way.

## Where an approved rule goes

| Kind | Target |
|---|---|
| code or explanation preference | `~/.agent-profile/profile.md` (one git commit per approval) |
| project convention | the repo's `AGENTS.md` |
| correction made while a skill was running | that skill's `SKILL.md` |
| short behavioural rule | the lessons store (`lessons.py add`) |
| repeated procedure of 3+ steps | a new skill |
| "never do X" that a regex can detect | a hookify rule file in the repo's `.claude/` |

`cockpit learn rules` lists what has been written. To undo a profile rule: `git -C ~/.agent-profile revert <commit>`.
