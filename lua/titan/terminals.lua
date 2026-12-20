-- The terminals the reader opens beside Neovim in. Each one knows:
--   here()           whether Neovim is in it
--   open(argv)       runs argv in a pane beside Neovim: its id, or nil and why
--   alive(id)        whether that pane is still there (left out: it can't tell)
--   close(id)        closes it (left out: it can't)
-- To add one, write its table and put it in ORDER.

local Rex = require("titan.rex")
local run = require("titan.run")

local T = {}

-- The label the reader's pane has in Rex.
local LABEL = "Titan reader"

local function set(name)
  return vim.env[name] ~= nil and vim.env[name] ~= ""
end

-- AppleScript, `argv` passed to its run handler: Ghostty and iTerm2 open,
-- find and close their panes so. What it returns, or nil and why not.
local function osascript(script, argv)
  return run({ "osascript", "-e", script, unpack(argv) })
end

-- The argv as one line a shell (Ghostty) or iTerm2 splits back into it.
local function line(argv)
  return table.concat(vim.tbl_map(vim.fn.shellescape, argv), " ")
end

local tmux = {
  here = function()
    return set("TMUX")
  end,
  open = function(argv)
    return run({ "tmux", "split-window", "-h", "-d", "-P", "-F", "#{pane_id}", unpack(argv) })
  end,
  alive = function(id)
    return run({ "tmux", "display-message", "-p", "-t", id, "#{pane_id}" }) ~= nil
  end,
  close = function(id)
    run({ "tmux", "kill-pane", "-t", id })
  end,
}

local rex = {
  here = function()
    return set("REX_BLOCK") and Rex.exe() ~= nil
  end,
  open = function(argv)
    local out, err = run({ Rex.exe(), "split", "--json", "--focus=false", "--split", "right", "--label", LABEL, "-b", vim.env.REX_BLOCK, "--", unpack(argv) })
    if not out then
      return nil, err
    end
    local ok, said = pcall(vim.json.decode, out)
    -- Opened all the same when Rex doesn't say which: found by its label.
    return ok and type(said) == "table" and type(said.block_ids) == "table" and said.block_ids[1] or ""
  end,
  alive = function(id)
    return run({ Rex.exe(), "capture", "-b", id }) ~= nil
  end,
  close = function(id)
    run({ Rex.exe(), "block", "close", id })
  end,
}

local kitty = {
  here = function()
    return set("KITTY_WINDOW_ID")
  end,
  open = function(argv)
    return run({ "kitten", "@", "launch", "--location=vsplit", "--keep-focus", unpack(argv) })
  end,
  alive = function(id)
    return run({ "kitten", "@", "ls", "--match", "id:" .. id }) ~= nil
  end,
  close = function(id)
    run({ "kitten", "@", "close-window", "--match", "id:" .. id })
  end,
}

local wezterm = {
  here = function()
    return set("WEZTERM_PANE")
  end,
  open = function(argv)
    local id, err = run({ "wezterm", "cli", "split-pane", "--right", "--", unpack(argv) })
    if id then
      run({ "wezterm", "cli", "activate-pane", "--pane-id", vim.env.WEZTERM_PANE })
    end
    return id, err
  end,
}

-- The terminal device Neovim draws on: its own, or its parent's (the UI's,
-- when this one is the server it started).
local function own_tty()
  local pid = vim.fn.getpid()
  for _ = 1, 4 do
    local out = run({ "ps", "-o", "tty=,ppid=", "-p", tostring(pid) })
    local tty, ppid = (out or ""):match("^(%S+)%s+(%d+)")
    if not tty then
      return nil
    end
    if tty ~= "??" and tty ~= "-" then
      return "/dev/" .. tty
    end
    pid = tonumber(ppid)
  end
end

-- Ghostty: the terminal Neovim is in, found by its device, split to the
-- right with the reader, and focus given back.
local GHOSTTY_OPEN = [[
on run argv
  tell application "Ghostty"
    set here to first terminal whose tty is (item 1 of argv)
    set config to new surface configuration
    set command of config to (item 2 of argv)
    set reader to split here direction right with configuration config
    focus here
    return id of reader
  end tell
end run]]
local GHOSTTY_ALIVE = [[
on run argv
  tell application "Ghostty" to return exists (first terminal whose id is (item 1 of argv))
end run]]
local GHOSTTY_CLOSE = [[
on run argv
  tell application "Ghostty" to close (first terminal whose id is (item 1 of argv))
end run]]

local ghostty = {
  here = function()
    return vim.env.TERM_PROGRAM == "ghostty"
  end,
  open = function(argv)
    local tty = own_tty()
    if not tty then
      return nil, "couldn't tell which Ghostty terminal Neovim is in"
    end
    local id, err = osascript(GHOSTTY_OPEN, { tty, line(argv) })
    return id ~= "" and id or nil, err
  end,
  alive = function(id)
    return osascript(GHOSTTY_ALIVE, { id }) == "true"
  end,
  close = function(id)
    osascript(GHOSTTY_CLOSE, { id })
  end,
}

-- iTerm2: the session Neovim is in ($ITERM_SESSION_ID ends in its unique
-- id), split to the right with the reader, and selected again.
local ITERM_FIND = [[
on find(want)
  tell application "iTerm2"
    repeat with w in windows
      repeat with t in tabs of w
        repeat with s in sessions of t
          if unique id of s is want then return s
        end repeat
      end repeat
    end repeat
  end tell
  return missing value
end find
]]
local ITERM_OPEN = ITERM_FIND .. [[
on run argv
  set here to find(item 1 of argv)
  if here is missing value then error "no iTerm2 session " & (item 1 of argv)
  tell application "iTerm2"
    tell here to set reader to (split vertically with default profile command (item 2 of argv))
    tell here to select
    return unique id of reader
  end tell
end run]]
local ITERM_ALIVE = ITERM_FIND .. [[
on run argv
  return find(item 1 of argv) is not missing value
end run]]
local ITERM_CLOSE = ITERM_FIND .. [[
on run argv
  set s to find(item 1 of argv)
  if s is not missing value then tell application "iTerm2" to close s
end run]]

local iterm = {
  here = function()
    return set("ITERM_SESSION_ID")
  end,
  open = function(argv)
    local here = vim.env.ITERM_SESSION_ID:match(":(.+)$") or vim.env.ITERM_SESSION_ID
    local id, err = osascript(ITERM_OPEN, { here, line(argv) })
    return id ~= "" and id or nil, err
  end,
  alive = function(id)
    return osascript(ITERM_ALIVE, { id }) == "true"
  end,
  close = function(id)
    osascript(ITERM_CLOSE, { id })
  end,
}

local KINDS = { tmux = tmux, rex = rex, kitty = kitty, wezterm = wezterm, ghostty = ghostty, iterm = iterm }
-- Asked in this order which one Neovim is in: tmux runs inside the others.
local ORDER = { "tmux", "rex", "kitty", "wezterm", "ghostty", "iterm" }

-- The terminal `pane` is in, when Neovim is in it too: one saved in
-- Rex isn't the reader of a Neovim in kitty.
local function own(pane)
  local terminal = pane and pane.id and KINDS[pane.kind]
  return terminal and terminal.here() and terminal or nil
end

-- The reader already open: the pane Rex has by its label, else `saved`, the
-- one an earlier Neovim opened; nil when neither is there any more.
function T.find(saved)
  local block = rex.here() and Rex.labelled(Rex.blocks(), LABEL)
  if block then
    return { kind = "rex", id = block }
  end
  local terminal = own(saved)
  return terminal and terminal.alive and terminal.alive(saved.id) and saved or nil
end

-- Opens argv beside Neovim: { kind, id }, or nil and why not.
function T.open(argv)
  for _, kind in ipairs(ORDER) do
    if KINDS[kind].here() then
      local id, err = KINDS[kind].open(argv)
      return id and { kind = kind, id = id }, err
    end
  end
  return nil, "the reader opens beside Neovim in tmux, Rex, kitty, WezTerm, Ghostty or iTerm2"
end

-- Closes the reader's pane, `saved` or the one Rex has by its label.
function T.close(saved)
  local block = rex.here() and Rex.labelled(Rex.blocks(), LABEL)
  if block then
    return rex.close(block)
  end
  local terminal = own(saved)
  if terminal and terminal.close then
    terminal.close(saved.id)
  end
end

return T
