# Changelog

## 0.1.5 (2026-12-08)

### Other

- Every session started in a project is told what the project holds: its pull requests, issues and tickets, links, files, artifacts, worktree and branch (or why it runs in a scratch folder)
- The cockpit `link_to_project` tool: an agent adds the pull requests, tickets and documents it creates or finds to its project
- GitHub sync attaches a pull request on the branch of a worktree a project session works in (child sessions too)
- A worktree that cannot be created, or is removed, leaves no empty folder behind

## 0.1.4 (2026-12-08)

### Other

- Hide pasted API keys from the agent while letting it use them

## 0.1.3 (2026-12-08)

### Other

- Repositories: ask gh for the login when no sync has recorded one

## 0.1.2 (2026-12-08)

The first release with downloads and an update feed: 0.1.0 and 0.1.1 were published without files. It
carries everything listed under 0.1.1.

### Other

- Release workflow: take the release id from the create call; never publish without assets

## 0.1.1 (2026-12-08)

### Other

- Learn: write AGENTS.md lines only in repos the user owns
- Cockpit tools for OpenCode, Run as on spawn cards, task output, verified Background
- Open outside links in the default browser instead of the app window
- Subagents on OpenCode, an Agents panel, background tasks and image attach

## 0.1.0 (2026-12-07)

First release of Agent Workspace: a macOS app for running and supervising Claude Code sessions.

### Added

- Sessions: start, resume in place and follow Claude Code sessions with streaming, plan approval, permission
  answers, model and permission-mode switching, diffs, subagents, images, rewind and a live-session memory cap.
- Projects: sessions, notes, links, worktrees, connected GitHub pull requests and issues and Linear issues,
  a canvas, and Generate actions for names, links and artifacts.
- Home, Work board and search; an inbox for everything that waits for you, answerable from anywhere.
- Agents (profiles), connectors with pause and per-session switches, and child sessions in their own worktrees.
- Automations: a switch-on library of scheduled and triggered workflows with safety and cost guards.
- Learnings and Activity: corrections captured as rules, and a record of what got done.
- The `cockpit` CLI and Claude Code hooks (`scripts/install.sh`); the app keeps an installed CLI up to date.
- Updates: the app checks GitHub releases quietly and installs a new version from Settings › About.
