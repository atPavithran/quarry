#!/usr/bin/env bash
# Checks for a conventional commit header:  type(scope)!: subject
# Usage: commit-msg.sh [--strict] <file>
# --strict (used by CI) also rejects fixup!/squash! commits.
set -euo pipefail

strict=0
if [[ ${1:-} == --strict ]]; then
  strict=1
  shift
fi
file=${1:?usage: commit-msg.sh [--strict] <file>}

# Git adds lines starting with '#' as help text; they are not part of the message.
message=$(grep -v '^#' "$file" || true)
header=$(sed -n '1p' <<<"$message")
second=$(sed -n '2p' <<<"$message")

fail() {
  printf 'commit-msg: %s\n  got:      %s\n  expected: type(scope): subject, e.g. "feat(search): find issues by language"\n' \
    "$1" "$header" >&2
  exit 1
}

case $header in
  "Merge "* | 'Revert "'*) exit 0 ;;
  "fixup! "* | "squash! "* | "amend! "*)
    ((strict == 0)) || fail "squash this commit before merging"
    exit 0
    ;;
esac

pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert|release)(\([a-z0-9][a-z0-9-]*\))?!?: [^ ].*$'
[[ $header =~ $pattern ]] || fail "not a conventional commit"
((${#header} <= 72)) || fail "header is ${#header} characters, the limit is 72"
[[ $header != *. ]] || fail "header must not end with a period"
[[ -z $second ]] || fail "leave the second line blank"
