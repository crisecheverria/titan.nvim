-- The socket to titand: starts titand when nothing answers, sends requests,
-- and tells the parts that asked what comes back.
--
-- It is state.lua's table with functions: C:request sends, C.on listens.
-- Feeds get their own session's lines (Feed:receive); everything else goes
-- to those listening, so this file knows none of them.

local Build = require("titan.build")
local Config = require("titan.config")
local Titand = require("titan.titand")
local C = require("titan.state")

local uv = vim.uv

local function socket()
  return Config.values.socket or Titand.default_socket()
end

-- Sends `op`; `callback(answer)` once titand answers it.
function C:request(op, callback)
  if callback then
    self.next_req = self.next_req + 1
    op.req = self.next_req
    self.waiting[op.req] = callback
  end
  local line = vim.json.encode(op) .. "\n"
  if self.pipe and not self.connecting then
    self.pipe:write(line)
  else
    self.outbox[#self.outbox + 1] = line
    C.connect()
  end
end

function C:closed(key)
  self.feeds[key] = nil
  self:request({ op = "close_view", session = key })
end

-- type -> the functions called with each message of it.
local listeners = {}

-- `heard(message)` for each message of `type` titand sends (sessions,
-- spaces, event, ask, show), after state.lua has what it says.
function C.on(type, heard)
  listeners[type] = listeners[type] or {}
  table.insert(listeners[type], heard)
end

-- What titand says of one session, for its feed.
local FOR_FEED = { reset = true, append = true, update = true, stream = true, stream_set = true, status = true }

local function on_line(m)
  local t = m.type
  if m.session and C.feeds[m.session] and FOR_FEED[t] then
    C.feeds[m.session]:receive(m)
  elseif t == "sessions" then
    C.sessions = m.sessions
    vim.cmd("redrawstatus")
  elseif t == "spaces" then
    C.spaces = m.spaces
  elseif t == "hello" then
    if C.restarting then
      C.restarting = false
      vim.notify("Titan: titand restarted")
    end
  elseif t == "error" then
    vim.notify("Titan: " .. (m.error or "?"), vim.log.levels.ERROR)
  end
  for _, heard in ipairs(listeners[t] or {}) do
    heard(m)
  end
  if m.req and C.waiting[m.req] then
    local cb = C.waiting[m.req]
    C.waiting[m.req] = nil
    cb(m)
  end
end

local partial = {} -- the pieces of a line not yet whole

local function on_data(chunk)
  local lines, from = {}, 1
  while true do
    local nl = chunk:find("\n", from, true)
    partial[#partial + 1] = chunk:sub(from, nl and nl - 1 or -1)
    if not nl then
      break
    end
    local ok, m = pcall(vim.json.decode, table.concat(partial), { luanil = { object = true, array = true } })
    partial, from = {}, nl + 1
    if ok then
      lines[#lines + 1] = m
    end
  end
  if #lines > 0 then
    vim.schedule(function()
      for _, m in ipairs(lines) do
        on_line(m)
      end
    end)
  end
end

local function lost()
  C.pipe = nil
  C.connecting = false
  C.waiting = {}
  partial = {}
  vim.schedule(function()
    if C.restarting then
      -- It ended as asked: start the one on disk and come back to it.
      return C.connect()
    end
    vim.notify("Titan: lost titand", vim.log.levels.WARN)
  end)
end

-- How often a titand just started is tried before giving up, and how long
-- between tries: a debug build with many sessions takes a moment to listen.
local TRIES, TRY_MS = 20, 250

-- `tries`: how many times a titand this started has been tried so far.
function C.connect(tries)
  if C.pipe or C.connecting then
    return
  end
  C.connecting = true
  local pipe = uv.new_pipe(false)
  pipe:connect(socket(), function(err)
    if err then
      pipe:close()
      C.connecting = false
      vim.schedule(function()
        if not tries and Config.values.cmd and vim.fn.executable(Config.values.cmd[1]) == 0 and Titand.buildable() then
          -- Never built: build it here, then start it.
          return Build.build(function()
            C.connect()
          end)
        elseif not tries and Config.values.cmd then
          -- Not running: start it, and try again once it listens.
          -- No pipes to this Neovim: titand outlives it, and would end
          -- at its next message, written to a closed one.
          local ok = pcall(vim.system, Config.values.cmd, { detach = true, stdout = false, stderr = false })
          if not ok then
            C.restarting = false
            return vim.notify("Titan: couldn't start " .. table.concat(Config.values.cmd, " "), vim.log.levels.ERROR)
          end
          vim.defer_fn(function()
            C.connect(1)
          end, TRY_MS)
        elseif (tries or 0) < TRIES then
          -- Starting, or started by something else: try again for a while.
          vim.defer_fn(function()
            C.connect((tries or 0) + 1)
          end, TRY_MS)
        else
          C.restarting = false
          vim.notify("Titan: titand doesn't answer on " .. socket() .. ": " .. err, vim.log.levels.ERROR)
        end
      end)
      return
    end
    C.pipe = pipe
    C.connecting = false
    -- New panes open in Rex beside this Neovim, and notifications wait
    -- while it has the focus.
    -- (os.getenv, not vim.env: this runs in a fast event.)
    local block, pane = os.getenv("REX_BLOCK"), os.getenv("TMUX_PANE")
    if (block and block ~= "") or (pane and pane ~= "") then
      pipe:write(vim.json.encode({ op = "here", rex_block = block, tmux_pane = pane }) .. "\n")
    end
    local focus = { op = "focus", focused = true, rex_block = block, tmux_pane = pane }
    pipe:write(vim.json.encode(focus) .. "\n")
    for _, line in ipairs(C.outbox) do
      pipe:write(line)
    end
    C.outbox = {}
    -- Feeds open from before a lost connection come back.
    for key in pairs(C.feeds) do
      pipe:write(vim.json.encode({ op = "open", session = key }) .. "\n")
    end
    pipe:read_start(function(rerr, chunk)
      if rerr or not chunk then
        pipe:close()
        return lost()
      end
      on_data(chunk)
    end)
  end)
end

-- Tells titand whether this Neovim has the focus: it posts notifications
-- while none has, and opens new panes beside the one that has.
function C.tell_focus(focused)
  if not C.pipe then
    return
  end
  local focus = { op = "focus", focused = focused, rex_block = vim.env.REX_BLOCK, tmux_pane = vim.env.TMUX_PANE }
  C:request(focus)
end

-- :Titan restart: titand ends and the one on disk is started, as after a
-- rebuild. Its sessions keep running in titan-agentd meanwhile, and the
-- feeds open here come back. A titand from before `quit` says it can't.
function C.restart()
  if not Config.values.cmd then
    return vim.notify("Titan: nothing to start titand with (setup's cmd)", vim.log.levels.ERROR)
  end
  C.restarting = true
  C:request({ op = "quit" }, function(m)
    if m.type == "error" then
      C.restarting = false
      vim.notify("Titan: this titand is older than :Titan restart. Stop it once with `pkill -x titand`; the next :Titan starts the new one.", vim.log.levels.WARN)
    end
  end)
end

return C
