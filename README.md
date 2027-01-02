# titan.nvim

Claude Code sessions in Neovim. Each session is a feed in a buffer with a
prompt below it. You answer Claude's permissions and questions in place,
and titan.nvim tells you when a session needs you.

The sessions run in `titand`, a small program beside Neovim, so they keep
running when you close a feed or restart Neovim.

https://github.com/user-attachments/assets/611a4d5a-e900-46f4-99f2-121cb04175f6

*The demo (1:58, no sound): `:Titan`, `:Titan commands`, `:Titan spaces`,
`:Titan note` and `:Titan space new`, in Rex and then in Neovide.
[Open it on its own](https://cdn.jsdelivr.net/gh/crisecheverria/titan.nvim@main/images/demo.mp4).*

![A Space in Neovide: its session, its notes and the prompt](images/spaces-neovide.png)

## Where it runs

titan.nvim is made for [Rex](https://www.superlogical.com/rex), and works
in any terminal Neovim runs in. Tested so far: Rex, Neovide, kitty and
Ghostty. Others, such as Alacritty and WezTerm, should work too but
haven't been tried yet.

**In Rex**, with two more tools, a session looks its best:

- [neorex](https://github.com/alexrlocke/neorex) runs Neovim with each of
  its windows as a Rex pane.
- [mddog](https://mddog.dev)'s reader (`mdd`) then shows the session's
  conversation in a pane of its own, with real heading sizes, tables,
  diagrams and pictures, while the prompt stays a Neovim pane under it.
- Rex's tabs show each session working, waiting on you, or done (this
  one without neorex too).

![A session in Rex: the conversation in mddog, with a picture Claude read, and the prompt under it](images/session-rex.png)

`:Titan tools` downloads neorex and mddog at the versions titan.nvim pins
(it needs `curl` and `tar`). Then start Neovim through neorex in Rex; the
[advanced guide](docs/advanced.md#neorex) has a shell function that does
it for you.

**Everywhere else** (Neovide, kitty, Ghostty, and Rex without neorex) the
session is a feed in a Neovim buffer, drawn in titan.nvim's own Markdown
style, with the prompt below it. neorex and the mddog session panes are
Rex only. You can still open a reply in mddog beside Neovim with `R`.
Neovide also shows a progress bar while Claude works.

![A session in kitty: the feed with a picture Claude read, and the prompt under it](images/session-kitty.png)

## Requirements

- Neovim 0.11 or newer
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (`claude` on your PATH), signed in
- Rust, through [rustup](https://rustup.rs): titan.nvim builds `titand` with it
- For Rex: Rex (macOS), and neorex and mddog through `:Titan tools` (`curl`, `tar`)

### Other plugins

titan.nvim needs no other plugin. It works better with these, when you
have them:

- [snacks.nvim](https://github.com/folke/snacks.nvim)'s picker shows the
  lists of sessions, Spaces and commands in your own picker layout, and
  `x` or `d` on a row of `:Titan spaces` deletes that Space. Turn it on
  with `require("snacks").setup({ picker = { enabled = true } })`. Without
  it, lists use whatever picker your `vim.ui.select` has, or Neovim's
  plain one.
- [render-markdown.nvim](https://github.com/MeanderingProgrammer/render-markdown.nvim)
  draws the conversation's Markdown when it is loaded. Without it,
  titan.nvim draws it itself.

With neorex in Rex, these lists open in Rex's palette instead.

## Install

The first time you use it, titan.nvim builds `titand` in its own folder
(`cargo build --release`, a few minutes). No setup options are needed.

With [lazy.nvim](https://github.com/folke/lazy.nvim):

```lua
{
  "crisecheverria/titan.nvim",
  build = "cargo build --release",
  config = function()
    require("titan").setup()
  end,
}
```

With Neovim's own `vim.pack` (Neovim 0.12+):

```lua
vim.pack.add({ "https://github.com/crisecheverria/titan.nvim" })
require("titan").setup()
```

After an update, run `:Titan build`, then `:Titan restart`.

`:checkhealth titan` says whether everything titan.nvim needs is there,
and what to run for what's missing. It only looks: it builds, downloads
and starts nothing.

## Sessions

| Command | What it does |
|---|---|
| `:Titan` | Lists your sessions; pick one to open it. Those that need you come first (⚑) |
| `:Titan new [dir]` | Starts a new session in `dir`, or asks which folder |
| `:Titan antigravity [dir]`, `:Titan mistral [dir]` | The same with Google's Antigravity (`agy`) or Mistral's Vibe (`vibe-acp`) instead of Claude, once it is installed and signed in |
| `:Titan end` | Ends the session in view |
| `:Titan commands` | Lists every `:Titan` command with what it does; pick one to run it |

In the prompt, `<C-s>` sends and `<C-c>` interrupts. In the feed or the
prompt, `<M-a>`, `<M-A>` and `<M-d>` allow once, allow always or deny
what Claude asks. In the feed, `<CR>` opens a tool's result.

## Spaces

A Space is a piece of work with a name and a goal, in a git worktree of its
own (branch `space/<name>`), with a session that works there. It commits to
that branch and doesn't push or merge unless you ask.

| Command | What it does |
|---|---|
| `:Titan space` | Makes a Space: asks its name, its goal and the project folder |
| `:Titan spaces` | Lists your Spaces; pick one to open its session, in a tab page of its own |
| `:Titan board` | Where the work stands: the goal, the commits and what isn't committed yet |

Give a few Spaces a big goal each, and step in only when one needs you:

1. Make one with `:Titan space`. Say the result you want and how to prove it,
   not the steps: "search answers in under 100 ms, proven by a benchmark".
2. `:Titan mode auto` in it lets it work with fewer questions.
3. Leave it. `:Titan inbox` lists what waits on you, across sessions.
4. Steer it with a message, or from its [note](#notes).

A Space splits a goal with independent parts among workers of its own, each
in its own worktree, and asks you before it merges their work. Workers start
in your usual permission mode, not the Space's.

## Notes

A Space's note is one Markdown file that keeps track of the work and
steers it. It has the core of the Space in sections:

- `## Goal`: what the Space is for.
- `## Steer`: what you write to the session. Saving the note sends it
  what's new here, so you steer without typing in the prompt.
- `## Plan`: the session keeps it up to date, as a checklist.
- `## Log`: the session adds a dated entry after each change (files,
  commits, test results).
- `## Decisions`: what was decided, and why.

So you can see what the session did and what it plans next in one place.
The note lives in your notes folder, not in the worktree: it is never
committed, and it stays after the Space is gone.

| Command | What it does |
|---|---|
| `:Titan note` | Opens the note of the Space in view (or one you pick), made the first time |

Notes are off until you say where they go:

```lua
require("titan").setup({
  space_notes = { folder = "~/notes/spaces" },
})
```

## More

[docs/advanced.md](docs/advanced.md) has the rest: every command and key,
the setup options, other plugin managers, Markdown and the mddog reader,
neorex and Rex, the inbox, workers and timers, shells, the browser and
notifications.

## License

Apache-2.0. See [LICENSE](LICENSE).
