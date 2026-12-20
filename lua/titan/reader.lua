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

local Config = require("titan.config")
local Conversation = require("titan.conversation")
local Mddog = require("titan.mddog")
local Terminals = require("titan.terminals")
local Tools = require("titan.tools")

local R = {}

-- The reader's command; false: none.
Config.apply(function(config)
  R.cmd = config.reader or false
end)

-- Whether the reader shows the whole conversation (since the last /clear)
-- and keeps it whole as replies come, instead of one reply at a time.
R.whole = false
-- fetch(key, done(text)): the whole conversation of session `key`.
R.fetch = Conversation.whole

-- Whether the reader was opened (R) in this Neovim, so replies follow.
R.following = false
-- The session in view, whose replies the reader follows.
R.current = nil

R.local_images, R.typed_pictures = Mddog.local_images, Mddog.typed_pictures

-- The file the reader shows (the same for every session).
function R.file()
  return Mddog.dir() .. "/reader.md"
end

-- The pane last opened, kept beside the file for after a restart.
local function saved()
  local ok, pane = pcall(function()
    return vim.json.decode(table.concat(vim.fn.readfile(Mddog.dir() .. "/pane.json"), "\n"))
  end)
  return ok and type(pane) == "table" and pane or nil
end

local function save(pane)
  pcall(vim.fn.writefile, { vim.json.encode(pane) }, Mddog.dir() .. "/pane.json")
end

local function write(text)
  return Mddog.write(R.file(), text)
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
  local own = R.cmd == "mdd" and Tools.path("mdd")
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
  if Terminals.find(saved()) then
    return
  end
  local pane, err = Terminals.open({ "/usr/bin/env", "EDITOR=" .. Mddog.editor(), exe, file })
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
  Terminals.close(saved())
end

vim.api.nvim_create_autocmd("VimLeavePre", {
  group = vim.api.nvim_create_augroup("titan_reader", { clear = true }),
  callback = function()
    pcall(R.close)
  end,
})

return R
