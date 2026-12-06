---
name: explain
description: Explain a piece of work as a step-by-step artifact in the Agent Cockpit Artifacts tab. Use when a work item starts, when asked to "explain this ticket", "walk me through this change", "how does this work", or "make an explainer", and before a large change so the user can check the plan.
---

# Explain

Write one explainer for the current work item and publish it with the `publish_artifact` tool of
the `cockpit` MCP server. The reader is the person supervising this session. They will read it
later, away from this conversation, to decide whether the work is right, so it has to stand alone.

## 1. Read how they like things explained

If `~/.agent-profile/profile.md` exists, read it and follow its "Explanations" section. It is
written from their own corrections, so where it disagrees with this file, it wins. If the file or
the section is missing, use the defaults in step 4.

## 2. Read the ticket

Find what the work is. Use the first of these that exists:

- The issue or pull request linked to this session: `gh issue view <n> --comments` or
  `gh pr view <n> --comments`. Read the comments too, since decisions are often made there.
- The task the user gave in this session.
- The branch name and recent commits: `git log --oneline -15`, `git diff main...HEAD --stat`.

Write down, in one or two sentences, what is wrong or missing today and what "done" looks like.
If you cannot say that, the ticket is unclear: put the question under "Open decisions" and do not
invent an answer.

## 3. Read the code

Read the code the work touches before you write anything. Search for the entry point (the route,
command, handler or job the ticket is about), then follow the calls until you reach the code that
has to change. Open the files and read the functions. An explainer written from file names is a
guess, and the reader will act on it.

Collect as you go:

- the path the data or request takes, function by function;
- each file that has to change and what changes in it;
- anything that surprised you: a second caller, a cache, a flag, a test that pins the old behaviour.

## 4. Write the artifact

Use these five sections, in this order, with these headings.

```markdown
# <What the work is, in plain words>

## Problem
What is wrong or missing, who notices, and how you can see it. Two to five sentences.
Quote the error or the ticket where that is clearer than a paraphrase.

## Mechanism
How the relevant code works today, as numbered steps, from the trigger to the result.
One step per function or hop. Name the function and file in each step (`login()` in
`src/auth/session.ts:42`). Then say where in those steps the problem happens and why.
Then the fix: what changes, at which step.

## Files touched
| File | Change |
| --- | --- |
| `path/to/file` | What changes and why this file |

List only files that change. Mention a test file when the tests for the change live there.

## Control flow
A Mermaid diagram of the mechanism after the fix. Mark what is new or changed.

## Open decisions
Choices the user has to make, each with the options, what each costs, and the one you
would pick. Write "None" if there are none.
```

Defaults, when the profile does not say otherwise:

- Start from what the reader already knows, and define a term the first time it appears.
- Prefer a concrete example (a real request, a real value) to a general statement.
- Keep it short enough to read in about three minutes. Leave out anything they would not miss.
- Say what you verified by reading or running, and what you are inferring.

For the diagram, use a `flowchart TD` for branching logic or a `sequenceDiagram` when the point is
who calls whom. Keep it under about twelve nodes: a diagram that needs scrolling explains less
than the numbered steps do. Label nodes with what happens, with the function name second. Quote
labels that contain brackets or punctuation, for example `A["validate(token)"]`.

````markdown
```mermaid
flowchart TD
    A["Request: POST /login"] --> B["validate credentials<br/>checkPassword()"]
    B -->|valid| C["create session<br/>createSession()"]
    B -->|invalid| D["401 with reason"]
    C --> E["NEW: rotate refresh token<br/>rotateToken()"]
    E --> F["200 with cookie"]
```
````

## 5. Publish

Call `publish_artifact` with:

- `title`: the work item's name, for example `Fix: session expires on refresh (#42)`. Publishing
  the same title again replaces the earlier version, so reuse the title when you update it.
- `markdown`: the whole artifact.

The tool saves it to `.cockpit/artifacts/<slug>.md` in the project and shows it in the item's
Artifacts tab. Then tell the user in one line that it is published and whether there are open
decisions.

If an open decision blocks the work, ask it with `request_decision` after publishing, with the
same options. Do not start the change until it is answered.

If the `cockpit` tools are not available in this session, write the same Markdown to
`.cockpit/artifacts/<slug>.md` yourself and say that it was not published to the app.

## When the user corrects the explanation

If they say it was too long, too abstract, in the wrong order, or missing something they always
want, fix this artifact, publish it again under the same title, and record the preference with the
`learn` tool (`note`: what they want, in their words; `evidence`: the part they objected to). That
is how the "Explanations" section of their profile improves.
