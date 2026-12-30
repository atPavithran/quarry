#!/usr/bin/env bash
# Squash-merges a PR only if every check passed and it is up to date with main.
# Usage: scripts/merge.sh <pr-number>
#
# GitHub does not enforce merge rules on free private repos, so this does.
set -euo pipefail
pr=${1:?usage: scripts/merge.sh <pr-number>}

stop() {
  printf 'merge: %s\n' "$1" >&2
  exit 1
}

IFS=$'\t' read -r state draft base head < <(
  gh pr view "$pr" --json state,isDraft,baseRefName,headRefOid \
    --jq '[.state, .isDraft, .baseRefName, .headRefOid] | @tsv'
) || stop "could not read PR #$pr"

[[ $state == OPEN ]] || stop "PR #$pr is $state"
[[ $draft == false ]] || stop "PR #$pr is still a draft"
[[ $base == main ]] || stop "PR #$pr targets $base, not main"

# Fails if any check failed, is still running, or never ran.
gh pr checks "$pr" || stop "checks have not all passed"

behind=$(gh api "repos/{owner}/{repo}/compare/main...$head" --jq .behind_by)
[[ $behind == 0 ]] || stop "branch is $behind commit(s) behind main; update it first"

# --match-head-commit refuses if someone pushed after the checks above.
gh pr merge "$pr" --squash --delete-branch --match-head-commit "$head"
