-- A reply, or the whole conversation, in mddog (https://mddog.dev): a
-- Markdown reader that draws real heading sizes, tables, diagrams and math
-- as pictures, which Neovim's grid of text can't. It runs in a pane beside
-- Neovim: in tmux, Rex, kitty, WezTerm, Ghostty or iTerm2.
--
-- There is one reader, for every session: one file, rewritten each time,
-- which mddog reloads when it changes, so the pane already open shows the
-- new text instead of another opening. It is found again after Neovim
-- restarts: in Rex by its label, in tmux, kitty, Ghostty and iTerm2 by the
-- pane saved beside the file. WezTerm opens a new one each time.
--
-- Once open, it follows: each new reply of the session in view shows in it,
-- and switching sessions shows that one's latest. It closes when Neovim
-- quits.

local R = {}

-- The reader's command; false: none.
R.cmd = "mdd"

local LABEL = "Titan reader"

-- Whether the reader shows the whole conversation (since the last /clear)
-- and keeps it whole as replies come, instead of one reply at a time.
R.whole = false
-- fetch(key, done(text)): the whole conversation of session `key`; set by
-- titan's init.
R.fetch = nil

-- Whether the reader was opened (R) in this Neovim, so replies follow.
R.following = false
-- The session in view, whose replies the reader follows.
R.current = nil

local function dir()
  local d = vim.fn.stdpath("cache") .. "/titan/read"
  vim.fn.mkdir(d, "p")
  return d
end

-- The file the reader shows (the same for every session).
function R.file()
  return dir() .. "/reader.md"
end

-- The pane last opened, kept beside the file for after a restart.
local function saved()
  local ok, pane = pcall(function()
    return vim.json.decode(table.concat(vim.fn.readfile(dir() .. "/pane.json"), "\n"))
  end)
  return ok and type(pane) == "table" and pane or nil
end

local function save(pane)
  pcall(vim.fn.writefile, { vim.json.encode(pane) }, dir() .. "/pane.json")
end

local function run(args)
  local ok, res = pcall(function()
    return vim.system(args, { text = true }):wait(3000)
  end)
  if not ok or not res or res.code ~= 0 then
    return nil, ok and res and vim.trim((res.stderr or "") .. (res.stdout or "")) or tostring(res)
  end
  return vim.trim(res.stdout or "")
end

-- Rex's own command: on PATH, else the one its server installs.
local function rex()
  local on_path = vim.fn.exepath("rex")
  if on_path ~= "" then
    return on_path
  end
  local at = vim.fn.expand("~/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex")
  return vim.fn.executable(at) == 1 and at or nil
end

-- The reader already open in Rex: the block with its label, in the window
-- of this Neovim's block when there is one.
local function rex_reader()
  local out = vim.env.REX_BLOCK and rex() and run({ rex(), "block", "ls", "--json", "--short=false" })
  local ok, said = pcall(vim.json.decode, out or "")
  if not ok or type(said) ~= "table" or type(said.blocks) ~= "table" then
    return nil
  end
  local window
  for _, b in ipairs(said.blocks) do
    if b.block_id == vim.env.REX_BLOCK then
      window = b.window_id
    end
  end
  for _, b in ipairs(said.blocks) do
    if b.label == LABEL and (window == nil or b.window_id == window) then
      return { kind = "rex", id = b.block_id }
    end
  end
end

-- AppleScript, `argv` passed to its run handler: Ghostty and iTerm2 open,
-- find and close their panes so. What it returns, or nil and why not.
local function osascript(script, argv)
  return run({ "osascript", "-e", script, unpack(argv or {}) })
end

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

local function in_ghostty()
  return vim.env.TERM_PROGRAM == "ghostty"
end

local function in_iterm()
  return vim.env.ITERM_SESSION_ID ~= nil and vim.env.ITERM_SESSION_ID ~= ""
end

local function in_tmux()
  return vim.env.TMUX ~= nil and vim.env.TMUX ~= ""
end

local function in_rex()
  return vim.env.REX_BLOCK ~= nil and vim.env.REX_BLOCK ~= ""
end

local function in_kitty()
  return vim.env.KITTY_WINDOW_ID ~= nil and vim.env.KITTY_WINDOW_ID ~= ""
end

-- The argv as one line a shell (Ghostty) or iTerm2 splits back into it.
local function line(argv)
  return table.concat(vim.tbl_map(vim.fn.shellescape, argv), " ")
end

-- Whether a pane opened before is still there.
local function alive(pane)
  if not pane or not pane.id then
    return false
  end
  -- Only a pane of the terminal Neovim is in counts: one saved in Rex
  -- isn't the reader of a Neovim in kitty.
  if pane.kind == "tmux" and in_tmux() then
    return run({ "tmux", "display-message", "-p", "-t", pane.id, "#{pane_id}" }) ~= nil
  elseif pane.kind == "rex" and in_rex() and rex() then
    return run({ rex(), "capture", "-b", pane.id }) ~= nil
  elseif pane.kind == "ghostty" and in_ghostty() then
    return osascript(GHOSTTY_ALIVE, { pane.id }) == "true"
  elseif pane.kind == "iterm" and in_iterm() then
    return osascript(ITERM_ALIVE, { pane.id }) == "true"
  elseif pane.kind == "kitty" and in_kitty() then
    return run({ "kitten", "@", "ls", "--match", "id:" .. pane.id }) ~= nil
  end
  return false
end

-- Opens `exe file` beside Neovim. The pane, or nil and why not.
local function open_pane(exe, file, editor)
  local argv = { "/usr/bin/env", "EDITOR=" .. editor, exe, file }
  if in_tmux() then
    local id, err = run({ "tmux", "split-window", "-h", "-d", "-P", "-F", "#{pane_id}", unpack(argv) })
    return id and { kind = "tmux", id = id }, err
  end
  if in_rex() and rex() then
    local out, err = run({ rex(), "split", "--json", "--focus=false", "--split", "right", "--label", LABEL, "-b", vim.env.REX_BLOCK, "--", unpack(argv) })
    if not out then
      return nil, err
    end
    local ok, said = pcall(vim.json.decode, out)
    local id = ok and type(said) == "table" and type(said.block_ids) == "table" and said.block_ids[1] or nil
    return { kind = "rex", id = id }
  end
  if in_kitty() then
    local id, err = run({ "kitten", "@", "launch", "--location=vsplit", "--keep-focus", unpack(argv) })
    return id and { kind = "kitty", id = id }, err
  end
  if vim.env.WEZTERM_PANE and vim.env.WEZTERM_PANE ~= "" then
    local id, err = run({ "wezterm", "cli", "split-pane", "--right", "--", unpack(argv) })
    if id then
      run({ "wezterm", "cli", "activate-pane", "--pane-id", vim.env.WEZTERM_PANE })
    end
    return id and { kind = "wezterm", id = id }, err
  end
  if in_ghostty() then
    local tty = own_tty()
    if not tty then
      return nil, "couldn't tell which Ghostty terminal Neovim is in"
    end
    local id, err = osascript(GHOSTTY_OPEN, { tty, line(argv) })
    return id and id ~= "" and { kind = "ghostty", id = id } or nil, err
  end
  if in_iterm() then
    local here = vim.env.ITERM_SESSION_ID:match(":(.+)$") or vim.env.ITERM_SESSION_ID
    local id, err = osascript(ITERM_OPEN, { here, line(argv) })
    return id and id ~= "" and { kind = "iterm", id = id } or nil, err
  end
  return nil, "the reader opens beside Neovim in tmux, Rex, kitty, WezTerm, Ghostty or iTerm2"
end

-- mddog shows only pictures inside a root folder (here the home folder),
-- and reads a path starting with / from that root. A picture's absolute
-- path becomes a file:// link, which it takes; one outside home is copied
-- beside the reader's file first.
function R.local_images(text)
  local home = vim.uv.os_homedir() or vim.env.HOME or ""
  return (text:gsub("(!%[[^%]]*%]%()([^%)%s]+)", function(head, path)
    -- A link's spaces and brackets come escaped (%20).
    path = path:gsub("%%(%x%x)", function(h)
      return string.char(tonumber(h, 16))
    end)
    if path:sub(1, 2) == "~/" then
      path = home .. path:sub(2)
    end
    if path:sub(1, 1) ~= "/" or vim.fn.filereadable(path) == 0 then
      return nil
    end
    if home == "" or not vim.startswith(path, home .. "/") then
      local copy = dir() .. "/img/" .. vim.fn.sha256(path):sub(1, 16) .. "." .. (path:match("%.(%w+)$") or "png")
      vim.fn.mkdir(dir() .. "/img", "p")
      -- Copied once: its name is a hash of where it is.
      if not vim.uv.fs_stat(copy) and not vim.uv.fs_copyfile(path, copy) then
        return nil
      end
      path = copy
    end
    -- vim.uri on Neovim 0.13, vim.uri_from_fname before.
    local from_fname = type(vim.uri) == "table" and vim.uri.from_fname or vim.uri_from_fname
    return head .. from_fname(path)
  end))
end

-- Pictures whose path the person typed in a message (a screenshot's,
-- spaces as "\ "), when the file is there: shown at the end of that
-- message, in the whole conversation's Markdown (## You sections).
local PICTURE = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

local function typed_paths(line)
  local found = {}
  local held = line:gsub("\\ ", "\1")
  for raw in held:gmatch("(~?/[^%s'\"`<>]+)") do
    local path = raw:gsub("\1", " "):gsub("[%.,;:!%?%)%]]+$", "")
    local ext = (path:match("%.(%w+)$") or ""):lower()
    if PICTURE[ext] then
      local full = path:sub(1, 2) == "~/" and ((vim.uv.os_homedir() or "") .. path:sub(2)) or path
      if vim.fn.filereadable(full) == 1 then
        found[#found + 1] = full
      end
    end
  end
  return found
end

function R.typed_pictures(text)
  local out, section, under, read = {}, nil, {}, {}
  local function put_under()
    local seen = {}
    for _, path in ipairs(under) do
      -- Once each; and not one Claude read under the message: the
      -- picture its Read hands back shows already.
      if not seen[path] and not read[path] then
        seen[path] = true
        out[#out + 1] = "![](" .. path:gsub("[ %(%)]", function(c)
          return ("%%%02X"):format(c:byte())
        end) .. ")"
        out[#out + 1] = ""
      end
    end
    under, read = {}, {}
  end
  for line in (text .. "\n"):gmatch("(.-)\n") do
    if line:match("^## ") then
      put_under()
      section = line:sub(4)
    elseif section == "You" then
      local tool, arg = line:match("^%- (%u[%w_]*): (.*)$")
      if tool == "Read" then
        read[arg] = true
      elseif not tool and not line:match("^!%[") then
        -- The person's own words: not a tool's row, nor a picture's link
        -- the export put there.
        vim.list_extend(under, typed_paths(line))
      end
    end
    out[#out + 1] = line
  end
  put_under()
  return (table.concat(out, "\n"):gsub("\n+$", "\n"))
end

local function write(text)
  text = R.local_images(text)
  local file = R.file()
  -- Written in place, so a reader watching the file sees it change.
  local f = io.open(file, "w")
  if not f then
    return nil
  end
  f:write(text)
  f:close()
  return file
end

-- A new reply of session `key`, or the latest of a session just shown:
-- in the reader, when it was opened and `key` is the session in view.
-- With R.whole, the whole conversation instead, fetched again; a /clear
-- (`text` nil) starts it over.
function R.follow(key, text)
  if not (R.following and R.cmd and key == R.current) then
    return
  end
  if R.whole and R.fetch then
    return R.fetch(key, function(whole)
      if key == R.current and type(whole) == "string" then
        write(whole)
      end
    end)
  end
  if type(text) == "string" and vim.trim(text) ~= "" then
    write(text)
  end
end

-- The reader's program: titan.nvim's own mdd (tools.lua) when the reader
-- is "mdd" and that's installed, else R.cmd on the PATH; nil when neither.
function R.exe()
  if not R.cmd then
    return nil
  end
  local own = R.cmd == "mdd" and require("titan.tools").path("mdd")
  local exe = own or vim.fn.exepath(R.cmd)
  return exe ~= "" and exe or nil
end

-- Shows `text` (Markdown) in the reader, opening it if it isn't open.
function R.show(text)
  if not R.cmd then
    return vim.notify("Titan: the reader is off (reader = false)")
  end
  local exe = R.exe()
  if not exe then
    local where = R.cmd == "mdd" and ":Titan tools installs it" or "https://mddog.dev"
    return vim.notify(("Titan: the reader needs %s, mddog's reader: %s"):format(R.cmd, where), vim.log.levels.WARN)
  end
  local file = write(text)
  if not file then
    return vim.notify("Titan: couldn't write " .. R.file(), vim.log.levels.ERROR)
  end
  R.following = true
  if (vim.env.REX_BLOCK and rex_reader()) or alive(saved()) then
    return
  end
  -- mddog's `e` opens $EDITOR, else vi; a pane may not get the shell's.
  local editor = (vim.env.EDITOR and vim.env.EDITOR ~= "") and vim.env.EDITOR or vim.v.progpath
  local pane, err = open_pane(exe, file, editor)
  if not pane then
    return vim.notify("Titan: " .. (err or "couldn't open the reader"), vim.log.levels.WARN)
  end
  save(pane)
end

-- The reader opened here closes when Neovim quits.
function R.close()
  if not R.following then
    return
  end
  local pane = (vim.env.REX_BLOCK and rex_reader()) or saved()
  if pane and pane.kind == "rex" and rex() then
    run({ rex(), "block", "close", pane.id })
  elseif pane and pane.kind == "tmux" and in_tmux() then
    run({ "tmux", "kill-pane", "-t", pane.id })
  elseif pane and pane.kind == "kitty" and in_kitty() then
    run({ "kitten", "@", "close-window", "--match", "id:" .. pane.id })
  elseif pane and pane.kind == "ghostty" and in_ghostty() then
    osascript(GHOSTTY_CLOSE, { pane.id })
  elseif pane and pane.kind == "iterm" and in_iterm() then
    osascript(ITERM_CLOSE, { pane.id })
  end
end

-- For view.lua: runs a command (the output, or nil and why), and Rex's
-- own command.
R.run = run
R.rex = rex

vim.api.nvim_create_autocmd("VimLeavePre", {
  group = vim.api.nvim_create_augroup("titan_reader", { clear = true }),
  callback = function()
    pcall(R.close)
  end,
})

return R
