-- The session in view's MCP servers, as Claude reported them when it started:
-- each with how it connected and, opened with <CR>, its tools. `s` opens an
-- interactive `claude` in the session's folder, as its account, with /mcp,
-- to sign in to a server or fix one; the session takes it in once restarted.

local Client = require("titan.client")
local List = require("titan.list")
local Panel = require("titan.panel")

local M = {}

local panel
local of -- the session whose servers these are
local reply -- what titand said of them
local unfolded = {} -- server name -> whether its tools show
local at_row = {} -- row -> the server on it

local MARKS = { connected = "✓", ["needs-auth"] = "⚑", failed = "✗", pending = "…" }
local WORDS = { connected = "connected", ["needs-auth"] = "needs sign-in", failed = "failed", pending = "connecting" }

function M.draw()
  local m = reply
  if not panel:valid() or not m then
    return
  end
  local s = List.by_key(of) or {}
  local lines = { ("MCP servers of %s  (<CR> tools · s sign in with /mcp · r refresh · q close)"):format(s.title or of), "" }
  local rows = {}
  local servers = m.servers or {}
  if #servers == 0 then
    lines[#lines + 1] = m.started and "  none: this session has no MCP servers" or ("  not known yet: the session hasn't started %s (send it a message)"):format(List.agent(of))
  end
  local width = 0
  for _, sv in ipairs(servers) do
    width = math.max(width, vim.fn.strdisplaywidth(sv.name))
  end
  for _, sv in ipairs(servers) do
    local n = #(sv.tools or {})
    local state = WORDS[sv.status] or sv.status
    local tools = n > 0 and (" · %d tool%s"):format(n, n == 1 and "" or "s") or ""
    lines[#lines + 1] = ("  %s %s%s  %s%s"):format(MARKS[sv.status] or "?", sv.name, (" "):rep(width - vim.fn.strdisplaywidth(sv.name)), state, tools)
    rows[#lines] = sv
    if unfolded[sv.name] then
      for _, t in ipairs(sv.tools or {}) do
        lines[#lines + 1] = "      " .. t
        rows[#lines] = sv
      end
    end
  end
  at_row = rows
  panel:fill(lines)
end

function M.refresh()
  if not of then
    return
  end
  Client:request({ op = "mcp", session = of }, function(m)
    if m.type == "mcp" then
      reply = m
      M.draw()
    end
  end)
end

-- An interactive claude where the session runs, as its account: /mcp there
-- signs in to a server or shows why one failed.
local function sign_in()
  local who = List.agent(of)
  if who ~= "Claude" then
    return vim.notify(("Titan: %s signs in to its own MCP servers, in its own program"):format(who))
  end
  local m = reply or {}
  local cwd = m.cwd and m.cwd ~= vim.NIL and m.cwd or vim.fn.getcwd()
  local cmd = { "env", "-u", "CLAUDECODE" }
  if m.config_dir and m.config_dir ~= vim.NIL then
    cmd[#cmd + 1] = "CLAUDE_CONFIG_DIR=" .. m.config_dir
  else
    vim.list_extend(cmd, { "-u", "CLAUDE_CONFIG_DIR" })
  end
  vim.list_extend(cmd, { "claude", "/mcp" })
  vim.cmd("botright 20split | enew")
  vim.fn.jobstart(cmd, { term = true, cwd = cwd })
  vim.cmd("startinsert")
  vim.notify("Titan: sign in with /mcp here, then restart the session (or start a new one) to use the server")
end

panel = Panel.new("titan://mcp", "titanmcp", {
  ["<CR>"] = function()
    local sv = at_row[Panel.row()]
    if sv then
      unfolded[sv.name] = not unfolded[sv.name]
      M.draw()
    end
  end,
  s = sign_in,
  r = M.refresh,
})

function M.open()
  local feed = List.need_feed()
  if not feed then
    return
  end
  if of ~= feed.key then
    unfolded, reply = {}, nil
  end
  of = feed.key
  panel:show(12)
  M.refresh()
end

return M
