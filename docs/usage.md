# Usage

The first screen asks whether AI review is on. With it off, Claude is never used.

| Key | Does |
|---|---|
| `f` | Find issues on GitHub: `rust llm`, `fastapi`, `react size:small stars:5000 label:bug` |
| `/` | Filter the listed issues |
| `e` | Show details |
| `enter` | Start: fork, clone, make a branch and write a brief (asks first) |
| `n` | Add an issue to My work by its link |
| `o` | Open in the browser |
| `s` / `x` / `p` | Skip the issue / block the project / pin the project |
| `a` | Turn AI review on or off |
| `?` | Everything else |

Issues come in three lanes: **Quick wins** (small, in projects that merge quickly), **Profile** (well-known projects) and **Deep dives** (larger work). The language of a project never affects its rank.

It also works without the full-screen app: see `quarry --help`.

## My work

Issues you start land in **My work**. You can also press `n` and paste a link to any issue on GitHub, even one that is already taken. It is kept under **Not started**, and nothing is forked until you press `enter` on it.

If you already opened a pull request for an issue, quarry finds it when the pull request says it closes the issue.
