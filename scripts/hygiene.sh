#!/usr/bin/env bash
# House rules that the compiler and clippy do not cover.
set -euo pipefail
cd "$(dirname "$0")/.."

status=0

# reject <why> <pattern> <path>...   Paths that do not exist yet are skipped.
reject() {
  local why=$1 pattern=$2 hits path
  shift 2
  for path in "$@"; do
    [[ -e $path ]] || continue
    hits=$(grep -rHnE --include='*.rs' "$pattern" "$path" || true)
    if [[ -n $hits ]]; then
      printf 'hygiene: %s\n%s\n' "$why" "$hits" >&2
      status=1
    fi
  done
}

reject "open an issue instead of leaving a task marker" \
  '//.*\b(TODO|FIXME|XXX|HACK)\b' src tests
reject "delete commented-out code; git remembers it" \
  '^\s*//\s*(let|fn|pub|if|for|while|match|return|use|struct|enum|impl)\b.*[;{]\s*$' src tests

# Deciding what to show must not touch files, the network or the clock, so it
# can be tested with plain values.
reject "search and ranking logic must stay free of I/O" \
  'std::(fs|env|process|net|thread|io)\b|SystemTime|Instant::now|\b(tokio|rusqlite|ratatui)::' \
  src/issues.rs src/rank.rs src/search.rs src/track.rs src/handoff.rs src/pull.rs
reject "app state must stay free of I/O" \
  'std::(fs|env|process|net|thread|io)\b|SystemTime|Utc::now|\brusqlite::' src/tui/app.rs

reject "tests must not touch your real home or data folder" \
  'var(_os)?\("(HOME|XDG_[A-Z_]+)"\)|home_dir\(' tests

exit "$status"
