#!/bin/bash
# Bumps the version everywhere it lives, writes the CHANGELOG section, commits "Release vX.Y.Z" and
# creates the local annotated tag vX.Y.Z. Pushing the tag (`git push origin HEAD:main vX.Y.Z`) starts the
# release build (.github/workflows/release.yml).
#
#   scripts/version.sh [--skip-ci-check] patch | minor | major | X.Y.Z
#
# Refuses to tag unless the latest ci.yml run on origin/main is a completed success for origin/main's head commit:
# a release built from a red main fails the same checks again. `--skip-ci-check` releases anyway.
#
# The version lives in Cargo.toml ([workspace.package], inherited by every crate, the `cockpit` CLI and
# the app; tauri.conf.json has none, so Tauri reads it from there) and in the two package.json files.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

skip_ci=""
if [ "${1:-}" = "--skip-ci-check" ]; then skip_ci=1; shift; fi
[ $# -eq 1 ] || { echo "usage: scripts/version.sh [--skip-ci-check] patch|minor|major|X.Y.Z" >&2; exit 2; }
[ -z "$(git status --porcelain)" ] || { echo "version.sh: commit or stash your changes first" >&2; exit 1; }
# Every tool the script runs, checked before any file is edited: a missing cargo used to leave a
# half-bumped tree (versions edited, Cargo.lock not).
tools="git sed cargo"; [ -n "$skip_ci" ] || tools="$tools ${GH:-gh}"
for tool in $tools; do
  command -v "$tool" >/dev/null || { echo "version.sh: $tool is not on PATH (see CLAUDE.md for the PATH setup)" >&2; exit 1; }
done
# The release commit must land on main as a fast-forward: refuse if HEAD is behind or has diverged from origin/main,
# otherwise the push is rejected after the commit and tag already exist (or the tag ships commits main never gets).
git fetch -q origin main
if ! git merge-base --is-ancestor origin/main HEAD; then
  if git merge-base --is-ancestor HEAD origin/main; then why="HEAD is behind origin/main"; else why="HEAD has diverged from origin/main"; fi
  echo "version.sh: $why; rebase onto origin/main first so the release fast-forwards main" >&2
  exit 1
fi

# CI gate: `gh` is $GH when set (the test stubs it).
if [ -z "$skip_ci" ]; then
  main_sha="$(git rev-parse origin/main)"
  run="$("${GH:-gh}" run list --branch main --workflow ci.yml --limit 1 --json status,conclusion,headSha,url --jq '.[0] | "\(.status) \(.conclusion) \(.headSha) \(.url)"')" \
    || { echo "version.sh: could not read the CI runs with gh (signed in? or pass --skip-ci-check)" >&2; exit 1; }
  read -r ci_status ci_conclusion ci_sha ci_url <<<"$run"
  if [ -z "${ci_status:-}" ] || [ "$ci_status" = null ]; then
    echo "version.sh: no ci.yml run found on main; wait for CI or pass --skip-ci-check" >&2; exit 1
  fi
  if [ "$ci_status" != completed ] || [ "$ci_conclusion" != success ] || [ "$ci_sha" != "$main_sha" ]; then
    echo "version.sh: CI on main is not green for origin/main (${main_sha:0:7}): latest run is $ci_status/$ci_conclusion on ${ci_sha:0:7} $ci_url" >&2
    echo "version.sh: fix main first, or pass --skip-ci-check to release anyway" >&2
    exit 1
  fi
fi

current="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
IFS=. read -r major minor patch <<<"${current%%-*}"
case "$1" in
  major) next="$((major + 1)).0.0" ;;
  minor) next="$major.$((minor + 1)).0" ;;
  patch) next="$major.$minor.$((patch + 1))" ;;
  [0-9]*.[0-9]*.[0-9]*) next="$1" ;;
  *) echo "version.sh: '$1' is not patch, minor, major or X.Y.Z" >&2; exit 2 ;;
esac
git rev-parse -q --verify "refs/tags/v$next" >/dev/null && { echo "version.sh: tag v$next exists" >&2; exit 1; }
echo "$current -> $next"
# The tree was clean above, so any exit before the release commit puts every edited file back.
committed=""
trap '[ -n "$committed" ] || { echo "version.sh: failed; restoring the tree" >&2; git checkout -q -- .; }' EXIT

# Cargo: the workspace version, and the path dependencies that pin it (`version = "X.Y.Z", path = ...`).
sed -i '' "/^\[workspace.package\]/,/^\[/s/^version = \".*\"/version = \"$next\"/" Cargo.toml
grep -rl --include=Cargo.toml "version = \"$current\", path = " crates app/src-tauri 2>/dev/null | while read -r f; do
  sed -i '' "s/version = \"$current\", path = /version = \"$next\", path = /g" "$f"
done
for f in app/package.json sidecar/claude/package.json; do
  sed -i '' "1,/\"version\": \"[^\"]*\"/s/\"version\": \"[^\"]*\"/\"version\": \"$next\"/" "$f"
done
cargo update --workspace --offline -q 2>/dev/null || cargo update --workspace -q

# CHANGELOG: the commits since the last tag, grouped by their conventional prefix when they have one. Commit
# titles here are prose without a prefix (CLAUDE.md), so most land under "Changes".
last="$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)"
range="${last:+$last..}HEAD"
section="$(mktemp)"
{
  echo "## $next ($(date +%Y-%m-%d))"
  echo
  for group in "feat:Added" "fix:Fixed" "perf:Faster" "refactor:Changed" "docs:Docs"; do
    prefix="${group%%:*}"
    lines="$(git log --no-merges --format=%s "$range" | grep -E "^$prefix(\([^)]*\))?!?: " | sed -E "s/^$prefix(\([^)]*\))?!?: /- /" || true)"
    [ -n "$lines" ] && printf '### %s\n\n%s\n\n' "${group#*:}" "$lines"
  done
  other="$(git log --no-merges --format=%s "$range" | grep -vE '^(feat|fix|perf|refactor|docs|chore|ci|test|build|style)(\([^)]*\))?!?: ' | grep -v '^Release v' | sed 's/^/- /' || true)"
  [ -n "$other" ] && printf '### Changes\n\n%s\n\n' "$other"
} >"$section"
if [ -f CHANGELOG.md ]; then
  { sed -n '1,/^## /{/^## /!p;}' CHANGELOG.md; cat "$section"; sed -n '/^## /,$p' CHANGELOG.md; } >CHANGELOG.md.new
else
  { printf '# Changelog\n\n'; cat "$section"; } >CHANGELOG.md.new
fi
mv CHANGELOG.md.new CHANGELOG.md
rm -f "$section"

git add Cargo.toml Cargo.lock crates app/src-tauri/Cargo.toml app/package.json sidecar/claude/package.json CHANGELOG.md
git commit -q -m "Release v$next"
committed=1
git tag -a "v$next" -m "Release v$next"
echo "Committed and tagged v$next (local only)."
echo "To reword the notes first: edit CHANGELOG.md, git commit --amend -a --no-edit, git tag -fa v$next -m \"Release v$next\""
echo "Then: git push origin HEAD:main v$next"
