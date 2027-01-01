# How titan.nvim is put together

titand hosts the Claude sessions and does the thinking. This plugin shows
them in Neovim, and sends back what you type and answer.

```
titand  --lines over a socket-->  client  -->  a feed's queue  -->  its buffer
                                         \-->  state, then whoever listens
titand  <--C:request({ op = ... })--  anything you do
```

## The rules

1. The modules are in six layers, below. A module uses modules of its own
   layer or a lower one, never a higher one, and no two use each other in a
   circle.
2. Nothing in here uses `require("titan")`, the public face. It is for your
   config and for scripts.
3. What titand says goes up by listening, not by calling up: a module that
   cares does `Client.on("sessions", f)`, so `client.lua` knows none of them.
4. Settings are read from `config.lua` when they are needed. A module that
   keeps one for itself takes it with `Config.apply(f)`, which runs again at
   each `setup()`.
5. A file holds one concern and is at most 500 lines.

`test/architecture.lua` checks them against the tables below, so a new
file has to be added to them. What it checks, and what is left to the
person reading a change:

- Rules 1 and 2: whole.
- Rule 3: that `client.lua`, and all it uses, is layer 1 and `build`.
- Rule 4: that `Config.values` (or `require("titan.config").values`) is
  not read at a module's top level, outside a function, and is replaced
  only in `config.lua` and `init.lua`. A setting read in a function and
  then kept (in a table, a closure, an open feed) isn't seen: check those
  by hand. So is `Config["values"]`.
- Rule 5: the 500 lines. Whether a file holds one concern isn't checked.

Two things are too big for a file: a feed and the mddog view. Each is one
table of functions (`feed/base.lua`, `view/base.lua`) which the files in its
folder add to, one concern each. `function F:winbar` is written in one
place; search for that.

## 1. Basics

No sessions, no windows of Titan's.

| Module | What it is for |
|---|---|
| `state` | What this Neovim knows of titand: plain data |
| `config` | `setup()`'s options and their defaults; whether neorex runs this Neovim |
| `titand` | Where titand's program, sources and socket are |
| `tools` | mddog's reader and neorex, pinned: downloading them (`:Titan tools`) |
| `run` | Runs a command, waiting for it or not |
| `rex` | Rex's panes, through its own command |
| `mddog` | The files mddog shows, and pictures as links it draws |
| `panel` | A small buffer of rows with keys: the inbox, workers, workflows, MCP, a board |
| `own_ui` | `vim.ui` as it was before neorex took it |
| `drop` | A paste that is only paths to files; a copied picture saved to attach |

## 2. Talking to titand

| Module | What it is for |
|---|---|
| `client` | The socket: connecting, starting titand, requests, listening |
| `build` | `:Titan build` |
| `list` | The sessions as last listed: order, counts, the one in view |
| `conversation` | A session's whole conversation as Markdown |
| `strip` | The Spaces strip for the tabline, the window title, and which Space is in view |
| `progress` | Neovide's progress bar while the session in view works |
| `rex_status` | Rex's marks for the session in a prompt: working, waiting on you, done |

## 3. The conversation outside Neovim

| Module | What it is for |
|---|---|
| `terminals` | Opening a pane beside Neovim in tmux, Rex, kitty, WezTerm, Ghostty, iTerm2 |
| `reader` | `R`: one mddog beside Neovim, following the session in view |
| `view` | Under neorex, a session's pane is mddog: when |
| `view.base` | The panes open, and asking Rex about them |
| `view.text` | The file each shows, with the reply being written |
| `view.place` | Opening it in the feed's place, closing it |
| `view.windows` | Splits and files opened from the prompt go beside it |
| `view.handoff` | mddog's `:` and `i`, handed back to Neovim |

## 4. The feed

| Module | What it is for |
|---|---|
| `feed` | Makes a feed: its buffer, its prompt |
| `feed.base` | The table the files here add to |
| `feed.items` | An item as lines of text; touches no buffer |
| `feed.blocks` | Those lines in the buffer: adding, redrawing, the reply arriving |
| `feed.stream` | titand's lines, drawn in batches |
| `feed.bars` | The bars over the feed and the prompt; the spinner |
| `feed.keys` | The keys |
| `feed.prompt` | Sending, attached files, completion |
| `feed.answers` | Answering a permission or a question |
| `feed.diff` | A change before and after |
| `feed.read` | `R` |
| `feed.jump` | The ↓ Latest button |
| `feed.pictures` | Pictures, on the rows kept for them |
| `feed.windows` | Showing the feed and its prompt, the focus |
| `feed.parked` | Terminals and Space notes that hide with their session |
| `pictures` | Drawing pictures on the screen |
| `markdown` | Titan's own Markdown style: what to draw, and when |
| `markdown.draw` | How each piece of it looks |
| `questions` | Asking Claude's questions, one at a time |
| `ask` | What titan.nvim itself asks: lists, a line to type, confirming |

## 5. What you can do

| Module | What it is for |
|---|---|
| `sessions` | Opening, starting, naming, setting, ending sessions |
| `side` | `:Titan side`: a session in a column at the left or right |
| `share` | Reading, exporting, sharing and carrying on a conversation |
| `inbox` | `:Titan inbox` |
| `workers` | `:Titan workers` |
| `workflows` | `:Titan workflows`: the workflow runs Claude Code's `/workflows` would show |
| `mcp` | `:Titan mcp` |
| `spaces` | Spaces and their board |
| `tabs` | A tab page for each Space; going from one to another |
| `tidy` | After a Space is deleted: its tab page goes, and nothing stays in a worktree that is gone |
| `notes` | `:Titan note`: a Space's note, steering its session on save |
| `notices` | What comes unasked: a session finished, needs you, or asks to run a command |
| `revive` | Titan's windows after `:restart` or a session file |

## 6. The face

| Module | What it is for |
|---|---|
| `init` | `require("titan")`: `setup()`, and each public function and the module it lives in |
| `command` | `:Titan`: each subcommand and the function it runs |
| `health` | `:checkhealth titan`: what titan.nvim needs, and what's missing; it only looks |

## Adding things

- **A `:Titan` subcommand**: a function in the module of layer 5 it belongs
  to, then a line in `command.lua`, and in `init.lua` if scripts should call
  it. `test/api.lua` lists both.
- **A setting**: its default and what it does in `config.lua`.
- **A kind of feed item**: its lines in `feed/items.lua`, its colour in
  `row_color` of `feed/blocks.lua`.
- **A terminal for the reader**: a table in `terminals.lua`.
- **A view of rows**: a `Panel`, as in `workers.lua`, the shortest one.

## Checking

`test/run.sh` runs everything. `test/bench.lua` prints how long the costly
parts take, to compare before and after a change.
