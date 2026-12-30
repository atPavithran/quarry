# Working on quarry

A Rust terminal app that finds open source issues worth working on. It is also a learning project: the owner writes the parts that teach something. An AI agent should explain, give hints and review, and only write those parts when asked.

## Set up a clone

```sh
uv tool install pre-commit
pre-commit install
```

## Making a change

1. Open an issue that says what and why.
2. Branch from an up-to-date `main`: `feat/12-short-name`.
3. Commit in small steps: `feat(search): find issues by language`.
4. Run `scripts/verify.sh`.
5. Push and open a PR that closes the issue.
6. When CI is green and the PR is reviewed, the owner merges it on GitHub (squash).

Commit types: `feat fix docs style refactor perf test build ci chore revert release`. The scope is optional.

## Which check catches what

| Check | Catches | Runs |
|---|---|---|
| `cargo fmt` | Inconsistent formatting | Commit, CI |
| `cargo clippy` | Likely bugs, unidiomatic code, code that can crash | Commit, CI |
| `scripts/hygiene.sh` | Leftover task notes, dead code, I/O in pure logic | Commit, CI |
| `scripts/commit-msg.sh` | Badly formed commit messages and PR titles | Commit, CI |
| `cargo test` | Wrong behaviour | Push, CI |
| Release build and smoke test | A binary that does not build or start | CI |
| Kani proof | A project name that could escape the workspace folder | CI |
| Weekly job | macOS breakage, dependencies with known security holes | Mondays |

## Rules

- No `unsafe`, `unwrap`, `expect`, `panic!` or `todo!` in the app. Return a `Result` instead. Tests may use `unwrap`, `expect` and `panic!`.
- Tests never call GitHub or Claude, and never read the real home folder.
- Nothing merges to `main` without a PR.
