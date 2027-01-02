-- Rex's marks for the session in a prompt: working, waiting on you, done.
-- Rex shows a program's status (OSC 7501, its Program Status Protocol) on
-- the pane's header and its tab: a spinner while Claude works, a mark while
-- it waits on you, and one when a turn has ended that you haven't seen.
--
-- Under neorex each Neovim window is a Rex pane with a terminal of its own,
-- which Neovim doesn't write to: the status is written to the terminal of
-- the pane showing the prompt. Neovim alone in Rex writes it to its own.
-- Only what changed is sent, and only for a session whose prompt is shown.

local Config = require("titan.config")
local Rex = require("titan.rex")

local M = {}

-- For checks to replace: running a command (run.lua), Rex's command, and
-- writing to a terminal (`path` nil: Neovim's own).
M.run = require("titan.run")
M.exe = Rex.exe
-- Whether Neovim draws in a terminal: a headless one (a script, a check)
-- has none of its own to write to.
function M.has_ui()
  return #vim.api.nvim_list_uis() > 0
end
function M.write(path, bytes)
  if not path then
    return pcall(vim.api.nvim_chan_send, 2, bytes)
  end
  local fd = vim.uv.fs_open(path, "w", 0)
  if not fd then
    return false
  end
  local ok = vim.uv.fs_write(fd, bytes)
  vim.uv.fs_close(fd)
  return ok ~= nil
end

-- What was last sent: the session and its report.
local last
-- block -> the terminal device of the program in it.
local ttys = {}

-- One line, without control characters, short: as the protocol asks.
local function line(text)
  text = tostring(text or ""):gsub("%c", " "):gsub("%s+", " ")
  text = vim.trim(text)
  if vim.fn.strchars(text) > 100 then
    text = vim.fn.strcharpart(text, 0, 99) .. "…"
  end
  return text
end

-- The session's state for Rex: idle, working, blocked or done, with its
-- kind and message. Done is a turn that ended (it was working) and stays
-- until the next turn or you.
function M.state(feed)
  local st = feed.status or {}
  local waiting = feed.pending and feed:pending() or nil
  local item = waiting and waiting.item
  local who = st.agent or "Claude"
  local state, kind, msg
  if item and type(item.questions) == "table" and #item.questions > 0 then
    state, kind, msg = "blocked", "question", who .. " asks you"
  elseif item then
    state, kind, msg = "blocked", "permission", ("%s wants: %s"):format(item.name or who, item.description or item.text or "")
  elseif st.needs_you then
    state, msg = "blocked", st.why or who .. " waits on you"
  elseif feed.busy and feed:busy() then
    state, msg = "working", (st.state == "working" and st.activity and st.activity ~= "") and st.activity or "working"
  elseif feed.rex_state == "working" or feed.rex_state == "done" then
    state, msg = "done", who .. " is done"
  else
    state = "idle"
  end
  feed.rex_state = state
  return state, kind, msg and line(msg) or nil
end

-- The OSC 7501 report for the session.
function M.report(feed)
  local state, kind, msg = M.state(feed)
  local parts = { "state=" .. state, "app=claude-code" }
  if kind then
    parts[#parts + 1] = "kind=" .. kind
  end
  local title = line((feed.status or {}).title or "")
  if title ~= "" then
    parts[#parts + 1] = "title=" .. vim.base64.encode(title)
  end
  if msg and msg ~= "" then
    parts[#parts + 1] = "msg=" .. vim.base64.encode(msg)
  end
  return "\27]7501;" .. table.concat(parts, ":") .. "\27\\"
end

-- The terminal of the Rex pane showing `buf` (by its label, the tail of
-- its name, as neorex gives it): `done(path, block)`, nil when not found.
local function tty_of(buf, done)
  local exe = M.exe()
  if not exe then
    return done(nil)
  end
  local label = vim.api.nvim_buf_get_name(buf):match("([^/]+)$")
  M.run({ exe, "block", "ls", "--json", "--short=false" }, function(out)
    local ok, said = pcall(vim.json.decode, out or "")
    local block = ok and type(said) == "table" and Rex.labelled(said.blocks, label) or nil
    if not block then
      return done(nil)
    end
    if ttys[block] then
      return done(ttys[block], block)
    end
    M.run({ exe, "block", "call", "-b", block, "process" }, function(proc)
      local okp, p = pcall(vim.json.decode, proc or "")
      local pid = okp and type(p) == "table" and type(p.foreground) == "table" and p.foreground.pid or nil
      if not pid then
        return done(nil)
      end
      M.run({ "ps", "-o", "tty=", "-p", tostring(pid) }, function(tty)
        tty = tty and vim.trim(tty) or ""
        if tty == "" or tty:find("?", 1, true) then
          return done(nil)
        end
        ttys[block] = "/dev/" .. tty
        done(ttys[block], block)
      end)
    end)
  end)
end

-- Sends Rex the session's state, when it changed and its prompt is shown.
function M.refresh(feed)
  if Config.values.rex_status == false or not vim.env.REX_BLOCK or not feed.prompt then
    return
  end
  if #vim.fn.win_findbuf(feed.prompt) == 0 then
    return
  end
  local report = M.report(feed)
  local now = feed.key .. report
  if now == last then
    return
  end
  last = now
  if not Config.neorex() then
    return M.has_ui() and M.write(nil, report)
  end
  tty_of(feed.prompt, function(path, block)
    -- Something newer was sent meanwhile: that one stands.
    if not path or last ~= now then
      return
    end
    if not M.write(path, report) and block then
      ttys[block] = nil
      last = nil
    end
  end)
end

-- For checks: forget what was sent and found.
function M.reset()
  last, ttys = nil, {}
end

return M
