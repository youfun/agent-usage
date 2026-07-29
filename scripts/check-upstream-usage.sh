#!/usr/bin/env bash
# Diff Grok Build usage-related sources against the pin in upstream.json.
#
# Usage:
#   ./scripts/check-upstream-usage.sh
#   ./scripts/check-upstream-usage.sh --src /path/to/grok-build
#   ./scripts/check-upstream-usage.sh --src /tmp/grok-build --since HEAD~20
#   GROK_BUILD_SRC=~/src/grok-build ./scripts/check-upstream-usage.sh
#
# Exit codes:
#   0  no commits touching tracked paths since pin (or --since)
#   1  commits found (review needed) or usage error
#   2  missing clone / git failure

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PIN_FILE="$ROOT/upstream.json"
SRC="${GROK_BUILD_SRC:-}"
SINCE=""
SHOW_DIFF=0

usage() {
  sed -n '2,12p' "$0" | sed 's/^# \?//'
  exit 2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --src) SRC="$2"; shift 2 ;;
    --since) SINCE="$2"; shift 2 ;;
    --diff) SHOW_DIFF=1; shift ;;
    -h|--help) usage ;;
    *) echo "unknown arg: $1" >&2; usage ;;
  esac
done

if [[ ! -f "$PIN_FILE" ]]; then
  echo "missing $PIN_FILE" >&2
  exit 2
fi

if ! command -v jq >/dev/null 2>&1; then
  echo "jq is required" >&2
  exit 2
fi

PIN_COMMIT="$(jq -r .commit "$PIN_FILE")"
PIN_SHORT="$(jq -r .commitShort "$PIN_FILE")"
REPO="$(jq -r .repo "$PIN_FILE")"
# Bash 3.2 (macOS) has no mapfile — use a portable path list.
PATHS=()
while IFS= read -r line; do
  [[ -n "$line" ]] && PATHS+=("$line")
done < <(jq -r '.paths[]' "$PIN_FILE")

# Default clone locations (dev machines)
if [[ -z "$SRC" ]]; then
  for cand in \
    "${GROK_BUILD_SRC:-}" \
    /private/tmp/grok-build \
    /tmp/grok-build \
    "$HOME/dev-code/selftool/grok-build" \
    "$HOME/dev-code/grok-build" \
    "$ROOT/../grok-build"
  do
    [[ -z "$cand" ]] && continue
    if [[ -d "$cand/.git" ]]; then
      SRC="$cand"
      break
    fi
  done
fi

if [[ -z "$SRC" || ! -d "$SRC/.git" ]]; then
  cat >&2 <<EOF
No grok-build clone found.

  git clone --filter=blob:none $REPO /tmp/grok-build
  export GROK_BUILD_SRC=/tmp/grok-build
  $0 --src /tmp/grok-build
EOF
  exit 2
fi

SRC="$(cd "$SRC" && pwd)"
echo "upstream repo:  $REPO"
echo "pin commit:     $PIN_SHORT ($PIN_COMMIT)"
echo "local clone:    $SRC"
echo "local HEAD:     $(git -C "$SRC" rev-parse --short HEAD) ($(git -C "$SRC" rev-parse HEAD))"
echo

# Ensure pin is fetchable for range logs (optional)
if ! git -C "$SRC" cat-file -e "${PIN_COMMIT}^{commit}" 2>/dev/null; then
  echo "pin commit not in local clone; fetching..."
  git -C "$SRC" fetch --depth=1 origin "$PIN_COMMIT" 2>/dev/null \
    || git -C "$SRC" fetch origin 2>/dev/null \
    || true
fi

if ! git -C "$SRC" cat-file -e "${PIN_COMMIT}^{commit}" 2>/dev/null; then
  echo "warning: pin $PIN_COMMIT not available locally; using --since if set" >&2
  RANGE_BASE="${SINCE:-}"
else
  RANGE_BASE="${SINCE:-$PIN_COMMIT}"
fi

if [[ -z "$RANGE_BASE" ]]; then
  echo "cannot resolve range base" >&2
  exit 2
fi

echo "=== commits since $RANGE_BASE touching usage paths ==="
set +e
LOG="$(git -C "$SRC" log --oneline "${RANGE_BASE}..HEAD" -- "${PATHS[@]}" 2>&1)"
LOG_RC=$?
set -e
if [[ $LOG_RC -ne 0 ]]; then
  echo "$LOG" >&2
  echo "(tip: full history may be missing with blobless/shallow clones; try git fetch --unshallow)" >&2
  exit 2
fi

if [[ -z "$LOG" ]]; then
  echo "(none)"
  echo
  echo "OK — no tracked usage-path commits since range base."
  EXIT=0
else
  echo "$LOG"
  echo
  echo "REVIEW NEEDED — usage-related upstream changes found."
  echo "See docs/UPSTREAM.md for re-verify checklist."
  EXIT=1
fi

echo
echo "=== symbol smoke (HEAD working tree) ==="
for sym in \
  UsageLedger \
  PromptUsage \
  USD_TICKS_PER_USD \
  reported_cost_ticks \
  record_main_loop_call \
  increment_prompt_index \
  scrub_untrustworthy_costs \
  freeze_prompt_usage \
  TurnCompleted
do
  if rg -q --glob '*.rs' "\b${sym}\b" "$SRC/crates" 2>/dev/null; then
    echo "  ok  $sym"
  else
    echo "  !!  $sym  (not found — rename/removal?)"
    EXIT=1
  fi
done

if [[ $SHOW_DIFF -eq 1 ]] && git -C "$SRC" cat-file -e "${PIN_COMMIT}^{commit}" 2>/dev/null; then
  echo
  echo "=== stat diff pin..HEAD (tracked paths) ==="
  git -C "$SRC" diff --stat "${PIN_COMMIT}..HEAD" -- "${PATHS[@]}" || true
fi

echo
echo "Permalink pin tree:"
echo "  ${REPO}/tree/${PIN_COMMIT}"
echo "Docs: $ROOT/docs/UPSTREAM.md"

exit "$EXIT"
