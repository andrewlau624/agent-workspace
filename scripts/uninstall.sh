#!/bin/bash
# Removes what scripts/install.sh added. Leaves ~/.cockpit (your data) in place.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HOME/.local/bin/cockpit"
python3 - "$BIN" <<'PY'
import json, os, sys
path = os.path.expanduser("~/.claude/settings.json")
settings = json.load(open(path))
command = sys.argv[1] + " hook"
hooks = settings.get("hooks", {})
for event in list(hooks):
    hooks[event] = [g for g in hooks[event] if not any(h.get("command") == command for h in g.get("hooks", []))]
    if not hooks[event]:
        del hooks[event]
json.dump(settings, open(path, "w"), indent=2)
PY
for skill in learn explain; do
  target="$HOME/.claude/skills/$skill"
  [ "$(readlink "$target" 2>/dev/null || true)" = "$REPO/skills/$skill" ] && rm "$target"
done
claude mcp remove --scope user cockpit >/dev/null 2>&1 || true
rm -f "$BIN"
echo "Removed hooks, skills, MCP server and binary. Earlier versions of what was replaced are in ~/.cockpit/backup."
