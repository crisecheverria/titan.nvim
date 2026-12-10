# titan.nvim

Claude Code sessions in Neovim. Each session is a feed in a buffer, with a
prompt below it. You answer its permission requests and questions in
place, and titan.nvim tells you when a session needs you.

The sessions run in `titand`, a small program beside Neovim, so they keep
running when you close a feed, restart Neovim, or restart `titand` itself.
Sessions can start workers, open shells for dev servers and tests, browse
in a Chrome of their own, and look up your earlier conversations.

Made in honour of Neovim. Works on macOS and Linux.

## Requirements

- Neovim 0.11 or newer
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (`claude` on your PATH), signed in
- Rust, through [rustup](https://rustup.rs): the plugin's build step compiles `titand`
- Optional:
  - tmux, or Rex on macOS: where sessions open their shells
  - Google Chrome and `npx` (Node): the sessions' browser
  - Notifications: `terminal-notifier` on macOS (clickable), `notify-send` on Linux

## Install

titan.nvim builds `titand` and its helpers itself, in its own folder, the
first time you use it (`cargo build --release`; a few minutes the first
time). So any plugin manager works, and none needs a build step. After an
update, run `:Titan build`, then `:Titan restart`, or let your manager
build it as below.

With Neovim's own `vim.pack` (Neovim 0.12+):

```lua
-- Builds titand when the plugin is installed or updated.
vim.api.nvim_create_autocmd("PackChanged", {
  callback = function(ev)
    if ev.data.spec.name == "titan.nvim" and ev.data.kind ~= "delete" then
      vim.system({ "cargo", "build", "--release" }, { cwd = ev.data.path })
    end
  end,
})
vim.pack.add({ "https://github.com/crisecheverria/titan.nvim" })
require("titan").setup()
```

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

With [vim-plug](https://github.com/junegunn/vim-plug):

```vim
Plug 'crisecheverria/titan.nvim', { 'do': 'cargo build --release' }
```

then `lua require("titan").setup()` after `plug#end()`.

Without a manager, clone it into a package and set it up:

```sh
git clone https://github.com/crisecheverria/titan.nvim \
  ~/.local/share/nvim/site/pack/titan/start/titan.nvim
```

```lua
require("titan").setup()
```

The plugin starts `titand` from its `target/release` when nothing answers
on its socket. To use a `titand` of your own, set `cmd`:

```lua
require("titan").setup({ cmd = { "/path/to/titand" } })
```

## Use

| | |
|---|---|
| `:Titan` | The session list: those that need you first (⚑), then those with news (●), then the newest. Opening a session puts its feed and prompt in the session's folder, so file links, `:!git` and the statusline there match it: only those two buffers on Neovim 0.13 (`:bcd`), the whole tab before (`:tcd`). `follow_folder = "tab"` always moves the tab; `false` turns it off |
| `:Titan new [dir]` | Starts a new session in `dir`; without one, asks which folder (Neovim's, to start with) |
| `:Titan next` | Opens the next session that needs you or has news |
| `:Titan rename [title]` | Renames the session in view, or asks for the new name |
| `:Titan model [name]` | Sets the model of the session in view: fable, opus, sonnet, haiku (or picks one) |
| `:Titan effort [level]` | Sets its effort: low, medium, high, xhigh, max |
| `:Titan mode [mode]` | Sets its permission mode: manual, acceptEdits, auto, bypassPermissions |
| `:Titan export` | Opens the conversation in view as Markdown in a new tab; `:w` saves it |
| `:Titan copy` | Copies that Markdown to the clipboard |
| `:Titan share` | Opens a cleaned copy to give someone: secrets, emails, your home folder and login hidden |
| `:Titan continue <file>` | Starts a session that carries on from a shared copy; its first message waits in the prompt |
| `:Titan inbox` | Everything that needs you, across sessions, most pressing first |
| `:Titan space` | Makes a Space: asks its name, its goal and the project folder |
| `:Titan spaces` | The Spaces: picks one and opens its session |
| `:Titan board` | Where the work stands in the Space in view (or one you pick) |
| `:Titan workers` | The session in view's summary, its workers and its timers and watches |
| `:Titan mcp` | The session in view's MCP servers, as Claude reported them when it started: connected (✓), needs sign-in (⚑), failed (✗). `<CR>` shows a server's tools; `s` opens `claude` with `/mcp` in the session's folder, as its account, to sign in (the session picks the server up once restarted) |
| `:Titan restart` | Ends titand and starts the build on disk, as after a rebuild. Sessions keep running, and the feeds open come back |
| `:Titan build` | Builds titand and its helpers in the plugin's folder (`cargo build --release`), as after an update; then `:Titan restart`. On Neovim 0.12+ a progress message says which crate it compiles |
| `:Titan close` | Closes the feed in view; the session keeps running |
| `:Titan end` | Ends the session in view |
| `:Titan stats` | Shows how late the feed in view is drawing |
| `:Titan browse [url]` | Opens `url`, or the one under the cursor, in your own browser |

Opening a session from a feed or its prompt replaces what's there, so the
feed and its prompt keep one place on screen. To give a session a place of
its own, put `:tab` or `:vert` before the command: `:tab Titan` picks a
session and opens it in a new tab, and `:vert Titan next` opens the next
one in a split beside you. Feeds are buffers, so `<C-^>` goes back to the
one before.

In the prompt box:

| Key | What it does |
|---|---|
| `<C-s>` (or `<CR>` in normal mode) | Sends the message |
| `<M-CR>` | Sends it after the current turn ends |
| `<M-x>` | Removes the files dropped on the prompt |
| `<C-c>` | Interrupts |
| `<M-a>` / `<M-A>` / `<M-d>` | Allows once, allows always, or denies what waits on you, without leaving the prompt (in the feed too) |
| `<M-g>` | Goes to what waits on you: its change for an edit, else its line in the feed |
| `<M-b>` | Jumps to the latest reply (in the feed too). When the feed is scrolled up past its last line, a small ↓ Latest button at its foot does the same when clicked |
| `@` | Completes a file or folder in the session's folder, as `@path`, which Claude reads |
| `/` (at the start) | Completes the session's slash commands |

In the feed:

| Key | What it does |
|---|---|
| `<CR>` | Opens or closes a tool's result or a thought |
| `a` / `A` / `d` | Allows once, allows always, or denies what Claude asks. While it waits, the feed shows what it would do in full (the command, the file, or the tool's input) and the prompt's bar shows it in short |
| `D` | Shows the change Claude asks to make: the whole file now and after, side by side in a new tab, where `a` / `A` / `d` answer it and `q` closes it. It opens by itself when the request arrives and closes once it is answered; `auto_diff = false` turns that off |
| `gf` | Opens the tool's file |
| `i` | Goes to the prompt box |

While a session waits on you, its feed's bar and its prompt's bar turn the
warning colour.

### Claude's questions

When Claude asks you something (AskUserQuestion), the feed shows each
question with its numbered options:

```
  ? Storage: Which database?
      1. Postgres  —  What the others use
      2. SQLite  —  One file
  ? Checks: Which checks?   (pick any)
      1. Unit
      2. End to end
      a answer · d don't answer
```

`a` on it asks each question in turn with `vim.ui.select`, so your picker
does the asking. "Something else…" takes your own words. A question that
takes several picks is asked again after each one, marking what is picked,
until you choose Done. Leaving any of them sends nothing, and the question
stays open. Once answered, the feed shows what you said beside each one.

Claude reads nothing new while a question or permission waits, so sending
then takes you to it (and asks the question) and keeps your message in the
prompt for after. While Claude works, the feed's bar and the prompt's bar
show a spinner, what it is doing, and for how long.

A terminal you open beside a session's feed (`:vsplit | terminal`, say)
belongs to that session: switching the tab to another session hides it,
still running, and switching back brings it back where it was.

Neovim's own `:restart`, or a session file, brings Titan's windows back
empty (they hold only a buffer's name); titan.nvim puts each session's feed
and prompt back in them, and closes its other views. The sessions
themselves run in titand, so nothing of theirs is lost.

## The inbox

`:Titan inbox` lists everything that needs you: a pane a session asks to
use, a permission or question waiting, an action auto mode blocked, a
session that failed or finished. It updates as sessions change.

| Key | What it does |
|---|---|
| `<CR>` | Opens the session |
| `a` / `A` / `d` | Allows once, allows always (or in this pane), denies |
| `1`–`9` | Picks one of a question's answers, when it is one question with one pick |
| `a` on a question | Answers it as the feed does: each question in turn |
| `c` | Clears a finished session |
| `r` / `q` | Reads it again / closes it |

## Workers, timers and watches

A session can start workers: Claude sessions of their own for tasks it
hands off. It can also set up checks that wake it later: a timer
(`worker_schedule`), files changing in a folder (`worker_listen`), a
command's new output (`worker_watch_command`), a pane it opened printing a
line that matches or a command failing there (`worker_watch_pane`), or
another session's turn ending (`worker_watch_session`). Each sends the
session a message when it fires. They are kept when titand restarts.

`:Titan workers` shows them for the session in view, with the summary it
keeps (`worker_ledger`).

| Key | What it does |
|---|---|
| `<CR>` | Opens the worker under the cursor |
| `x` | Stops the check under the cursor |
| `q` | Closes it |

A turn started by a command's output ends without a notice. When a session
says you should know now (`worker_notify`), it shows as a notice in Neovim
and as a desktop notification, even while you're in Neovim.

## Spaces

A Space is a piece of work with a name and a goal, in a git worktree of its
own. `:Titan space` asks for the name, the goal and the project folder (a
git repository). titand makes a worktree of the project on the branch
`space/<name>`, beside it in `<project>.worktrees/`, and starts a session
there, briefed with the goal. The session commits to that branch as it
works, and doesn't push, merge or open a pull request unless you ask.

`:Titan spaces` lists them: ⚑ needs you, … working, ✗ its worktree is
gone. Opening one goes to its session; one that ended starts again and
carries its last conversation on.

`:Titan board` shows where the work stands in the Space in view (or one you
pick): its goal, what's committed on its branch, what isn't committed yet,
and the change since it started.

| Key | What it does |
|---|---|
| `r` | Reads it again |
| `o` | Opens the Space's session |
| `q` | Closes it |

The worktree stays when its session ends. When the work is merged, remove
it with `git worktree remove`. titand keeps its Spaces in `spaces.json`,
beside its state.

## Shells

A session can open a pane to run something you should watch: a dev
server, a build, tests. The pane opens next to the Neovim you used last:

- in **tmux**, when Neovim runs inside it;
- else in **Rex**, on macOS, when it's installed;
- else, with neither, sessions are told there are no shells.

Titan asks you first:

- **Allow once** opens it, or types this one time.
- **Allow in this pane** also lets the session type there again without asking.
- **Deny** refuses, and the session is told so.

If nobody answers within the time limit, the answer is no. A session can
read and bring forward the panes it opened without asking. It can't use
any other pane.

Set `ask` in `setup()` to put the question to you some other way:
`ask = function(prompt, choices, done) ... end`.

## Notifications

When a session needs you or finishes and no Neovim has the focus, `titand`
posts a desktop notification. There's one per session, and a newer one
replaces the older. Looking at the session takes its notification away.

On macOS, `terminal-notifier` (`brew install terminal-notifier`) makes
them clickable: a click brings Rex forward on the Neovim you used last and
opens that session. Without it, they can't be clicked. On Linux they go
through `notify-send`. `titand --no-notify` turns them off.

## The browser

Sessions browse with [Chrome DevTools MCP](https://github.com/ChromeDevTools/chrome-devtools-mcp),
from the Chrome team. Each session gets a Chrome window of its own the
first time it opens a page. The window uses a fresh profile, so it isn't
signed in to anything and sessions don't share tabs. It closes after 30
minutes unused. If a page needs you, such as a sign-in or a two-factor
code, the session asks you to do it in that window.

It needs Google Chrome and `npx` (Node). If your Claude account already
has a `chrome-devtools` server in its settings, sessions use that one as
you set it up. Otherwise `titand` adds its own. `titand --no-browser` or
`TITAND_BROWSER=off` turns it off; sessions are then told there's no
browser.

## Statusline

Add `require("titan").statusline()` to yours. It shows `⚑ 2 · ● 1 · … 3`:
two sessions need you, one has news and three are working.
`require("titan").counts()` gives the numbers (`need`, `news`,
`working`), to draw them your own way.

## Setup options

```lua
require("titan").setup({
  socket = nil,          -- titand's socket; nil: its default
  cmd = { "titand" },    -- how to start titand (default: the plugin's own build)
  notify = true,         -- notices for sessions you aren't looking at
  follow_folder = true,  -- the feed and prompt go to the session's folder (:bcd on 0.13, else the tab's :tcd); "tab": always the tab
  pictures = 12,         -- a tool's pictures drawn this many rows tall (Neovim 0.13, kitty/Ghostty/Rex); false: a row with the path
  drops = true,          -- files dropped on the prompt are attached (pictures as pictures); <M-x> removes them; false: pasted as text
  lists = nil,           -- added to vim.ui.select's options for :Titan and :Titan spaces; nil: with Snacks, your picker layout, whole
  auto_diff = true,      -- an edit Claude asks to make opens before/after in a tab
  -- ask = function(prompt, choices, done) ... end: how questions are put to you
})
```

titand's config file is `~/.config/titan/config` (`key = value` lines):
`session-tools`, `orchestration` and `worker-ledger` turn the earlier
sessions' tools, workers and the worker summary on or off, and
`claude-account = Name, config folder, project folders…` uses another
Claude account for the folders listed.

## How it fits together

- `lua/titan`: the plugin. It talks to `titand` over a Unix socket, one JSON object a line each way.
- `crates/titand`: hosts the sessions, keeps them across restarts, and serves their feeds and what needs you to every Neovim connected.
- `crates/titan-helpers`: `titan-agentd`, which keeps the Claude processes running while `titand` restarts, and `titan-mcp`, the MCP server Claude starts for Titan's tools (workers, panes, earlier sessions).
- `crates/titan-core`, `crates/titan-engine`: sessions over Claude Code's stream-json, the feed they build, transcripts, workers and where things live on disk.

## Develop

```sh
cargo build                 # titand and its helpers, in target/debug
cargo test                  # the Rust tests, on a fake Claude
test/run.sh                 # titand + the plugin on the fake Claude, headless
test/run.sh flood           # the same with a flood of output, and how late it drew
```

Point Neovim at your checkout to try it (`vim.opt.rtp:prepend("~/src/titan.nvim")`);
the plugin starts the `titand` in its `target/debug` when there's no release
build.

## License

Apache-2.0. See [LICENSE](LICENSE).
