#!/bin/bash
# Tests the CI gate of scripts/version.sh against a stubbed `gh` in a throwaway clone: scripts/version_test.sh
set -euo pipefail
SRC="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
git init -q -b main "$tmp/origin.git" --bare
git clone -q "$tmp/origin.git" "$tmp/work" 2>/dev/null
cd "$tmp/work"
mkdir scripts && cp "$SRC/scripts/version.sh" scripts/
printf '[workspace.package]\nversion = "0.1.0"\n' >Cargo.toml
git add -A && git commit -qm first && git push -q origin main
sha="$(git rev-parse HEAD)"

# A `gh` that prints one canned `status conclusion sha url` line, as the --jq in version.sh would.
cat >"$tmp/gh" <<EOF
#!/bin/sh
echo "\$STUB_RUN"
EOF
chmod +x "$tmp/gh"
export GH="$tmp/gh"

fails=0
expect() { # <name> <expected exit> <stderr substring> -- args...
  local name="$1" want="$2" needle="$3"; shift 4
  local out code=0
  out="$(scripts/version.sh "$@" 2>&1)" || code=$?
  git checkout -q -- . 2>/dev/null || true
  if [ "$code" = "$want" ] && grep -qF -- "$needle" <<<"$out"; then
    echo "ok   $name"
  else
    echo "FAIL $name (exit $code): $out"; fails=$((fails + 1))
  fi
}

STUB_RUN="completed failure $sha https://ci/1" expect "red CI refuses" 1 "CI on main is not green" -- patch
STUB_RUN="in_progress  $sha https://ci/2" expect "running CI refuses" 1 "CI on main is not green" -- patch
STUB_RUN="completed success deadbeef https://ci/3" expect "green run of an older commit refuses" 1 "CI on main is not green" -- patch
STUB_RUN="null null null null" expect "no run refuses" 1 "no ci.yml run found" -- patch
# Past the gate the script bumps, then fails (the throwaway repo has no Cargo.lock): exit 1, so reaching "0.1.0 -> 0.1.1" is the check.
STUB_RUN="completed success $sha https://ci/4" expect "green CI passes the gate" 1 "0.1.0 -> 0.1.1" -- patch
STUB_RUN="completed failure $sha https://ci/1" expect "--skip-ci-check releases past red CI" 1 "0.1.0 -> 0.1.1" -- --skip-ci-check patch
[ "$fails" = 0 ]
