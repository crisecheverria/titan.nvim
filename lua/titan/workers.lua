-- The session in view's workers and checks: its summary (worker_ledger),
-- the workers it started, and its timers and watches, which `x` stops.

local Client = require("titan.client")
local List = require("titan.list")
local Panel = require("titan.panel")
local Sessions = require("titan.sessions")
local State = require("titan.state")

local W = {}

local panel
local of -- the session whose workers these are
local at_row = {} -- row -> the worker or the check on it

function W.draw()
  if not panel:valid() or not of then
    return
  end
  local s = List.by_key(of) or {}
  local lines = { ("Workers of %s  (<CR> open · x stop a check · q close)"):format(s.title or of), "" }
  local rows = {}
  local function add(line, row)
    lines[#lines + 1] = line
    rows[#lines] = row
  end
  if s.ledger and s.ledger ~= "" then
    add("Summary")
    for l in (s.ledger .. "\n"):gmatch("(.-)\n") do
      add("  " .. l)
    end
    add("")
  end
  add("Workers")
  local any = false
  for _, w in ipairs(State.sessions) do
    if w.parent == of then
      any = true
      local state = w.needs_you and "needs you" or (w.state == "working" and (w.activity or "working")) or w.state or "?"
      add(("  %s · %s"):format(w.title or w.key, state), { session = w.key })
    end
  end
  if not any then
    add("  none")
  end
  add("")
  add("Checks")
  if not s.checks or #s.checks == 0 then
    add("  none")
  end
  for _, c in ipairs(s.checks or {}) do
    add(("  %s · %s · %s"):format(c.id, (c.task or ""):gsub("\n.*", ""), c.when or ""), { check = c.id })
  end
  at_row = rows
  panel:fill(lines)
end

local function act(how)
  local row = at_row[Panel.row()]
  if not row then
    return
  end
  if how == "open" and row.session then
    vim.cmd("close")
    Sessions.open(row.session)
  elseif how == "stop" and row.check then
    Client:request({ op = "unschedule", session = of, id = row.check })
  end
end

panel = Panel.new("titan://workers", "titanworkers", {
  ["<CR>"] = function() act("open") end,
  x = function() act("stop") end,
})

function W.open()
  local feed = List.need_feed()
  if not feed then
    return
  end
  of = feed.key
  panel:show(12)
  W.draw()
  vim.api.nvim_win_set_cursor(0, { 1, 0 })
end

Client.on("sessions", W.draw)

return W
