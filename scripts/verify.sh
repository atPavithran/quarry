#!/usr/bin/env bash
# Every check in one go. Run this before opening a PR.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
scripts/hygiene.sh
cargo test --locked

printf 'verify: ok\n'
