-- The session in view's workflow runs, as Claude Code's /workflows shows
-- them in its own terminal, which a session titand runs can't open: each
-- run's phases and agents, what each does now, read again every 2 seconds
-- while one runs. <CR> on an agent shows its conversation.

local Client = require("titan.client")
local List = require("titan.list")
local Panel = require("titan.panel")

local W = {}

local EVERY_MS = 2000

local panel, agent_panel
local of -- the session whose runs these are
local reply -- what titand said of them
local at_row = {} -- row -> { run, agent }
local timer

local MARKS = { running = "…", done = "✓", stopped = "■", failed = "✗", error = "✗" }

-- 754000 -> "12m 34s"
local function took(ms)
  local s = math.floor((tonumber(ms) or 0) / 1000)
  if s < 60 then
    return s .. "s"
  elseif s < 3600 then
    return ("%dm %02ds"):format(s / 60, s % 60)
  end
  return ("%dh %02dm"):format(s / 3600, (s % 3600) / 60)
end

local function given(v)
  return v ~= nil and v ~= vim.NIL and v ~= ""
end

-- A run's head: its name, how it stands, where it is, how long.
local function head(run)
  local parts = { run.name or "workflow", run.status or "?" }
  if run.status == "running" then
    if given(run.phase) then
      parts[#parts + 1] = run.phase
    end
    if given(run.started) then
      parts[#parts + 1] = took(os.time() * 1000 - run.started)
    end
  else
    if given(run.duration_ms) then
      parts[#parts + 1] = took(run.duration_ms)
    end
    if given(run.tokens) then
      parts[#parts + 1] = ("%dk tokens"):format(math.floor(run.tokens / 1000 + 0.5))
    end
    if given(run.tool_calls) then
      parts[#parts + 1] = run.tool_calls .. " tool calls"
    end
  end
  return table.concat(parts, " · ")
end

-- Its phases, the one it's in [in brackets] while it runs.
local function phases(run)
  local out = {}
  for _, p in ipairs(run.phases or {}) do
    out[#out + 1] = (run.status == "running" and p == run.phase) and ("[" .. p .. "]") or p
  end
  return table.concat(out, " → ")
end

local function agent_line(a)
  local parts = { a.label or a.id }
  if given(a.phase) then
    parts[#parts + 1] = a.phase
  end
  if given(a.model) then
    -- claude-fable-5-2 -> fable, as a run going on names it.
    parts[#parts + 1] = (a.model:gsub("^claude%-", ""):gsub("%-[%d%-]+$", ""))
  end
  if a.state ~= "running" and a.state ~= "done" then
    parts[#parts + 1] = a.state
  end
  local said = a.state == "done" and given(a.summary) and a.summary or a.last
  local line = ("    %s %s"):format(MARKS[a.state] or "·", table.concat(parts, " · "))
  return given(said) and (line .. "  —  " .. said) or line
end

local function running()
  for _, run in ipairs(reply and reply.runs or {}) do
    if run.status == "running" then
      return true
    end
  end
  return false
end

function W.draw()
  if not panel:valid() or not reply then
    return
  end
  local s = List.by_key(of) or {}
  local lines = { ("Workflows of %s  (<CR> an agent's conversation · r refresh · q close)"):format(s.title or of), "" }
  local rows = {}
  local runs = reply.runs or {}
  if given(reply.text) then
    lines[#lines + 1] = "  " .. reply.text
  elseif #runs == 0 then
    lines[#lines + 1] = "  none: this conversation hasn't run a workflow"
  end
  for _, run in ipairs(runs) do
    lines[#lines + 1] = head(run)
    rows[#lines] = { run = run }
    if #(run.phases or {}) > 0 then
      lines[#lines + 1] = "  " .. phases(run)
      rows[#lines] = { run = run }
    end
    for _, key in ipairs({ "error", "result" }) do
      if given(run[key]) then
        lines[#lines + 1] = "  " .. run[key]
        rows[#lines] = { run = run }
      end
    end
    for _, a in ipairs(run.agents or {}) do
      lines[#lines + 1] = agent_line(a)
      rows[#lines] = { run = run, agent = a }
    end
    lines[#lines + 1] = ""
  end
  at_row = rows
  panel:fill(lines)
end

local function stop()
  if timer then
    timer:stop()
    timer:close()
    timer = nil
  end
end

function W.refresh()
  if not of then
    return
  end
  Client:request({ op = "workflows", session = of }, function(m)
    if m.type ~= "workflows" then
      reply = { runs = {}, text = "Titan: " .. (m.error or "couldn't read the workflows") }
    else
      reply = m
    end
    W.draw()
    -- Read again while one runs and the list is in a window.
    if running() and panel:shown() then
      if not timer then
        timer = vim.uv.new_timer()
        timer:start(EVERY_MS, EVERY_MS, vim.schedule_wrap(function()
          if panel:shown() then
            W.refresh()
          else
            stop()
          end
        end))
      end
    else
      stop()
    end
  end)
end

-- Agent `a` of `run`: its conversation, in a buffer of its own.
local function show_agent(run, a)
  agent_panel:show()
  agent_panel:fill({ "Reading " .. (a.label or a.id) .. "'s conversation…" })
  Client:request({ op = "workflow_agent", session = of, run = run.id, agent = a.id }, function(m)
    local text = m.type == "workflow_agent" and m.text or ("Titan: " .. (m.error or "couldn't read it"))
    local lines = { ("# %s · %s   (q close)"):format(run.name or "workflow", a.label or a.id), "" }
    vim.list_extend(lines, vim.split(text or "", "\n", { plain = true }))
    agent_panel:fill(lines)
  end)
end

panel = Panel.new("titan://workflows", "titanworkflows", {
  ["<CR>"] = function()
    local row = at_row[Panel.row()]
    if row and row.agent then
      show_agent(row.run, row.agent)
    end
  end,
  r = W.refresh,
})
agent_panel = Panel.new("titan://workflow-agent", "markdown", {})

function W.open()
  local feed = List.need_feed()
  if not feed then
    return
  end
  if of ~= feed.key then
    reply = nil
  end
  of = feed.key
  panel:show(15)
  if not reply then
    panel:fill({ "Reading the workflows…" })
  end
  W.refresh()
end

return W
