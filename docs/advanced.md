# titan.nvim: everything else

The [README](../README.md) has the basics. This is the rest: the
requirements that are optional, every way to install, every command and
key, and the setup options.

## Requirements

- Neovim 0.11 or newer
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (`claude` on your PATH), signed in
- Rust, through [rustup](https://rustup.rs): the plugin's build step compiles `titand`
- Optional:
  - tmux, or Rex on macOS: where sessions open their shells
  - [mddog](https://mddog.dev)'s reader (`mdd`): behind `R` and `:Titan read`, and the session panes under neorex
  - [neorex](https://github.com/alexrlocke/neorex), with Rex: Neovim whose windows are Rex panes (see [neorex](#neorex))
  - `:Titan tools` downloads both, at versions titan.nvim pins; that needs `curl` and `tar`
  - Google Chrome and `npx` (Node): the sessions' browser
  - Neovim plugins: snacks.nvim's picker and render-markdown.nvim (see [Other plugins](../README.md#other-plugins)); none is needed
  - Notifications: `terminal-notifier` on macOS (clickable), `notify-send` on Linux

## Install, every way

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
| `:Titan` | The session list, in columns: those that need you first (⚑), then your Spaces by number (named and marked as in the Spaces strip; picking one goes to its tab page), then those with news (●), then the newest, and last the sessions of Spaces you deleted, marked "Space deleted". A worktree shows as `project · branch`. Opening a session puts its feed and prompt in the session's folder, so file links, `:!git` and the statusline there match it: only those two buffers on Neovim 0.13 (`:bcd`), the whole tab before (`:tcd`). `follow_folder = "tab"` always moves the tab; `false` turns it off |
| `:Titan new [dir]` | Starts a new session in `dir`; without one, asks which folder (Neovim's, to start with) |
| `:Titan antigravity [dir]`, `:Titan mistral [dir]` | The same with Google's Antigravity (`agy`) or Mistral's Vibe (`vibe-acp`) instead of Claude, once it is installed and signed in |
| `:Titan next` | Opens the next session that needs you or has news |
| `:Titan rename [title]` | Renames the session in view, or asks for the new name |
| `:Titan model [name]` | Sets the model of the session in view: fable, opus, sonnet, haiku (or picks one); another agent's own models, once it has started |
| `:Titan effort [level]` | Sets its effort: low, medium, high, xhigh, max |
| `:Titan mode [mode]` | Sets its permission mode: manual, acceptEdits, auto, bypassPermissions |
| `:Titan export` | Opens the conversation in view as Markdown in a new tab; `:w` saves it |
| `:Titan copy` | Copies that Markdown to the clipboard |
| `:Titan read` | Opens the conversation in a Markdown reader beside Neovim (see [Markdown](#markdown)) |
| `:Titan share` | Opens a cleaned copy to give someone: secrets, emails, your home folder and login hidden |
| `:Titan continue <file>` | Starts a session that carries on from a shared copy; its first message waits in the prompt |
| `:Titan inbox` | Everything that needs you, across sessions, most pressing first |
| `:Titan space`, `:Titan space new` | Makes a Space: asks its name, its goal and the project folder |
| `:Titan spaces` | The Spaces: picks one and opens its session, in the Space's own tab page. With Snacks' picker, `x` or `d` on a row (`<C-x>` while typing) deletes that Space |
| `:Titan space <n>` | Goes to Space number n, as the Spaces strip numbers them |
| `:Titan space next\|prev\|last` | Goes to the next Space, the one before, or back to the last one you were in |
| `:Titan space delete` | Takes a Space no longer used out of the list; asks whether its worktree goes too |
| `:Titan board` | Where the work stands in the Space in view (or one you pick) |
| `:Titan note` | The Space's note: its goal, plan, log and decisions; saving sends what's new under `## Steer` to its session (see [Space notes](#space-notes)) |
| `:Titan workers` | The session in view's summary, its workers and its timers and watches |
| `:Titan workflows` | The workflow runs of the session in view, live: each run's phase and every agent's state and last step. `<CR>` on an agent shows its conversation, `r` refreshes. `/workflows` in the prompt opens it too |
| `:Titan mcp` | The session in view's MCP servers, as Claude reported them when it started: connected (✓), needs sign-in (⚑), failed (✗). `<CR>` shows a server's tools; `s` opens `claude` with `/mcp` in the session's folder, as its account, to sign in (the session picks the server up once restarted) |
| `:Titan restart` | Ends titand and starts the build on disk, as after a rebuild. Sessions keep running, and the feeds open come back |
| `:Titan build` | Builds titand and its helpers in the plugin's folder (`cargo build --release`), as after an update; then `:Titan restart`. On Neovim 0.12+ a progress message says which crate it compiles |
| `:Titan tools` | Downloads mddog's reader and neorex at the versions titan.nvim pins, unless they're there, and says where each one is (see [neorex](#neorex)) |
| `:Titan close` | Closes the feed in view; the session keeps running |
| `:Titan end` | Ends the session in view |
| `:Titan commands` | Lists every `:Titan` command with what it does; picking one runs it |
| `:Titan stats` | Shows how late the feed in view is drawing |
| `:Titan browse [url]` | Opens `url`, or the one under the cursor, in your own browser |
| `:Titan side [left\|right]` | Opens the session in view (or one you pick) in a column at the side of the tab, its prompt under it, as chat sidebars sit beside the code; again closes it. `left` or `right` opens it there, or moves it. The column keeps its width (`side_width`) when windows even out |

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
| `<C-v>` | Attaches a copied picture (a screenshot on the clipboard); with none, `<C-v>` as always. In Neovide `<D-v>` (Cmd+V) too, which pastes the text when no picture is copied. macOS, or Linux with `wl-paste` or `xclip` |
| `<C-c>` | Interrupts |
| `<M-a>` / `<M-A>` / `<M-d>` | Allows once, allows always, or denies what waits on you, without leaving the prompt (in the feed too) |
| `<M-g>` | Goes to what waits on you: its change for an edit, else its line in the feed. Under neorex, the end of the session's mddog pane, where a command Claude wants to run shows in full until you answer |
| `<M-b>` | Jumps to the latest reply (in the feed too, and under neorex in the session's mddog pane). When the feed is scrolled up past its last line, a small ↓ Latest button at its foot does the same when clicked |
| `@` | Completes a file or folder in the session's folder, as `@path`, which Claude reads |
| `/` (at the start) | Completes the session's slash commands |

In the feed:

| Key | What it does |
|---|---|
| `<CR>` | Opens or closes a tool's result or a thought |
| `a` / `A` / `d` | Allows once, allows always, or denies what Claude asks. While it waits, the feed shows what it would do in full (the command, the file, or the tool's input) and the prompt's bar shows it in short |
| `D` | Shows the change Claude asks to make: the whole file now and after, side by side in a new tab, where `a` / `A` / `d` answer it and `q` closes it. It opens by itself when the request arrives and closes once it is answered; `auto_diff = false` turns that off |
| `gf` | Opens the tool's file |
| `R` | Opens the reply under the cursor in the Markdown reader beside Neovim; elsewhere, the whole conversation |
| `i` | Goes to the prompt box |

While a session waits on you, its feed's bar and its prompt's bar turn the
warning colour.

### Markdown

The feed's filetype is `titan`, read by Neovim's Markdown parser. Only
your messages, Claude's replies and an open tool result are Markdown, each
block on its own: the feed's own rows (`●` a tool, `⎿` its result, `✻`
thinking, `⚠` a question) have titan.nvim's colours, so nothing takes them
for a list, a quote or a code block. That also keeps a long feed fast:
Neovim parses only the blocks on screen.

- With [render-markdown.nvim](https://github.com/MeanderingProgrammer/render-markdown.nvim)
  loaded, it draws the feed: titan.nvim adds `titan` to its `file_types`.
  Lazy-loaded on `ft = "markdown"`, it isn't loaded yet when the feed opens;
  add `"titan"` to that `ft` list.
- Else titan.nvim draws it: headings without their `#` (the first two on a
  band), code on a shaded ground, bullets, quote bars and rules.
  `markdown = false` leaves only Neovim's own highlighting. Other plugins,
  such as markview.nvim, draw it when `titan` is among their filetypes.

A terminal draws every letter the same size, so no plugin can make a
heading bigger in Neovim. For that, `R` (or `:Titan read`) opens the reply
in [mddog](https://mddog.dev)'s reader (`mdd`) in a pane beside Neovim, in
tmux, Rex, kitty, WezTerm, Ghostty or iTerm2. It draws real heading sizes, tables, diagrams
and math. There is one reader for every session: reading again rewrites
its file and mddog reloads it. It is found again after Neovim restarts (in
Rex by its "Titan reader" label, in tmux, Ghostty and iTerm2 by its saved
pane); kitty and WezTerm open another pane. Ghostty and iTerm2 open it
with AppleScript: macOS may ask once to let the terminal control itself. Once open, it follows: each new reply of the
session in view shows in it, and switching sessions shows that one's
latest reply. It closes when Neovim quits.
`reader = false` turns it off. `reader_whole = true` makes it show the
whole conversation since the last `/clear`, kept whole as replies come,
with its pictures: those attached to a message, those a tool hands back,
and picture paths typed in a message. Under [neorex](#neorex) that's the
default.

### neorex

[neorex](https://github.com/alexrlocke/neorex) runs Neovim inside Rex with
each Neovim window as a Rex pane. titan.nvim notices when neorex runs it
(`vim.g.neorex`) and works differently; in kitty, or in plain Neovim inside
Rex, nothing changes. neorex isn't needed: without it, titan.nvim works as
described above.

Under neorex:

- A session's pane is mddog, not the Neovim feed: the whole conversation
  since the last `/clear`, its pictures, and the reply being written as it
  comes. It stays at the end unless you scroll up. The prompt stays a
  Neovim pane under it, a quarter of its height (`prompt_share = 0.25`)
  when Rex's Autobalance Splits setting is off (neorex asks for it off
  too). The command line's completion list is drawn inside that pane. This needs mddog; without
  it the feed stays in Neovim.
- neorex has one tab page, so a change Claude asks to make opens before
  and after in two panes instead of a tab, as do `:tab Titan` and
  `:Titan share`.
- `:Titan` and `:Titan spaces` list in Rex's palette (Rex 1.0.1 or newer),
  even when your other lists stay in another picker: each session with its
  folder and state, each Space with its goal and state. What titan.nvim
  itself asks is asked there too: `:Titan end`, `:Titan space delete`, the
  lists of `:Titan model`, `effort` and `mode`, and what you type for
  `:Titan new`, `rename` and `space` (Rex doesn't complete folders).
- Pictures in the feed aren't drawn; mddog shows them instead.
- A question Claude asks shows in full at the end of the session's pane,
  each option with its whole description, while `vim.ui.select` asks it:
  your usual picker, not Rex's palette, which cuts long lines. A session
  asking to run a command in a pane is asked there too, and so is an answer
  you type. That holds when `vim.g.neorex_config` sends `vim.ui` to Rex:
  these use the picker and input you had before it, and the rest of Neovim
  keeps asking in Rex.

`neorex = false` turns all of this off, except that Claude's questions and
commands still stay out of Rex's palette.

titan.nvim keeps its own copies of mddog's reader and neorex, at versions
it pins, built from forks on the `titan` branch
([mddog](https://github.com/crisecheverria/mddog),
[neorex](https://github.com/crisecheverria/neorex); both MIT). Nothing
is downloaded until you run `:Titan tools`: it puts them in
`~/.local/share/nvim/titan/tools`, checks each one's checksum before
unpacking it, and says where each one is. Run it again after an update to
move to newer pins; until then the ones you have keep working. The reader
uses this `mdd` before one on your PATH. With `tools = false`,
`:Titan tools` downloads nothing either and the PATH's are used.

To have `nvim` start neorex in a Rex pane (`nvim`, `nvim .`, `nvim file`),
and plain Neovim everywhere else, put this in your shell's startup file
(zsh or bash):

```sh
nvim() {
  local neorex="${XDG_DATA_HOME:-$HOME/.local/share}/nvim/titan/tools/bin/neorex"
  [ -x "$neorex" ] || neorex=$(command -v neorex)
  if [ -n "$REX_BLOCK" ] && [ -z "$NVIM" ] && [ -n "$neorex" ]; then
    "$neorex" "$@"
  else
    command nvim "$@"
  fi
}
```

`command nvim` is still plain Neovim in Rex.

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

A Space's session on the left, its notes on the right and the prompt
under them, in Rex (above) and in Neovide (below):

![A Space in Rex: its session, its notes and the prompt](../images/spaces-rex.png)

![A Space in Neovide: its session, its notes and the prompt](../images/spaces-neovide.png)

`:Titan spaces` lists them: ⚑ needs you, … working, ✗ its worktree is
gone. Opening one goes to its session; one that ended starts again and
carries its last conversation on.

`:Titan space delete` takes a Space you no longer use out of the list. It
asks first: delete only the Space (its worktree and session stay), or its
worktree too (its session ends and what isn't committed there is lost; its
branch keeps every commit).

`:Titan board` shows where the work stands in the Space in view (or one you
pick): its goal, what's committed on its branch, what isn't committed yet,
and the change since it started.

| Key | What it does |
|---|---|
| `r` | Reads it again |
| `o` | Opens the Space's session |
| `q` | Closes it |

A board opens in its Space's tab page.

The worktree stays when its session ends. When the work is merged, remove
it with `git worktree remove`. titand keeps its Spaces in `spaces.json`,
beside its state.

### Space notes

`:Titan note` opens the note of the Space in view (or one you pick), made
from a template the first time: `## Goal`, `## Steer`, `## Plan`, `## Log`
and `## Decisions`. It is a Markdown file at
`folder/<group>/<project folder>/<space name>.md`, outside the worktree,
so it is never committed and outlives the Space.

Saving the note sends the Space's session the lines that are new under
`## Steer`. The session keeps `## Plan` as a checklist and adds a dated
entry to `## Log` after each change; it never edits `## Steer`. When the
session changes the note, an open buffer of it reloads, and the Space is
marked until you look at it.

```lua
require("titan").setup({
  space_notes = {
    folder = "~/notes/spaces",
    -- { folder, group } pairs: a project under the folder goes in that group; else "other".
    groups = { { "~/work", "work" }, { "~/src", "personal" } },
  },
})
```

### A tab page for each Space

Opening a Space (`:Titan spaces`, `:Titan space <n>`) goes to a tab page of
its own, made the first time, with `:tcd` to the Space's worktree (even
with `follow_folder = false`). Its session, its board and the terminals you
open there stay in it; opening the Space again goes back to that tab. The
tab you came from keeps its folder. `:vert Titan spaces` and `:split Titan
spaces` open the Space in the split they make; `:tab Titan spaces` opens it
in a new tab, which becomes the Space's tab if it has none yet. Under
[neorex](#neorex), which has one tab page, the Space opens where you are.
`space_tabs = false` turns the tab pages off: the Space opens in the window
you are in, as before.

Deleting a Space, here or anywhere else, closes its tab page, so `:restart`
doesn't bring it back; a session you kept is still in `:Titan`. Files and
terminals open there stay as hidden buffers, and a tab page showing a file
with unsaved changes stays open. When a worktree is gone, whatever else was
in it moves to the project's folder: `:restart` can't load a tab page whose
folder is missing, or any after it.

`:Titan space 2` goes to Space 2, `:Titan space next` and `prev` to the one
after and before (round at the ends), and `:Titan space last` back to the
Space you were in before this one. From Lua: `require("titan").go_space(2)`,
`next_space()`, `prev_space()`, `last_space()`. Numbers are places in the
list: when Space 2 is deleted, Space 3 becomes 2.

With `space_keys = true`, `<C-1>`..`<C-9>` go to Space 1..9, `<C-,>` and
`<C-.>` to the one before and after, and `` <C-`> `` back to the last one, in
normal, insert and terminal mode. They take the place of maps of your own on
those keys. Neovide, kitty and Ghostty send these keys to Neovim; most other
terminals don't. If your config runs `:mapclear` after `setup()`, it takes
them away: map them yourself to `:Titan space <n>`, `prev`, `next`, `last`.

### The Spaces strip

`require("titan").tabline_spaces()` gives every Space by number with a mark,
for your tabline: `⚑` needs you, `…` working, `✓` ready or done, `!` an
error, `○` not running, `✗` its worktree is gone. The Space in view (its
session has the cursor, or you are in its tab page) has its name too, under
`TitanSpaceCurrent` (linked to `TabLineSel`); the others are under
`TitanSpace` (linked to `TabLine`). It is made again only when the Spaces,
the sessions or the tab in view change, so it is cheap to call at every
redraw.

With no tabline of your own:

```lua
vim.o.tabline = "%!v:lua.require'titan'.tabline_spaces()"
vim.o.showtabline = 2 -- shown with one tab page too (under neorex there is only one)
```

With a tabline function of your own, put it in front of what it gives:

```lua
function _G.tabline()
  local parts = {}
  -- ... your tabs, skipping Space tabs if you like: vim.t[tab].titan_space
  return require("titan").tabline_spaces() .. table.concat(parts) .. "%#TabLineFill#%T"
end
```

### The window title

While a Space is in view, the window title is `Space: session title`, handy
in Neovide. It is Neovim's `'titlestring'`, so it shows with
`vim.o.title = true`. With no Space in view your own `'titlestring'` comes
back. `space_title = false` leaves it alone.

### Neovide's progress bar

In Neovide, its progress bar (a thin line along the top of the window)
fills while the session in view works, and runs out when the turn ends or
the session waits on you. It says Claude is at it, not how far along. It
goes through Neovim's `Progress` event, so nothing is written in the
message line. `progress = false` turns it off.

### Rex's tabs

In Rex, the session in the prompt shows on the prompt's pane and its tab,
as Rex shows any program that reports its state: a spinner while Claude
works, a mark while it waits on you (a question, a permission), and one
when a turn has ended that you haven't looked at. Under neorex it is the
prompt's own pane; with Neovim alone in Rex, Neovim's. `rex_status =
false` turns it off.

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
`ask = function(prompt, choices, done) ... end`. It also asks before
a Space is deleted, under [neorex](#neorex) too.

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
  markdown = true,       -- titan.nvim draws the feed's Markdown when no Markdown plugin does; false: Neovim's highlighting only
  reader = "mdd",        -- R and :Titan read open this Markdown reader beside Neovim (mddog); false: none
  reader_whole = nil,    -- the reader shows the whole conversation, with pictures; nil: under neorex only
  neorex = true,         -- under neorex, sessions show in mddog panes, and edits, :tab Titan and :Titan share open as panes
  tools = true,          -- :Titan tools may download its pinned mdd and neorex; false: never, the PATH's
  lists = nil,           -- added to vim.ui.select's options for :Titan and :Titan spaces; nil: with Snacks, your picker layout, whole
  side = "right",        -- :Titan side's column: "right" or "left" (:Titan side left|right moves it)
  side_width = 0.4,      -- its width: columns, or a share of the screen when 1 or less
  prompt_height = 6,     -- the prompt's rows when it opens; :resize still changes it
  prompt_share = 0.25,   -- under neorex: the prompt pane's share of the session's place
  space_tabs = true,     -- a Space opens in a tab page of its own, in its worktree; false: where you are
  space_keys = false,    -- true: <C-1>..<C-9>, <C-,>, <C-.>, <C-`> go to Spaces (Neovide, kitty, Ghostty)
  space_notes = false,   -- { folder = "~/notes/spaces", groups = {...} }: a note for each Space (:Titan note)
  space_title = true,    -- while a Space is in view, the window title is "Space: session title"
  progress = true,       -- in Neovide, its progress bar fills while the session in view works
  rex_status = true,     -- in Rex, the prompt's pane and tab show the session working, waiting on you, done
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

- `lua/titan`: the plugin. It talks to `titand` over a Unix socket, one JSON object a line each way. [Its own README](../lua/titan/README.md) says how it is put together and where to add things.
- `crates/titand`: hosts the sessions, keeps them across restarts, and serves their feeds and what needs you to every Neovim connected.
- `crates/titan-helpers`: `titan-agentd`, which keeps the Claude processes running while `titand` restarts, and `titan-mcp`, the MCP server Claude starts for Titan's tools (workers, panes, earlier sessions).
- `crates/titan-core`, `crates/titan-engine`: sessions over Claude Code's stream-json, the feed they build, transcripts, workers and where things live on disk.

## Develop

```sh
cargo build                 # titand and its helpers, in target/debug
cargo test                  # the Rust tests, on a fake Claude
test/run.sh                 # titand + the plugin on the fake Claude, headless
test/run.sh flood           # the same with a flood of output, and how late it drew
nvim --headless -u NONE -l test/bench.lua   # how long the plugin's costly parts take
```

Point Neovim at your checkout to try it (`vim.opt.rtp:prepend("~/src/titan.nvim")`);
the plugin starts the `titand` in its `target/debug` when there's no release
build.
