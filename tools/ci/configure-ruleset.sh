#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: tools/ci/configure-ruleset.sh [--dry-run] [--repo OWNER/REPO]"
  echo "  --dry-run        print the ruleset JSON payload and exit without calling the API"
  echo "  --repo OWNER/REPO  repository to configure (default: \$GH_REPO, else the origin remote, else tinybrowser-dev/tinybrowser)"
  echo "Applying requires an authenticated gh with admin rights on the repository."
}

dry_run=false
repo="${GH_REPO:-}"
while (( $# > 0 )); do
  case "$1" in
    --dry-run) dry_run=true ;;
    --repo)
      if (( $# < 2 )) || [[ -z "$2" ]]; then
        echo "error: --repo needs OWNER/REPO" >&2
        usage >&2
        exit 2
      fi
      repo="$2"
      shift
      ;;
    --repo=*)
      repo="${1#--repo=}"
      if [[ -z "$repo" ]]; then
        echo "error: --repo needs OWNER/REPO" >&2
        usage >&2
        exit 2
      fi
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ -z "$repo" ]]; then
  from_remote="$(git -C "$root" remote get-url origin 2>/dev/null | sed -E 's#^(git@github\.com:|https://github\.com/|ssh://git@github\.com/)##; s#\.git$##' || true)"
  if [[ "$from_remote" =~ ^[^/]+/[^/]+$ ]]; then
    repo="$from_remote"
  fi
fi
repo="${repo:-tinybrowser-dev/tinybrowser}"
if [[ ! "$repo" =~ ^[^/[:space:]]+/[^/[:space:]]+$ ]]; then
  echo "error: repository must be OWNER/REPO, got $repo" >&2
  exit 2
fi

ruleset_name="main-merge-queue"
required_checks=(
  "rust clippy & fmt"
  "rust tests"
  "cross-compile (wasm, android)"
  "js packages, executor & website"
  "lint (idl, comments, js, python, deps)"
  "playwright: build, bridge isolation and upstream suite"
  "rust tests (asan & lsan, units)"
  "rust tests (asan & lsan, browser-1)"
  "rust tests (asan & lsan, browser-2)"
  "wpt: score & publish"
  "wpt: blink cdp corpus"
  "wpt: chromium extension corpus"
)

checks_json=""
for context in "${required_checks[@]}"; do
  entry="{\"context\": \"$context\", \"integration_id\": null}"
  if [[ -z "$checks_json" ]]; then
    checks_json="$entry"
  else
    checks_json="$checks_json, $entry"
  fi
done

payload=$(cat <<JSON
{
  "name": "$ruleset_name",
  "target": "branch",
  "enforcement": "active",
  "conditions": {
    "ref_name": {
      "include": ["refs/heads/main"],
      "exclude": []
    }
  },
  "rules": [
    {
      "type": "deletion"
    },
    {
      "type": "non_fast_forward"
    },
    {
      "type": "pull_request",
      "parameters": {
        "required_approving_review_count": 0,
        "dismiss_stale_reviews_on_push": true,
        "require_code_owner_review": false,
        "require_last_push_approval": false,
        "required_review_thread_resolution": false
      }
    },
    {
      "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": true,
        "required_status_checks": [$checks_json]
      }
    },
    {
      "type": "merge_queue",
      "parameters": {
        "check_response_timeout_minutes": 180,
        "grouping_strategy": "ALLGREEN",
        "max_entries_to_build": 5,
        "max_entries_to_merge": 5,
        "merge_method": "SQUASH",
        "min_entries_to_merge": 1,
        "min_entries_to_merge_wait_minutes": 0
      }
    }
  ]
}
JSON
)

pretty_json() {
  if command -v jq >/dev/null 2>&1; then
    jq .
  elif command -v python3 >/dev/null 2>&1; then
    python3 -m json.tool
  elif command -v uv >/dev/null 2>&1; then
    uv run python -m json.tool
  else
    cat
  fi
}

valid_json() {
  if command -v jq >/dev/null 2>&1; then
    jq empty
  elif command -v python3 >/dev/null 2>&1; then
    python3 -m json.tool >/dev/null
  elif command -v uv >/dev/null 2>&1; then
    uv run python -m json.tool >/dev/null
  else
    return 1
  fi
}

if ! printf '%s' "$payload" | valid_json; then
  echo "error: generated ruleset payload is not valid JSON" >&2
  exit 1
fi

if [[ "$dry_run" == "true" ]]; then
  printf '%s' "$payload" | pretty_json
  exit 0
fi

if ! command -v gh >/dev/null 2>&1; then
  echo "error: gh is required to apply the ruleset (or pass --dry-run)" >&2
  exit 1
fi
if ! gh auth status >/dev/null 2>&1; then
  echo "error: gh is not authenticated; run gh auth login first" >&2
  exit 1
fi

payload_file="$(mktemp)"
trap 'rm -f "$payload_file"' EXIT
printf '%s' "$payload" > "$payload_file"

existing_id="$(gh api "repos/$repo/rulesets" --paginate --jq ".[] | select(.name == \"$ruleset_name\") | .id" | head -n 1)"
if [[ -n "$existing_id" ]]; then
  gh api -X PUT "repos/$repo/rulesets/$existing_id" --input "$payload_file" >/dev/null
  echo "updated ruleset $ruleset_name (id $existing_id) on $repo for refs/heads/main"
else
  gh api -X POST "repos/$repo/rulesets" --input "$payload_file" >/dev/null
  echo "created ruleset $ruleset_name on $repo for refs/heads/main"
fi
