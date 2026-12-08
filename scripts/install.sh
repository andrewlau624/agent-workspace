#!/bin/bash
# Installs Agent Cockpit into this user's Claude Code setup. Idempotent; backs up what it changes
# to ~/.cockpit/backup. Undo with scripts/uninstall.sh.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HOME/.local/bin/cockpit"
TS="$(date +%Y%m%d-%H%M%S)"
for tool in cargo python3 claude bun; do
  command -v "$tool" >/dev/null || { echo "install.sh: $tool is not on PATH" >&2; exit 1; }
done
mkdir -p "$HOME/.cockpit/backup" "$HOME/.cockpit/workflows" "$HOME/.local/bin"

echo "1/6 build and install the cockpit binary -> $BIN"
(cd "$REPO" && cargo build -q --release -p cockpit)
rm -f "$BIN" && cp "$REPO/target/release/cockpit" "$BIN"   # replace, never overwrite in place: macOS kills a binary whose signed pages changed

echo "2/6 register hooks and keep transcripts for a year (backup: ~/.cockpit/backup/settings.json.$TS)"
cp "$HOME/.claude/settings.json" "$HOME/.cockpit/backup/settings.json.$TS"
python3 - "$BIN" <<'PY'
import json, os, sys
path = os.path.expanduser("~/.claude/settings.json")
settings = json.load(open(path))
command = sys.argv[1] + " hook"
# One entry per event; `cockpit hook` fans out to learn, telemetry, sessions and brag.
events = {"UserPromptSubmit": None, "PreToolUse": "Skill", "PostToolUse": "Skill", "PostToolUseFailure": None,
          "Notification": None, "Stop": None, "SessionStart": None, "SessionEnd": None}
hooks = settings.setdefault("hooks", {})
for event, matcher in events.items():
    groups = hooks.setdefault(event, [])
    if any(h.get("command") == command for g in groups for h in g.get("hooks", [])):
        continue
    group = {"hooks": [{"type": "command", "command": command, "timeout": 5}]}
    if matcher:
        group["matcher"] = matcher
    groups.append(group)
settings.setdefault("cleanupPeriodDays", 365)  # default 30 would delete brag/telemetry history
json.dump(settings, open(path, "w"), indent=2)
PY

echo "3/6 skills: /learn and /explain (an existing learn skill is moved to ~/.cockpit/backup)"
for skill in learn explain; do
  target="$HOME/.claude/skills/$skill"
  if [ -e "$target" ] && [ "$(readlink "$target" 2>/dev/null || true)" != "$REPO/skills/$skill" ]; then
    mv "$target" "$HOME/.cockpit/backup/skills-$skill.$TS"
  fi
  ln -sfn "$REPO/skills/$skill" "$target"
done

echo "4/6 MCP server (request_decision, notify, publish_artifact, learn)"
claude mcp get cockpit >/dev/null 2>&1 || claude mcp add --scope user --transport stdio cockpit -- "$BIN" mcp

echo "5/6 sidecar dependencies"
(cd "$REPO/sidecar/claude" && bun install --silent)

echo "6/6 workflows that only touch local data (brag digest, learn prune); the PR/CI ones stay opt-in"
cp -n "$REPO/workflows/brag-digest.yaml" "$REPO/workflows/learn-prune.yaml" "$HOME/.cockpit/workflows/" || true

echo
echo "Done. New Claude Code sessions pick this up. Opt-in extras:"
echo "  cp $REPO/workflows/{pr-feedback,ci-fix,morning-brief}.yaml ~/.cockpit/workflows/   # agents acting on your PRs"
echo "  claude plugin install hookify@claude-plugins-official"
echo "  claude plugin install claude-md-management@claude-plugins-official"
echo "  After the first approved profile rule: add '@~/.agent-profile/profile.md' to ~/.claude/CLAUDE.md"
