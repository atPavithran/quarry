<p align="center">
  <img src="docs/images/banner.png" alt="quarry — find open source issues worth working on, and start">
</p>

<p align="center">
  <img alt="Rust 1.101" src="https://img.shields.io/badge/Rust-1.101-8c8c8c?style=flat-square">
  <img alt="License MIT" src="https://img.shields.io/badge/license-MIT-green?style=flat-square">
</p>

<p align="center">
  <samp>
    Finds unclaimed issues in projects that merge outside pull requests.<br>
    Pick one, and it forks, clones, branches and briefs you.
  </samp>
</p>

<p align="center">
  <img src="docs/images/demo.gif" width="88%" alt="quarry searching for Rust LLM projects, expanding an issue, starting it and reading its brief">
</p>

<samp>

> Searching GitHub for "good first issue" mostly turns up tiny projects and issues someone
> already took. quarry chooses the projects first, then looks inside them for work.

</samp>

<br>

# ⚙️ Installation

<table>
<tr>
<td width="50%" valign="top">

<samp>

**📝 Prerequisites**

1. **Rust**, through [rustup](https://rustup.rs)
2. **git**
3. **[GitHub CLI](https://cli.github.com)**, logged in with `gh auth login`

<br>

**🔮 Optional**

- **[Claude Code](https://claude.com/claude-code)** — only for AI review and full briefs

</samp>

</td>
<td width="50%" valign="top">

<samp>

**🪴 Usage**

1. Get the code:

       gh repo clone atPavithran/quarry
       cd quarry

2. Install it:

       cargo install --locked --path .

3. Open it:

       quarry

</samp>

</td>
</tr>
</table>

<br>

# ✨ Features

<table>
  <tr>
    <td width="50%" valign="top"><samp>
      <b>Projects that say yes</b>
      <br><br>
      Reads each project's last 50 closed pull requests and counts only the ones from
      outsiders. Projects that merge fewer than 15% of them are left out.
    </samp></td>
    <td width="50%" valign="top"><samp>
      <b>Issues nobody has taken</b>
      <br><br>
      Skips issues with an assignee, an open pull request or a recent "I'm working on this".
      A claim older than 30 days is shown as possibly stale.
    </samp></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><samp>
      <b>Three reasons to pick one</b>
      <br><br>
      Quick wins are small and merge fast, Profile is well-known projects, and Deep dives
      are larger. A project's language never affects its rank.
    </samp></td>
    <td width="50%" valign="top"><samp>
      <b>Search by language or framework</b>
      <br><br>
      Type <code>rust llm</code> or <code>react size:small</code> to search all of GitHub.
      Each search stays in the left pane with its own count.
    </samp></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><samp>
      <b>AI review is a switch, not a requirement</b>
      <br><br>
      On, Claude rates each issue and says what you would learn. Off, simple rules do the
      ranking, and Claude runs only when you open it.
    </samp></td>
    <td width="50%" valign="top"><samp>
      <b>Follows what you started</b>
      <br><br>
      Shows reviews, comments and failed checks next to your work. Hand them to Claude Code,
      or open one in the browser to reply.
    </samp></td>
  </tr>
</table>

<br>

# 📱 Preview

<table>
  <tr>
    <td width="33%"><img src="docs/images/details.png" alt="An expanded issue with its size, merge rate and what it asks for"></td>
    <td width="33%"><img src="docs/images/brief.png" alt="A brief naming the files to read and the commands to run"></td>
    <td width="33%"><img src="docs/images/work.png" alt="Started issues, one with a review asking for changes"></td>
  </tr>
  <tr>
    <td width="33%" align="center" valign="top"><samp>
      <b>Choose</b>
      <br><br>
      What it asks, what you learn, what could go wrong.
    </samp></td>
    <td width="33%" align="center" valign="top"><samp>
      <b>Understand</b>
      <br><br>
      Where to look, how to test, and the project's rules.
    </samp></td>
    <td width="33%" align="center" valign="top"><samp>
      <b>Follow up</b>
      <br><br>
      Every started issue, and what is new.
    </samp></td>
  </tr>
</table>

<br>

# 🚀 Getting started

<samp>

| | Step | What happens |
|---|---|---|
| **1** | **Run `quarry`** | Choose whether AI review is on. The first list takes a minute or two; after that it opens from saved results. |
| **2** | **Look around** | **↑ ↓** to move, **e** for details, **o** to open the issue in your browser. |
| **3** | **Search** | **f**, then words such as `rust llm`. **/** filters what is already listed. |
| **4** | **Start one** | **Enter**, then **y**. It forks the project to your account, clones it, makes a branch and writes the brief. |
| **5** | **Come back** | **My work** hands the issue to Claude Code, opens the pull request when you confirm, and shows the news. |

It also works without the full-screen app:

```sh
quarry find rust llm
```

```text
Quick wins
  globex/tokenforge#412  Panic when the vocabulary file is empty
      Rust · small · unclaimed · 71% of outside PRs merged
      https://github.com/globex/tokenforge/issues/412

Profile
  cyberdyne/skylight#640  Spans from nested calls get the wrong parent
      Rust · medium · unclaimed · 58% of outside PRs merged
      https://github.com/cyberdyne/skylight/issues/640

Deep dives
  globex/tokenforge#430  Train a tokenizer on several files at once
      Rust · large · unclaimed · 71% of outside PRs merged
      https://github.com/globex/tokenforge/issues/430
```

</samp>

<br>

# 📚 Docs

<samp>

| Guide | Covers |
|---|---|
| [Usage](docs/usage.md) | Every key, the search filters and the three lanes |
| [Settings](docs/settings.md) | Topics, minimum stars, pinned and blocked projects, where clones go |
| [Notifications](docs/notifications.md) | Background checks and desktop notifications on Linux |
| [Safety](docs/safety.md) | What quarry never does, and what Claude is allowed to read |
| [Code guide](AGENTS.md) | Where things are, and the checks every change goes through |

</samp>

<br>

<hr>

<p align="center">
  <samp>
    <a href="LICENSE">MIT</a> &middot; built with <a href="https://ratatui.rs">Ratatui</a> &middot; the look follows <a href="https://github.com/wreckage0907/loom">loom</a>
  </samp>
</p>
